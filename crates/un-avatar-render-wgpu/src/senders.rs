//! 同じ人の動きをいくつもの送り手が送る時、部位ごとに1つだけを選ぶ。決まりは UNMF 2 の `docs/schema.md`。
//!
//! 先に測った物を送った方を使い、1秒途切れたら替わる。混ぜると、関節や表情が2人の間で震える。
//! 同じ送り手の別のストリームは、1つの送り手として重ねる。

use un_motion_frame::*;

const HOLD_NS: u64 = 1_000_000_000;
/// 覚えておく表情の数。壊れた送り手が名前を変え続けても、増え続けないように。
const EXPRESSION_LIMIT: usize = 512;

#[derive(Clone, Debug, PartialEq)]
struct Sender {
	id: Option<String>,
	/// `id` が無い時だけ使う。
	fallback: Option<(CoordinateSpace, Option<String>, Option<String>)>,
}

impl Sender {
	fn of(frame: &UNMotionFrame) -> Self {
		let id = frame.sender_id.clone();
		let fallback = id.is_none().then(|| {
			(
				frame.header.coordinate_space,
				frame.metadata.producer.clone(),
				frame.header.stream_id.clone(),
			)
		});
		Self { id, fallback }
	}
}

#[derive(Default)]
struct Slot {
	user: Option<Sender>,
	measured: Option<u64>,
	seen: u64,
}

impl Slot {
	/// この部位に `sender` を使うか。測っていない物 (保った手など) は、使っている送り手から席を奪わない。
	fn take(&mut self, sender: &Sender, measured: bool, now: u64) -> bool {
		let gone = |t: u64| now.saturating_sub(t) >= HOLD_NS;
		let free = match &self.user {
			None => true,
			Some(user) if user == sender => true,
			Some(_) if measured => self.measured.is_none_or(gone),
			Some(_) => gone(self.seen),
		};
		if !free {
			return false;
		}
		if self.user.as_ref() != Some(sender) {
			self.user = Some(sender.clone());
			self.measured = None;
		}
		self.seen = now;
		if measured {
			self.measured = Some(now);
		}
		true
	}
}

/// 0 でない値を最後に入れた送り手とストリーム。
struct Raised {
	name: String,
	sender: Sender,
	stream: Option<String>,
}

#[derive(Default)]
pub(super) struct Senders {
	body: Slot,
	expressions: Slot,
	/// `FaceMotion.head`。頭だけをカメラが、表情を電話が送ることがあるので、表情とは別に選ぶ。
	head: Slot,
	eyes: Slot,
	hands: [Slot; 2],
	voice: Slot,
	speech: Slot,
	/// 体の骨として頭・左手・右手が来た時刻。同じ関節を書く `face.head` と `wrist` より先に使う。
	bones: [Option<u64>; 3],
	raised: Vec<Raised>,
}

fn measured(state: Option<SampleState>) -> bool {
	matches!(state.unwrap_or(SampleState::Valid), SampleState::Valid | SampleState::Inferred)
}

fn is_eye(bone: HumanoidBone) -> bool {
	matches!(bone, HumanoidBone::LeftEye | HumanoidBone::RightEye)
}

fn bare(name: &str) -> &str {
	name.strip_prefix("arkit:").unwrap_or(name)
}

fn is_eye_look(name: &str) -> bool {
	bare(name).get(..7).is_some_and(|n| n.eq_ignore_ascii_case("eyeLook"))
}

impl Senders {
	/// 使わない部位を `frame` から外す。
	pub(super) fn choose(&mut self, frame: &mut UNMotionFrame, now: u64) {
		let sender = Sender::of(frame);
		self.choose_body(frame, &sender, now);
		self.choose_face(frame, &sender, now);
		if let Some(eyes) = &frame.eyes {
			let good = eyes.tracking_state != TrackingState::Lost && measured(frame.parts.eyes.state);
			if !self.eyes.take(&sender, good, now) {
				frame.eyes = None;
			}
		}
		let states = [frame.parts.left_hand.state, frame.parts.right_hand.state];
		for (i, part) in [&mut frame.left_hand, &mut frame.right_hand].into_iter().enumerate() {
			let Some(hand) = part else { continue };
			let good =
				hand.tracking_state != TrackingState::Lost && measured(states[i]) && (hand.wrist.is_some() || !hand.fingers.is_empty());
			if !self.hands[i].take(&sender, good, now) {
				*part = None;
			} else if self.has_bone(i + 1, now) {
				hand.wrist = None;
			}
		}
		let slot = match frame.mouth.as_ref().map(|m| m.origin) {
			Some(MouthOrigin::Voice) => &mut self.voice,
			Some(MouthOrigin::Speech) => &mut self.speech,
			Some(MouthOrigin::Unknown) | None => return,
		};
		if !slot.take(&sender, true, now) {
			frame.mouth = None;
		}
	}

	fn has_bone(&self, index: usize, now: u64) -> bool {
		self.bones[index].is_some_and(|t| now.saturating_sub(t) < HOLD_NS)
	}

	fn choose_body(&mut self, frame: &mut UNMotionFrame, sender: &Sender, now: u64) {
		let Some(body) = &frame.body else { return };
		let lost = body.tracking_state == TrackingState::Lost;
		let pose = body.humanoid.as_ref();
		let mut bones = pose.iter().flat_map(|p| &p.bones).filter(|b| !is_eye(b.bone)).peekable();
		// 目の骨だけを送る物は、体の送り手ではない。
		if !lost && bones.peek().is_none() && pose.is_none_or(|p| p.root.is_none()) {
			return;
		}
		let good =
			!lost && measured(frame.parts.body.state) && (pose.is_some_and(|p| p.root.is_some()) || bones.any(|b| measured(Some(b.state))));
		if !self.body.take(sender, good, now) {
			frame.body = None;
			return;
		}
		for (time, bone) in self
			.bones
			.iter_mut()
			.zip([HumanoidBone::Head, HumanoidBone::LeftHand, HumanoidBone::RightHand])
		{
			if lost {
				*time = None;
			} else if pose.is_some_and(|p| p.bones.iter().any(|b| b.bone == bone && b.state != SampleState::Missing)) {
				*time = Some(now);
			}
		}
	}

	fn choose_face(&mut self, frame: &mut UNMotionFrame, sender: &Sender, now: u64) {
		let has_head_bone = self.has_bone(0, now);
		let Some(face) = &mut frame.face else { return };
		let lost = face.tracking_state == TrackingState::Lost;
		let part = measured(frame.parts.face.state);
		let had_head = self.head.user.as_ref() == Some(sender);
		let keeps_head = if lost || face.head.is_some() {
			self.head.take(sender, !lost && part && face.head.is_some(), now)
		} else {
			false
		};
		if !keeps_head || has_head_bone {
			face.head = None;
		}
		// 表情を送っていない事を、理由つきで言っている。頭だけの顔が、ほかの送り手の表情を消さないように。
		let silent = !lost && frame.parts.face.absence.is_some();
		let mut own = face.expressions.iter().filter(|e| !is_eye_look(&e.name)).peekable();
		// 目の表情だけを足す物は、顔の送り手ではない。
		let only_eyes = !lost && own.peek().is_none() && self.expressions.user.as_ref() != Some(sender);
		let good = !lost && part && own.any(|e| measured(Some(e.state)));
		if silent {
			face.expressions.clear();
		} else if !only_eyes {
			if self.expressions.take(sender, good, now) {
				if !lost {
					let stream = &frame.header.stream_id;
					// VMC は、来た物だけを写し取るので、省いた事に意味が無い。
					self.fill_omitted(face, sender, stream, frame.header.coordinate_space != CoordinateSpace::Vmc);
				}
			} else {
				face.expressions.clear();
			}
		}
		let taken_from_other = lost && !had_head && self.expressions.user.as_ref() != Some(sender);
		if (face.head.is_none() && face.expressions.is_empty() && !lost) || taken_from_other {
			frame.face = None;
		}
	}

	/// 載せなくなった表情を 0 にする。前の送り手だけが上げていた表情も戻す。
	fn fill_omitted(&mut self, face: &mut FaceMotion, sender: &Sender, stream: &Option<String>, full: bool) {
		let given = |face: &FaceMotion, name: &str| face.expressions.iter().any(|e| bare(&e.name).eq_ignore_ascii_case(bare(name)));
		self.raised.retain(|r| {
			let ours = &r.sender == sender;
			if given(face, &r.name) {
				return false;
			}
			if ours && (!full || &r.stream != stream) {
				return true;
			}
			face.expressions.push(ExpressionSample {
				name: r.name.clone(),
				value: 0.,
				confidence: 1.,
				source_index: None,
				state: SampleState::Valid,
			});
			false
		});
		for e in face.expressions.iter().filter(|e| e.value != 0. && e.state != SampleState::Missing) {
			if self.raised.len() == EXPRESSION_LIMIT {
				break;
			}
			self.raised.push(Raised {
				name: e.name.clone(),
				sender: sender.clone(),
				stream: stream.clone(),
			});
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	const MS: u64 = 1_000_000;

	fn from(sender: &str, stream: &str) -> UNMotionFrame {
		let mut f = UNMotionFrame::new(0);
		f.header.coordinate_space = CoordinateSpace::UNMotion;
		f.header.stream_id = Some(stream.into());
		f.sender_id = Some(sender.into());
		f
	}
	fn turned() -> TransformSample {
		TransformSample {
			translation: None,
			rotation: Some(Quatf {
				x: 0.,
				y: 0.,
				z: 0.,
				w: 1.,
			}),
			scale: None,
			linear_velocity: None,
			angular_velocity: None,
		}
	}
	fn body(mut f: UNMotionFrame, bones: &[HumanoidBone], state: SampleState) -> UNMotionFrame {
		let bones = bones.iter().map(|&bone| BoneSample {
			bone,
			transform: turned(),
			confidence: 1.,
			source_index: None,
			state,
		});
		f.body = Some(BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: bones.collect(),
			}),
		});
		f
	}
	fn face(mut f: UNMotionFrame, head: bool, expressions: &[(&str, f32)]) -> UNMotionFrame {
		f.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			head: head.then(turned),
			expressions: expressions
				.iter()
				.map(|&(name, value)| ExpressionSample {
					name: name.into(),
					value,
					confidence: 1.,
					source_index: None,
					state: SampleState::Valid,
				})
				.collect(),
		});
		f
	}
	fn mouth(sender: &str, origin: MouthOrigin) -> UNMotionFrame {
		let mut f = from(sender, "mouth");
		f.mouth = Some(MouthMotion {
			origin,
			..Default::default()
		});
		f
	}
	fn pass(s: &mut Senders, mut f: UNMotionFrame, now: u64) -> UNMotionFrame {
		s.choose(&mut f, now * MS);
		f
	}
	fn values(f: &UNMotionFrame) -> Vec<(&str, f32)> {
		f.face
			.iter()
			.flat_map(|f| &f.expressions)
			.map(|e| (e.name.as_str(), e.value))
			.collect()
	}
	const VALID: SampleState = SampleState::Valid;
	const HEAD: &[HumanoidBone] = &[HumanoidBone::Head];

	#[test]
	fn the_first_sender_keeps_a_part_until_it_is_silent_for_a_second() {
		let mut s = Senders::default();
		assert!(pass(&mut s, body(from("a", ""), HEAD, VALID), 0).body.is_some());
		assert!(pass(&mut s, body(from("b", ""), HEAD, VALID), 10).body.is_none());
		// 部位が違えば、別の送り手から採る。
		assert_eq!(values(&pass(&mut s, face(from("b", ""), false, &[("jawOpen", 0.5)]), 10)).len(), 1);
		// 同じ送り手の別のストリームは重ねる。
		assert!(pass(&mut s, body(from("a", "gesture"), HEAD, VALID), 500).body.is_some());
		assert!(pass(&mut s, body(from("b", ""), HEAD, VALID), 1499).body.is_none());
		assert!(pass(&mut s, body(from("b", ""), HEAD, VALID), 1500).body.is_some());
		assert!(
			pass(&mut s, body(from("a", ""), HEAD, VALID), 1510).body.is_none(),
			"戻っても替えない"
		);
	}

	#[test]
	fn a_pose_nobody_measured_gives_way_and_never_takes_over() {
		let mut s = Senders::default();
		assert!(pass(&mut s, body(from("a", ""), HEAD, SampleState::Fallback), 0).body.is_some());
		assert!(pass(&mut s, body(from("b", ""), HEAD, SampleState::Held), 10).body.is_none());
		assert!(pass(&mut s, body(from("b", ""), HEAD, VALID), 20).body.is_some());
		assert!(pass(&mut s, body(from("a", ""), HEAD, SampleState::Fallback), 30).body.is_none());
		// 保っているだけになって1秒たてば、測っている方へ替わる。
		for t in (100..=1000).step_by(100) {
			assert!(pass(&mut s, body(from("b", ""), HEAD, SampleState::Held), t).body.is_some());
		}
		assert!(pass(&mut s, body(from("a", ""), HEAD, VALID), 1020).body.is_some());
	}

	#[test]
	fn a_lost_notice_counts_only_from_the_sender_in_use() {
		let mut s = Senders::default();
		pass(&mut s, face(body(from("a", ""), HEAD, VALID), false, &[("jawOpen", 0.5)]), 0);
		let lost = |sender| {
			let mut f = face(body(from(sender, ""), &[], VALID), false, &[]);
			f.body.as_mut().unwrap().tracking_state = TrackingState::Lost;
			f.face.as_mut().unwrap().tracking_state = TrackingState::Lost;
			f
		};
		let f = pass(&mut s, lost("b"), 10);
		assert!(f.body.is_none() && f.face.is_none());
		let f = pass(&mut s, lost("a"), 20);
		assert!(f.body.is_some() && f.face.is_some());
		// 頭だけを任せている送り手が見失った事は、表情が別の送り手の物でも伝える。
		let mut s = Senders::default();
		pass(&mut s, face(from("a", ""), true, &[]), 0);
		pass(&mut s, face(from("b", ""), false, &[("jawOpen", 0.5)]), 0);
		assert!(pass(&mut s, lost("a"), 10).face.is_some());
	}

	#[test]
	fn a_phone_adds_a_face_to_the_body_of_a_camera() {
		let mut s = Senders::default();
		// 電話が先に始まり、頭と表情を送る。
		let phone = || face(from("phone", ""), true, &[("jawOpen", 0.5)]);
		assert!(pass(&mut s, phone(), 0).face.unwrap().head.is_some());
		// カメラの体は止められず、頭は骨の方を使う。
		assert!(pass(&mut s, body(from("camera", ""), HEAD, VALID), 10).body.is_some());
		let f = pass(&mut s, phone(), 20);
		assert!(f.face.as_ref().unwrap().head.is_none());
		assert_eq!(values(&f), [("jawOpen", 0.5)]);
		// 表情を切ったカメラの頭は、電話の表情を消さない。
		let mut f = face(from("camera", ""), true, &[]);
		f.parts.face.absence = Some(Absence::Disabled);
		assert!(pass(&mut s, f, 30).face.is_none());
		assert_eq!(values(&pass(&mut s, phone(), 40)), [("jawOpen", 0.5)]);
		// 体が止まれば、電話の頭が戻る。
		assert!(pass(&mut s, phone(), 1010).face.unwrap().head.is_some());
	}

	#[test]
	fn an_omitted_expression_returns_to_zero_once() {
		let mut s = Senders::default();
		pass(&mut s, face(from("a", "x"), false, &[("jawOpen", 0.5), ("Joy", 1.)]), 0);
		pass(&mut s, face(from("a", "y"), false, &[("Angry", 1.)]), 5);
		assert_eq!(
			values(&pass(&mut s, face(from("a", "x"), false, &[("JawOpen", 0.4)]), 10)),
			[("JawOpen", 0.4), ("Joy", 0.)]
		);
		assert_eq!(
			values(&pass(&mut s, face(from("a", "x"), false, &[("jawOpen", 0.4)]), 20)),
			[("jawOpen", 0.4)]
		);
		// `face` の無いフレームは、何も言っていない。
		assert!(pass(&mut s, body(from("a", "x"), HEAD, VALID), 30).face.is_none());
		// 替わった送り手が知らない表情も戻す。
		assert_eq!(
			values(&pass(&mut s, face(from("b", "x"), false, &[("jawOpen", 0.1)]), 1100)),
			[("jawOpen", 0.1), ("Angry", 0.)]
		);
	}

	#[test]
	fn vmc_keeps_what_it_did_not_repeat() {
		let mut s = Senders::default();
		let vmc = |names: &[(&str, f32)]| {
			let mut f = face(UNMotionFrame::new(0), false, names);
			f.header.coordinate_space = CoordinateSpace::Vmc;
			f
		};
		pass(&mut s, vmc(&[("Joy", 1.), ("A", 1.)]), 0);
		assert_eq!(values(&pass(&mut s, vmc(&[("A", 0.5)]), 10)), [("A", 0.5)]);
	}

	#[test]
	fn an_eye_tracker_does_not_take_the_face_or_the_body() {
		let mut s = Senders::default();
		let eyes = || {
			let bones = body(from("eyes", ""), &[HumanoidBone::LeftEye], VALID);
			face(bones, false, &[("eyeLookInLeft", 0.5)])
		};
		let f = pass(&mut s, eyes(), 0);
		assert!(f.body.is_some() && values(&f).len() == 1);
		let camera = || face(body(from("camera", ""), HEAD, VALID), false, &[("jawOpen", 0.5)]);
		let f = pass(&mut s, camera(), 10);
		assert!(f.body.is_some() && values(&f).len() == 1);
		let f = pass(&mut s, eyes(), 20);
		assert!(f.body.is_some() && values(&f).len() == 1);
	}

	#[test]
	fn a_wrist_yields_to_the_hand_bone() {
		let mut s = Senders::default();
		pass(&mut s, body(from("a", ""), &[HumanoidBone::LeftHand], VALID), 0);
		let mut f = from("b", "");
		let hand = HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			wrist: Some(turned()),
			fingers: vec![],
		};
		(f.left_hand, f.right_hand) = (Some(hand.clone()), Some(hand));
		let f = pass(&mut s, f, 10);
		assert!(f.left_hand.unwrap().wrist.is_none());
		assert!(f.right_hand.unwrap().wrist.is_some());
	}

	#[test]
	fn the_first_mouth_is_kept_until_it_falls_silent() {
		use MouthOrigin::*;
		let mut s = Senders::default();
		assert!(pass(&mut s, mouth("a", Voice), 0).mouth.is_some());
		assert!(pass(&mut s, mouth("b", Voice), 10).mouth.is_none());
		assert!(pass(&mut s, mouth("b", Speech), 11).mouth.is_some());
		assert!(pass(&mut s, mouth("b", Voice), 999).mouth.is_none());
		assert!(pass(&mut s, mouth("b", Voice), 1000).mouth.is_some());
	}
}
