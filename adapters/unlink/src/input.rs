//! Read from the render tick so the previous generation cannot live in a second interpolation queue.
use super::*;
use std::{collections::HashMap, io, time::Instant};
use un_motion_frame_link::{
	Change,
	host::{Local, Reader},
	motion::{
		live::{CHANNELS, Channel, Item, Series},
		*,
	},
};
pub struct Input {
	start: Instant,
	clock: u64,
	readers: Vec<(String, Reader)>,
	inbox: Inbox,
	cache: HashMap<(Channel, Series), UNMotionFrame>,
}
impl Input {
	pub fn open(keys: &[String], external: bool) -> Result<Option<Self>> {
		let routes: Vec<_> = keys.iter().map(|key| Local::configured(key)).collect::<Result<_>>()?;
		if routes.iter().all(Option::is_none) {
			return Ok(None);
		}
		if external || routes.iter().any(Option::is_none) {
			return Err(io::Error::other("mixed local/legacy routes require explicit assignment"));
		}
		Self::from_routes(keys, routes.into_iter().flatten().collect()).map(Some)
	}
	pub fn from_routes(keys: &[String], routes: Vec<Local>) -> Result<Self> {
		if keys.is_empty() || keys.len() != routes.len() {
			return Err(io::ErrorKind::InvalidInput.into());
		}
		let actors = routes.iter().filter_map(|r| r.subject.as_deref()).collect::<Vec<_>>();
		let inbox = match actors.as_slice() {
			[] => owner(
				&keys
					.iter()
					.map(|s| {
						let key = s.trim_end_matches('/');
						// The dedicated UNDR helper publishes only the owner's voice on lip.
						(key, if key == "lip" { Source::Microphone } else { Source::Tracking })
					})
					.collect::<Vec<_>>(),
			)?,
			[id] if keys.len() == 1 => companion(&keys[0], id)?,
			_ => return Err(io::Error::other("one renderer cannot combine different subjects")),
		};
		let start = Instant::now();
		let readers = keys
			.iter()
			.zip(routes)
			.map(|(key, r)| Ok((key.trim_end_matches('/').to_string(), r.subscribe(key)?)))
			.collect::<Result<_>>()?;
		Ok(Self {
			start,
			clock: 0,
			readers,
			inbox,
			cache: HashMap::new(),
		})
	}
	pub fn has(&self, channel: Channel) -> bool {
		self.inbox.state().items(channel).next().is_some()
	}
	pub fn drain(&mut self, out: &mut Vec<UNMotionFrame>) -> Result<usize> {
		let cutoff = Instant::now();
		let mut last = cutoff;
		let mut updates = Vec::new();
		for (key, reader) in &self.readers {
			for _ in 0..64 {
				let Some((at, event)) = reader.poll()? else { break };
				last = last.max(at);
				updates.push((at, key, event));
			}
		}
		updates.sort_by_key(|u| u.0);
		let mut count = 0;
		let cache = &mut self.cache;
		for (at, key, event) in updates {
			// A different reader may have advanced the shared clock since this event was queued.
			let received = self.clock.max(at.duration_since(self.start).as_nanos() as u64);
			let change = self.inbox.update_with(key, received, event, |report, frame| {
				if let Some(series) = &report.accepted_series {
					for &c in &report.accepted {
						let mut split = UNMotionFrame::new(frame.header.sequence);
						split.header.clone_from(&frame.header);
						split.metadata.clone_from(&frame.metadata);
						split.sources.clone_from(&frame.sources);
						split.subject.clone_from(&frame.subject);
						split.sender_id.clone_from(&frame.sender_id);
						match c {
							Body => {
								split.body.clone_from(&frame.body);
								split.parts.body = frame.parts.body;
							}
							Eyes => {
								split.eyes.clone_from(&frame.eyes);
								split.parts.eyes = frame.parts.eyes;
							}
							Head | Expressions => {
								split.face.clone_from(&frame.face);
								split.parts.face = frame.parts.face;
							}
							LeftHand => {
								split.left_hand.clone_from(&frame.left_hand);
								split.parts.left_hand = frame.parts.left_hand;
							}
							RightHand => {
								split.right_hand.clone_from(&frame.right_hand);
								split.parts.right_hand = frame.parts.right_hand;
							}
							Speech | Voice => split.mouth.clone_from(&frame.mouth),
							Unknown => continue,
						}
						cache.insert((c, series.clone()), split);
					}
				}
			});
			match change {
				Ok(Change::Connected | Change::Disconnected) => cache.retain(|(_, s), _| s.origin.route != *key),
				Ok(Change::Motion(_)) => count += 1,
				Ok(Change::Retrying(_)) => {}
				Err(e) => eprintln!("UNLink rejected {key}: {e}"),
			}
		}
		let now = last.duration_since(self.start).as_nanos() as u64;
		self.inbox.tick(now)?;
		self.clock = now;
		let state = self.inbox.state();
		// A newer stream of the same sender can temporarily mask every item.
		// Keep that sender's other stream until the receiver drops its ownership.
		// The receiver bounds the number of series per generation.
		cache.retain(|(c, s), _| state.selected(*c) == Some(&s.origin));
		for c in CHANNELS {
			for ((part, s), raw) in cache.iter().filter(|((part, _), _)| *part == c) {
				if !state.items(c).any(|(_, effective, _)| effective == s) {
					continue;
				}
				let accepted = |item| state.get(*part, &item).is_some_and(|(who, _)| who == s);
				let mut f = raw.clone();
				if let Some(b) = f.body.as_mut().and_then(|b| b.humanoid.as_mut()) {
					if !accepted(Item::Root) {
						b.root = None;
					}
					b.bones.retain(|v| accepted(Item::Bone(v.bone)));
				}
				if let Some(face) = &mut f.face {
					if !accepted(Item::Head) || state.get(Body, &Item::Bone(HumanoidBone::Head)).is_some() {
						face.head = None;
					}
					face.expressions.retain(|e| accepted(Item::Expression(e.name.clone())));
					if face.head.is_none() && face.expressions.is_empty() {
						continue;
					}
				}
				if let Some(e) = &mut f.eyes {
					if !accepted(Item::LeftGaze) {
						e.left_gaze = None;
					}
					if !accepted(Item::RightGaze) {
						e.right_gaze = None;
					}
					if !accepted(Item::CombinedGaze) {
						e.combined_gaze = None;
					}
					if !accepted(Item::BlinkLeft) {
						e.blink_left = None;
					}
					if !accepted(Item::BlinkRight) {
						e.blink_right = None;
					}
				}
				if let Some(h) = f.left_hand.as_mut().or(f.right_hand.as_mut()) {
					let bone = if c == LeftHand {
						HumanoidBone::LeftHand
					} else {
						HumanoidBone::RightHand
					};
					if !accepted(Item::Wrist) || state.get(Body, &Item::Bone(bone)).is_some() {
						h.wrist = None;
					}
					h.fingers.retain(|v| accepted(Item::Finger(v.finger)));
				}
				out.push(f);
			}
		}
		Ok(count)
	}
}
