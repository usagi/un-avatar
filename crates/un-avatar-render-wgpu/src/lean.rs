//! 乗り出し。U.N. Motion が肩幅で送る、いつもの座り位置からのずれ。
//!
//! 送り手が急に止まると、最後の位置に残ってしまう。届かなくなったら元の位置へ戻し、また届いたらなめらかに付いて行く。
use un_motion_frame::*;

/// これより長く届かなければ、戻し始める。
const SILENCE_NS: u64 = 300_000_000;
const RETURN_NS: f32 = 1_000_000_000.0;
const FOLLOW_NS: f32 = 300_000_000.0;

#[derive(Default)]
pub(super) struct Lean {
	/// 最後に届いた位置だけを持つコマ。
	last: Option<UNMotionFrame>,
	heard: u64,
	sampled: u64,
	/// 0 は元の位置、1 は届いた位置。
	strength: f32,
}

fn root(frame: &UNMotionFrame) -> Option<&TransformSample> {
	frame.body.as_ref()?.humanoid.as_ref()?.root.as_ref()
}

fn is_lean(frame: &UNMotionFrame) -> bool {
	frame.header.length_unit == LengthUnit::ShoulderWidth && root(frame).is_some_and(|r| r.translation.is_some())
}

fn scale(frame: &mut UNMotionFrame, by: f32) {
	let root = frame.body.as_mut().and_then(|b| b.humanoid.as_mut()).and_then(|h| h.root.as_mut());
	if let Some(at) = root.and_then(|r| r.translation.as_mut()) {
		*at = Vec3f {
			x: at.x * by,
			y: at.y * by,
			z: at.z * by,
		};
	}
}

impl Lean {
	pub(super) fn hear(&mut self, frame: &UNMotionFrame, now: u64) {
		if is_lean(frame) {
			self.heard = now;
		}
	}

	/// `out` は、この描画で当てるコマ。位置に強さを掛け、届いていない間は戻すコマを足す。
	pub(super) fn apply(&mut self, now: u64, out: &mut Vec<UNMotionFrame>) {
		let Some(newest) = out.iter().rposition(|f| root(f).is_some()) else {
			return self.settle(now, out);
		};
		if !is_lean(&out[newest]) {
			// 体の移動を別の決まりで送る物へ替わった。
			*self = Self::default();
			return;
		}
		if self.last.is_none() {
			self.sampled = now;
		}
		let mut last = UNMotionFrame::new(out[newest].header.sequence);
		last.header = out[newest].header.clone();
		last.sender_id = out[newest].sender_id.clone();
		last.body = out[newest].body.as_ref().map(|b| BodyMotion {
			tracking_state: b.tracking_state,
			confidence: b.confidence,
			humanoid: Some(HumanoidPose {
				root: root(&out[newest]).cloned(),
				bones: vec![],
			}),
		});
		self.last = Some(last);
		self.step(now);
		let by = self.eased();
		for frame in out.iter_mut().filter(|f| is_lean(f)) {
			scale(frame, by);
		}
	}

	fn settle(&mut self, now: u64, out: &mut Vec<UNMotionFrame>) {
		let before = self.strength;
		self.step(now);
		if self.strength != before
			&& let Some(last) = &self.last
		{
			let mut frame = last.clone();
			scale(&mut frame, self.eased());
			out.push(frame);
		}
	}

	fn step(&mut self, now: u64) {
		let dt = now.saturating_sub(self.sampled) as f32;
		self.sampled = now;
		self.strength = if now.saturating_sub(self.heard) > SILENCE_NS {
			self.strength - dt / RETURN_NS
		} else {
			self.strength + dt / FOLLOW_NS
		}
		.clamp(0.0, 1.0);
	}

	fn eased(&self) -> f32 {
		self.strength * self.strength * (3.0 - 2.0 * self.strength)
	}
}

#[cfg(test)]
mod tests {
	use super::super::motion_playback::Playback;
	use super::*;

	const MS: u64 = 1_000_000;

	fn frame(sequence: u64, z: f32) -> UNMotionFrame {
		let mut f = UNMotionFrame::new(sequence);
		f.header.length_unit = LengthUnit::ShoulderWidth;
		f.header.expected_dt_ns = Some(33 * MS);
		f.body = Some(BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: Some(TransformSample {
					translation: Some(Vec3f { x: 0.0, y: 0.0, z }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				bones: vec![],
			}),
		});
		f
	}

	/// 10 ms ごとに描き、`send` が返した物を受け取る。描いた位置を返す。
	fn run(playback: &mut Playback, from: u64, to: u64, send: impl Fn(u64) -> Option<UNMotionFrame>, shown: &mut f32) -> Vec<f32> {
		(from / 10..to / 10)
			.map(|tick| {
				let now = tick * 10 * MS;
				if tick % 3 == 0
					&& let Some(f) = send(tick)
				{
					playback.push(&f, now);
				}
				let mut out = vec![];
				playback.sample(now, &mut out);
				for f in &out {
					if let Some(at) = root(f).and_then(|r| r.translation.as_ref()) {
						*shown = at.z;
					}
				}
				*shown
			})
			.collect()
	}

	#[test]
	fn a_lean_returns_smoothly_when_the_sender_vanishes_and_follows_again() {
		let (mut playback, mut shown) = (Playback::default(), 0.0);
		let steady = |tick| Some(frame(tick, 1.0));
		let up = run(&mut playback, 1000, 2000, steady, &mut shown);
		assert_eq!(shown, 1.0);
		let kept = run(&mut playback, 2000, 2250, |_| None, &mut shown);
		assert!(kept.iter().all(|z| *z == 1.0), "a short gap moves nothing");
		let down = run(&mut playback, 2250, 9000, |_| None, &mut shown);
		assert_eq!(shown, 0.0);
		let again = run(&mut playback, 9000, 10000, steady, &mut shown);
		assert_eq!(shown, 1.0);
		for moved in [up, down, again] {
			assert!(moved.windows(2).all(|w| (w[1] - w[0]).abs() < 0.08), "{moved:?}");
		}
	}

	#[test]
	fn a_lean_returns_while_the_same_sender_goes_on_without_it() {
		let (mut playback, mut shown) = (Playback::default(), 0.0);
		run(&mut playback, 1000, 2000, |tick| Some(frame(tick, 1.0)), &mut shown);
		let bones_only = |tick| {
			let mut f = frame(tick, 0.0);
			let pose = f.body.as_mut()?.humanoid.as_mut()?;
			pose.bones.push(BoneSample {
				bone: HumanoidBone::Head,
				transform: pose.root.take()?,
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			});
			Some(f)
		};
		run(&mut playback, 2000, 4000, bones_only, &mut shown);
		assert_eq!(shown, 0.0);
	}

	#[test]
	fn a_position_in_metres_is_left_alone() {
		let (mut playback, mut shown) = (Playback::default(), 0.0);
		let metres = |tick| {
			let mut f = frame(tick, 1.0);
			f.header.length_unit = LengthUnit::Meter;
			Some(f)
		};
		run(&mut playback, 1000, 1050, metres, &mut shown);
		run(&mut playback, 1050, 4000, |_| None, &mut shown);
		assert_eq!(shown, 1.0);
	}
}
