//! 待ち姿。動きが届かない部位を、腕を下ろして息をし、まばたきをする姿へなめらかに移す。
//!
//! 届いた動きには手を加えない。骨は、届いた向きを控えてから混ぜ、次のコマの前に元へ戻す。

use super::{Quat, UnaDocument, humanoid_node_index};
use std::collections::BTreeMap;
use un_motion_frame::*;

const SECOND: f32 = 1e9;
/// これだけ途切れたら、待ち姿へ移り始める。短い途切れや、送り手の入れ替わりでは動かない。
const WAIT_NS: u64 = 2_000_000_000;
const RISE: f32 = 1.6;
const FALL: f32 = 0.4;

const TORSO: usize = 0;
const HEAD: usize = 1;
const ARMS: [usize; 2] = [2, 3];
const HANDS: [usize; 2] = [4, 5];
const FACE: usize = 6;
const WRISTS: [usize; 2] = [7, 8];
const PARTS: usize = 9;

use HumanoidBone as Bone;
const BONES: [(&str, Bone, usize); 24] = [
	("hips", Bone::Hips, TORSO),
	("spine", Bone::Spine, TORSO),
	("chest", Bone::Chest, TORSO),
	("upperChest", Bone::UpperChest, TORSO),
	("leftUpperLeg", Bone::LeftUpperLeg, TORSO),
	("leftLowerLeg", Bone::LeftLowerLeg, TORSO),
	("leftFoot", Bone::LeftFoot, TORSO),
	("leftToes", Bone::LeftToes, TORSO),
	("rightUpperLeg", Bone::RightUpperLeg, TORSO),
	("rightLowerLeg", Bone::RightLowerLeg, TORSO),
	("rightFoot", Bone::RightFoot, TORSO),
	("rightToes", Bone::RightToes, TORSO),
	("neck", Bone::Neck, HEAD),
	("head", Bone::Head, HEAD),
	("leftShoulder", Bone::LeftShoulder, ARMS[0]),
	("leftUpperArm", Bone::LeftUpperArm, ARMS[0]),
	("leftLowerArm", Bone::LeftLowerArm, ARMS[0]),
	("leftHand", Bone::LeftHand, WRISTS[0]),
	("rightShoulder", Bone::RightShoulder, ARMS[1]),
	("rightUpperArm", Bone::RightUpperArm, ARMS[1]),
	("rightLowerArm", Bone::RightLowerArm, ARMS[1]),
	("rightHand", Bone::RightHand, WRISTS[1]),
	("leftEye", Bone::LeftEye, FACE),
	("rightEye", Bone::RightEye, FACE),
];
const FINGERS: [(&str, Finger, [f32; 3]); 4] = [
	("Index", Finger::Index, [10., 16., 8.]),
	("Middle", Finger::Middle, [14., 20., 10.]),
	("Ring", Finger::Ring, [17., 23., 12.]),
	("Little", Finger::Little, [19., 25., 12.]),
];
const LIDS: [&str; 2] = ["EyeBlinkLeft", "EyeBlinkRight"];

/// どの部位の動きが、最後にいつ届いたか。再生側は途切れた後も動きを作り続けるので、受け取った所で控える。
#[derive(Clone, Default)]
pub(super) struct Heard([Option<u64>; PARTS]);

impl Heard {
	pub fn hear(&mut self, frame: &UNMotionFrame, now: u64) {
		let mut mark = |part: usize| self.0[part] = Some(now);
		let body = frame.body.as_ref().filter(|b| b.tracking_state != TrackingState::Lost);
		for bone in body.and_then(|b| b.humanoid.as_ref()).map_or(&[][..], |p| &p.bones) {
			if bone.state != SampleState::Missing
				&& bone.transform.rotation.is_some()
				&& let Some((_, _, part)) = BONES.iter().find(|(_, b, _)| *b == bone.bone)
			{
				mark(*part);
				// 腕だけが届く時の手首は、腕の先に任せる。
				if let Some(side) = ARMS.iter().position(|arm| arm == part) {
					mark(WRISTS[side]);
				}
			}
		}
		if let Some(face) = frame.face.as_ref().filter(|f| f.tracking_state != TrackingState::Lost) {
			if face.head.is_some() {
				mark(HEAD);
			}
			if face.expressions.iter().any(|e| e.state != SampleState::Missing) {
				mark(FACE);
			}
		}
		if frame.eyes.as_ref().is_some_and(|e| e.tracking_state != TrackingState::Lost) {
			mark(FACE);
		}
		for (side, hand) in [&frame.left_hand, &frame.right_hand].into_iter().enumerate() {
			if hand
				.as_ref()
				.is_some_and(|h| h.tracking_state != TrackingState::Lost && !h.fingers.is_empty())
			{
				mark(HANDS[side]);
			}
			if hand
				.as_ref()
				.is_some_and(|h| h.tracking_state != TrackingState::Lost && h.wrist.is_some())
			{
				mark(WRISTS[side]);
			}
		}
	}

	fn live(&self, part: usize, now: u64) -> bool {
		self.0[part].is_some_and(|at| now.saturating_sub(at) < WAIT_NS)
	}
}

#[derive(Default)]
struct Blink {
	/// 閉じ始めてからの秒数。負の間は待つ。
	at: f32,
}

#[derive(Default)]
struct Look {
	from: [f32; 2],
	to: [f32; 2],
	at: f32,
	until: f32,
}

struct Joint {
	node: usize,
	part: usize,
	/// 届いた動きのまま、混ぜる前の姿。
	tracked: [f32; 16],
}

pub(super) struct Idle {
	on: bool,
	strength: [f32; PARTS],
	sampled: Option<u64>,
	/// 並べたアバターの息がそろわないよう、始まりをずらす。
	time: f32,
	seed: u32,
	blink: Blink,
	look: Look,
	joints: Option<Vec<Joint>>,
	/// 骨が、混ぜた姿になっている。
	mixed: bool,
	/// 届いた表情の、最後の値。
	faces: BTreeMap<String, f32>,
	lids: bool,
	/// まぶたを開いた値へ戻し終えていない。
	lidded: bool,
}

impl Idle {
	pub fn new(seed: u32) -> Self {
		let mut idle = Self {
			on: false,
			strength: [0.; PARTS],
			sampled: None,
			time: 0.,
			seed,
			blink: Blink { at: -2. },
			look: Look::default(),
			joints: None,
			mixed: false,
			faces: BTreeMap::new(),
			lids: false,
			lidded: false,
		};
		idle.time = idle.random(0., 600.);
		idle
	}

	pub fn set_enabled(&mut self, on: bool) {
		self.on = on;
	}

	/// 体が替わった。姿と表情は、新しい体で控え直す。
	pub fn reset_rig(&mut self) {
		self.joints = None;
		self.mixed = false;
		self.faces.clear();
		self.lids = false;
		self.lidded = false;
	}

	pub fn active(&self) -> bool {
		self.on || self.mixed || self.lidded || self.strength.iter().any(|s| *s > 0.)
	}

	fn random(&mut self, from: f32, to: f32) -> f32 {
		self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
		from + (to - from) * ((self.seed >> 8) as f32 / (1 << 24) as f32)
	}

	/// 届いた動きを当てる前に、骨を届いた姿へ戻す。
	pub fn restore(&mut self, doc: &mut UnaDocument) {
		if !std::mem::take(&mut self.mixed) {
			return;
		}
		let (Some(joints), Some(scene)) = (&self.joints, &mut doc.scene) else {
			return;
		};
		for joint in joints {
			scene.nodes[joint.node].transform = joint.tracked;
		}
	}

	/// 描く前に当てた、届いた表情を覚える。
	pub fn note(&mut self, frame: &UNMotionFrame) {
		for e in frame.face.iter().flat_map(|f| &f.expressions) {
			if e.name.to_ascii_lowercase().contains("blink") {
				self.lids = true;
			}
			if let Some(value) = self.faces.get_mut(&e.name) {
				*value = e.value;
			} else {
				self.faces.insert(e.name.clone(), e.value);
			}
		}
	}

	/// 時を進め、当てるコマを作る。`arms`: 腕と指も受け持つ。`lids`: アバターが自分ではまばたきをしない。
	pub fn frame(&mut self, heard: &Heard, now: u64, arms: bool, lids: bool) -> Option<UNMotionFrame> {
		let first = self.sampled.is_none();
		let seconds = self.sampled.map_or(0., |t| (now.saturating_sub(t) as f32 / SECOND).min(0.25));
		self.sampled = Some(now);
		for part in 0..PARTS {
			let ours = self.on && (arms || !((ARMS[0]..=HANDS[1]).contains(&part) || WRISTS.contains(&part))) && !heard.live(part, now);
			let step = if ours { seconds / RISE } else { -seconds / FALL };
			// 呼んだ直後は、腕を広げた姿を見せずに始める。
			self.strength[part] = if ours && first {
				1.
			} else {
				(self.strength[part] + step).clamp(0., 1.)
			};
		}
		if self.strength.iter().all(|s| *s == 0.) && !self.lidded {
			return None;
		}
		self.time += seconds;
		Some(self.pose(seconds, heard.live(FACE, now), lids || self.lids))
	}

	fn pose(&mut self, seconds: f32, face_live: bool, lids: bool) -> UNMotionFrame {
		let t = self.time;
		// 周期の合わない波を重ね、同じ動きを繰り返して見えないようにする。
		let drift = |a: f32, b: f32, phase: f32| ((t / a + phase).sin() * 0.62 + (t / b + phase * 1.7).sin() * 0.38).clamp(-1., 1.);
		let breath = (t * std::f32::consts::TAU / 4.3).sin();
		let deg = |x: f32, y: f32, z: f32| {
			Quat::from_rotation_y(y.to_radians()) * Quat::from_rotation_x(x.to_radians()) * Quat::from_rotation_z(z.to_radians())
		};
		let (roll, turn) = (drift(1.9, 3.1, 0.4), drift(2.7, 4.3, 2.1));
		let mut bones = Vec::with_capacity(BONES.len());
		for (_, bone, part) in BONES {
			if self.strength[part] <= 0. || part == FACE {
				continue;
			}
			use Bone::*;
			bones.push(sample(
				bone,
				match bone {
					Spine => deg(0.4 - breath * 0.3, turn * 0.9, roll * 0.9),
					Chest => deg(-breath * 0.7, turn * 0.8, -roll * 0.5),
					UpperChest => deg(-breath * 0.5, 0., 0.),
					Neck => deg(0.8 + breath * 0.5, drift(3.7, 2.3, 1.3) * 1.6, -roll * 0.5),
					Head => deg(
						0.6 + breath * 0.5 + drift(2.9, 5.3, 3.3) * 1.1,
						drift(3.7, 2.3, 1.1) * 2.6,
						drift(4.1, 2.6, 0.2) * 1.3,
					),
					LeftShoulder => deg(0., 0., 2. - breath * 0.7),
					RightShoulder => deg(0., 0., -2. + breath * 0.7),
					// 体の揺れにつられず、下へ垂れる。
					LeftUpperArm => deg(0., 3., 69. - roll * 0.6 + breath * 0.5),
					RightUpperArm => deg(0., -3., -69. - roll * 0.6 - breath * 0.5),
					LeftLowerArm => deg(0., 11. + drift(3.3, 5.1, 0.9), 2.),
					RightLowerArm => deg(0., -11. + drift(3.6, 4.7, 2.9), -2.),
					LeftHand => deg(0., 0., 4.),
					RightHand => deg(0., 0., -4.),
					_ => Quat::IDENTITY,
				},
			));
		}
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.header.length_unit = LengthUnit::Meter;
		frame.body = (!bones.is_empty()).then(|| BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			humanoid: Some(HumanoidPose { root: None, bones }),
		});
		for (side, sign) in [1., -1.].into_iter().enumerate() {
			if self.strength[HANDS[side]] > 0. {
				let fingers = FINGERS.iter().map(|(_, finger, curl)| FingerPose {
					finger: *finger,
					joints: curl.iter().map(|c| rotation(deg(0., 0., sign * c))).collect(),
					confidence: 1.,
				});
				let hand = HandMotion {
					tracking_state: TrackingState::Valid,
					confidence: 1.,
					wrist: None,
					fingers: fingers.collect(),
				};
				*[&mut frame.left_hand, &mut frame.right_hand][side] = Some(hand);
			}
		}
		self.face(&mut frame, seconds, face_live, lids);
		frame
	}

	fn face(&mut self, frame: &mut UNMotionFrame, seconds: f32, live: bool, lids: bool) {
		let strength = self.strength[FACE];
		let put = |name: &str, value: f32| ExpressionSample {
			name: name.to_string(),
			value,
			confidence: 1.,
			source_index: None,
			state: SampleState::Valid,
		};
		let mut expressions = Vec::new();
		if live {
			// 届いた顔には触れない。届かないまぶただけ、開いて終える。
			if std::mem::take(&mut self.lidded) {
				let mine = LIDS.iter().filter(|lid| !self.faces.keys().any(|n| n.eq_ignore_ascii_case(lid)));
				expressions.extend(mine.map(|lid| put(lid, 0.)));
			}
		} else if strength > 0. {
			// 途切れた時の笑いや、閉じかけのまぶたで固まらないよう、ゆっくり素顔へ戻す。
			let calm = 1. - ease(strength);
			let kept = self
				.faces
				.iter()
				.filter(|(name, _)| !lids || !LIDS.iter().any(|l| l.eq_ignore_ascii_case(name)));
			expressions.extend(kept.map(|(name, value)| put(name, value * calm)));
			if lids {
				let shut = self.blink(seconds);
				for lid in LIDS {
					let last = self
						.faces
						.iter()
						.find(|(name, _)| name.eq_ignore_ascii_case(lid))
						.map_or(0., |(_, v)| *v);
					expressions.push(put(lid, (last * calm).max(shut * ease(strength))));
				}
				self.lidded = true;
			}
			let [yaw, pitch] = self.look(seconds).map(|v| (v * ease(strength)).to_radians());
			let direction = Vec3f {
				x: yaw.sin() * pitch.cos(),
				y: pitch.sin(),
				z: yaw.cos() * pitch.cos(),
			};
			frame.eyes = Some(EyeMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.,
				left_gaze: None,
				right_gaze: None,
				combined_gaze: Some(GazeSample {
					origin: None,
					direction,
					target: None,
					confidence: 1.,
					source_index: None,
				}),
				blink_left: None,
				blink_right: None,
			});
		} else if std::mem::take(&mut self.lidded) {
			expressions.extend(LIDS.map(|lid| put(lid, 0.)));
		}
		if !expressions.is_empty() {
			frame.face = Some(FaceMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.,
				head: None,
				expressions,
			});
		}
	}

	fn blink(&mut self, seconds: f32) -> f32 {
		self.blink.at += seconds;
		let t = self.blink.at;
		if t > 0.26 {
			// たまに、続けて2回。
			self.blink.at = if self.random(0., 1.) < 0.14 { -0.1 } else { -self.random(2., 5.6) };
			return 0.;
		}
		match t {
			..0. => 0.,
			0. ..0.08 => ease(t / 0.08),
			..0.12 => 1.,
			_ => 1. - ease((t - 0.12) / 0.14),
		}
	}

	/// 目の向き。右と上の度数。時々すっと移り、半分ほどは正面へ戻る。
	fn look(&mut self, seconds: f32) -> [f32; 2] {
		self.look.at += seconds;
		if self.look.at > self.look.until {
			let to = if self.random(0., 1.) < 0.5 {
				[0.; 2]
			} else {
				[self.random(-7., 7.), self.random(-3.5, 2.5)]
			};
			self.look = Look {
				from: self.look.to,
				to,
				at: 0.,
				until: self.random(0.9, 3.8),
			};
		}
		let k = ease((self.look.at / 0.07).min(1.));
		std::array::from_fn(|i| self.look.from[i] + (self.look.to[i] - self.look.from[i]) * k)
	}

	/// 当てる前の姿を控える。
	pub fn keep(&mut self, doc: &UnaDocument) {
		let (Some(scene), Some(profile)) = (&doc.scene, &doc.humanoid_profile) else {
			return;
		};
		let joints = self.joints.get_or_insert_with(|| {
			let bones = BONES.iter().map(|(name, _, part)| (name.to_string(), *part));
			let fingers = ["left", "right"].into_iter().zip(HANDS).flat_map(|(side, part)| {
				FINGERS
					.iter()
					.flat_map(move |(name, ..)| ["Proximal", "Intermediate", "Distal"].map(|joint| (format!("{side}{name}{joint}"), part)))
			});
			let found = bones
				.chain(fingers)
				.filter_map(|(name, part)| Some((humanoid_node_index(profile, &[&name])?, part)));
			let mut joints: Vec<Joint> = Vec::new();
			for (node, part) in found {
				if node < scene.nodes.len() && !joints.iter().any(|j| j.node == node) {
					joints.push(Joint {
						node,
						part,
						tracked: [0.; 16],
					});
				}
			}
			joints
		});
		for joint in joints {
			joint.tracked = scene.nodes[joint.node].transform;
		}
	}

	/// 待ち姿を当てた骨を、届いた姿と混ぜる。混ぜる途中の物があれば `true`。
	pub fn mix(&mut self, doc: &mut UnaDocument) -> bool {
		let (Some(joints), Some(scene)) = (&self.joints, &mut doc.scene) else {
			return false;
		};
		self.mixed = true;
		let mut between = false;
		for joint in joints {
			let k = ease(self.strength[joint.part]);
			let node = &mut scene.nodes[joint.node].transform;
			if k <= 0. {
				*node = joint.tracked;
			} else if k < 1. {
				between = true;
				let (_, idle, _) = super::Mat4::from_cols_array(node).to_scale_rotation_translation();
				let (scale, tracked, at) = super::Mat4::from_cols_array(&joint.tracked).to_scale_rotation_translation();
				*node = super::Mat4::from_scale_rotation_translation(scale, tracked.slerp(idle, k), at).to_cols_array();
			}
		}
		between
	}
}

fn ease(t: f32) -> f32 {
	t * t * (3. - 2. * t)
}

fn rotation(q: Quat) -> TransformSample {
	TransformSample {
		translation: None,
		rotation: Some(Quatf {
			x: q.x,
			y: q.y,
			z: q.z,
			w: q.w,
		}),
		scale: None,
		linear_velocity: None,
		angular_velocity: None,
	}
}

fn sample(bone: Bone, q: Quat) -> BoneSample {
	BoneSample {
		bone,
		transform: rotation(q),
		confidence: 1.,
		source_index: None,
		state: SampleState::Valid,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const TICK: u64 = 16_666_667;

	fn idle() -> Idle {
		let mut idle = Idle::new(7);
		idle.set_enabled(true);
		idle
	}

	fn tracked(smile: f32) -> UNMotionFrame {
		let mut f = UNMotionFrame::new(0);
		f.body = Some(BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![sample(Bone::Head, Quat::IDENTITY)],
			}),
		});
		f.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			head: None,
			expressions: vec![ExpressionSample {
				name: "smile".into(),
				value: smile,
				confidence: 1.,
				source_index: None,
				state: SampleState::Valid,
			}],
		});
		f
	}

	fn value(f: &UNMotionFrame, name: &str) -> Option<f32> {
		f.face.as_ref()?.expressions.iter().find(|e| e.name == name).map(|e| e.value)
	}

	#[test]
	fn an_avatar_without_motion_stands_from_its_first_frame() {
		let mut idle = idle();
		let f = idle.frame(&Heard::default(), 0, true, true).unwrap();
		assert_eq!(idle.strength, [1.; PARTS]);
		let bones = &f.body.unwrap().humanoid.unwrap().bones;
		assert!(bones.iter().any(|b| b.bone == Bone::LeftUpperArm) && f.left_hand.is_some());
	}

	#[test]
	fn only_silent_parts_are_taken_over_and_given_back() {
		let (mut idle, mut heard) = (idle(), Heard::default());
		heard.hear(&tracked(1.), 0);
		idle.note(&tracked(1.));
		let f = idle.frame(&heard, 0, true, true).unwrap();
		assert_eq!((idle.strength[HEAD], idle.strength[FACE], idle.strength[ARMS[0]]), (0., 0., 1.));
		assert!(f.eyes.is_none() && value(&f, "smile").is_none());
		// 途切れて2秒は待ち、その後ゆっくり素顔へ戻る。
		let mut last = 1.;
		for i in 1..300 {
			let f = idle.frame(&heard, i * TICK, true, true).unwrap();
			if i * TICK < WAIT_NS {
				assert_eq!(value(&f, "smile"), None);
			} else {
				let now = value(&f, "smile").unwrap();
				assert!(now <= last && last - now < 0.05, "{last} {now}");
				last = now;
			}
		}
		assert_eq!((last, idle.strength[HEAD]), (0., 1.));
		// 戻って来たら、すぐに譲る。まぶたは開いて終える。
		heard.hear(&tracked(0.5), 300 * TICK);
		let f = idle.frame(&heard, 300 * TICK, true, true).unwrap();
		assert_eq!((value(&f, LIDS[0]), value(&f, "smile")), (Some(0.), None));
		let f = idle.frame(&heard, 301 * TICK, true, true).unwrap();
		assert!(f.face.is_none() && f.eyes.is_none());
		for i in 302..330 {
			idle.frame(&heard, i * TICK, true, true);
		}
		assert_eq!((idle.strength[HEAD], idle.strength[ARMS[0]]), (0., 1.));
	}

	/// 手首だけに付けた追跡具は、腕の動きは任せ、手首は譲らない。
	#[test]
	fn a_tracker_on_the_wrist_keeps_the_wrist() {
		let (mut idle, mut heard) = (idle(), Heard::default());
		let mut f = UNMotionFrame::new(0);
		f.left_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			wrist: Some(sample(Bone::LeftHand, Quat::IDENTITY).transform),
			fingers: vec![],
		});
		heard.hear(&f, 0);
		let f = idle.frame(&heard, 0, true, true).unwrap();
		assert_eq!(
			(idle.strength[WRISTS[0]], idle.strength[WRISTS[1]], idle.strength[ARMS[0]]),
			(0., 1., 1.)
		);
		let bones = &f.body.unwrap().humanoid.unwrap().bones;
		assert!(!bones.iter().any(|b| b.bone == Bone::LeftHand) && bones.iter().any(|b| b.bone == Bone::LeftUpperArm));
		let mut heard = Heard::default();
		let mut f = UNMotionFrame::new(0);
		f.body = Some(BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![sample(Bone::RightLowerArm, Quat::IDENTITY)],
			}),
		});
		heard.hear(&f, 0);
		assert!(heard.live(ARMS[1], 0) && heard.live(WRISTS[1], 0) && !heard.live(WRISTS[0], 0));
	}

	#[test]
	fn it_blinks_a_few_times_a_minute_and_never_jumps() {
		let mut idle = idle();
		let (mut shut, mut blinks) = (false, 0);
		let mut before: Option<Vec<Quat>> = None;
		for i in 0..3600 {
			let f = idle.frame(&Heard::default(), i * TICK, true, true).unwrap();
			let lid = value(&f, LIDS[0]).unwrap();
			assert!((0. ..=1.).contains(&lid));
			blinks += usize::from(lid > 0.9 && !shut);
			shut = lid > 0.9;
			let pose: Vec<Quat> = f
				.body
				.unwrap()
				.humanoid
				.unwrap()
				.bones
				.iter()
				.map(|b| b.transform.rotation.map(|r| Quat::from_xyzw(r.x, r.y, r.z, r.w)).unwrap())
				.collect();
			if let Some(before) = &before {
				for (a, b) in before.iter().zip(&pose) {
					assert!(a.angle_between(*b).to_degrees() < 0.12);
				}
			}
			before = Some(pose);
		}
		assert!((10..30).contains(&blinks), "{blinks}");
	}

	#[test]
	fn the_chosen_arm_pose_and_the_makers_blinks_stay() {
		let mut idle = idle();
		let f = idle.frame(&Heard::default(), 0, false, false).unwrap();
		assert!(f.left_hand.is_none() && f.right_hand.is_none() && f.face.is_none());
		assert!(!f.body.unwrap().humanoid.unwrap().bones.iter().any(|b| b.bone == Bone::LeftUpperArm));
	}

	#[test]
	fn turning_it_off_ends_it() {
		let mut idle = idle();
		idle.frame(&Heard::default(), 0, true, true);
		idle.set_enabled(false);
		assert!((1..60).any(|i| idle.frame(&Heard::default(), i * TICK, true, true).is_none()));
		assert!(!idle.active());
		assert!(Idle::new(1).frame(&Heard::default(), 0, true, true).is_none());
	}
}
