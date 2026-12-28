//! Linear, non-interruptible pose switches. The newest request wins while
//! the current blend is locked. No intermediate expression is written back
//! into the integer selector.
use std::{
	collections::BTreeMap,
	time::{Duration, Instant},
};

pub(super) struct Pose {
	pub id: String,
	pub seconds: f32,
	pub repeat: bool,
	pub weights: BTreeMap<String, f32>,
}

pub(super) struct Track {
	started: Instant,
	from: BTreeMap<String, f32>,
	current: Pose,
	pending: Option<(Instant, Pose)>,
	complete: bool,
}

impl Track {
	pub fn new(started: Instant, values: &BTreeMap<String, f32>, current: Pose) -> Self {
		let from = current
			.weights
			.keys()
			.map(|key| (key.clone(), values.get(key).copied().unwrap_or_default()))
			.collect();
		Self {
			started,
			from,
			current,
			pending: None,
			complete: false,
		}
	}

	// At 60 Hz the final pose is displayed for one tick before the next
	// AnyState evaluation. Advance over identical self transitions in O(1).
	fn next_start(&self, now: Instant) -> Instant {
		if self.current.seconds == 0.0 {
			return now;
		}
		let elapsed = now.saturating_duration_since(self.started).as_secs_f64() * 60.0;
		let period = (self.current.seconds * 60.0).ceil() as f64 + 1.0;
		let cycles = if self.current.repeat {
			((elapsed - 1e-5) / period).ceil().max(1.0)
		} else {
			1.0
		};
		self.started + Duration::from_secs_f64(cycles * period / 60.0)
	}

	fn switch(&mut self, start: Instant, pose: Pose) {
		self.from = std::mem::replace(&mut self.current, pose).weights;
		self.started = start;
		self.complete = false;
	}

	fn advance(&mut self, now: Instant) {
		if self.pending.as_ref().is_some_and(|(start, _)| now >= *start)
			&& let Some((start, pose)) = self.pending.take()
		{
			self.switch(start, pose);
		}
	}

	pub fn request(&mut self, now: Instant, pose: Pose) {
		self.advance(now);
		if pose.id == self.current.id {
			self.pending = None;
			self.complete = false;
			return;
		}
		let start = self.next_start(now);
		if start <= now {
			self.switch(now, pose);
		} else {
			self.pending = Some((start, pose));
		}
	}

	pub fn owns(&self, id: &str) -> bool {
		self.current.id == id || self.pending.as_ref().is_some_and(|(_, p)| p.id == id)
	}
	pub fn target_id(&self) -> &str {
		self.pending.as_ref().map_or(&self.current.id, |(_, p)| &p.id)
	}

	pub fn sample(&mut self, now: Instant, mut write: impl FnMut(&str, f32, &str)) {
		self.advance(now);
		if self.complete {
			return;
		}
		let t = if self.current.seconds > 0.0 {
			(now.saturating_duration_since(self.started).as_secs_f32() / self.current.seconds).min(1.0)
		} else {
			1.0
		};
		for (name, &end) in &self.current.weights {
			let start = self.from.get(name).copied().unwrap_or_default();
			write(name, if t >= 1.0 { end } else { start + (end - start) * t }, self.target_id());
		}
		self.complete = t >= 1.0;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	fn pose(id: &str, value: f32) -> Pose {
		Pose {
			id: id.into(),
			seconds: 0.05,
			repeat: false,
			weights: BTreeMap::from([("mouth".into(), value)]),
		}
	}
	fn sample(t: &mut Track, at: Instant) -> Option<f32> {
		let mut value = None;
		t.sample(at, |_, w, _| value = Some(w));
		value
	}
	#[test]
	fn latest_request_waits_then_crossfades_from_completed_pose() {
		let z = Instant::now();
		let at = |ms| z + Duration::from_millis(ms);
		let mut t = Track::new(z, &BTreeMap::new(), pose("joy", 1.));
		t.request(at(10), pose("off", 0.));
		t.request(at(20), pose("fun", 0.5));
		assert_eq!(t.target_id(), "fun");
		assert_eq!(sample(&mut t, at(25)), Some(0.5));
		assert_eq!(sample(&mut t, at(50)), Some(1.));
		assert!((sample(&mut t, at(92)).unwrap() - 0.746667).abs() < 0.0001);
		assert_eq!(sample(&mut t, at(120)), Some(0.5));
		assert_eq!(sample(&mut t, at(130)), None);
		t.request(at(140), pose("fun", 0.5));
		assert_eq!(sample(&mut t, at(140)), Some(0.5));
	}
	#[test]
	fn repeating_pose_cancels_pending_and_releases_at_next_boundary() {
		let z = Instant::now();
		let at = |ms| z + Duration::from_millis(ms);
		let mut t = Track::new(
			z,
			&BTreeMap::new(),
			Pose {
				repeat: true,
				..pose("joy", 1.)
			},
		);
		t.request(at(10), pose("fun", 0.5));
		t.request(at(20), pose("joy", 1.));
		assert!(!t.owns("fun"));
		assert_eq!(sample(&mut t, at(80)), Some(1.));
		t.request(
			at(90),
			Pose {
				seconds: 0.,
				..pose("off", 0.)
			},
		);
		assert_eq!(sample(&mut t, at(110)), None);
		assert_eq!(sample(&mut t, at(134)), Some(0.));
	}
}
