//! One source moves each eye: `eyes`, else the eye bone, else the `eyeLook` expressions.
//!
//! Senders often carry the same look two or three times. Applying all of them turns the eye twice.
//! The others are silenced here, before retargeting, so each eye keeps its source across frames.

use super::{Mat4, Quat};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use un_avatar_core::{UnaDocument, UnaExpressionCatalog, UnaExpressionOverride, UnaExpressionRules, UnaVrmExtension};
use un_motion_frame::*;

/// A better source this long gone gives way to the next one.
const HOLD: Duration = Duration::from_secs(1);
/// `eyeLook` 1.0 for avatars that have no eye bone.
const FULL_LOOK_DEG: f32 = 30.;
const BONES: [HumanoidBone; 2] = [HumanoidBone::LeftEye, HumanoidBone::RightEye];
/// In, out, up, down of the left and the right eye.
const LOOKS: [[&str; 4]; 2] = [
	["eyeLookInLeft", "eyeLookOutLeft", "eyeLookUpLeft", "eyeLookDownLeft"],
	["eyeLookInRight", "eyeLookOutRight", "eyeLookUpRight", "eyeLookDownRight"],
];

#[derive(Default)]
struct Eye {
	gaze: Option<Instant>,
	bone: Option<Instant>,
	/// The bone was turned by a source that has gone.
	turned: bool,
	/// The bone as the motion set it, and as it was held back after that.
	held: Option<([f32; 16], [f32; 16])>,
}

#[derive(Default)]
pub(super) struct Gaze {
	eyes: [Eye; 2],
	reach: Reach,
	looks: Option<Looks>,
	/// The look expressions were raised by a gaze that has gone.
	raised: bool,
	hold: Option<Hold>,
}

/// A VRM that looks by expressions: `[left, right, up, down]`.
#[derive(Debug, PartialEq)]
struct Looks {
	names: [String; 4],
	/// `(the look that is the most, the weight it gives)`.
	maps: [(f32, f32); 4],
}

/// Expressions of a VRM 1.0 that stop the eyes while they are on (`overrideLookAt`).
struct Hold {
	names: Vec<String>,
	rules: UnaExpressionRules,
	weights: Vec<f32>,
}

/// How far the avatar's eyes turn for how far the person looks, in degrees: `[in, out, up, down]` of
/// `(the look that is the most, the turn it gives)`. Turned as far as a person's, a drawn iris leaves the eye.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Reach([(f32, f32); 4]);

impl Reach {
	/// For avatars that do not say.
	const USUAL: Self = Self([(30., 15.), (30., 15.), (30., 10.), (30., 10.)]);

	/// The range the author of a VRM gave, and whether it is for the eye bones. If not, the turns are weights.
	fn of(vrm: Option<&UnaVrmExtension>) -> Option<(Self, bool)> {
		let source = &vrm?.source;
		let (look, kind, names, most, turn) = match source.get("lookAt") {
			Some(look) => (
				look,
				"type",
				[
					"rangeMapHorizontalInner",
					"rangeMapHorizontalOuter",
					"rangeMapVerticalUp",
					"rangeMapVerticalDown",
				],
				"inputMaxValue",
				"outputScale",
			),
			None => (
				source.get("firstPerson")?,
				"lookAtTypeName",
				[
					"lookAtHorizontalInner",
					"lookAtHorizontalOuter",
					"lookAtVerticalUp",
					"lookAtVerticalDown",
				],
				"xRange",
				"yRange",
			),
		};
		let bones = look.get(kind)?.as_str()?.eq_ignore_ascii_case("bone");
		let mut reach = Self::USUAL;
		for (slot, name) in reach.0.iter_mut().zip(names) {
			let map = look.get(name)?;
			let number = |key| map.get(key)?.as_f64().map(|v| v as f32).filter(|v| v.is_finite());
			*slot = (number(most)?.max(0.), number(turn)?);
		}
		Some((reach, bones))
	}

	fn turn(self, side: usize, radians: f32) -> f32 {
		let (most, turn) = self.0[side];
		(radians.to_degrees() / most.max(1e-3)).min(1.) * turn.to_radians()
	}

	/// Yaw to the person's right and pitch up of one eye.
	fn apply(self, eye: usize, yaw: f32, pitch: f32) -> (f32, f32) {
		let inward = (yaw > 0.) == (eye == 0);
		(
			self.turn(if inward { 0 } else { 1 }, yaw.abs()).copysign(yaw),
			self.turn(if pitch > 0. { 2 } else { 3 }, pitch.abs()).copysign(pitch),
		)
	}
}

impl Default for Reach {
	fn default() -> Self {
		Self::USUAL
	}
}

impl Looks {
	fn of(catalog: Option<&UnaExpressionCatalog>, Reach([_, out, up, down]): Reach) -> Option<Self> {
		let presets = &catalog?.presets;
		let find = |name| {
			let made = |p: &&un_avatar_core::UnaExpressionPreset| !p.binds.is_empty() || !p.materials.is_empty();
			let preset = presets.iter().find(|p| p.name.eq_ignore_ascii_case(name)).filter(made);
			preset.map(|p| p.name.clone())
		};
		Some(Self {
			names: [find("lookLeft")?, find("lookRight")?, find("lookUp")?, find("lookDown")?],
			// The VRM specification uses the outer range for both sides.
			maps: [out, out, up, down],
		})
	}

	fn put(&self, frame: &mut UNMotionFrame, yaw: f32, pitch: f32) {
		let parts = [-yaw, yaw, pitch, -pitch];
		let weights = std::array::from_fn(|i| {
			let (most, weight) = self.maps[i];
			((parts[i].to_degrees() / most.max(1e-3)).clamp(0., 1.) * weight).clamp(0., 1.)
		});
		put_expressions(frame, self.names.each_ref().map(String::as_str), weights);
	}
}

/// Yaw to the person's right and pitch up, in radians.
fn angles(direction: Vec3f) -> Option<(f32, f32)> {
	let v = glam::Vec3::new(direction.x, direction.y, direction.z).try_normalize()?;
	Some((v.x.atan2(v.z), v.y.asin()))
}

fn sample(rotation: Quat, state: SampleState, confidence: f32, bone: HumanoidBone) -> BoneSample {
	BoneSample {
		bone,
		transform: TransformSample {
			translation: None,
			rotation: Some(Quatf {
				x: rotation.x,
				y: rotation.y,
				z: rotation.z,
				w: rotation.w,
			}),
			scale: None,
			linear_velocity: None,
			angular_velocity: None,
		},
		confidence,
		source_index: None,
		state,
	}
}

fn put_bone(frame: &mut UNMotionFrame, sample: BoneSample) {
	let body = frame.body.get_or_insert(BodyMotion {
		tracking_state: TrackingState::Valid,
		confidence: sample.confidence,
		humanoid: None,
	});
	let pose = body.humanoid.get_or_insert(HumanoidPose {
		root: None,
		bones: Vec::new(),
	});
	pose.bones.retain(|b| b.bone != sample.bone);
	pose.bones.push(sample);
}

fn put_expressions(frame: &mut UNMotionFrame, names: [&str; 4], values: [f32; 4]) {
	let face = frame.face.get_or_insert(FaceMotion {
		tracking_state: TrackingState::Valid,
		confidence: 1.,
		head: None,
		expressions: Vec::new(),
	});
	face.expressions.retain(|e| !names.iter().any(|n| n.eq_ignore_ascii_case(&e.name)));
	face.expressions
		.extend(names.iter().zip(values).map(|(name, value)| ExpressionSample {
			name: name.to_string(),
			value,
			confidence: 1.,
			source_index: None,
			state: SampleState::Valid,
		}));
}

impl Gaze {
	pub(super) fn new(document: &UnaDocument) -> Self {
		let catalog = document.expression_catalog.as_ref();
		let (reach, looks) = match Reach::of(document.vrm.as_ref()) {
			Some((reach, true)) => (reach, None),
			Some((weights, false)) => (Reach::USUAL, Looks::of(catalog, weights)),
			None => (Reach::USUAL, None),
		};
		let holds = |c: &&UnaExpressionCatalog| c.presets.iter().any(|p| p.rule.look_at != UnaExpressionOverride::None);
		let hold = catalog.filter(holds).and_then(|catalog| {
			Some(Hold {
				names: catalog.presets.iter().map(|p| p.name.clone()).collect(),
				rules: UnaExpressionRules::new(catalog)?,
				weights: Vec::new(),
			})
		});
		Self {
			reach,
			looks,
			hold,
			..Default::default()
		}
	}

	/// Whether [`Self::hold_back`] has anything to do on this avatar.
	pub(super) fn can_hold_back(&self) -> bool {
		self.hold.is_some()
	}

	/// Moves the eye bones back towards the front while an expression asks for it. True when a bone moved.
	/// `eyes`: the node of each eye bone and how it rests.
	pub(super) fn hold_back(
		&mut self,
		document: &mut UnaDocument,
		overrides: Option<&BTreeMap<String, f32>>,
		eyes: [Option<(usize, [f32; 16])>; 2],
	) -> bool {
		let Some(hold) = &mut self.hold else { return false };
		let given = document.expression_weights.as_ref().map(|w| &w.preset_weights);
		hold.weights.clear();
		hold.weights.extend(hold.names.iter().map(|name| {
			let value = overrides.and_then(|o| o.get(name)).or_else(|| given?.get(name));
			value.copied().unwrap_or(0.)
		}));
		let free = hold.rules.look_at_left(&hold.weights);
		let Some(scene) = &mut document.scene else { return false };
		let mut moved = false;
		for (eye, place) in self.eyes.iter_mut().zip(eyes) {
			let Some((index, rest)) = place else { continue };
			let Some(node) = scene.nodes.get_mut(index) else { continue };
			if free >= 1. && eye.held.is_none() {
				continue;
			}
			let full = eye
				.held
				.filter(|(_, held)| *held == node.transform)
				.map_or(node.transform, |(full, _)| full);
			let held = if free >= 1. {
				full
			} else {
				let (scale, turn, place) = Mat4::from_cols_array(&full).to_scale_rotation_translation();
				let (_, front, _) = Mat4::from_cols_array(&rest).to_scale_rotation_translation();
				Mat4::from_scale_rotation_translation(scale, front.slerp(turn, free), place).to_cols_array()
			};
			eye.held = (free < 1.).then_some((full, held));
			moved |= node.transform != held;
			node.transform = held;
		}
		moved
	}

	/// Like `choose`, for a look this app made itself. It does not count as the person's gaze.
	pub(super) fn choose_own(&mut self, frame: &mut UNMotionFrame, has_bone: [bool; 2], has_face: bool, now: Instant) {
		let real = self.eyes.each_ref().map(|eye| eye.gaze);
		self.choose(frame, has_bone, has_face, now);
		for (eye, real) in self.eyes.iter_mut().zip(real) {
			eye.gaze = real;
		}
	}

	/// `has_bone`: the avatar has this eye bone and may use it. `has_face`: it may use expressions.
	pub(super) fn choose(&mut self, frame: &mut UNMotionFrame, has_bone: [bool; 2], has_face: bool, now: Instant) {
		let looks = self.looks.as_ref().filter(|_| has_face);
		let mut seen = Vec::new();
		let fresh = |t: Option<Instant>| t.is_some_and(|t| now.saturating_duration_since(t) < HOLD);
		let lost = frame.eyes.as_ref().is_some_and(|e| e.tracking_state == TrackingState::Lost);
		let state = frame.parts.eyes.state.unwrap_or(SampleState::Valid);
		for (i, eye) in self.eyes.iter_mut().enumerate() {
			if lost {
				eye.gaze = None;
			}
			let look = frame
				.eyes
				.as_ref()
				.filter(|_| !lost && state != SampleState::Missing && frame.header.coordinate_space == CoordinateSpace::UNMotion)
				.and_then(|e| [&e.left_gaze, &e.right_gaze][i].as_ref().or(e.combined_gaze.as_ref()))
				.and_then(|g| Some((angles(g.direction)?, g.confidence)));
			if let Some(((yaw, pitch), confidence)) = look {
				eye.gaze = Some(now);
				if looks.is_some() {
					seen.push((yaw, pitch));
					if std::mem::take(&mut eye.turned) {
						put_bone(frame, sample(Quat::IDENTITY, SampleState::Fallback, 1., BONES[i]));
					} else if let Some(pose) = frame.body.as_mut().and_then(|b| b.humanoid.as_mut()) {
						pose.bones.retain(|b| b.bone != BONES[i]);
					}
				} else if has_bone[i] {
					let (yaw, pitch) = self.reach.apply(i, yaw, pitch);
					let rotation = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch);
					put_bone(frame, sample(rotation, state, confidence, BONES[i]));
				} else {
					let part = |radians: f32| (radians.to_degrees() / FULL_LOOK_DEG).clamp(0., 1.);
					// The person's right is inward for the left eye.
					let inward = if i == 0 { yaw } else { -yaw };
					put_expressions(frame, LOOKS[i], [part(inward), part(-inward), part(pitch), part(-pitch)]);
					continue;
				}
			} else if fresh(eye.gaze)
				&& let Some(pose) = frame.body.as_mut().and_then(|b| b.humanoid.as_mut())
			{
				pose.bones.retain(|b| b.bone != BONES[i]);
			}
			let bones = frame.body.as_ref().and_then(|b| b.humanoid.as_ref()).map_or(&[][..], |p| &p.bones);
			if seen.is_empty() && has_bone[i] && bones.iter().any(|b| b.bone == BONES[i] && b.state != SampleState::Missing) {
				eye.bone = Some(now);
				eye.turned = true;
			}
			let is_look = |e: &ExpressionSample| LOOKS[i].iter().any(|n| n.eq_ignore_ascii_case(&e.name));
			if !frame.face.as_ref().is_some_and(|f| f.expressions.iter().any(is_look)) {
				continue;
			}
			if fresh(eye.gaze) || fresh(eye.bone) {
				// Zero, not absent: the avatar keeps the last value it was given.
				for e in frame.face.iter_mut().flat_map(|f| &mut f.expressions).filter(|e| is_look(e)) {
					e.value = 0.;
				}
			} else if std::mem::take(&mut eye.turned) {
				put_bone(frame, sample(Quat::IDENTITY, SampleState::Fallback, 1., BONES[i]));
			}
		}
		let Some(looks) = looks else { return };
		if !seen.is_empty() {
			// The expressions move both eyes at once.
			let count = seen.len() as f32;
			let (yaw, pitch) = seen
				.into_iter()
				.fold((0., 0.), |(a, b), (yaw, pitch)| (a + yaw / count, b + pitch / count));
			looks.put(frame, yaw, pitch);
			self.raised = true;
		} else if self.raised && !self.eyes.iter().any(|eye| fresh(eye.gaze)) {
			looks.put(frame, 0., 0.);
			self.raised = false;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	/// The eyes turn as far as the person's.
	const SAME: Reach = Reach([(90., 90.); 4]);
	fn same() -> Gaze {
		Gaze {
			reach: SAME,
			..Default::default()
		}
	}

	fn frame() -> UNMotionFrame {
		let mut frame = UNMotionFrame::new(1);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame
	}
	fn gaze(x: f32, y: f32, z: f32) -> UNMotionFrame {
		let mut frame = frame();
		frame.eyes = Some(EyeMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			left_gaze: None,
			right_gaze: None,
			combined_gaze: Some(GazeSample {
				origin: None,
				direction: Vec3f { x, y, z },
				target: None,
				confidence: 1.,
				source_index: None,
			}),
			blink_left: None,
			blink_right: None,
		});
		frame
	}
	fn turn(frame: &UNMotionFrame, eye: usize) -> Option<[f32; 4]> {
		let bones = &frame.body.as_ref()?.humanoid.as_ref()?.bones;
		let q = bones.iter().find(|b| b.bone == BONES[eye])?.transform.rotation?;
		Some([q.x, q.y, q.z, q.w].map(|v| (v * 1000.).round() / 1000.))
	}
	fn looks(frame: &UNMotionFrame, eye: usize) -> [f32; 4] {
		LOOKS[eye].map(|n| {
			let expressions = &frame.face.as_ref().unwrap().expressions;
			expressions.iter().find(|e| e.name == n).unwrap().value
		})
	}

	#[test]
	fn a_gaze_becomes_the_eye_rotation_of_the_schema() {
		for (direction, wanted) in [
			((0., 0., 1.), [0., 0., 0., 1.]),
			((0.5, 0., 0.866), [0., 0.259, 0., 0.966]),
			((0., 0.5, 0.866), [-0.259, 0., 0., 0.966]),
		] {
			let mut f = gaze(direction.0, direction.1, direction.2);
			same().choose(&mut f, [true; 2], true, Instant::now());
			for eye in [0, 1] {
				let got = turn(&f, eye).unwrap();
				assert!(got.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 0.002), "{got:?} {wanted:?}");
			}
		}
	}

	#[test]
	fn the_eyes_stay_inside_the_reach_of_the_avatar() {
		let vrm = |spec_version: &str, source| un_avatar_core::UnaVrmExtension {
			spec_version: spec_version.into(),
			meta: serde_json::Value::Null,
			humanoid_bones: Default::default(),
			mtoon_materials_v0: vec![],
			mtoon_material_indices_v1: vec![],
			source,
		};
		let v1 = |kind| {
			let map = |scale| serde_json::json!({ "inputMaxValue": 60, "outputScale": scale });
			serde_json::json!({ "lookAt": { "type": kind, "rangeMapHorizontalInner": map(8), "rangeMapHorizontalOuter": map(12),
				"rangeMapVerticalUp": map(10), "rangeMapVerticalDown": map(6) } })
		};
		let map = |scale| serde_json::json!({ "xRange": 60, "yRange": scale });
		let v0 = serde_json::json!({ "firstPerson": { "lookAtTypeName": "Bone", "lookAtHorizontalInner": map(8),
			"lookAtHorizontalOuter": map(12), "lookAtVerticalUp": map(10), "lookAtVerticalDown": map(6) } });
		let wanted = Reach([(60., 8.), (60., 12.), (60., 10.), (60., 6.)]);
		assert_eq!(Reach::of(Some(&vrm("1.0", v1("bone")))), Some((wanted, true)));
		assert_eq!(Reach::of(Some(&vrm("0.0", v0))), Some((wanted, true)));
		// The range of expressions is a weight, not an angle.
		assert_eq!(Reach::of(Some(&vrm("1.0", v1("expression")))), Some((wanted, false)));
		assert_eq!(Reach::of(None), None);
		let degrees = |eye, yaw: f32, pitch: f32| {
			let (yaw, pitch) = wanted.apply(eye, yaw.to_radians(), pitch.to_radians());
			(yaw.to_degrees().round(), pitch.to_degrees().round())
		};
		assert_eq!(degrees(0, 30., 30.), (4., 5.), "the left eye turns inward");
		assert_eq!(degrees(1, 30., -30.), (6., -3.), "the right eye turns outward");
		assert_eq!(degrees(0, -80., 0.), (-12., 0.), "never past the edge");
	}

	#[test]
	fn an_avatar_without_eye_bones_gets_expressions() {
		let mut f = gaze(0.5, 0., 0.866);
		same().choose(&mut f, [false; 2], true, Instant::now());
		assert!(turn(&f, 0).is_none());
		let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
		assert!(near(looks(&f, 0), [1., 0., 0., 0.]), "the left eye turns inward");
		assert!(near(looks(&f, 1), [0., 1., 0., 0.]), "the right eye turns outward");
	}

	#[test]
	fn only_the_best_source_moves_an_eye_and_the_next_takes_over() {
		let t = Instant::now();
		let mut chooser = same();
		let bone = Quat::from_rotation_y(0.4);
		let both = || {
			let mut f = frame();
			for eye in [0, 1] {
				put_bone(&mut f, sample(bone, SampleState::Valid, 1., BONES[eye]));
				put_expressions(&mut f, LOOKS[eye], [0.7, 0., 0., 0.]);
			}
			f
		};
		let mut f = both();
		chooser.choose(&mut f, [true; 2], true, t);
		assert!(turn(&f, 0).unwrap()[1] > 0.1);
		assert_eq!(looks(&f, 0), [0.; 4]);
		// 視線が来たら、別の送り手の骨も使わない。
		let mut f = gaze(0., 0., 1.);
		chooser.choose(&mut f, [true; 2], true, t);
		assert_eq!(turn(&f, 1), Some([0., 0., 0., 1.]));
		let mut f = both();
		chooser.choose(&mut f, [true; 2], true, t + HOLD / 2);
		assert_eq!((turn(&f, 0), looks(&f, 0)), (None, [0.; 4]));
		let mut f = both();
		chooser.choose(&mut f, [true; 2], true, t + HOLD);
		assert!(turn(&f, 0).unwrap()[1] > 0.1);
		// 表情だけになったら、骨は正面へ戻す。
		let mut f = frame();
		put_expressions(&mut f, LOOKS[0], [0.7, 0., 0., 0.]);
		chooser.choose(&mut f, [true; 2], true, t + HOLD * 3);
		assert_eq!((turn(&f, 0), looks(&f, 0)), (Some([0., 0., 0., 1.]), [0.7, 0., 0., 0.]));
	}

	/// 動きの見本や何もしない間の視線は、本物の目の動きを待たせない。
	#[test]
	fn an_own_look_does_not_hold_back_the_real_eyes() {
		let t = Instant::now();
		let mut chooser = same();
		chooser.choose_own(&mut gaze(0.2, 0., 1.), [true; 2], true, t);
		let mut f = frame();
		put_bone(&mut f, sample(Quat::from_rotation_y(0.4), SampleState::Valid, 1., BONES[0]));
		chooser.choose(&mut f, [true; 2], true, t + HOLD / 10);
		assert!(turn(&f, 0).unwrap()[1] > 0.1);
	}

	#[test]
	fn eyes_that_cannot_be_seen_are_left_alone() {
		let mut f = gaze(0.5, 0., 0.866);
		f.parts.eyes.state = Some(SampleState::Missing);
		same().choose(&mut f, [true; 2], true, Instant::now());
		assert!(f.body.is_none());
	}

	fn preset(name: &str, look_at: UnaExpressionOverride) -> un_avatar_core::UnaExpressionPreset {
		un_avatar_core::UnaExpressionPreset {
			name: name.into(),
			binds: vec![un_avatar_core::UnaMorphTargetBind {
				mesh_index: 0,
				primitive_index: 0,
				morph_target_index: 0,
				weight_scale: 1.,
			}],
			materials: vec![],
			rule: un_avatar_core::UnaExpressionRule {
				look_at,
				..Default::default()
			},
		}
	}

	#[test]
	fn a_vrm_that_looks_by_expressions_gets_its_own_names() {
		let map = serde_json::json!({ "inputMaxValue": 60, "outputScale": 1 });
		let look = serde_json::json!({ "type": "expression", "rangeMapHorizontalInner": map, "rangeMapHorizontalOuter": map,
			"rangeMapVerticalUp": map, "rangeMapVerticalDown": map });
		let mut document = UnaDocument {
			vrm: Some(UnaVrmExtension {
				spec_version: "1.0".into(),
				meta: serde_json::Value::Null,
				humanoid_bones: Default::default(),
				mtoon_materials_v0: vec![],
				mtoon_material_indices_v1: vec![],
				source: serde_json::json!({ "lookAt": look }),
			}),
			expression_catalog: Some(UnaExpressionCatalog {
				presets: ["lookLeft", "LookRight", "lookUp", "lookDown"]
					.map(|n| preset(n, UnaExpressionOverride::None))
					.into(),
			}),
			..Default::default()
		};
		let mut chooser = Gaze::new(&document);
		let t = Instant::now();
		let mut f = gaze(0.5, 0., 0.866);
		put_expressions(&mut f, LOOKS[0], [0.7, 0., 0., 0.]);
		chooser.choose(&mut f, [true; 2], true, t);
		let value = |f: &UNMotionFrame, name: &str| {
			let all = &f.face.as_ref().unwrap().expressions;
			(all.iter().find(|e| e.name == name).unwrap().value * 100.).round()
		};
		assert_eq!([value(&f, "lookLeft"), value(&f, "LookRight"), value(&f, "lookUp")], [0., 50., 0.]);
		assert_eq!((looks(&f, 0), turn(&f, 0)), ([0.; 4], None));
		// The gaze has gone: let go of the expressions once.
		let mut f = frame();
		chooser.choose(&mut f, [true; 2], true, t + HOLD);
		assert_eq!(value(&f, "LookRight"), 0.);
		let mut f = frame();
		chooser.choose(&mut f, [true; 2], true, t + HOLD * 2);
		assert!(f.face.is_none());
		// Shapes that were never made: the bones are the only way.
		document.expression_catalog = None;
		let mut f = gaze(0.5, 0., 0.866);
		Gaze::new(&document).choose(&mut f, [true; 2], true, t);
		assert!(turn(&f, 0).unwrap()[1] > 0.1);
	}

	#[test]
	fn an_expression_holds_the_eye_bones_and_gives_them_back() {
		let turned = Mat4::from_rotation_y(0.4).to_cols_array();
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: vec![serde_json::from_value(serde_json::json!({ "transform": turned, "children": [] })).unwrap()],
				..Default::default()
			}),
			expression_catalog: Some(UnaExpressionCatalog {
				presets: vec![preset("happy", UnaExpressionOverride::Blend)],
			}),
			..Default::default()
		};
		let mut held = Gaze::new(&document);
		assert!(held.can_hold_back());
		let eyes = [Some((0, Mat4::IDENTITY.to_cols_array())), None];
		let mut yaw = |document: &mut UnaDocument, happy: f32| {
			held.hold_back(document, Some(&[("happy".to_string(), happy)].into()), eyes);
			let node = Mat4::from_cols_array(&document.scene.as_ref().unwrap().nodes[0].transform);
			(node.to_scale_rotation_translation().1.to_scaled_axis().y * 1000.).round()
		};
		assert_eq!(yaw(&mut document, 0.), 400.);
		assert_eq!(yaw(&mut document, 0.5), 200.);
		assert_eq!(yaw(&mut document, 0.5), 200., "held once, not again and again");
		assert_eq!(yaw(&mut document, 1.), 0.);
		document.scene.as_mut().unwrap().nodes[0].transform = Mat4::from_rotation_y(0.2).to_cols_array();
		assert_eq!(yaw(&mut document, 0.5), 100., "the motion went on");
		assert_eq!(yaw(&mut document, 0.), 200.);
	}
}
