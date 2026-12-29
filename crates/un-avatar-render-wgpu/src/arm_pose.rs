//! Humanoid fallback applied after retargeting and before secondary motion.
//! Each joint owns its last incoming rotation, independently of the displayed
//! blend. Recompute the shoulder relative to the hips to keep wrists steady
//! while the chest turns. Never write translations or stretch bones.

use super::input_devices::{ARM, Grip, Reach};
use super::{Mat4, Quat, UnaDocument, UnaSceneNode, Vec3, humanoid_node_index, scene_parent_indices};
use std::time::Instant;
use un_avatar_core::{ArmPose, ArmPoseMode};
use un_motion_frame::{HumanoidBone as Bone, SampleState, TrackingState, UNMotionFrame};

#[derive(Default)]
pub(super) struct Controller {
	pub config: ArmPose,
	/// 手元の機器を使う手の行き先。
	pub reach: [Option<Reach>; 2],
	/// カメラに映った手より、手元の機器を優先するか。
	pub over_camera: bool,
	place: Option<Mat4>,
	stepped: Option<Instant>,
	rig: Option<Rig>,
	unavailable: bool,
}
struct Rig {
	arms: [Arm; 2],
	hips: Vec<usize>,
	basis: Quat,
	origin: Vec3,
	rest_hips: Quat,
}
struct Curl {
	id: usize,
	finger: un_motion_frame::Finger,
	segment: usize,
	axis: Vec3,
	/// 手から先、この関節まで。
	chain: Vec<usize>,
	joint: Joint,
}
struct Arm {
	/// 前のコマで使った設定と、手首の行き先。
	config: ArmPose,
	wrist: Option<Vec3>,
	fingers: Vec<Curl>,
	sign: f32,
	ids: [usize; 3],
	paths: [Vec<usize>; 3],
	rest: [Mat4; 3],
	joints: [Joint; 3],
}
#[derive(Default)]
struct Joint {
	last: Option<Instant>,
	measured: Option<Quat>,
	raw: Option<Quat>,
	output: Option<Quat>,
	transition: Option<(Instant, Quat)>,
	live: bool,
}
/// 人差し指から小指までの番号。
fn slot(finger: un_motion_frame::Finger) -> Option<usize> {
	use un_motion_frame::Finger::*;
	[Index, Middle, Ring, Little].iter().position(|f| *f == finger)
}
/// 姿の変え方。
#[derive(Clone, Copy, Default)]
struct How {
	/// 選んだ形が替わった所か。
	changed: bool,
	/// 映った手より、選んだ形を優先するか。
	over_camera: bool,
}
fn world(nodes: &[UnaSceneNode], path: &[usize]) -> Mat4 {
	path.iter()
		.fold(Mat4::IDENTITY, |m, &i| m * Mat4::from_cols_array(&nodes[i].transform))
}
fn rot(m: Mat4) -> Quat {
	m.to_scale_rotation_translation().1.normalize()
}
fn pos(m: Mat4) -> Vec3 {
	m.w_axis.truncate()
}
fn is_measured(state: SampleState) -> bool {
	matches!(state, SampleState::Valid | SampleState::Inferred)
}
pub(super) fn synthetic(notes: &[String], side: usize) -> bool {
	let prefix = ["mediapipe.stability left_arm=", "mediapipe.stability right_arm="][side];
	notes.iter().any(|n| {
		matches!(
			n.strip_prefix(prefix),
			Some("held" | "rest_pose_hands_missing" | "hold_hands_missing" | "drop_hands_missing")
		)
	})
}
impl Joint {
	fn sample(&mut self, now: Instant, base: Quat, how: How) -> Quat {
		let How { changed, over_camera } = how;
		let live = !over_camera && self.last.is_some_and(|t| now.duration_since(t).as_millis() < 160);
		if live != self.live || (changed && !live) {
			self.transition = self.output.map(|q| (now, q));
			self.live = live;
		}
		let mut target = if live { self.measured.unwrap_or(base) } else { base };
		if let Some((start, from)) = self.transition {
			let t = now.duration_since(start).as_secs_f32() / 0.22;
			if t >= 1. {
				self.transition = None;
			} else {
				target = from.slerp(target, t * t * (3. - 2. * t));
			}
		}
		self.output = Some(target);
		target
	}
}

impl Rig {
	fn new(doc: &UnaDocument, nodes: &[UnaSceneNode]) -> Option<Self> {
		let profile = doc.humanoid_profile.as_ref()?;
		let parents = scene_parent_indices(doc.scene.as_ref()?);
		let id = |name: &str| humanoid_node_index(profile, &[name]).filter(|&i| i < nodes.len());
		let path = |mut i: usize| {
			let mut p = vec![i];
			while let Some(&Some(parent)) = parents.get(i) {
				if parent >= nodes.len() || p.len() >= nodes.len() {
					return None;
				}
				p.push(parent);
				i = parent;
			}
			p.reverse();
			Some(p)
		};
		let arm = |side: &str, sign| {
			let ids = [
				id(&format!("{side}UpperArm"))?,
				id(&format!("{side}LowerArm"))?,
				id(&format!("{side}Hand"))?,
			];
			let paths = [path(ids[0])?, path(ids[1])?, path(ids[2])?];
			if !paths[1].starts_with(&paths[0]) || !paths[2].starts_with(&paths[1]) {
				return None;
			}
			let rest = paths.each_ref().map(|p| world(nodes, p));
			if rest.iter().any(|m| !m.is_finite() || m.determinant().abs() < 1e-12)
				|| rest.windows(2).any(|p| pos(p[0]).distance(pos(p[1])) < 1e-5)
			{
				return None;
			}
			let mut fingers = Vec::new();
			use un_motion_frame::Finger::*;
			for (name, finger) in [
				("Index", Index),
				("Middle", Middle),
				("Ring", Ring),
				("Little", Little),
				("Thumb", Thumb),
			] {
				// 親指の付け根から数えた名前は、VRM 1.0 とほかで1つずれる。
				let palm = finger == Thumb && id(&format!("{side}ThumbMetacarpal")).is_some();
				let parts = if palm {
					["Metacarpal", "Proximal", "Distal"]
				} else {
					["Proximal", "Intermediate", "Distal"]
				};
				for (segment, part) in parts.into_iter().enumerate() {
					if let Some(i) = id(&format!("{side}{name}{part}"))
						&& let Some(p) = path(i)
						&& p.starts_with(&paths[2])
					{
						let axis = Vec3::Z;
						fingers.push(Curl {
							id: i,
							finger,
							segment,
							axis,
							chain: p[paths[2].len()..].to_vec(),
							joint: Default::default(),
						});
					}
				}
			}
			Some(Arm {
				config: Default::default(),
				wrist: None,
				fingers,
				ids,
				paths,
				sign,
				rest,
				joints: Default::default(),
			})
		};
		let arms = [arm("left", 1.)?, arm("right", -1.)?];
		let hips = path(id("hips")?)?;
		let h = world(nodes, &hips);
		let [a, b] = arms.each_ref().map(|a| pos(a.rest[0]));
		let origin = (a + b) * 0.5;
		let x = (a - b).try_normalize()?;
		let z = x.cross(origin - pos(h)).try_normalize()?;
		let basis = Quat::from_mat3(&glam::Mat3::from_cols(x, z.cross(x), z));
		let mut arms = arms;
		for arm in &mut arms {
			for finger in &mut arm.fingers {
				finger.axis = rot(world(nodes, &path(finger.id)?)).inverse() * (basis * Vec3::Z);
			}
		}
		Some(Self {
			arms,
			hips,
			basis,
			origin,
			rest_hips: rot(h),
		})
	}
}

fn wrist_turn(s: f32, c: ArmPose) -> Quat {
	let pad = c.mode == ArmPoseMode::Gamepad;
	let angle = |x: f32| (s * x).to_radians();
	// Reflection across the sagittal plane negates axial Y and Z, never X.
	// Reversing X as well turns both palms in the same direction.
	Quat::from_euler(
		glam::EulerRot::YZX,
		angle(if pad { -110. } else { -97. }),
		angle((if pad { -5. } else { -8. }) + c.pitch.clamp(-20., 20.)),
		((if pad { -72. } else { -6. }) - c.roll.clamp(-20., 20.)).to_radians(),
	)
}

/// `aim` は手首の行き先と向き。無ければ、選んだ形の決まった所。
fn solve(s: f32, c: ArmPose, a: Vec3, b: Vec3, d: Vec3, root: Vec3, aim: Option<(Vec3, Quat)>) -> [Quat; 3] {
	let pad = c.mode == ArmPoseMode::Gamepad;
	let l = a.distance(b);
	let r = b.distance(d);
	let span = l + r;
	let offset = |x: f32| x.clamp(-20., 20.) * 0.01;
	let width = if pad {
		0.275
	} else if s > 0. {
		0.275
	} else {
		0.437
	};
	let height = if pad { -0.34 } else { -0.41 };
	let depth = if pad {
		0.525
	} else if s > 0. {
		0.60
	} else {
		0.55
	};
	let rest = Vec3::new(
		s * (width + offset(c.width)).max(0.13),
		height + offset(c.height),
		depth + offset(c.depth),
	) * span;
	let (target, wrist) = aim.unwrap_or_else(|| (rest, wrist_turn(s, c)));
	let v = target - root;
	let u = v.normalize_or(Vec3::Z);
	let len = v.length().clamp((l - r).abs() + l.min(r) * 0.001, span - l.min(r) * 0.02);
	let h = (l * l - r * r + len * len) / (2. * len);
	let pole = Vec3::new(s * 0.47, -1., -0.45);
	let radial = (pole - u * pole.dot(u)).normalize_or(u.any_orthonormal_vector());
	let elbow = u * h + Quat::from_axis_angle(u, (s * c.elbow.clamp(-20., 20.)).to_radians()) * radial * (l * l - h * h).max(0.).sqrt();
	[
		Quat::from_rotation_arc((b - a).normalize(), elbow.normalize()),
		Quat::from_rotation_arc(wrist * (d - b).normalize(), (u * len - elbow).normalize()) * wrist,
		wrist,
	]
}

impl Arm {
	/// 休んだ姿から指だけを曲げた時の、手首から `grip` までの向きと長さ (世界の軸のまま)。
	fn grip(&self, rest: &[UnaSceneNode], grip: Grip, curls: &[[f32; 3]; 4], down: Vec3, arm: f32) -> Vec3 {
		use un_motion_frame::Finger::*;
		let hand = pos(self.rest[2]);
		let plain = (hand - pos(self.rest[1])).normalize_or_zero() * arm;
		let joints = |finger| {
			let mut m = self.rest[2];
			let mut from = 0;
			let mut seen = Vec::new();
			for curl in self.fingers.iter().filter(|c| c.finger == finger) {
				for &node in curl.chain.get(from..).unwrap_or_default() {
					m *= Mat4::from_cols_array(&rest[node].transform);
				}
				from = curl.chain.len();
				if let Some(slot) = slot(finger) {
					m *= Mat4::from_quat(self.bend(curl, curls[slot][curl.segment]));
				}
				seen.push(pos(m) - hand);
			}
			seen
		};
		match grip {
			Grip::Tip(finger) => match joints([Index, Middle, Ring, Little][finger.min(3)])[..] {
				[.., a, b] => b + (b - a) * 0.8,
				_ => plain * 0.32 + down * arm * 0.06,
			},
			Grip::Palm => {
				let knuckles: Vec<_> = [Index, Little].into_iter().filter_map(|f| joints(f).first().copied()).collect();
				let middle = if knuckles.is_empty() {
					plain * 0.18
				} else {
					knuckles.iter().sum::<Vec3>() / knuckles.len() as f32
				};
				middle * 0.75 + down * arm * 0.035
			}
		}
	}

	fn bend(&self, curl: &Curl, degrees: f32) -> Quat {
		Quat::from_axis_angle(curl.axis.normalize(), (-self.sign * degrees).to_radians())
	}

	/// 親指の付け根を、先が `goal` を向くように回す。`turned` は、休んだ姿の手から今の手への回し。
	fn thumb(&self, rest: &[UnaSceneNode], goal: Vec3, turned: Quat) -> Option<Quat> {
		let mut chain = self.fingers.iter().filter(|c| c.finger == un_motion_frame::Finger::Thumb);
		let (first, last) = (chain.next()?, chain.next_back()?);
		let along = |chain: &[usize]| {
			chain
				.iter()
				.fold(self.rest[2], |m, &i| m * Mat4::from_cols_array(&rest[i].transform))
		};
		let (base, end) = (along(&first.chain), along(&last.chain));
		let tip = (pos(end) - pos(base)) * 1.5;
		// 手首を原点にした世界の軸で、付け根から先と、付け根から行き先。
		let want = turned.inverse() * goal - (pos(base) - pos(self.rest[2]));
		let turn = Quat::from_rotation_arc(tip.try_normalize()?, want.try_normalize()?);
		let (axis, angle) = turn.to_axis_angle();
		let turn = Quat::from_axis_angle(axis, angle.min(1.1));
		let parent = rot(along(&first.chain[..first.chain.len() - 1]));
		Some((parent.inverse() * turn * rot(base)).normalize())
	}
}

impl Controller {
	pub fn active(&self) -> bool {
		self.rig.is_some() || (!self.unavailable && self.wanted())
	}
	fn wanted(&self) -> bool {
		self.config.mode != ArmPoseMode::Off || self.reach.iter().any(Option::is_some)
	}
	/// 手元の機器を置く、体から世界への変換。長さは、腕を `ARM` とした m。
	pub fn place(&self) -> Option<Mat4> {
		self.rig.as_ref().and(self.place)
	}
	pub fn reset_rig(&mut self) {
		self.rig = None;
		self.place = None;
		self.unavailable = false;
	}
	fn prepare(&mut self, doc: &UnaDocument, nodes: &[UnaSceneNode]) {
		if self.active() && self.rig.is_none() {
			self.rig = Rig::new(doc, nodes);
			self.unavailable = self.rig.is_none();
			if self.unavailable {
				eprintln!("arm pose: incomplete humanoid arm chains")
			}
		}
	}
	pub fn observe(&mut self, doc: &UnaDocument, nodes: &[UnaSceneNode], frame: &UNMotionFrame) {
		self.prepare(doc, nodes);
		let Some(rig) = &mut self.rig else { return };
		let pose = frame
			.body
			.as_ref()
			.filter(|b| b.tracking_state != TrackingState::Lost)
			.and_then(|b| b.humanoid.as_ref());
		let now = Instant::now();
		let scene = doc.scene.as_ref().unwrap();
		for (i, arm) in rig.arms.iter_mut().enumerate() {
			let keys = if i == 0 {
				[Bone::LeftUpperArm, Bone::LeftLowerArm, Bone::LeftHand]
			} else {
				[Bone::RightUpperArm, Bone::RightLowerArm, Bone::RightHand]
			};
			let (hand, state) = if i == 0 {
				(&frame.left_hand, frame.parts.left_hand.state)
			} else {
				(&frame.right_hand, frame.parts.right_hand.state)
			};
			// Senders keep a hidden hand going with held or relaxed fingers.
			let seen = state.is_none_or(is_measured);
			let hand = hand.as_ref().filter(|h| h.tracking_state != TrackingState::Lost);
			for curl in &mut arm.fingers {
				if hand.is_some_and(|h| {
					h.fingers
						.iter()
						.any(|f| f.finger == curl.finger && f.joints.get(curl.segment).is_some_and(|j| j.rotation.is_some()))
				}) {
					let q = rot(Mat4::from_cols_array(&scene.nodes[curl.id].transform));
					curl.joint.raw = Some(q);
					if seen {
						curl.joint.measured = Some(q);
						curl.joint.last = Some(now);
					}
				}
			}
			for (j, key) in keys.into_iter().enumerate() {
				let sample = pose.and_then(|p| {
					p.bones
						.iter()
						.find(|b| b.bone == key && b.state != SampleState::Missing && b.transform.rotation.is_some())
				});
				let wrist = j == 2 && hand.and_then(|h| h.wrist.as_ref()).is_some_and(|w| w.rotation.is_some());
				if sample.is_some() || wrist {
					let joint = &mut arm.joints[j];
					let q = rot(Mat4::from_cols_array(&scene.nodes[arm.ids[j]].transform));
					joint.raw = Some(q);
					if sample.map_or(seen, |s| is_measured(s.state)) {
						joint.measured = Some(q);
						joint.last = Some(now);
					}
				}
			}
		}
	}
	pub fn apply(&mut self, doc: &mut UnaDocument, rest: &[UnaSceneNode]) -> bool {
		self.prepare(doc, rest);
		let Some(rig) = &mut self.rig else { return false };
		let nodes = &mut doc.scene.as_mut().unwrap().nodes;
		let now = Instant::now();
		let dt = self.stepped.map_or(1., |t| now.duration_since(t).as_secs_f32());
		self.stepped = Some(now);
		let mut dirty = false;
		let off = self.config.mode == ArmPoseMode::Off && self.reach.iter().all(Option::is_none);
		let delta = rot(world(nodes, &rig.hips)) * rig.rest_hips.inverse();
		let span = rig
			.arms
			.iter()
			.map(|arm| pos(arm.rest[0]).distance(pos(arm.rest[1])) + pos(arm.rest[1]).distance(pos(arm.rest[2])))
			.sum::<f32>()
			/ 2.;
		let hips = world(nodes, &rig.hips);
		self.place = Some(Mat4::from_scale_rotation_translation(
			Vec3::splat(span / ARM),
			(delta * rig.basis).normalize(),
			pos(hips) + delta * (rig.origin - pos(world(rest, &rig.hips))),
		));
		for (arm, reach) in rig.arms.iter_mut().zip(self.reach) {
			let mut config = self.config;
			if let Some(reach) = reach {
				config.mode = if reach.pad { ArmPoseMode::Gamepad } else { ArmPoseMode::Desk };
			} else if config.mode == ArmPoseMode::Off && !off {
				config.mode = ArmPoseMode::Desk;
			}
			let how = How {
				changed: arm.config != config,
				over_camera: self.over_camera,
			};
			arm.config = config;
			let [a, b, d] = arm.rest.map(|m| rig.basis.inverse() * (pos(m) - rig.origin));
			let root = rig.basis.inverse() * delta.inverse() * (pos(world(nodes, &arm.paths[0])) - pos(world(nodes, &rig.hips)))
				- rig.basis.inverse() * (rig.origin - pos(world(rest, &rig.hips)));
			let turn = Quat::from_rotation_x(reach.map_or(0., |r| r.lean)) * wrist_turn(arm.sign, config);
			let aim = reach.map(|reach| {
				let grip = arm.grip(rest, reach.grip, &reach.curls, rig.basis * Vec3::NEG_Y, span);
				let goal = reach.at * span / ARM - turn * (rig.basis.inverse() * grip);
				let from = arm.wrist.unwrap_or(goal);
				from + (goal - from) * (1. - (-dt * 26.).exp())
			});
			arm.wrist = aim;
			let rotations = solve(arm.sign, config, a, b, d, root, aim.map(|at| (at, turn)));
			let mut prior = Quat::IDENTITY;
			for (j, &id) in arm.ids.iter().enumerate() {
				let parent = &arm.paths[j][..arm.paths[j].len() - 1];
				let bind = rot(Mat4::from_cols_array(&rest[id].transform));
				let desired = rot(arm.rest[j]) * bind.inverse();
				let swing = rig.basis * rotations[j] * rig.basis.inverse();
				let local = if j == 0 {
					rot(world(nodes, parent)).inverse() * delta * swing * rot(arm.rest[j])
				} else {
					desired.inverse() * prior.inverse() * swing * rot(arm.rest[j])
				};
				prior = swing;
				let joint = &mut arm.joints[j];
				dirty |= write_joint(&mut nodes[id], joint, bind, local, now, off, how);
			}
			let thumb = reach.and_then(|r| r.thumb).zip(arm.wrist).and_then(|(goal, wrist)| {
				let turned = rig.basis * turn * rig.basis.inverse();
				arm.thumb(rest, rig.basis * (goal * span / ARM - wrist), turned)
			});
			for i in 0..arm.fingers.len() {
				let curl = &arm.fingers[i];
				let bind = rot(Mat4::from_cols_array(&rest[curl.id].transform));
				let local = if curl.finger == un_motion_frame::Finger::Thumb {
					match thumb {
						Some(turn) if curl.segment == 0 => turn,
						Some(_) => bind,
						// 親指は、選んだ形には含めない。使い終えたら届いた動きへ返す。
						None => {
							let curl = &mut arm.fingers[i];
							if curl.joint.output.take().is_some() {
								dirty |= write_joint(&mut nodes[curl.id], &mut curl.joint, bind, bind, now, true, how);
							}
							continue;
						}
					}
				} else {
					let degrees = match reach {
						Some(reach) => reach.curls[slot(curl.finger).unwrap_or(0)],
						None if config.mode == ArmPoseMode::Gamepad => [43., 58., 27.],
						None => [9., 17., 8.],
					};
					bind * arm.bend(curl, degrees[curl.segment])
				};
				let curl = &mut arm.fingers[i];
				dirty |= write_joint(&mut nodes[curl.id], &mut curl.joint, bind, local, now, off, how);
			}
		}
		if off {
			self.reset_rig();
		}
		dirty
	}
}
fn write_joint(node: &mut UnaSceneNode, joint: &mut Joint, bind: Quat, local: Quat, now: Instant, off: bool, how: How) -> bool {
	let (scale, old, t) = Mat4::from_cols_array(&node.transform).to_scale_rotation_translation();
	let q = if off {
		joint.raw.unwrap_or(bind)
	} else {
		joint.sample(now, local.normalize(), how)
	};
	if q.is_finite() && (old - q).length_squared().min((old + q).length_squared()) > 1e-12 {
		node.transform = Mat4::from_scale_rotation_translation(scale, q, t).to_cols_array();
		return true;
	}
	false
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn independent_hold_and_return() {
		let start = Instant::now();
		let at = |ms| start + std::time::Duration::from_millis(ms);
		let rest = Quat::IDENTITY;
		let target = Quat::from_rotation_x(1.);
		let mut l = Joint::default();
		let mut r = Joint::default();
		for j in [&mut l, &mut r] {
			j.sample(start, rest, How::default());
			j.last = Some(start);
			j.measured = Some(target);
			j.sample(start, rest, How::default());
		}
		for ms in (50..=600).step_by(50) {
			r.last = Some(at(ms));
			r.sample(at(ms), rest, How::default());
			l.sample(at(ms), rest, How::default());
		}
		assert_eq!(l.output, Some(rest));
		assert_eq!(r.output, Some(target));
		for ms in [650, 760, 880] {
			l.last = Some(at(ms));
			l.sample(at(ms), rest, How::default());
			if ms == 760 {
				assert!((l.output.unwrap().angle_between(rest) - 0.5).abs() < 0.001);
			}
		}
		assert_eq!(l.output, Some(target));
	}
	/// 両腕と、両手の人差し指を持つ体。
	fn body() -> UnaDocument {
		let mut nodes: Vec<UnaSceneNode> = Vec::new();
		let mut bones = serde_json::Map::new();
		let mut add = |name: &str, at: [f32; 3], parent: Option<usize>| {
			let transform = Mat4::from_translation(at.into()).to_cols_array();
			let id = nodes.len();
			nodes.push(
				serde_json::from_value(serde_json::json!({"name": name, "transform": transform, "children": [], "mesh": null})).unwrap(),
			);
			if let Some(parent) = parent {
				nodes[parent].children.push(id);
			}
			bones.insert(name.into(), id.into());
			id
		};
		let hips = add("hips", [0., 1., 0.], None);
		for (side, s) in [("left", 1.), ("right", -1.)] {
			let upper = add(&format!("{side}UpperArm"), [s * 0.1, 0.4, 0.], Some(hips));
			let lower = add(&format!("{side}LowerArm"), [s * 0.25, 0., 0.], Some(upper));
			let hand = add(&format!("{side}Hand"), [s * 0.22, 0., 0.], Some(lower));
			let mut last = add(&format!("{side}IndexProximal"), [s * 0.08, 0., 0.03], Some(hand));
			for part in ["Intermediate", "Distal"] {
				last = add(&format!("{side}Index{part}"), [s * 0.03, 0., 0.], Some(last));
			}
			let thumb = add(&format!("{side}ThumbProximal"), [s * 0.02, 0., 0.03], Some(hand));
			add(&format!("{side}ThumbDistal"), [s * 0.03, 0., 0.02], Some(thumb));
		}
		UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes,
				roots: vec![hips],
				..Default::default()
			}),
			humanoid_profile: Some(serde_json::from_value(serde_json::json!({ "bone_node_indices": bones })).unwrap()),
			..Default::default()
		}
	}

	#[test]
	fn a_hidden_hand_takes_the_chosen_shape_fingers_and_wrist_too() {
		use un_motion_frame::{Finger, FingerPose, HandMotion, Quatf, TransformSample};
		let turned = |x: f32| TransformSample {
			translation: None,
			rotation: Some(Quatf {
				x,
				y: 0.,
				z: 0.,
				w: (1. - x * x).sqrt(),
			}),
			scale: None,
			linear_velocity: None,
			angular_velocity: None,
		};
		let hand = |tracking_state| {
			Some(HandMotion {
				tracking_state,
				confidence: 1.,
				wrist: Some(turned(0.1)),
				fingers: vec![FingerPose {
					finger: Finger::Index,
					joints: vec![turned(0.1)],
					confidence: 1.,
				}],
			})
		};
		let doc = body();
		let rest = doc.scene.as_ref().unwrap().nodes.clone();
		let mut arms = Controller {
			config: ArmPose {
				mode: ArmPoseMode::Gamepad,
				..Default::default()
			},
			..Default::default()
		};
		let mut seen = |left: Option<SampleState>, right: Option<SampleState>, present: bool| {
			for arm in arms.rig.iter_mut().flat_map(|r| &mut r.arms) {
				arm.joints
					.iter_mut()
					.chain(arm.fingers.iter_mut().map(|f| &mut f.joint))
					.for_each(|j| j.last = None);
			}
			let mut frame = UNMotionFrame::new(1);
			if present {
				(frame.left_hand, frame.right_hand) = (hand(TrackingState::Valid), hand(TrackingState::Recovering));
			}
			(frame.parts.left_hand.state, frame.parts.right_hand.state) = (left, right);
			arms.observe(&doc, &rest, &frame);
			let arms = &arms.rig.as_ref().unwrap().arms;
			[0, 1].map(|i| (arms[i].joints[2].last.is_some(), arms[i].fingers[0].joint.last.is_some()))
		};
		let (real, made) = ((true, true), (false, false));
		assert_eq!(seen(None, None, false), [made; 2]);
		assert_eq!(seen(None, None, true), [real; 2]);
		assert_eq!(seen(Some(SampleState::Valid), Some(SampleState::Inferred), true), [real; 2]);
		assert_eq!(seen(Some(SampleState::Valid), Some(SampleState::Held), true), [real, made]);
		assert_eq!(seen(Some(SampleState::Fallback), Some(SampleState::Valid), true), [made, real]);
		assert_eq!(seen(Some(SampleState::Fallback), Some(SampleState::Fallback), true), [made; 2]);
	}

	#[test]
	fn fingertips_land_on_the_key_and_the_thumb_turns_to_its_stick() {
		let mut doc = body();
		let rest = doc.scene.as_ref().unwrap().nodes.clone();
		// 体ごと傾けて動かしても、机の物と手は離れない。
		doc.scene.as_mut().unwrap().nodes[0].transform =
			(Mat4::from_translation(Vec3::new(0.3, 1.1, -0.2)) * Mat4::from_rotation_y(0.5) * Mat4::from_rotation_x(0.1)).to_cols_array();
		let mut arms = Controller::default();
		let reach = |s: f32, pad| {
			Some(Reach {
				at: Vec3::new(s * 0.09, -0.25, if pad { 0.3 } else { 0.42 }),
				grip: if pad { Grip::Palm } else { Grip::Tip(0) },
				curls: [[25., 35., 18.]; 4],
				thumb: pad.then_some(Vec3::new(s * 0.03, -0.2, 0.3)),
				pad,
				lean: if pad { 0. } else { 0.4 },
			})
		};
		arms.reach = [reach(1., false), reach(-1., false)];
		assert!(arms.apply(&mut doc, &rest) && arms.active());
		let place = arms.place().unwrap();
		let at = |doc: &UnaDocument, arms: &Controller, arm: usize, i: usize| {
			let arm = &arms.rig.as_ref().unwrap().arms[arm];
			let path: Vec<_> = arm.paths[2].iter().chain(&arm.fingers[i].chain).copied().collect();
			pos(world(&doc.scene.as_ref().unwrap().nodes, &path))
		};
		for (i, s) in [(0, 1.), (1, -1.)] {
			let (a, b) = (at(&doc, &arms, i, 1), at(&doc, &arms, i, 2));
			let goal = place.transform_point3(Vec3::new(s * 0.09, -0.25, 0.42));
			assert!((b + (b - a) * 0.8).distance(goal) < 1e-3, "{:?} {goal:?}", b + (b - a) * 0.8);
		}
		let thumb = |doc: &UnaDocument, arms: &Controller| {
			rot(Mat4::from_cols_array(
				&doc.scene.as_ref().unwrap().nodes[arms.rig.as_ref().unwrap().arms[0].fingers[3].id].transform,
			))
		};
		assert!(thumb(&doc, &arms).angle_between(Quat::IDENTITY) < 1e-3);
		arms.reach = [reach(1., true), reach(-1., true)];
		arms.reset_rig();
		arms.apply(&mut doc, &rest);
		let turned = thumb(&doc, &arms);
		assert!(turned.angle_between(Quat::IDENTITY) > 0.05 && turned.is_finite());
		// 使い終えたら、親指も腕も元へ返す。
		arms.reach = [None; 2];
		arms.apply(&mut doc, &rest);
		assert!(
			thumb(
				&doc,
				&Controller {
					rig: Rig::new(&doc, &rest),
					..Default::default()
				}
			)
			.angle_between(Quat::IDENTITY)
				< 1e-3
		);
		assert!(!arms.active() && arms.place().is_none());
	}

	#[test]
	fn sender_rest_is_not_a_measurement() {
		let notes = vec!["mediapipe.stability left_arm=rest_pose_hands_missing".into()];
		assert!(synthetic(&notes, 0));
		assert!(!synthetic(&notes, 1));
	}
	#[test]
	fn grip_and_adjustments_are_mirrored_without_moving_the_wrist() {
		for degrees in [-20., 0., 20.] {
			let pose = ArmPose {
				mode: ArmPoseMode::Gamepad,
				elbow: degrees,
				pitch: degrees,
				roll: degrees,
				..Default::default()
			};
			let arm = |s: f32| {
				let a = Vec3::X * s * 0.08;
				let segment = Vec3::X * s * 0.2;
				let [upper, lower, wrist] = solve(s, pose, a, a + segment, a + segment * 2., a, None);
				let elbow = a + upper * segment;
				let hand = elbow + lower * segment;
				assert!(hand.distance(Vec3::new(s * 0.275, -0.34, 0.525) * 0.4) < 1e-5);
				let palm = wrist * Vec3::NEG_Y;
				assert!(palm.x * s < -0.6);
				[elbow, hand, palm, wrist * (Vec3::X * s)]
			};
			for (l, r) in arm(1.).into_iter().zip(arm(-1.)) {
				assert!(l.distance(r * Vec3::new(-1., 1., 1.)) < 1e-5);
			}
		}
	}

	#[test]
	fn reachable_across_body_sizes() {
		for sign in [-1., 1.] {
			for scale in [0.1, 1., 3.] {
				for mode in [ArmPoseMode::Desk, ArmPoseMode::Gamepad] {
					for h in [-20., 0., 20.] {
						let a = Vec3::X * sign * 0.08 * scale;
						let b = a * 3.;
						let d = b * 1.9;
						let [upper, lower, hand] = solve(
							sign,
							ArmPose {
								mode,
								height: h,
								depth: h,
								width: h,
								elbow: h,
								pitch: h,
								roll: h,
							},
							a,
							b,
							d,
							a,
							None,
						);
						assert!(upper.is_normalized() && lower.is_normalized() && hand.is_normalized());
						let wrist = a + upper * (b - a) + lower * (d - b);
						assert!(wrist.z > 0. && wrist.y < 0. && wrist.x * sign > 0.);
					}
				}
			}
		}
	}
}
