//! 体の部位ごとに、いまどこから動きが届いているか。画面に出して、つなぎ間違いを見つけやすくする。

use un_motion_frame::*;

/// これだけ途切れた送り先は、もう見せない。
const HOLD_NS: u64 = 1_000_000_000;
/// 送り手が書く名前を、そのまま長く出さない。
const NAME_CHARS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Part {
	Body,
	Face,
	Eyes,
	Hands,
	Mouth,
}

const PARTS: [Part; 5] = [Part::Body, Part::Face, Part::Eyes, Part::Hands, Part::Mouth];

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Source {
	pub part: Part,
	/// `vmc`、または送り手が名乗った名前。
	pub from: String,
}

#[derive(Default)]
pub(super) struct Sources([Option<(String, u64)>; PARTS.len()]);

fn name(frame: &UNMotionFrame) -> String {
	if frame.header.coordinate_space == CoordinateSpace::Vmc {
		return "vmc".into();
	}
	let given = frame.metadata.producer.as_deref().unwrap_or_default();
	given.trim().chars().filter(|c| !c.is_control()).take(NAME_CHARS).collect()
}

fn alive(state: TrackingState) -> bool {
	state != TrackingState::Lost
}

fn carries(frame: &UNMotionFrame, part: Part) -> bool {
	match part {
		Part::Body => frame.body.as_ref().is_some_and(|b| {
			let bone =
				|b: &BoneSample| b.state != SampleState::Missing && !matches!(b.bone, HumanoidBone::LeftEye | HumanoidBone::RightEye);
			alive(b.tracking_state) && b.humanoid.as_ref().is_some_and(|h| h.root.is_some() || h.bones.iter().any(bone))
		}),
		Part::Face => frame.face.as_ref().is_some_and(|f| {
			alive(f.tracking_state) && (f.head.is_some() || f.expressions.iter().any(|e| e.state != SampleState::Missing))
		}),
		Part::Eyes => frame
			.eyes
			.as_ref()
			.is_some_and(|e| alive(e.tracking_state) && (e.combined_gaze.is_some() || e.left_gaze.is_some() || e.right_gaze.is_some())),
		Part::Hands => [&frame.left_hand, &frame.right_hand]
			.into_iter()
			.flatten()
			.any(|h| alive(h.tracking_state) && (h.wrist.is_some() || !h.fingers.is_empty())),
		Part::Mouth => frame.mouth.is_some(),
	}
}

impl Sources {
	/// `frame` は、使う送り手を選んだ後の物。
	pub(super) fn note(&mut self, frame: &UNMotionFrame, now: u64) {
		for (slot, part) in self.0.iter_mut().zip(PARTS) {
			if !carries(frame, part) {
				continue;
			}
			// 同じ送り手が同じ部位を2つの入力から重ねる時に、名前がちらつかないように。
			match slot {
				Some((from, seen)) if now.saturating_sub(*seen) < HOLD_NS => {
					if *from == name(frame) {
						*seen = now;
					}
				}
				_ => *slot = Some((name(frame), now)),
			}
		}
	}

	pub(super) fn list(&self, now: u64) -> Vec<Source> {
		self.0
			.iter()
			.zip(PARTS)
			.filter_map(|(slot, part)| {
				let (from, seen) = slot.as_ref()?;
				(now.saturating_sub(*seen) < HOLD_NS).then(|| Source { part, from: from.clone() })
			})
			.collect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn hand(producer: Option<&str>, space: CoordinateSpace, state: TrackingState) -> UNMotionFrame {
		let mut f = UNMotionFrame::new(0);
		f.header.coordinate_space = space;
		f.metadata.producer = producer.map(String::from);
		f.left_hand = Some(HandMotion {
			tracking_state: state,
			confidence: 1.,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Index,
				joints: vec![],
				confidence: 1.,
			}],
		});
		f
	}

	#[test]
	fn a_part_names_one_source_until_it_falls_silent() {
		let mut s = Sources::default();
		s.note(&hand(Some("cam\n"), CoordinateSpace::UNMotion, TrackingState::Valid), 0);
		s.note(&hand(None, CoordinateSpace::Vmc, TrackingState::Valid), 10);
		assert_eq!(
			s.list(20),
			[Source {
				part: Part::Hands,
				from: "cam".into()
			}]
		);
		assert!(s.list(HOLD_NS).is_empty());
		s.note(&hand(None, CoordinateSpace::Vmc, TrackingState::Valid), HOLD_NS);
		assert_eq!(s.list(HOLD_NS)[0].from, "vmc");
	}

	#[test]
	fn a_lost_part_is_not_arriving() {
		let mut s = Sources::default();
		s.note(&hand(None, CoordinateSpace::UNMotion, TrackingState::Lost), 0);
		assert!(s.list(0).is_empty());
	}
}
