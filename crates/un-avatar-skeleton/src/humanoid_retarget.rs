//! Humanoid リターゲット：`UNMotionFrame` → `UnaSceneSnapshot` ノード局所行列。

use glam::{EulerRot, Mat4, Quat, Vec3};
use std::collections::BTreeMap;
use un_avatar_core::{
	UnaDocument, UnaHumanoidRuntimeBasis, UnaNodeConstraint, UnaNodeConstraintAimAxis, UnaNodeConstraintAxis, UnaNodeConstraintKind,
	UnaRuntimeRetargetInputs, UnaSceneNode, UnaSceneSnapshot, UnaUnityConstraintWorldUpType, UnaVrchatConstraint, resolved_scene_roots,
};
use un_avatar_types::HumanoidProfile;
use un_motion_frame::{
	CoordinateSpace, Finger, HandMotion, HumanoidBone, HumanoidPose, LengthUnit, SampleState, TransformSample, UNMotionFrame,
};

type StringIndexLookup = Vec<(String, usize)>;
type ProfileNodeLookup = StringIndexLookup;
type ExpressionLookupEntries = StringIndexLookup;
const NO_PARENT: usize = usize::MAX;

type TargetHumanoidBasis = UnaHumanoidRuntimeBasis;

/// [`HumanoidBone`] を VRM / [`HumanoidProfile`] で使う小文字キーへ（import 時と同じ規約）。
pub fn humanoid_bone_profile_key(bone: HumanoidBone) -> &'static str {
	match bone {
		HumanoidBone::Hips => "hips",
		HumanoidBone::Spine => "spine",
		HumanoidBone::Chest => "chest",
		HumanoidBone::UpperChest => "upperchest",
		HumanoidBone::Neck => "neck",
		HumanoidBone::Head => "head",
		HumanoidBone::LeftShoulder => "leftshoulder",
		HumanoidBone::LeftUpperArm => "leftupperarm",
		HumanoidBone::LeftLowerArm => "leftlowerarm",
		HumanoidBone::LeftHand => "lefthand",
		HumanoidBone::RightShoulder => "rightshoulder",
		HumanoidBone::RightUpperArm => "rightupperarm",
		HumanoidBone::RightLowerArm => "rightlowerarm",
		HumanoidBone::RightHand => "righthand",
		HumanoidBone::LeftUpperLeg => "leftupperleg",
		HumanoidBone::LeftLowerLeg => "leftlowerleg",
		HumanoidBone::LeftFoot => "leftfoot",
		HumanoidBone::LeftToes => "lefttoes",
		HumanoidBone::RightUpperLeg => "rightupperleg",
		HumanoidBone::RightLowerLeg => "rightlowerleg",
		HumanoidBone::RightFoot => "rightfoot",
		HumanoidBone::RightToes => "righttoes",
		HumanoidBone::LeftEye => "lefteye",
		HumanoidBone::RightEye => "righteye",
		HumanoidBone::Jaw => "jaw",
		// No model has it.
		HumanoidBone::Unknown => "",
	}
}

fn humanoid_bone_index(bone: HumanoidBone) -> usize {
	match bone {
		HumanoidBone::Hips => 0,
		HumanoidBone::Spine => 1,
		HumanoidBone::Chest => 2,
		HumanoidBone::UpperChest => 3,
		HumanoidBone::Neck => 4,
		HumanoidBone::Head => 5,
		HumanoidBone::LeftShoulder => 6,
		HumanoidBone::LeftUpperArm => 7,
		HumanoidBone::LeftLowerArm => 8,
		HumanoidBone::LeftHand => 9,
		HumanoidBone::RightShoulder => 10,
		HumanoidBone::RightUpperArm => 11,
		HumanoidBone::RightLowerArm => 12,
		HumanoidBone::RightHand => 13,
		HumanoidBone::LeftUpperLeg => 14,
		HumanoidBone::LeftLowerLeg => 15,
		HumanoidBone::LeftFoot => 16,
		HumanoidBone::LeftToes => 17,
		HumanoidBone::RightUpperLeg => 18,
		HumanoidBone::RightLowerLeg => 19,
		HumanoidBone::RightFoot => 20,
		HumanoidBone::RightToes => 21,
		HumanoidBone::LeftEye => 22,
		HumanoidBone::RightEye => 23,
		HumanoidBone::Jaw => 24,
		// Past every table.
		HumanoidBone::Unknown => usize::MAX,
	}
}

const HUMANOID_PROFILE_BONES: &[HumanoidBone] = &[
	HumanoidBone::Hips,
	HumanoidBone::Spine,
	HumanoidBone::Chest,
	HumanoidBone::UpperChest,
	HumanoidBone::Neck,
	HumanoidBone::Head,
	HumanoidBone::LeftShoulder,
	HumanoidBone::LeftUpperArm,
	HumanoidBone::LeftLowerArm,
	HumanoidBone::LeftHand,
	HumanoidBone::RightShoulder,
	HumanoidBone::RightUpperArm,
	HumanoidBone::RightLowerArm,
	HumanoidBone::RightHand,
	HumanoidBone::LeftUpperLeg,
	HumanoidBone::LeftLowerLeg,
	HumanoidBone::LeftFoot,
	HumanoidBone::LeftToes,
	HumanoidBone::RightUpperLeg,
	HumanoidBone::RightLowerLeg,
	HumanoidBone::RightFoot,
	HumanoidBone::RightToes,
	HumanoidBone::LeftEye,
	HumanoidBone::RightEye,
	HumanoidBone::Jaw,
];

const HUMANOID_PROFILE_BONE_COUNT: usize = 25;

fn convert_rotation_from_coordinate_space(rotation: Quat, coordinate_space: CoordinateSpace, target_basis: TargetHumanoidBasis) -> Quat {
	match coordinate_space {
		CoordinateSpace::Vmc => match target_basis {
			TargetHumanoidBasis::Vrm0 => Quat::from_xyzw(-rotation.x, -rotation.y, rotation.z, rotation.w),
			TargetHumanoidBasis::Vrm1 | TargetHumanoidBasis::UnavatarUnity => {
				Quat::from_xyzw(rotation.x, -rotation.y, -rotation.z, rotation.w)
			}
			TargetHumanoidBasis::Native => rotation,
		},
		_ => rotation,
	}
}

fn convert_translation_from_coordinate_space(
	translation: Vec3,
	coordinate_space: CoordinateSpace,
	target_basis: TargetHumanoidBasis,
) -> Vec3 {
	match coordinate_space {
		CoordinateSpace::Vmc => match target_basis {
			TargetHumanoidBasis::Vrm0 => Vec3::new(translation.x, translation.y, -translation.z),
			TargetHumanoidBasis::Vrm1 | TargetHumanoidBasis::UnavatarUnity => Vec3::new(-translation.x, translation.y, translation.z),
			TargetHumanoidBasis::Native => translation,
		},
		_ => translation,
	}
}

fn transform_sample_rotation(t: &TransformSample, coordinate_space: CoordinateSpace, target_basis: TargetHumanoidBasis) -> Quat {
	let mut rotation = t
		.rotation
		.as_ref()
		.map(|quat| Quat::from_xyzw(quat.x, quat.y, quat.z, quat.w))
		.unwrap_or(Quat::IDENTITY);
	rotation = convert_rotation_from_coordinate_space(rotation, coordinate_space, target_basis);
	if rotation.length_squared() > 1e-20 {
		rotation = rotation.normalize();
	} else {
		rotation = Quat::IDENTITY;
	}
	rotation
}

fn transform_sample_translation(t: &TransformSample, coordinate_space: CoordinateSpace, target_basis: TargetHumanoidBasis) -> Vec3 {
	let translation = t
		.translation
		.as_ref()
		.map(|value| Vec3::new(value.x, value.y, value.z))
		.unwrap_or(Vec3::ZERO);
	convert_translation_from_coordinate_space(translation, coordinate_space, target_basis)
}

/// Every joint of the body, the wrists and the fingers is written in the same axes.
fn convert_unmotion_humanoid_rotation_to_target(rotation: Quat, target_basis: TargetHumanoidBasis) -> Quat {
	match target_basis {
		TargetHumanoidBasis::Vrm0 => Quat::from_xyzw(-rotation.x, -rotation.y, rotation.z, rotation.w),
		TargetHumanoidBasis::Vrm1 | TargetHumanoidBasis::UnavatarUnity => Quat::from_xyzw(rotation.x, -rotation.y, -rotation.z, rotation.w),
		TargetHumanoidBasis::Native => rotation,
	}
}

fn convert_unmotion_humanoid_translation_to_target(translation: Vec3, target_basis: TargetHumanoidBasis) -> Vec3 {
	match target_basis {
		TargetHumanoidBasis::Vrm0 => Vec3::new(translation.x, translation.y, -translation.z),
		TargetHumanoidBasis::Vrm1 | TargetHumanoidBasis::UnavatarUnity => Vec3::new(-translation.x, translation.y, translation.z),
		TargetHumanoidBasis::Native => translation,
	}
}

fn transform_humanoid_sample_rotation(t: &TransformSample, coordinate_space: CoordinateSpace, target_basis: TargetHumanoidBasis) -> Quat {
	if coordinate_space == CoordinateSpace::UNMotion {
		let mut rotation = t
			.rotation
			.as_ref()
			.map(|quat| Quat::from_xyzw(quat.x, quat.y, quat.z, quat.w))
			.unwrap_or(Quat::IDENTITY);
		rotation = convert_unmotion_humanoid_rotation_to_target(rotation, target_basis);
		if rotation.length_squared() > 1e-20 {
			return rotation.normalize();
		}
		return Quat::IDENTITY;
	}
	transform_sample_rotation(t, coordinate_space, target_basis)
}

fn transform_humanoid_sample_translation(
	t: &TransformSample,
	coordinate_space: CoordinateSpace,
	target_basis: TargetHumanoidBasis,
) -> Vec3 {
	if coordinate_space == CoordinateSpace::UNMotion {
		let translation = t
			.translation
			.as_ref()
			.map(|value| Vec3::new(value.x, value.y, value.z))
			.unwrap_or(Vec3::ZERO);
		return convert_unmotion_humanoid_translation_to_target(translation, target_basis);
	}
	transform_sample_translation(t, coordinate_space, target_basis)
}

#[derive(Clone, Copy, Debug)]
struct RetargetFrameContext<'a> {
	coordinate_space: CoordinateSpace,
	/// Metres in one unit of the frame's positions. 0 for units that say nothing about a size.
	metres: f32,
	target_basis: TargetHumanoidBasis,
	unavatar_adapter: Option<&'a UnavatarRetargetAdapter>,
	runtime: Option<&'a RuntimeRetargetData>,
	/// 回転を「骨の元の向きを持たない T ポーズ」からの差として送る入力(VMC)でだけ、元の姿勢の向き(変換表と同じ軸)を持つ。
	rest_world_rotations: Option<&'a [Quat]>,
}

impl<'a> RetargetFrameContext<'a> {
	fn new(
		coordinate_space: CoordinateSpace,
		metres: f32,
		target_basis: TargetHumanoidBasis,
		unavatar_adapter: Option<&'a UnavatarRetargetAdapter>,
		runtime: Option<&'a RuntimeRetargetData>,
	) -> Self {
		Self {
			coordinate_space,
			metres,
			target_basis,
			unavatar_adapter,
			runtime,
			rest_world_rotations: None,
		}
	}

	fn needs_unavatar_unmotion_adapter(self) -> bool {
		self.unavatar_adapter.is_some()
	}

	fn transform_rotation(self, sample: &TransformSample) -> Quat {
		transform_humanoid_sample_rotation(sample, self.coordinate_space, self.target_basis)
	}

	/// 骨 `node_index` に掛ける、その骨の軸で表した回転。
	///
	/// VMC の回転は体の軸で表した差で、VRChat 向けや VRM 1.0 の骨は自分の向きを持つ。
	/// そのまま掛けると別の軸で回るので、元の世界の向きで挟んで骨の軸へ移す。
	fn bone_rotation(self, sample: &TransformSample, node_index: usize) -> Quat {
		let rotation = self.transform_rotation(sample);
		match self.rest_world_rotations.and_then(|rest| rest.get(node_index)) {
			Some(&rest) => (rest.inverse() * rotation * rest).normalize(),
			None => rotation,
		}
	}

	fn transform_translation(self, sample: &TransformSample) -> Vec3 {
		transform_humanoid_sample_translation(sample, self.coordinate_space, self.target_basis) * self.metres
	}

	/// 根の位置。根は場面の軸で動くので、VRM 0 が読み込み時に回った分も掛ける。
	fn root_translation(self, sample: &TransformSample) -> Vec3 {
		let at = self.transform_translation(sample);
		match self.target_basis {
			TargetHumanoidBasis::Vrm0 => Vec3::new(-at.x, at.y, -at.z),
			_ => at,
		}
	}

	fn profile_lookup(self) -> Option<&'a ProfileNodeLookup> {
		self.runtime.map(|runtime| &runtime.profile_lookup)
	}

	fn body_bone_binding(self, bone: HumanoidBone) -> Option<NodeTransformBinding> {
		self.runtime
			.and_then(|runtime| runtime.body_bone_nodes.get(humanoid_bone_index(bone)).copied().flatten())
	}

	fn body_bone_node_index(self, profile: &HumanoidProfile, bone: HumanoidBone) -> Option<usize> {
		if self.has_runtime() {
			return self.body_bone_binding(bone).map(|binding| binding.node_index);
		}
		let key = humanoid_bone_profile_key(bone);
		profile_node_index_with_lookup(profile, self.profile_lookup(), key)
	}

	fn hand_bindings(self, side_prefix: &str) -> Option<&'a HandNodeBindings> {
		let side_index = side_index_from_prefix(side_prefix)?;
		self.runtime.and_then(|runtime| runtime.hand_nodes.get(side_index))
	}

	fn has_runtime(self) -> bool {
		self.runtime.is_some()
	}
}

fn unavatar_unmotion_limb_source_axis_in_target(role: HumanoidBone) -> Option<Vec3> {
	match role {
		HumanoidBone::LeftShoulder | HumanoidBone::LeftUpperArm | HumanoidBone::LeftLowerArm | HumanoidBone::LeftHand => Some(Vec3::X),
		HumanoidBone::RightShoulder | HumanoidBone::RightUpperArm | HumanoidBone::RightLowerArm | HumanoidBone::RightHand => Some(-Vec3::X),
		HumanoidBone::LeftUpperLeg | HumanoidBone::LeftLowerLeg | HumanoidBone::RightUpperLeg | HumanoidBone::RightLowerLeg => {
			Some(-Vec3::Y)
		}
		HumanoidBone::LeftFoot | HumanoidBone::RightFoot => Some(Vec3::Z),
		_ => None,
	}
}

fn humanoid_successor_profile_key(bone: HumanoidBone) -> Option<&'static str> {
	match bone {
		HumanoidBone::LeftShoulder => Some("leftupperarm"),
		HumanoidBone::LeftUpperArm => Some("leftlowerarm"),
		HumanoidBone::LeftLowerArm => Some("lefthand"),
		HumanoidBone::LeftHand => Some("leftmiddleproximal"),
		HumanoidBone::LeftUpperLeg => Some("leftlowerleg"),
		HumanoidBone::LeftLowerLeg => Some("leftfoot"),
		HumanoidBone::LeftFoot => Some("lefttoes"),
		HumanoidBone::RightShoulder => Some("rightupperarm"),
		HumanoidBone::RightUpperArm => Some("rightlowerarm"),
		HumanoidBone::RightLowerArm => Some("righthand"),
		HumanoidBone::RightHand => Some("rightmiddleproximal"),
		HumanoidBone::RightUpperLeg => Some("rightlowerleg"),
		HumanoidBone::RightLowerLeg => Some("rightfoot"),
		HumanoidBone::RightFoot => Some("righttoes"),
		_ => None,
	}
}

fn rest_child_axis_from_direct_child(nodes: &[UnaSceneNode], node_index: usize, child_index: usize) -> Option<(Quat, Vec3)> {
	let node = nodes.get(node_index)?;
	let (_, rest_rotation, _) = node_scale_rotation_translation(node);
	if !node.children.contains(&child_index) {
		return None;
	}
	let child = nodes.get(child_index)?;
	let (_, _, translation) = node_scale_rotation_translation(child);
	(translation.length_squared() > 1e-8).then(|| (rest_rotation, (rest_rotation * translation).normalize()))
}

fn rest_child_axis_from_direct_child_cached(
	nodes: &[UnaSceneNode],
	cache: Option<&RetargetRestCache>,
	node_index: usize,
	child_index: usize,
) -> Option<(Quat, Vec3)> {
	cache
		.and_then(|cache| cache.direct_child_axis(node_index, child_index))
		.or_else(|| rest_child_axis_from_direct_child(nodes, node_index, child_index))
}

fn rest_first_child_axis_in_parent_cached(
	nodes: &[UnaSceneNode],
	cache: Option<&RetargetRestCache>,
	node_index: usize,
) -> Option<(Quat, Vec3)> {
	let node = nodes.get(node_index)?;
	node.children
		.iter()
		.find_map(|&child| rest_child_axis_from_direct_child_cached(nodes, cache, node_index, child))
}

fn rest_named_child_axis_in_parent(
	nodes: &[UnaSceneNode],
	cache: Option<&RetargetRestCache>,
	node_index: usize,
	pattern: &str,
) -> Option<(Quat, Vec3)> {
	let node = nodes.get(node_index)?;
	node.children.iter().find_map(|&child| {
		let name = nodes.get(child).and_then(|node| node.name.as_deref()).unwrap_or("");
		normalize_profile_match_key(name)
			.contains(pattern)
			.then(|| rest_child_axis_from_direct_child_cached(nodes, cache, node_index, child))
			.flatten()
	})
}

fn rest_humanoid_child_axis_in_parent(
	profile: &HumanoidProfile,
	profile_lookup: Option<&ProfileNodeLookup>,
	nodes: &[UnaSceneNode],
	cache: Option<&RetargetRestCache>,
	node_index: usize,
	bone: HumanoidBone,
) -> Option<(Quat, Vec3)> {
	if let Some(key) = humanoid_successor_profile_key(bone) {
		if let Some(child_index) = profile_node_index_with_lookup(profile, profile_lookup, key) {
			if let Some(axis) = rest_child_axis_from_direct_child_cached(nodes, cache, node_index, child_index) {
				return Some(axis);
			}
		}
	}
	if matches!(bone, HumanoidBone::LeftFoot | HumanoidBone::RightFoot) {
		if let Some(axis) = rest_named_child_axis_in_parent(nodes, cache, node_index, "toe") {
			return Some(axis);
		}
	}
	rest_first_child_axis_in_parent_cached(nodes, cache, node_index)
}

#[derive(Debug)]
struct RetargetRestCache {
	local_rotations: Vec<Quat>,
	local_translations: Vec<Vec3>,
	parents: Vec<usize>,
	world_rotations: Vec<Quat>,
}

#[derive(Clone, Copy, Debug)]
struct NodeRestTransform {
	scale: Vec3,
	rotation: Quat,
	translation: Vec3,
}

impl NodeRestTransform {
	fn from_node(node: &UnaSceneNode) -> Self {
		let (scale, rotation, translation) = node_scale_rotation_translation(node);
		Self {
			scale,
			rotation,
			translation,
		}
	}
}

#[derive(Clone, Copy, Debug)]
struct NodeTransformBinding {
	node_index: usize,
	base: NodeRestTransform,
}

impl NodeTransformBinding {
	fn from_profile_key(
		profile: &HumanoidProfile,
		profile_lookup: &ProfileNodeLookup,
		scene: &UnaSceneSnapshot,
		rest_nodes: Option<&[UnaSceneNode]>,
		key: &str,
	) -> Option<Self> {
		let node_index = profile_node_index_with_lookup(profile, Some(profile_lookup), key)?;
		let base = node_base_transform_from_scene(scene, rest_nodes, node_index)?;
		Some(Self { node_index, base })
	}
}

#[derive(Clone, Copy, Debug)]
struct FingerNodeBinding {
	node: NodeTransformBinding,
	successor_node_index: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default)]
struct HandNodeBindings {
	wrist: Option<NodeTransformBinding>,
	fingers: [[Option<FingerNodeBinding>; 3]; 5],
}

#[derive(Debug, Default)]
struct ExpressionNameLookup {
	bilateral_blink: Option<usize>,
	preset_names: Vec<String>,
	exact_ascii_casefold: ExpressionLookupEntries,
	normalized: ExpressionLookupEntries,
	aliases: Vec<(&'static str, usize)>,
}

impl ExpressionNameLookup {
	fn is_empty(&self) -> bool {
		self.preset_names.is_empty()
	}

	fn preset_name_for(&self, name: &str) -> Option<&str> {
		self.preset_names.get(self.preset_index_for(name)?).map(String::as_str)
	}

	fn has_alias(&self, name: &str) -> bool {
		self.aliases.iter().any(|(alias, _)| alias.eq_ignore_ascii_case(name))
	}

	/// `name` を持たないモデルで、代わりに `shape`(別名でもよい)を動かす。
	fn add_alias(&mut self, name: &'static str, shape: &str) {
		if self.preset_index_for(name).is_some() || self.has_alias(name) {
			return;
		}
		let index = self.preset_index_for(shape).or_else(|| {
			self.aliases
				.iter()
				.find(|(alias, _)| alias.eq_ignore_ascii_case(shape))
				.map(|&(_, index)| index)
		});
		if let Some(index) = index {
			self.aliases.push((name, index));
		}
	}

	fn preset_index_for(&self, name: &str) -> Option<usize> {
		lookup_entry_index(&self.exact_ascii_casefold, &name.to_ascii_lowercase()).or_else(|| {
			let target = normalize_expression_match_key(name);
			lookup_entry_index(&self.normalized, &target)
		})
	}
}

#[derive(Debug, Default)]
struct RuntimeRetargetData {
	profile_lookup: ProfileNodeLookup,
	root_base: Option<NodeTransformBinding>,
	body_bone_nodes: [Option<NodeTransformBinding>; HUMANOID_PROFILE_BONE_COUNT],
	hand_nodes: [HandNodeBindings; 2],
	expression_lookup: ExpressionNameLookup,
}

#[derive(Clone, Copy)]
struct RetargetCompileInput<'a> {
	profile: Option<&'a HumanoidProfile>,
	scene: Option<&'a UnaSceneSnapshot>,
	rest_nodes: Option<&'a [UnaSceneNode]>,
	profile_lookup: &'a ProfileNodeLookup,
}

impl RetargetRestCache {
	fn new(nodes: &[UnaSceneNode], roots: &[usize]) -> Self {
		let (local_rotations, local_translations): (Vec<_>, Vec<_>) = nodes
			.iter()
			.map(|node| {
				let (_, rotation, translation) = node_scale_rotation_translation(node);
				(rotation, translation)
			})
			.unzip();
		let parents = compact_scene_parent_indices(nodes);
		let world_rotations = scene_world_rotations(nodes, roots);
		Self {
			local_rotations,
			local_translations,
			parents,
			world_rotations,
		}
	}

	fn parent_world_rotation(&self, node_index: usize) -> Quat {
		self.parents
			.get(node_index)
			.and_then(|&parent| (parent != NO_PARENT).then_some(parent))
			.and_then(|parent| self.world_rotations.get(parent).copied())
			.unwrap_or(Quat::IDENTITY)
	}

	fn direct_child_axis(&self, node_index: usize, child_index: usize) -> Option<(Quat, Vec3)> {
		if self.parents.get(child_index).copied() != Some(node_index) {
			return None;
		}
		let rest_rotation = *self.local_rotations.get(node_index)?;
		let translation = *self.local_translations.get(child_index)?;
		(translation.length_squared() > 1e-8).then(|| (rest_rotation, (rest_rotation * translation).normalize()))
	}
}

#[derive(Debug)]
struct UnavatarRetargetAdapter {
	rest_cache: RetargetRestCache,
	rest_axes: Vec<(usize, (Quat, Vec3))>,
}

impl UnavatarRetargetAdapter {
	fn new(profile: Option<&HumanoidProfile>, nodes: &[UnaSceneNode], roots: &[usize], profile_lookup: &ProfileNodeLookup) -> Self {
		let rest_cache = RetargetRestCache::new(nodes, roots);
		let rest_axes = precompute_unavatar_rest_axes(profile, nodes, &rest_cache, profile_lookup);
		Self { rest_cache, rest_axes }
	}

	fn rest_axis(&self, node_index: usize) -> Option<(Quat, Vec3)> {
		self.rest_axes
			.binary_search_by_key(&node_index, |(node_index, _)| *node_index)
			.ok()
			.map(|index| self.rest_axes[index].1)
	}
}

#[derive(Debug)]
pub struct HumanoidRetargetContext {
	target_basis: TargetHumanoidBasis,
	runtime: RuntimeRetargetData,
	unavatar_adapter: Option<UnavatarRetargetAdapter>,
	rest_world_rotations: Vec<Quat>,
	/// Between the upper arm joints at rest, in metres. 0 when the avatar has no arms.
	shoulder_width: f32,
}

impl HumanoidRetargetContext {
	pub fn for_document(document: &UnaDocument, rest_nodes: Option<&[UnaSceneNode]>) -> Self {
		Self::for_runtime_inputs(document.runtime_model().humanoid_retarget_inputs(), rest_nodes)
	}

	pub fn for_runtime_inputs(inputs: UnaRuntimeRetargetInputs<'_>, rest_nodes: Option<&[UnaSceneNode]>) -> Self {
		let target_basis = inputs.humanoid_basis;
		let profile = inputs.profile;
		let scene = inputs.scene;
		let profile_lookup = profile.map(precompute_profile_lookup).unwrap_or_default();
		let compile_input = RetargetCompileInput {
			profile,
			scene,
			rest_nodes,
			profile_lookup: &profile_lookup,
		};
		let root_base = precompute_root_base(compile_input);
		let body_bone_nodes = precompute_body_bone_nodes(compile_input);
		let hand_nodes = precompute_hand_nodes(compile_input);
		let mut expression_lookup = precompute_expression_lookup(inputs.expression_catalog);
		for (alias, shape) in [
			("blink", inputs.blink_shape),
			("a", inputs.mouth_open_shape),
			("JawOpen", inputs.mouth_open_shape),
		] {
			if let Some(shape) = shape
				&& expression_lookup.preset_name_for(alias).is_none()
				&& let Some(index) = expression_lookup.preset_names.iter().position(|n| n == shape)
			{
				expression_lookup.aliases.push((alias, index));
			}
		}
		add_vrm_expression_aliases(&mut expression_lookup);
		// Do not replace independent eyelid controls or infer a wink as a blink.
		if target_basis == TargetHumanoidBasis::UnavatarUnity
			&& ["EyeBlinkLeft", "EyeBlinkRight", "Blink_L", "Blink_R"]
				.iter()
				.all(|name| expression_lookup.preset_name_for(name).is_none())
			&& (inputs.blink_shape.is_some() || expression_lookup.preset_name_for("Blink").is_none())
		{
			let shape = inputs.blink_shape.unwrap_or("vrc.Blink");
			expression_lookup.bilateral_blink = expression_lookup.preset_names.iter().position(|n| n == shape);
		}
		let runtime = RuntimeRetargetData {
			profile_lookup,
			root_base,
			body_bone_nodes,
			hand_nodes,
			expression_lookup,
		};
		let unavatar_adapter = if target_basis == TargetHumanoidBasis::UnavatarUnity {
			scene.map(|scene| {
				let rest = rest_nodes.unwrap_or(&scene.nodes);
				UnavatarRetargetAdapter::new(profile, rest, &scene.roots, &runtime.profile_lookup)
			})
		} else {
			None
		};
		// VRM 0 は読み込み時に根を Y 回りに 180 度回してある。回転の変換表は回す前の軸なので、その分を戻す。
		let file_basis = match target_basis {
			TargetHumanoidBasis::Vrm0 => Quat::from_rotation_y(-std::f32::consts::PI),
			_ => Quat::IDENTITY,
		};
		let rest_world_rotations = scene
			.map(|scene| scene_world_rotations(rest_nodes.unwrap_or(&scene.nodes), &scene.roots))
			.unwrap_or_default()
			.into_iter()
			.map(|rotation| file_basis * rotation)
			.collect();
		let shoulder_width = scene.map_or(0.0, |scene| {
			let nodes = rest_nodes.unwrap_or(&scene.nodes);
			let world = scene_world_matrices(nodes, &scene.roots);
			let joint = |bone| {
				Some(
					world
						.get(runtime.body_bone_nodes[humanoid_bone_index(bone)]?.node_index)?
						.w_axis
						.truncate(),
				)
			};
			match (joint(HumanoidBone::LeftUpperArm), joint(HumanoidBone::RightUpperArm)) {
				(Some(left), Some(right)) => left.distance(right),
				_ => 0.0,
			}
		});
		Self {
			target_basis,
			runtime,
			unavatar_adapter,
			rest_world_rotations,
			shoulder_width,
		}
	}

	/// Whether the avatar has this bone.
	pub fn has_bone(&self, bone: HumanoidBone) -> bool {
		self.bone_node(bone).is_some()
	}

	/// The scene node of this bone.
	/// 体の位置を書く節。
	pub fn root_node(&self) -> Option<usize> {
		Some(self.runtime.root_base?.node_index)
	}

	pub fn bone_node(&self, bone: HumanoidBone) -> Option<usize> {
		Some(self.runtime.body_bone_nodes.get(humanoid_bone_index(bone))?.as_ref()?.node_index)
	}

	fn frame_context(&self, coordinate_space: CoordinateSpace, unit: LengthUnit) -> RetargetFrameContext<'_> {
		let metres = match unit {
			LengthUnit::Meter => 1.0,
			LengthUnit::Centimeter => 0.01,
			LengthUnit::Millimeter => 0.001,
			LengthUnit::ShoulderWidth => self.shoulder_width,
			LengthUnit::Normalized | LengthUnit::Unknown => 0.0,
		};
		let unavatar_adapter = if coordinate_space == CoordinateSpace::UNMotion && self.target_basis == TargetHumanoidBasis::UnavatarUnity {
			self.unavatar_adapter.as_ref()
		} else {
			None
		};
		RetargetFrameContext {
			rest_world_rotations: (coordinate_space == CoordinateSpace::Vmc).then_some(self.rest_world_rotations.as_slice()),
			..RetargetFrameContext::new(coordinate_space, metres, self.target_basis, unavatar_adapter, Some(&self.runtime))
		}
	}
}

fn precompute_profile_lookup(profile: &HumanoidProfile) -> ProfileNodeLookup {
	let mut lookup: ProfileNodeLookup = profile
		.bone_node_indices
		.iter()
		.map(|(key, &index)| (normalize_profile_match_key(key), index))
		.collect();
	sort_dedup_string_index_lookup(&mut lookup);
	lookup
}

fn profile_lookup_node_index(lookup: &ProfileNodeLookup, key: &str) -> Option<usize> {
	string_index_lookup_value(lookup, key)
}

fn lookup_entry_index(entries: &ExpressionLookupEntries, key: &str) -> Option<usize> {
	string_index_lookup_value(entries, key)
}

fn string_index_lookup_value(entries: &StringIndexLookup, key: &str) -> Option<usize> {
	entries
		.binary_search_by(|(candidate, _)| candidate.as_str().cmp(key))
		.ok()
		.map(|index| entries[index].1)
}

fn sort_dedup_string_index_lookup(entries: &mut StringIndexLookup) {
	entries.sort_by(|(a, _), (b, _)| a.cmp(b));
	entries.dedup_by(|(a, _), (b, _)| a == b);
}

fn is_under(nodes: &[UnaSceneNode], root: usize, wanted: usize) -> bool {
	let mut seen = vec![false; nodes.len()];
	let mut rest = vec![root];
	while let Some(index) = rest.pop() {
		if index == wanted {
			return true;
		}
		if let Some(node) = nodes.get(index)
			&& !std::mem::replace(&mut seen[index], true)
		{
			rest.extend(&node.children);
		}
	}
	false
}

fn precompute_root_base(input: RetargetCompileInput<'_>) -> Option<NodeTransformBinding> {
	let scene = input.scene?;
	let roots = scene.resolved_roots();
	// 部品の mesh が先に並び、骨の入った根が先頭でないアバターがある。
	let hips = input.profile.and_then(|p| p.bone_node_indices.get("hips"));
	let node_index = *roots
		.iter()
		.find(|&&root| hips.is_some_and(|&hips| is_under(&scene.nodes, root, hips)))
		.or(roots.first())?;
	node_base_transform_from_scene(scene, input.rest_nodes, node_index).map(|base| NodeTransformBinding { node_index, base })
}

fn node_base_transform_from_scene(
	scene: &UnaSceneSnapshot,
	rest_nodes: Option<&[UnaSceneNode]>,
	node_index: usize,
) -> Option<NodeRestTransform> {
	let nodes = rest_nodes.unwrap_or(&scene.nodes);
	nodes.get(node_index).map(NodeRestTransform::from_node)
}

fn precompute_body_bone_nodes(input: RetargetCompileInput<'_>) -> [Option<NodeTransformBinding>; HUMANOID_PROFILE_BONE_COUNT] {
	debug_assert_eq!(HUMANOID_PROFILE_BONES.len(), HUMANOID_PROFILE_BONE_COUNT);
	let mut nodes = [None; HUMANOID_PROFILE_BONE_COUNT];
	let (Some(profile), Some(scene)) = (input.profile, input.scene) else {
		return nodes;
	};
	for &bone in HUMANOID_PROFILE_BONES {
		let key = humanoid_bone_profile_key(bone);
		nodes[humanoid_bone_index(bone)] =
			NodeTransformBinding::from_profile_key(profile, input.profile_lookup, scene, input.rest_nodes, key);
	}
	nodes
}

fn precompute_hand_nodes(input: RetargetCompileInput<'_>) -> [HandNodeBindings; 2] {
	let mut hands = [HandNodeBindings::default(); 2];
	let (Some(profile), Some(scene)) = (input.profile, input.scene) else {
		return hands;
	};
	for (side_index, side_prefix) in ["left", "right"].into_iter().enumerate() {
		if let Some(key) = hand_profile_key(side_prefix) {
			hands[side_index].wrist = NodeTransformBinding::from_profile_key(profile, input.profile_lookup, scene, input.rest_nodes, key);
		}
	}
	for &(side_prefix, finger_key, segment) in FINGER_PROFILE_SEGMENTS {
		let vrm1 = has_vrm1_thumb(profile, input.profile_lookup, side_prefix);
		let Some(key) = finger_profile_key(side_prefix, finger_key, segment, vrm1) else {
			continue;
		};
		let Some(node) = NodeTransformBinding::from_profile_key(profile, input.profile_lookup, scene, input.rest_nodes, key) else {
			continue;
		};
		let Some(side_index) = side_index_from_prefix(side_prefix) else {
			continue;
		};
		let Some(finger_index) = finger_index_from_key(finger_key) else {
			continue;
		};
		let Some(segment_index) = segment_index_from_key(segment) else {
			continue;
		};
		let successor_node_index = finger_successor_profile_key(side_prefix, finger_key, segment, vrm1)
			.and_then(|successor_key| profile_node_index_with_lookup(profile, Some(input.profile_lookup), successor_key));
		hands[side_index].fingers[finger_index][segment_index] = Some(FingerNodeBinding {
			node,
			successor_node_index,
		});
	}
	hands
}

/// VRM 1.0 と 0.x の、同じ表情の名前。
const VRM_NAMES: [(&str, &str); 10] = [
	("aa", "a"),
	("ih", "i"),
	("ou", "u"),
	("ee", "e"),
	("oh", "o"),
	("blinkLeft", "blink_l"),
	("blinkRight", "blink_r"),
	("happy", "joy"),
	("sad", "sorrow"),
	("relaxed", "fun"),
];

/// 同じ表情の、もう一方の版の VRM での名前。
pub fn vrm_expression_twin(name: &str) -> Option<&'static str> {
	VRM_NAMES.iter().find_map(|&(v1, v0)| {
		if name.eq_ignore_ascii_case(v1) {
			Some(v0)
		} else {
			name.eq_ignore_ascii_case(v0).then_some(v1)
		}
	})
}

/// VRM の 1.0 と 0.x は同じ表情を違う名前で呼び、送り手がどちらの名前を使うかも決まっていない。
/// 顔の追跡(ARKit の名前)は、専用の形が無いモデルでは、標準のまばたきと「あ」の口を動かす。
/// 笑顔などの感情は、追跡の値から推し量らない。
fn add_vrm_expression_aliases(lookup: &mut ExpressionNameLookup) {
	const TRACKED: [(&str, &str); 3] = [("EyeBlinkLeft", "blinkLeft"), ("EyeBlinkRight", "blinkRight"), ("JawOpen", "aa")];
	let has_mouth = |lookup: &ExpressionNameLookup| {
		[0, 1].into_iter().any(|version| {
			VRM_NAMES[..5]
				.iter()
				.all(|&(v1, v0)| lookup.preset_index_for([v1, v0][version]).is_some())
		})
	};
	// 1文字の名前は偶然の一致があり得るので、5つの母音が揃った時だけ VRM の口とみなす。
	let first = if has_mouth(lookup) { 0 } else { 5 };
	for (v1, v0) in &VRM_NAMES[first..] {
		lookup.add_alias(v1, v0);
		lookup.add_alias(v0, v1);
	}
	for (tracked, shape) in TRACKED {
		if shape != "aa" || first == 0 {
			lookup.add_alias(tracked, shape);
		}
	}
	if lookup.bilateral_blink.is_none() && !lookup.has_alias("EyeBlinkLeft") && lookup.preset_index_for("EyeBlinkLeft").is_none() {
		lookup.bilateral_blink = lookup.preset_names.iter().position(|name| name == "blink");
	}
}

fn precompute_expression_lookup(catalog: Option<&un_avatar_core::UnaExpressionCatalog>) -> ExpressionNameLookup {
	let Some(catalog) = catalog else {
		return ExpressionNameLookup::default();
	};
	let mut lookup = ExpressionNameLookup::default();
	for preset in &catalog.presets {
		let index = lookup.preset_names.len();
		lookup.preset_names.push(preset.name.clone());
		lookup.exact_ascii_casefold.push((preset.name.to_ascii_lowercase(), index));
		lookup.normalized.push((normalize_expression_match_key(&preset.name), index));
	}
	sort_dedup_string_index_lookup(&mut lookup.exact_ascii_casefold);
	sort_dedup_string_index_lookup(&mut lookup.normalized);
	lookup
}

fn precompute_unavatar_rest_axes(
	profile: Option<&HumanoidProfile>,
	nodes: &[UnaSceneNode],
	cache: &RetargetRestCache,
	profile_lookup: &ProfileNodeLookup,
) -> Vec<(usize, (Quat, Vec3))> {
	let Some(profile) = profile else {
		return Vec::new();
	};
	let mut axes = BTreeMap::new();
	for bone in [
		HumanoidBone::LeftShoulder,
		HumanoidBone::LeftUpperArm,
		HumanoidBone::LeftLowerArm,
		HumanoidBone::LeftHand,
		HumanoidBone::RightShoulder,
		HumanoidBone::RightUpperArm,
		HumanoidBone::RightLowerArm,
		HumanoidBone::RightHand,
		HumanoidBone::LeftUpperLeg,
		HumanoidBone::LeftLowerLeg,
		HumanoidBone::LeftFoot,
		HumanoidBone::RightUpperLeg,
		HumanoidBone::RightLowerLeg,
		HumanoidBone::RightFoot,
	] {
		let key = humanoid_bone_profile_key(bone);
		let Some(node_index) = profile_node_index_with_lookup(profile, Some(profile_lookup), key) else {
			continue;
		};
		if let Some(axis) = rest_humanoid_child_axis_in_parent(profile, Some(profile_lookup), nodes, Some(cache), node_index, bone) {
			axes.insert(node_index, axis);
		}
	}
	for (side_prefix, finger_key, segment) in FINGER_PROFILE_SEGMENTS {
		let vrm1 = has_vrm1_thumb(profile, profile_lookup, side_prefix);
		let Some(key) = finger_profile_key(side_prefix, finger_key, segment, vrm1) else {
			continue;
		};
		let Some(node_index) = profile_node_index_with_lookup(profile, Some(profile_lookup), key) else {
			continue;
		};
		let axis = finger_successor_profile_key(side_prefix, finger_key, segment, vrm1)
			.and_then(|successor_key| profile_node_index_with_lookup(profile, Some(profile_lookup), successor_key))
			.and_then(|child_index| rest_child_axis_from_direct_child_cached(nodes, Some(cache), node_index, child_index))
			.or_else(|| rest_first_child_axis_in_parent_cached(nodes, Some(cache), node_index));
		if let Some(axis) = axis {
			axes.insert(node_index, axis);
		}
	}
	axes.into_iter().collect()
}

fn adapt_unavatar_unmotion_limb_axis(
	profile: &HumanoidProfile,
	rotation: Quat,
	nodes: &[UnaSceneNode],
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
	node_index: usize,
	role: HumanoidBone,
) -> Quat {
	if !frame_ctx.needs_unavatar_unmotion_adapter() {
		return rotation;
	}
	let Some(source_axis) = unavatar_unmotion_limb_source_axis_in_target(role) else {
		return rotation;
	};
	let rest = rest_nodes.unwrap_or(nodes);
	let Some(adapter) = frame_ctx.unavatar_adapter else {
		return rotation;
	};
	let cache = &adapter.rest_cache;
	let axis = adapter
		.rest_axis(node_index)
		.or_else(|| rest_humanoid_child_axis_in_parent(profile, frame_ctx.profile_lookup(), rest, Some(cache), node_index, role));
	let Some((rest_rotation, target_axis)) = axis else {
		return rotation;
	};
	let parent_world_rotation = cache.parent_world_rotation(node_index);
	let source_axis = if matches!(role, HumanoidBone::LeftFoot | HumanoidBone::RightFoot) {
		// 基準は靴底が水平な姿。足首からつま先へは初めから下がっているので、その下がり方は残し、向きだけを前へそろえる。
		let down = (parent_world_rotation * target_axis).y.clamp(-1.0, 1.0);
		Vec3::new(0.0, down, (1.0 - down * down).sqrt())
	} else {
		source_axis
	};
	let source_axis_in_parent = (parent_world_rotation.inverse() * source_axis).normalize_or_zero();
	if source_axis_in_parent.length_squared() < 1e-10 {
		return rotation;
	}
	let rotation_in_parent = parent_world_rotation.inverse() * rotation * parent_world_rotation;
	let adapter = Quat::from_rotation_arc(target_axis, source_axis_in_parent);
	let parent_space_delta = (rotation_in_parent * adapter).normalize();
	(rest_rotation.inverse() * parent_space_delta * rest_rotation).normalize()
}

fn unavatar_unmotion_finger_source_axis_in_target(side_prefix: &str, finger_key: &str, segment: &str) -> Vec3 {
	if finger_key == "thumb" && segment == "proximal" {
		const THUMB_REST_OPEN_RAD: f32 = 0.31;
		let side = if side_prefix == "left" { 1.0 } else { -1.0 };
		Vec3::new(side * THUMB_REST_OPEN_RAD.cos(), 0.0, THUMB_REST_OPEN_RAD.sin())
	} else if finger_key == "thumb" {
		const THUMB_FLEXION_REST_OPEN_RAD: f32 = 0.33;
		let side = if side_prefix == "left" { 1.0 } else { -1.0 };
		Vec3::new(side * THUMB_FLEXION_REST_OPEN_RAD.cos(), 0.0, -THUMB_FLEXION_REST_OPEN_RAD.sin())
	} else if side_prefix == "left" {
		Vec3::X
	} else {
		-Vec3::X
	}
}

const FINGER_PROFILE_SEGMENTS: &[(&str, &str, &str)] = &[
	("left", "thumb", "proximal"),
	("left", "thumb", "intermediate"),
	("left", "thumb", "distal"),
	("left", "index", "proximal"),
	("left", "index", "intermediate"),
	("left", "index", "distal"),
	("left", "middle", "proximal"),
	("left", "middle", "intermediate"),
	("left", "middle", "distal"),
	("left", "ring", "proximal"),
	("left", "ring", "intermediate"),
	("left", "ring", "distal"),
	("left", "little", "proximal"),
	("left", "little", "intermediate"),
	("left", "little", "distal"),
	("right", "thumb", "proximal"),
	("right", "thumb", "intermediate"),
	("right", "thumb", "distal"),
	("right", "index", "proximal"),
	("right", "index", "intermediate"),
	("right", "index", "distal"),
	("right", "middle", "proximal"),
	("right", "middle", "intermediate"),
	("right", "middle", "distal"),
	("right", "ring", "proximal"),
	("right", "ring", "intermediate"),
	("right", "ring", "distal"),
	("right", "little", "proximal"),
	("right", "little", "intermediate"),
	("right", "little", "distal"),
];

/// VRM 1.0 は、親指の付け根から metacarpal・proximal・distal と呼ぶ。ほかの指と VRM 0.x は proximal から始まる。
fn has_vrm1_thumb(profile: &HumanoidProfile, lookup: &ProfileNodeLookup, side_prefix: &str) -> bool {
	let has = |part: &str| profile_node_index_with_lookup(profile, Some(lookup), &format!("{side_prefix}thumb{part}")).is_some();
	has("metacarpal") && !has("intermediate")
}

fn finger_profile_key(side_prefix: &str, finger_key: &str, segment: &str, vrm1_thumb: bool) -> Option<&'static str> {
	if vrm1_thumb && finger_key == "thumb" {
		match (side_prefix, segment) {
			("left", "proximal") => return Some("leftthumbmetacarpal"),
			("left", "intermediate") => return Some("leftthumbproximal"),
			("right", "proximal") => return Some("rightthumbmetacarpal"),
			("right", "intermediate") => return Some("rightthumbproximal"),
			_ => {}
		}
	}
	match (side_prefix, finger_key, segment) {
		("left", "thumb", "proximal") => Some("leftthumbproximal"),
		("left", "thumb", "intermediate") => Some("leftthumbintermediate"),
		("left", "thumb", "distal") => Some("leftthumbdistal"),
		("left", "index", "proximal") => Some("leftindexproximal"),
		("left", "index", "intermediate") => Some("leftindexintermediate"),
		("left", "index", "distal") => Some("leftindexdistal"),
		("left", "middle", "proximal") => Some("leftmiddleproximal"),
		("left", "middle", "intermediate") => Some("leftmiddleintermediate"),
		("left", "middle", "distal") => Some("leftmiddledistal"),
		("left", "ring", "proximal") => Some("leftringproximal"),
		("left", "ring", "intermediate") => Some("leftringintermediate"),
		("left", "ring", "distal") => Some("leftringdistal"),
		("left", "little", "proximal") => Some("leftlittleproximal"),
		("left", "little", "intermediate") => Some("leftlittleintermediate"),
		("left", "little", "distal") => Some("leftlittledistal"),
		("right", "thumb", "proximal") => Some("rightthumbproximal"),
		("right", "thumb", "intermediate") => Some("rightthumbintermediate"),
		("right", "thumb", "distal") => Some("rightthumbdistal"),
		("right", "index", "proximal") => Some("rightindexproximal"),
		("right", "index", "intermediate") => Some("rightindexintermediate"),
		("right", "index", "distal") => Some("rightindexdistal"),
		("right", "middle", "proximal") => Some("rightmiddleproximal"),
		("right", "middle", "intermediate") => Some("rightmiddleintermediate"),
		("right", "middle", "distal") => Some("rightmiddledistal"),
		("right", "ring", "proximal") => Some("rightringproximal"),
		("right", "ring", "intermediate") => Some("rightringintermediate"),
		("right", "ring", "distal") => Some("rightringdistal"),
		("right", "little", "proximal") => Some("rightlittleproximal"),
		("right", "little", "intermediate") => Some("rightlittleintermediate"),
		("right", "little", "distal") => Some("rightlittledistal"),
		_ => None,
	}
}

fn finger_successor_profile_key(side_prefix: &str, finger_key: &str, segment: &str, vrm1_thumb: bool) -> Option<&'static str> {
	let next_segment = match segment {
		"proximal" => "intermediate",
		"intermediate" => "distal",
		_ => return None,
	};
	finger_profile_key(side_prefix, finger_key, next_segment, vrm1_thumb)
}

fn hand_profile_key(side_prefix: &str) -> Option<&'static str> {
	match side_prefix {
		"left" => Some("lefthand"),
		"right" => Some("righthand"),
		_ => None,
	}
}

fn side_index_from_prefix(side_prefix: &str) -> Option<usize> {
	match side_prefix {
		"left" => Some(0),
		"right" => Some(1),
		_ => None,
	}
}

fn finger_index_from_key(finger_key: &str) -> Option<usize> {
	match finger_key {
		"thumb" => Some(0),
		"index" => Some(1),
		"middle" => Some(2),
		"ring" => Some(3),
		"little" => Some(4),
		_ => None,
	}
}

fn finger_index_and_key(finger: Finger) -> Option<(usize, &'static str)> {
	Some(match finger {
		Finger::Thumb => (0, "thumb"),
		Finger::Index => (1, "index"),
		Finger::Middle => (2, "middle"),
		Finger::Ring => (3, "ring"),
		Finger::Little => (4, "little"),
		Finger::Unknown => return None,
	})
}

fn segment_index_from_key(segment: &str) -> Option<usize> {
	match segment {
		"proximal" => Some(0),
		"intermediate" => Some(1),
		"distal" => Some(2),
		_ => None,
	}
}

fn segment_key_from_index(index: usize) -> Option<&'static str> {
	match index {
		0 => Some("proximal"),
		1 => Some("intermediate"),
		2 => Some("distal"),
		_ => None,
	}
}

#[allow(clippy::too_many_arguments)]
fn adapt_unavatar_unmotion_finger_axis(
	rotation: Quat,
	nodes: &[UnaSceneNode],
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
	node_index: usize,
	side_prefix: &str,
	finger_key: &str,
	segment: &str,
	successor_node_index: Option<usize>,
) -> Quat {
	if !frame_ctx.needs_unavatar_unmotion_adapter() {
		return rotation;
	}
	if rotation.angle_between(Quat::IDENTITY) < 1e-5 {
		return Quat::IDENTITY;
	}
	let rest = rest_nodes.unwrap_or(nodes);
	let Some(adapter) = frame_ctx.unavatar_adapter else {
		return rotation;
	};
	let cache = &adapter.rest_cache;
	let axis = adapter.rest_axis(node_index).or_else(|| {
		successor_node_index
			.and_then(|child_index| rest_child_axis_from_direct_child_cached(rest, Some(cache), node_index, child_index))
			.or_else(|| rest_first_child_axis_in_parent_cached(rest, Some(cache), node_index))
	});
	let Some((rest_rotation, target_axis)) = axis else {
		return rotation;
	};
	let parent_world_rotation = cache.parent_world_rotation(node_index);
	let source_axis = unavatar_unmotion_finger_source_axis_in_target(side_prefix, finger_key, segment);
	let source_axis_in_parent = (parent_world_rotation.inverse() * source_axis).normalize_or_zero();
	if source_axis_in_parent.length_squared() < 1e-10 {
		return rotation;
	}
	let rotation_in_parent = parent_world_rotation.inverse() * rotation * parent_world_rotation;
	let parent_space_delta = if finger_key == "thumb" {
		rotation_in_parent.normalize()
	} else {
		let desired_axis = (rotation_in_parent * source_axis_in_parent).normalize_or_zero();
		if desired_axis.length_squared() < 1e-10 {
			return rotation;
		}
		Quat::from_rotation_arc(target_axis, desired_axis).normalize()
	};
	(rest_rotation.inverse() * parent_space_delta * rest_rotation).normalize()
}

struct HumanoidProfileTransformTarget<'a> {
	key: &'a str,
	transform: &'a TransformSample,
	bone: HumanoidBone,
}

fn apply_humanoid_transform_to_profile_node(
	profile: &HumanoidProfile,
	nodes: &mut [UnaSceneNode],
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
	target: HumanoidProfileTransformTarget<'_>,
) {
	let Some(ni) = profile_node_index_with_lookup(profile, frame_ctx.profile_lookup(), target.key) else {
		return;
	};
	apply_humanoid_transform_to_node_index(
		profile,
		nodes,
		rest_nodes,
		frame_ctx,
		ni,
		target.transform,
		target.bone,
		None,
		true,
		None,
	);
}

#[allow(clippy::too_many_arguments)]
fn apply_humanoid_transform_to_node_index(
	profile: &HumanoidProfile,
	nodes: &mut [UnaSceneNode],
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
	ni: usize,
	transform: &TransformSample,
	bone: HumanoidBone,
	compiled_base: Option<NodeRestTransform>,
	apply_translation: bool,
	eye_clamp_deg: Option<f32>,
) {
	let mut sample_rotation = frame_ctx.bone_rotation(transform, ni);
	sample_rotation = adapt_unavatar_unmotion_limb_axis(profile, sample_rotation, nodes, rest_nodes, frame_ctx, ni, bone);
	if let Some(node) = nodes.get_mut(ni) {
		if let Some(deg) = eye_clamp_deg {
			sample_rotation = clamp_eye_rotation(sample_rotation, deg);
		}
		write_retargeted_local_transform(
			node,
			RetargetLocalWrite {
				node_index: ni,
				rest_nodes,
				frame_ctx,
				compiled_base,
				sample_rotation,
				transform,
				apply_translation,
			},
		);
	}
}

#[allow(clippy::too_many_arguments)]
fn apply_finger_transform_to_profile_node(
	nodes: &mut [UnaSceneNode],
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
	node_index: usize,
	successor_node_index: Option<usize>,
	compiled_base: Option<NodeRestTransform>,
	side_prefix: &str,
	finger_key: &str,
	segment: &str,
	transform: &TransformSample,
) {
	let mut sample_rotation = frame_ctx.bone_rotation(transform, node_index);
	sample_rotation = adapt_unavatar_unmotion_finger_axis(
		sample_rotation,
		nodes,
		rest_nodes,
		frame_ctx,
		node_index,
		side_prefix,
		finger_key,
		segment,
		successor_node_index,
	);
	if let Some(node) = nodes.get_mut(node_index) {
		write_retargeted_local_transform(
			node,
			RetargetLocalWrite {
				node_index,
				rest_nodes,
				frame_ctx,
				compiled_base,
				sample_rotation,
				transform,
				apply_translation: true,
			},
		);
	}
}

struct RetargetLocalWrite<'a> {
	node_index: usize,
	rest_nodes: Option<&'a [UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'a>,
	compiled_base: Option<NodeRestTransform>,
	sample_rotation: Quat,
	transform: &'a TransformSample,
	apply_translation: bool,
}

fn write_retargeted_local_transform(node: &mut UnaSceneNode, input: RetargetLocalWrite<'_>) {
	let RetargetLocalWrite {
		node_index,
		rest_nodes,
		frame_ctx,
		compiled_base,
		sample_rotation,
		transform,
		apply_translation,
	} = input;
	let base = compiled_base.unwrap_or_else(|| base_node_transform(node_index, node, rest_nodes));
	let sample_translation = if apply_translation {
		frame_ctx.transform_translation(transform)
	} else {
		Vec3::ZERO
	};
	node.transform =
		Mat4::from_scale_rotation_translation(base.scale, base.rotation * sample_rotation, base.translation + sample_translation)
			.to_cols_array();
}

fn profile_node_index_with_lookup(profile: &HumanoidProfile, lookup: Option<&ProfileNodeLookup>, key: &str) -> Option<usize> {
	profile.bone_node_indices.get(key).copied().or_else(|| {
		let target = normalize_profile_match_key(key);
		if let Some(lookup) = lookup {
			return profile_lookup_node_index(lookup, &target);
		}
		profile
			.bone_node_indices
			.iter()
			.find(|(candidate, _)| normalize_profile_match_key(candidate) == target)
			.map(|(_, index)| *index)
	})
}

fn normalize_profile_match_key(name: &str) -> String {
	name.chars()
		.filter(|ch| ch.is_ascii_alphanumeric())
		.map(|ch| ch.to_ascii_lowercase())
		.collect()
}

fn apply_hand_motion_to_scene(
	profile: &HumanoidProfile,
	nodes: &mut [UnaSceneNode],
	hand: &HandMotion,
	side_prefix: &'static str,
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
	apply_wrist: bool,
) {
	if hand.tracking_state == un_motion_frame::TrackingState::Lost {
		return;
	}
	let hand_bindings = frame_ctx.hand_bindings(side_prefix);
	if apply_wrist {
		if let Some(wrist) = hand.wrist.as_ref() {
			let bone = if side_prefix == "left" {
				HumanoidBone::LeftHand
			} else {
				HumanoidBone::RightHand
			};
			if let Some(binding) = hand_bindings.and_then(|hand| hand.wrist) {
				apply_humanoid_transform_to_node_index(
					profile,
					nodes,
					rest_nodes,
					frame_ctx,
					binding.node_index,
					wrist,
					bone,
					Some(binding.base),
					true,
					None,
				);
			} else if let Some(key) = hand_profile_key(side_prefix) {
				apply_humanoid_transform_to_profile_node(
					profile,
					nodes,
					rest_nodes,
					frame_ctx,
					HumanoidProfileTransformTarget {
						key,
						transform: wrist,
						bone,
					},
				);
			}
		}
	}
	for finger in &hand.fingers {
		let Some((finger_index, finger_key)) = finger_index_and_key(finger.finger) else {
			continue;
		};
		for (index, joint) in finger.joints.iter().enumerate() {
			let Some(segment) = segment_key_from_index(index) else {
				continue;
			};
			let Some(binding) = hand_bindings.and_then(|hand| hand.fingers[finger_index][index]) else {
				continue;
			};
			apply_finger_transform_to_profile_node(
				nodes,
				rest_nodes,
				frame_ctx,
				binding.node.node_index,
				binding.successor_node_index,
				Some(binding.node.base),
				side_prefix,
				finger_key,
				segment,
				joint,
			);
		}
	}
}

#[derive(Clone, Copy, Debug, Default)]
struct BodyPoseOwnership {
	left_hand: bool,
	right_hand: bool,
}

impl BodyPoseOwnership {
	fn from_pose(pose: Option<&HumanoidPose>) -> Self {
		let Some(pose) = pose else {
			return Self::default();
		};
		let mut ownership = Self::default();
		for sample in &pose.bones {
			if sample.state == SampleState::Missing {
				continue;
			}
			match sample.bone {
				HumanoidBone::LeftHand => ownership.left_hand = true,
				HumanoidBone::RightHand => ownership.right_hand = true,
				_ => {}
			}
			if ownership.left_hand && ownership.right_hand {
				break;
			}
		}
		ownership
	}
}

fn node_scale_rotation_translation(node: &UnaSceneNode) -> (Vec3, Quat, Vec3) {
	let (scale, rotation, translation) = Mat4::from_cols_array(&node.transform).to_scale_rotation_translation();
	(scale, rotation, translation)
}

fn base_node_transform(node_index: usize, node: &UnaSceneNode, rest_nodes: Option<&[UnaSceneNode]>) -> NodeRestTransform {
	let base_node = rest_nodes.and_then(|rest| rest.get(node_index)).unwrap_or(node);
	NodeRestTransform::from_node(base_node)
}

fn root_base_transform(
	node_index: usize,
	node: &UnaSceneNode,
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
) -> Option<NodeRestTransform> {
	frame_ctx
		.runtime
		.and_then(|runtime| runtime.root_base)
		.filter(|binding| binding.node_index == node_index)
		.map(|binding| binding.base)
		.or_else(|| rest_nodes.and_then(|rest| rest.get(node_index)).map(NodeRestTransform::from_node))
		.or_else(|| frame_ctx.has_runtime().then(|| NodeRestTransform::from_node(node)))
}

fn constraint_axis(axis: UnaNodeConstraintAxis) -> Vec3 {
	match axis {
		UnaNodeConstraintAxis::X => Vec3::X,
		UnaNodeConstraintAxis::Y => Vec3::Y,
		UnaNodeConstraintAxis::Z => Vec3::Z,
	}
}

fn constraint_aim_axis(axis: UnaNodeConstraintAimAxis) -> Vec3 {
	match axis {
		UnaNodeConstraintAimAxis::PositiveX => Vec3::X,
		UnaNodeConstraintAimAxis::NegativeX => -Vec3::X,
		UnaNodeConstraintAimAxis::PositiveY => Vec3::Y,
		UnaNodeConstraintAimAxis::NegativeY => -Vec3::Y,
		UnaNodeConstraintAimAxis::PositiveZ => Vec3::Z,
		UnaNodeConstraintAimAxis::NegativeZ => -Vec3::Z,
	}
}

fn scene_world_matrices(nodes: &[UnaSceneNode], roots: &[usize]) -> Vec<Mat4> {
	let mut world = vec![Mat4::IDENTITY; nodes.len().max(1)];
	fn visit(nodes: &[UnaSceneNode], idx: usize, parent: Mat4, world: &mut [Mat4]) {
		if idx >= nodes.len() {
			return;
		}
		let local = Mat4::from_cols_array(&nodes[idx].transform);
		let w = parent * local;
		world[idx] = w;
		for &child in &nodes[idx].children {
			visit(nodes, child, w, world);
		}
	}
	for &root in resolved_scene_roots(nodes, roots).iter() {
		visit(nodes, root, Mat4::IDENTITY, &mut world);
	}
	world
}

fn scene_world_rotations(nodes: &[UnaSceneNode], roots: &[usize]) -> Vec<Quat> {
	scene_world_matrices(nodes, roots)
		.into_iter()
		.map(|matrix| matrix.to_scale_rotation_translation().1)
		.collect()
}

fn update_world_subtree(nodes: &[UnaSceneNode], parents: &[usize], world: &mut [Mat4], node_index: usize) {
	if node_index >= nodes.len() || node_index >= world.len() {
		return;
	}
	let parent_world = parents
		.get(node_index)
		.and_then(|&parent| (parent != NO_PARENT).then_some(parent))
		.and_then(|parent| world.get(parent).copied())
		.unwrap_or(Mat4::IDENTITY);
	fn visit(nodes: &[UnaSceneNode], idx: usize, parent: Mat4, world: &mut [Mat4]) {
		if idx >= nodes.len() || idx >= world.len() {
			return;
		}
		let current = parent * Mat4::from_cols_array(&nodes[idx].transform);
		world[idx] = current;
		for &child in &nodes[idx].children {
			visit(nodes, child, current, world);
		}
	}
	visit(nodes, node_index, parent_world, world);
}

fn compact_scene_parent_indices(nodes: &[UnaSceneNode]) -> Vec<usize> {
	let mut parents = vec![NO_PARENT; nodes.len()];
	for (parent, node) in nodes.iter().enumerate() {
		for &child in &node.children {
			if child < parents.len() {
				parents[child] = parent;
			}
		}
	}
	parents
}

fn set_node_rotation(node: &mut UnaSceneNode, rotation: Quat) {
	let (scale, _old_rotation, translation) = node_scale_rotation_translation(node);
	node.transform = Mat4::from_scale_rotation_translation(scale, rotation.normalize(), translation).to_cols_array();
}

fn euler_deg_to_quat(value: [f32; 3]) -> Quat {
	Quat::from_euler(EulerRot::XYZ, value[0].to_radians(), value[1].to_radians(), value[2].to_radians()).normalize()
}

fn constraint_vec3(value: [f32; 3]) -> Vec3 {
	Vec3::new(value[0], value[1], value[2])
}

fn constraint_quat(value: [f32; 4]) -> Quat {
	let value = Quat::from_xyzw(value[0], value[1], value[2], value[3]);
	if value.is_finite() && value.length_squared() > 1e-12 {
		value.normalize()
	} else {
		Quat::IDENTITY
	}
}

fn constraint_sources<'a>(c: &'a UnaNodeConstraint) -> impl Iterator<Item = (usize, f32)> + 'a {
	c.sources
		.iter()
		.map(|source| (source.source_node, source.weight.max(0.0)))
		.chain(c.sources.is_empty().then_some((c.source_node, 1.0)))
}

fn weighted_constraint_position(c: &UnaNodeConstraint, world: &[Mat4]) -> Option<Vec3> {
	let mut weighted = Vec3::ZERO;
	let mut total = 0.0;
	for (node, weight) in constraint_sources(c) {
		if weight <= 0.0 || node >= world.len() {
			continue;
		}
		weighted += world[node].transform_point3(Vec3::ZERO) * weight;
		total += weight;
	}
	(total > 0.0).then_some(weighted / total)
}

/// Unity は、割合を先に合計で割り、並び順に正規化線形補間で混ぜる（2022.3 で実測）。
fn weighted_constraint_rotation(c: &UnaNodeConstraint, world: &[Mat4]) -> Option<Quat> {
	let sources = || constraint_sources(c).filter(|&(node, weight)| weight > 0.0 && node < world.len());
	let total: f32 = sources().map(|(_, weight)| weight).sum();
	sources().fold(None, |blended: Option<Quat>, (node, weight)| {
		let rotation = world[node].to_scale_rotation_translation().1.normalize();
		Some(blended.map_or(rotation, |previous| previous.lerp(rotation, weight / total)))
	})
}

/// Unity の回す軸の選び方。混ぜ終えた向きを Unity の角度（Z → X → Y の順）で見て、選ばない軸は元の値のままにする。
fn filter_constraint_rotation_axes(authored: Quat, blended: Quat, [x, y, z]: [bool; 3]) -> Quat {
	if x && y && z {
		return blended.normalize();
	}
	let (ay, ax, az) = authored.normalize().to_euler(EulerRot::YXZ);
	let (by, bx, bz) = blended.normalize().to_euler(EulerRot::YXZ);
	Quat::from_euler(
		EulerRot::YXZ,
		if y { by } else { ay },
		if x { bx } else { ax },
		if z { bz } else { az },
	)
	.normalize()
}

fn constraint_parent_world(world: &[Mat4], parents: &[usize], node: usize) -> Mat4 {
	let parent = parents.get(node).filter(|&&parent| parent != NO_PARENT);
	parent.and_then(|&parent| world.get(parent)).copied().unwrap_or(Mat4::IDENTITY)
}

/// `aim` を前、`up` を上寄りにした向き。2つが並ぶと決まらない。
fn facing(aim: Vec3, up: Vec3) -> Option<Quat> {
	let side = up.cross(aim).try_normalize()?;
	Some(Quat::from_mat3(&glam::Mat3::from_cols(side, aim.cross(side), aim)))
}

fn blend_constraint_axis(current: Vec3, target: Vec3, x: bool, y: bool, z: bool) -> Vec3 {
	Vec3::new(
		if x { target.x } else { current.x },
		if y { target.y } else { current.y },
		if z { target.z } else { current.z },
	)
}

fn apply_rotation_constraint(nodes: &mut [UnaSceneNode], rest_nodes: &[UnaSceneNode], c: &UnaNodeConstraint) {
	let Some(src) = nodes.get(c.source_node) else { return };
	let Some(src_rest) = rest_nodes.get(c.source_node) else { return };
	let Some(dst_rest) = rest_nodes.get(c.target_node) else { return };
	let (_, src_rotation, _) = node_scale_rotation_translation(src);
	let (_, src_rest_rotation, _) = node_scale_rotation_translation(src_rest);
	let (_, dst_rest_rotation, _) = node_scale_rotation_translation(dst_rest);
	let src_delta = src_rest_rotation.inverse() * src_rotation;
	let target = dst_rest_rotation * src_delta;
	let result = dst_rest_rotation.slerp(target.normalize(), c.weight.clamp(0.0, 1.0));
	if let Some(dst) = nodes.get_mut(c.target_node) {
		set_node_rotation(dst, result);
	}
}

fn apply_roll_constraint(nodes: &mut [UnaSceneNode], rest_nodes: &[UnaSceneNode], c: &UnaNodeConstraint, axis: UnaNodeConstraintAxis) {
	let Some(src) = nodes.get(c.source_node) else { return };
	let Some(src_rest) = rest_nodes.get(c.source_node) else { return };
	let Some(dst_rest) = rest_nodes.get(c.target_node) else { return };
	let (_, src_rotation, _) = node_scale_rotation_translation(src);
	let (_, src_rest_rotation, _) = node_scale_rotation_translation(src_rest);
	let (_, dst_rest_rotation, _) = node_scale_rotation_translation(dst_rest);
	let axis = constraint_axis(axis);
	let src_delta = src_rest_rotation.inverse() * src_rotation;
	let src_delta_in_parent = src_rest_rotation * src_delta * src_rest_rotation.inverse();
	let src_delta_in_dst = dst_rest_rotation.inverse() * src_delta_in_parent * dst_rest_rotation;
	let to_vec = (src_delta_in_dst * axis).normalize_or_zero();
	if to_vec.length_squared() < 1e-10 {
		return;
	}
	let from_to = Quat::from_rotation_arc(axis, to_vec);
	let target = dst_rest_rotation * from_to.inverse() * src_delta_in_dst;
	let result = dst_rest_rotation.slerp(target.normalize(), c.weight.clamp(0.0, 1.0));
	if let Some(dst) = nodes.get_mut(c.target_node) {
		set_node_rotation(dst, result);
	}
}

fn apply_aim_constraint(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_nodes: &[UnaSceneNode],
	parents: &[usize],
	c: &UnaNodeConstraint,
	axis: UnaNodeConstraintAimAxis,
) {
	if c.source_node >= nodes.len() || c.target_node >= nodes.len() || c.target_node >= rest_nodes.len() {
		return;
	}
	let src_pos = world[c.source_node].transform_point3(Vec3::ZERO);
	let dst_pos = world[c.target_node].transform_point3(Vec3::ZERO);
	let to_vec = (src_pos - dst_pos).normalize_or_zero();
	if to_vec.length_squared() < 1e-10 {
		return;
	}
	let parent_world_rotation = parents
		.get(c.target_node)
		.and_then(|&parent| (parent != NO_PARENT).then_some(parent))
		.and_then(|parent| world.get(parent).copied())
		.map(|m| m.to_scale_rotation_translation().1)
		.unwrap_or(Quat::IDENTITY);
	let (_, dst_rest_rotation, _) = node_scale_rotation_translation(&rest_nodes[c.target_node]);
	let axis = constraint_aim_axis(axis);
	let from_vec = (parent_world_rotation * dst_rest_rotation * axis).normalize_or_zero();
	if from_vec.length_squared() < 1e-10 {
		return;
	}
	let from_to = Quat::from_rotation_arc(from_vec, to_vec);
	let target = parent_world_rotation.inverse() * from_to * parent_world_rotation * dst_rest_rotation;
	let result = dst_rest_rotation.slerp(target.normalize(), c.weight.clamp(0.0, 1.0));
	if let Some(dst) = nodes.get_mut(c.target_node) {
		set_node_rotation(dst, result);
		update_world_subtree(nodes, parents, world, c.target_node);
	}
}

fn aim_up(kind: UnaUnityConstraintWorldUpType, vector: Vec3, object: Option<Mat4>, from: Vec3) -> Option<Vec3> {
	match kind {
		UnaUnityConstraintWorldUpType::SceneUp => Some(Vec3::Y),
		// 上に使う物が選ばれていない時、Unity も VRChat も世界の原点を使う。
		UnaUnityConstraintWorldUpType::ObjectUp => Some(object.unwrap_or(Mat4::IDENTITY).transform_point3(Vec3::ZERO) - from),
		UnaUnityConstraintWorldUpType::ObjectRotationUp => object.map(|matrix| matrix.to_scale_rotation_translation().1 * vector),
		UnaUnityConstraintWorldUpType::Vector => Some(vector),
		UnaUnityConstraintWorldUpType::None => None,
	}
}

/// `local_aim` を `desired_aim` へ、`local_up` を `up` 寄りへ向ける回転。
fn aimed(local_aim: Vec3, local_up: Vec3, desired_aim: Vec3, up: Option<Vec3>) -> Quat {
	let upright = up.map(Vec3::normalize_or_zero).and_then(|up| {
		let local = facing(local_aim, local_up.normalize_or_zero())?;
		Some(facing(desired_aim, up)? * local.inverse())
	});
	upright.unwrap_or_else(|| Quat::from_rotation_arc(local_aim, desired_aim))
}

/// VRChat の拘束。Unity の物とは、1 つだけの元の重みが 1 に満たない時の位置、割合が 0 の時、選ばない軸の扱いが違う（SDK 3.10.4 で実測）。
fn apply_vrchat_constraint(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_world: &[Mat4],
	parents: &[usize],
	c: &UnaNodeConstraint,
	v: &UnaVrchatConstraint,
) {
	let index = c.target_node;
	if index >= nodes.len() || index >= world.len() {
		return;
	}
	let held = rest_world.get(index).filter(|_| v.freeze_to_world);
	let in_world = held.is_some() || !v.solve_in_local_space;
	let matrix = |node: usize| {
		if in_world {
			world[node]
		} else {
			Mat4::from_cols_array(&nodes[node].transform)
		}
	};
	let parent = if in_world {
		constraint_parent_world(world, parents, index)
	} else {
		Mat4::IDENTITY
	};
	let size = |matrix: Mat4| matrix.to_scale_rotation_translation().0.abs().max(Vec3::splat(1e-6));

	let sources: Vec<_> = c
		.sources
		.iter()
		.filter(|s| s.source_node < world.len())
		.map(|s| {
			let from = matrix(s.source_node);
			let turn = from.to_scale_rotation_translation().1.normalize();
			let place = from.transform_point3(Vec3::ZERO) + turn * constraint_vec3(s.translation_offset);
			(s.weight.max(0.0), place, turn * euler_deg_to_quat(s.rotation_offset), size(from))
		})
		.collect();
	let total: f32 = sources.iter().map(|s| s.0).sum();
	let weight = match (held, total > 0.0) {
		(Some(_), _) => 1.0,
		(None, true) => c.weight.clamp(0.0, 1.0),
		(None, false) => 0.0,
	};
	// 元が 1 つだけの時は、1 に満たない重みで割らず、そのまま掛ける。
	let shared = if sources.len() == 1 {
		total.max(1.0)
	} else {
		total.max(f32::MIN_POSITIVE)
	};
	let place = sources.iter().map(|s| s.1 * s.0).sum::<Vec3>() / shared;
	let (mut scale, mut rotation, mut translation) = node_scale_rotation_translation(&nodes[index]);

	if v.position_axes != [false; 3] {
		let goal = match held {
			Some(held) => parent.inverse().transform_point3(held.transform_point3(Vec3::ZERO)),
			None => parent.inverse().transform_point3(place) + constraint_vec3(v.position_offset),
		};
		let [x, y, z] = v.position_axes;
		translation = blend_constraint_axis(translation, constraint_vec3(v.position_at_rest).lerp(goal, weight), x, y, z);
	}
	if v.rotation_axes != [false; 3] {
		let mixed = || {
			let mut turns = sources.iter().filter(|s| s.0 > 0.0).map(|s| (s.0, s.2));
			let (_, first) = turns.next()?;
			Some(turns.fold(first, |mix, (weight, turn)| mix.lerp(turn, weight / total)))
		};
		let goal = match (held, &v.aim) {
			(Some(held), _) => Some(held.to_scale_rotation_translation().1),
			(None, None) => mixed().map(|turn| turn * constraint_quat(v.rotation_offset)),
			(None, Some(aim)) => {
				let from = matrix(index).transform_point3(Vec3::ZERO);
				let ahead = (place - from).normalize_or_zero();
				let local_aim = constraint_vec3(aim.aim_vector).normalize_or_zero();
				let object = aim.world_up_node.filter(|&node| node < world.len()).map(matrix);
				let up = aim_up(aim.world_up_type, constraint_vec3(aim.world_up_vector), object, from);
				(ahead != Vec3::ZERO && local_aim != Vec3::ZERO)
					.then(|| aimed(local_aim, constraint_vec3(aim.up_vector), ahead, up) * constraint_quat(v.rotation_offset))
			}
		};
		let rest = constraint_quat(v.rotation_at_rest);
		let parent_turn = parent.to_scale_rotation_translation().1.normalize();
		let blended = match goal {
			Some(goal) if weight > 0.0 => rest.lerp((parent_turn.inverse() * goal).normalize(), weight),
			_ => rest,
		};
		rotation = filter_constraint_rotation_axes(rotation, blended, v.rotation_axes);
	}
	if v.scale_axes != [false; 3] {
		let goal = match held {
			Some(held) => size(*held) / size(parent),
			None if total > 0.0 => {
				// 補正は元ごとに掛かるので、重みの合計が元の数と違うと強さが変わる。重み 0 の元も数に入る。
				let offset = constraint_vec3(v.scale_offset).powf(sources.len() as f32 / total);
				let mixed = sources.iter().fold(offset, |all, s| all * s.3.powf(s.0 / total));
				mixed / size(parent)
			}
			None => Vec3::ONE,
		};
		let [x, y, z] = v.scale_axes;
		scale = blend_constraint_axis(scale, constraint_vec3(v.scale_at_rest).lerp(goal, weight), x, y, z);
	}
	let local = Mat4::from_scale_rotation_translation(scale, rotation, translation);
	if local.is_finite() {
		nodes[index].transform = local.to_cols_array();
		update_world_subtree(nodes, parents, world, index);
	}
}

#[allow(clippy::too_many_arguments)]
fn apply_unity_aim_constraint(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_nodes: &[UnaSceneNode],
	parents: &[usize],
	c: &UnaNodeConstraint,
	aim_vector: [f32; 3],
	up_vector: [f32; 3],
	world_up_vector: [f32; 3],
	world_up_type: UnaUnityConstraintWorldUpType,
	world_up_node: Option<usize>,
	rotate_x: bool,
	rotate_y: bool,
	rotate_z: bool,
	rotation_at_rest: [f32; 4],
	rotation_offset: [f32; 4],
) {
	if c.target_node >= nodes.len() || c.target_node >= world.len() {
		return;
	}
	let Some(source_position) = weighted_constraint_position(c, world) else {
		return;
	};
	let target_position = world[c.target_node].transform_point3(Vec3::ZERO);
	let desired_aim = (source_position - target_position).normalize_or_zero();
	let local_aim = constraint_vec3(aim_vector).normalize_or_zero();
	if desired_aim.length_squared() < 1e-10 || local_aim.length_squared() < 1e-10 {
		return;
	}
	let up_object = world_up_node.and_then(|node| world.get(node)).copied();
	let up = aim_up(world_up_type, constraint_vec3(world_up_vector), up_object, target_position);
	let target_world_rotation = aimed(local_aim, constraint_vec3(up_vector), desired_aim, up) * constraint_quat(rotation_offset);
	write_unity_rotation(
		nodes,
		world,
		rest_nodes,
		parents,
		c,
		target_world_rotation,
		rotation_at_rest,
		[rotate_x, rotate_y, rotate_z],
	);
}

/// 世界での向きを、親から見た向きへ直し、割合と軸の選び方を効かせて書く。
#[allow(clippy::too_many_arguments)]
fn write_unity_rotation(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_nodes: &[UnaSceneNode],
	parents: &[usize],
	c: &UnaNodeConstraint,
	target_world_rotation: Quat,
	rotation_at_rest: [f32; 4],
	axes: [bool; 3],
) {
	let (Some(target), Some(authored)) = (nodes.get_mut(c.target_node), rest_nodes.get(c.target_node)) else {
		return;
	};
	let parent_rotation = constraint_parent_world(world, parents, c.target_node)
		.to_scale_rotation_translation()
		.1;
	let target_local = (parent_rotation.normalize().inverse() * target_world_rotation).normalize();
	let blended = constraint_quat(rotation_at_rest).lerp(target_local, c.weight.clamp(0.0, 1.0));
	let (_, authored, _) = node_scale_rotation_translation(authored);
	set_node_rotation(target, filter_constraint_rotation_axes(authored, blended, axes));
	update_world_subtree(nodes, parents, world, c.target_node);
}

#[allow(clippy::too_many_arguments)]
fn apply_unity_position_constraint(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_nodes: &[UnaSceneNode],
	parents: &[usize],
	c: &UnaNodeConstraint,
	translate_x: bool,
	translate_y: bool,
	translate_z: bool,
	translation_at_rest: [f32; 3],
	translation_offset: [f32; 3],
) {
	let (Some(target), Some(authored)) = (nodes.get_mut(c.target_node), rest_nodes.get(c.target_node)) else {
		return;
	};
	let Some(source_world_position) = weighted_constraint_position(c, world) else {
		return;
	};
	let parent_world = constraint_parent_world(world, parents, c.target_node);
	let desired_local = parent_world.inverse().transform_point3(source_world_position) + constraint_vec3(translation_offset);
	let blended = constraint_vec3(translation_at_rest).lerp(desired_local, c.weight.clamp(0.0, 1.0));
	let (_, _, authored) = node_scale_rotation_translation(authored);
	let result = blend_constraint_axis(authored, blended, translate_x, translate_y, translate_z);
	let (scale, rotation, _) = node_scale_rotation_translation(target);
	target.transform = Mat4::from_scale_rotation_translation(scale, rotation, result).to_cols_array();
	update_world_subtree(nodes, parents, world, c.target_node);
}

#[allow(clippy::too_many_arguments)]
fn apply_unity_scale_constraint(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_nodes: &[UnaSceneNode],
	parents: &[usize],
	c: &UnaNodeConstraint,
	[scale_x, scale_y, scale_z]: [bool; 3],
	scale_at_rest: [f32; 3],
	scale_offset: [f32; 3],
) {
	let (Some(target), Some(authored)) = (nodes.get_mut(c.target_node), rest_nodes.get(c.target_node)) else {
		return;
	};
	// 大きさ 0 で隠す使い方があるので、割る前に下限を付ける。
	let size = |matrix: Mat4| matrix.to_scale_rotation_translation().0.abs().max(Vec3::splat(1e-6));
	let sources = || constraint_sources(c).filter(|&(node, weight)| weight > 0.0 && node < world.len());
	let total: f32 = sources().map(|(_, weight)| weight).sum();
	if total <= 0.0 {
		return;
	}
	// Unity は、いくつもの元の大きさを掛け算の平均で混ぜる（2022.3 で実測）。
	let source = sources().fold(Vec3::ONE, |all, (node, weight)| all * size(world[node]).powf(weight / total));
	let desired = source / size(constraint_parent_world(world, parents, c.target_node)) * constraint_vec3(scale_offset);
	let blended = constraint_vec3(scale_at_rest).lerp(desired, c.weight.clamp(0.0, 1.0));
	let (authored, _, _) = node_scale_rotation_translation(authored);
	let result = blend_constraint_axis(authored, blended, scale_x, scale_y, scale_z);
	let (_, rotation, translation) = node_scale_rotation_translation(target);
	let local = Mat4::from_scale_rotation_translation(result, rotation, translation);
	if local.is_finite() {
		target.transform = local.to_cols_array();
		update_world_subtree(nodes, parents, world, c.target_node);
	}
}

fn apply_unity_parent_constraint(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_nodes: &[UnaSceneNode],
	parents: &[usize],
	c: &UnaNodeConstraint,
) {
	let index = c.target_node;
	let Some(rest) = rest_nodes.get(index) else { return };
	if index >= nodes.len() || c.weight <= 0.0 {
		return;
	}
	let sum: f32 = c
		.sources
		.iter()
		.filter(|s| s.source_node < world.len())
		.map(|s| s.weight.max(0.0))
		.sum();
	if !(sum > 0.0 && sum.is_finite()) {
		return;
	}
	let mut position = Vec3::ZERO;
	let mut rotation: Option<Quat> = None;
	for source in &c.sources {
		let Some(matrix) = world.get(source.source_node) else { continue };
		let weight = source.weight.max(0.0) / sum;
		if weight == 0.0 {
			continue;
		}
		position += matrix.transform_point3(constraint_vec3(source.translation_offset)) * weight;
		let (_, source_rotation, _) = matrix.to_scale_rotation_translation();
		let q = (source_rotation * euler_deg_to_quat(source.rotation_offset)).normalize();
		// Unity applies rotations in source order with the normalized source
		// weight, not the running ratio used by a weighted position average.
		rotation = Some(rotation.map_or(q, |prev| prev.lerp(q, weight)));
	}
	let Some(rotation) = rotation else { return };
	let parent = parents.get(index).and_then(|&p| world.get(p)).copied().unwrap_or(Mat4::IDENTITY);
	let (_, parent_rotation, _) = parent.to_scale_rotation_translation();
	let (scale, base_rotation, base_position) = node_scale_rotation_translation(rest);
	let weight = c.weight.clamp(0.0, 1.0);
	// Blend against the local bind pose under the moving parent. Using
	// rest-world here pins the unweighted portion to its original location.
	let local_position = base_position.lerp(parent.inverse().transform_point3(position), weight);
	let local_rotation = base_rotation
		.normalize()
		.lerp((parent_rotation.inverse() * rotation).normalize(), weight);
	let local = Mat4::from_scale_rotation_translation(scale, local_rotation, local_position);
	if local.is_finite() {
		nodes[index].transform = local.to_cols_array();
		update_world_subtree(nodes, parents, world, index);
	}
}

fn apply_parent_constraint(
	nodes: &mut [UnaSceneNode],
	world: &mut [Mat4],
	rest_nodes: &[UnaSceneNode],
	rest_world: &[Mat4],
	parents: &[usize],
	c: &UnaNodeConstraint,
	translate_x: bool,
	translate_y: bool,
	translate_z: bool,
	rotate_x: bool,
	rotate_y: bool,
	rotate_z: bool,
) {
	if c.target_node >= nodes.len() || c.target_node >= rest_nodes.len() {
		return;
	}
	let constraint_weight = c.weight.clamp(0.0, 1.0);
	if constraint_weight <= 0.0 {
		return;
	}
	let current_parent_world = parents
		.get(c.target_node)
		.and_then(|&parent| (parent != NO_PARENT).then_some(parent))
		.and_then(|parent| world.get(parent).copied())
		.unwrap_or(Mat4::IDENTITY);
	let target_rest_world = rest_world.get(c.target_node).copied().unwrap_or_else(|| {
		rest_nodes
			.get(c.target_node)
			.map(|node| Mat4::from_cols_array(&node.transform))
			.unwrap_or(Mat4::IDENTITY)
	});
	let source_iter = if c.sources.is_empty() { None } else { Some(c.sources.as_slice()) };
	let mut total_weight = 0.0_f32;
	let mut blended_translation = Vec3::ZERO;
	let mut blended_rotation: Option<Quat> = None;
	if let Some(sources) = source_iter {
		for source in sources {
			if source.source_node >= world.len() || source.source_node >= rest_world.len() {
				continue;
			}
			let source_weight = source.weight.max(0.0);
			if source_weight <= 0.0 {
				continue;
			}
			let offset = Mat4::from_scale_rotation_translation(
				Vec3::ONE,
				euler_deg_to_quat(source.rotation_offset),
				constraint_vec3(source.translation_offset),
			);
			let source_rest_world = rest_world[source.source_node];
			let source_delta = world[source.source_node] * source_rest_world.inverse();
			let (_, rotation, translation) = (source_delta * target_rest_world * offset).to_scale_rotation_translation();
			let next_total = total_weight + source_weight;
			let t = if next_total > 0.0 { source_weight / next_total } else { 0.0 };
			blended_translation = if total_weight <= 0.0 {
				translation
			} else {
				blended_translation.lerp(translation, t)
			};
			blended_rotation = Some(match blended_rotation {
				Some(previous) => previous.slerp(rotation.normalize(), t),
				None => rotation.normalize(),
			});
			total_weight = next_total;
		}
	} else if c.source_node < world.len() && c.source_node < rest_world.len() {
		let source_delta = world[c.source_node] * rest_world[c.source_node].inverse();
		let (_, rotation, translation) = (source_delta * target_rest_world).to_scale_rotation_translation();
		blended_translation = translation;
		blended_rotation = Some(rotation.normalize());
		total_weight = 1.0;
	}
	if total_weight <= 0.0 {
		return;
	}
	let (rest_scale, rest_rotation, rest_translation) = target_rest_world.to_scale_rotation_translation();
	let target_translation = blend_constraint_axis(rest_translation, blended_translation, translate_x, translate_y, translate_z);
	let target_rotation = if rotate_x && rotate_y && rotate_z {
		blended_rotation.unwrap_or(rest_rotation)
	} else if rotate_x || rotate_y || rotate_z {
		blended_rotation.unwrap_or(rest_rotation)
	} else {
		rest_rotation
	};
	let constrained_translation = rest_translation.lerp(target_translation, constraint_weight);
	let constrained_rotation = if rotate_x || rotate_y || rotate_z {
		rest_rotation.slerp(target_rotation.normalize(), constraint_weight)
	} else {
		rest_rotation
	};
	let target_world = Mat4::from_scale_rotation_translation(rest_scale, constrained_rotation.normalize(), constrained_translation);
	let local = current_parent_world.inverse() * target_world;
	if local.to_cols_array().iter().all(|value| value.is_finite()) {
		if let Some(target) = nodes.get_mut(c.target_node) {
			target.transform = local.to_cols_array();
			update_world_subtree(nodes, parents, world, c.target_node);
		}
	}
}

/// VRM 1 node constraint と `.unavatar` の source-neutral Unity constraint を現在のノード姿勢へ適用する。
///
/// `rest_nodes` は importer 直後のノード列を渡す。制約は rest rotation からの差分として評価するため、
/// VMC などで Humanoid ボーンを書き換えた直後に呼ぶ。
pub fn apply_node_constraints_to_scene(
	nodes: &mut [UnaSceneNode],
	roots: &[usize],
	constraints: &[UnaNodeConstraint],
	rest_nodes: &[UnaSceneNode],
) {
	apply_node_constraints(nodes, roots, constraints.iter(), rest_nodes);
}

/// Unity と VRChat の拘束を、揺れ物が動いた後の姿勢でもう一度効かせる。揺れる骨を追う物は、これで同じコマのうちに追い付く。
/// VRM の拘束は、仕様どおり揺れ物の前だけに効かせる。
pub fn apply_constraints_after_dynamics(scene: &mut UnaSceneSnapshot, rest_nodes: &[UnaSceneNode]) {
	use UnaNodeConstraintKind as Kind;
	let UnaSceneSnapshot {
		nodes,
		roots,
		node_constraints,
		..
	} = scene;
	let after = |c: &&UnaNodeConstraint| !matches!(c.kind, Kind::Roll { .. } | Kind::Aim { .. } | Kind::Rotation);
	apply_node_constraints(nodes, roots, node_constraints.iter().filter(after), rest_nodes);
}

fn apply_node_constraints<'a>(
	nodes: &mut [UnaSceneNode],
	roots: &[usize],
	constraints: impl Iterator<Item = &'a UnaNodeConstraint>,
	rest_nodes: &[UnaSceneNode],
) {
	if nodes.is_empty() || rest_nodes.is_empty() {
		return;
	}
	let mut parents = None;
	let mut rest_world = None;
	let mut current_world = None;
	for c in constraints {
		match c.kind {
			UnaNodeConstraintKind::Rotation => {
				apply_rotation_constraint(nodes, rest_nodes, c);
				current_world = None;
			}
			UnaNodeConstraintKind::Roll { axis } => {
				apply_roll_constraint(nodes, rest_nodes, c, axis);
				current_world = None;
			}
			UnaNodeConstraintKind::Aim { axis } => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				apply_aim_constraint(nodes, world, rest_nodes, parents, c, axis);
			}
			UnaNodeConstraintKind::UnityParent => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				apply_unity_parent_constraint(nodes, world, rest_nodes, parents, c);
			}
			UnaNodeConstraintKind::Parent {
				translate_x,
				translate_y,
				translate_z,
				rotate_x,
				rotate_y,
				rotate_z,
				..
			} => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let rest_world = rest_world.get_or_insert_with(|| scene_world_matrices(rest_nodes, roots));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				apply_parent_constraint(
					nodes,
					world,
					rest_nodes,
					rest_world,
					parents,
					c,
					translate_x,
					translate_y,
					translate_z,
					rotate_x,
					rotate_y,
					rotate_z,
				);
			}
			UnaNodeConstraintKind::UnityAim {
				aim_vector,
				up_vector,
				world_up_vector,
				world_up_type,
				world_up_node,
				rotate_x,
				rotate_y,
				rotate_z,
				rotation_at_rest,
				rotation_offset,
			} => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				apply_unity_aim_constraint(
					nodes,
					world,
					rest_nodes,
					parents,
					c,
					aim_vector,
					up_vector,
					world_up_vector,
					world_up_type,
					world_up_node,
					rotate_x,
					rotate_y,
					rotate_z,
					rotation_at_rest,
					rotation_offset,
				);
			}
			UnaNodeConstraintKind::UnityRotation {
				rotate_x,
				rotate_y,
				rotate_z,
				rotation_at_rest,
				rotation_offset,
			} => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				if let Some(source) = weighted_constraint_rotation(c, world) {
					let turned = source * constraint_quat(rotation_offset);
					write_unity_rotation(
						nodes,
						world,
						rest_nodes,
						parents,
						c,
						turned,
						rotation_at_rest,
						[rotate_x, rotate_y, rotate_z],
					);
				}
			}
			UnaNodeConstraintKind::UnityPosition {
				translate_x,
				translate_y,
				translate_z,
				translation_at_rest,
				translation_offset,
			} => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				apply_unity_position_constraint(
					nodes,
					world,
					rest_nodes,
					parents,
					c,
					translate_x,
					translate_y,
					translate_z,
					translation_at_rest,
					translation_offset,
				);
			}
			UnaNodeConstraintKind::UnityScale {
				scale_x,
				scale_y,
				scale_z,
				scale_at_rest,
				scale_offset,
			} => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				let axes = [scale_x, scale_y, scale_z];
				apply_unity_scale_constraint(nodes, world, rest_nodes, parents, c, axes, scale_at_rest, scale_offset);
			}
			UnaNodeConstraintKind::Vrchat(settings) => {
				let parents = parents.get_or_insert_with(|| compact_scene_parent_indices(nodes));
				let rest_world = rest_world.get_or_insert_with(|| scene_world_matrices(rest_nodes, roots));
				let world = current_world.get_or_insert_with(|| scene_world_matrices(nodes, roots));
				apply_vrchat_constraint(nodes, world, rest_world, parents, c, &settings);
			}
		}
	}
}

/// [`apply_un_motion_frame_to_document`] のオプション（目周り切り分けなど）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApplyUnMotionFrameOpts {
	/// `frame.face` の式を `expression_weights` に反映するか。
	pub apply_expressions: bool,
	/// Humanoid の LeftEye / RightEye をノードへ書き込むか（VMC の視線相当）。
	pub apply_eye_bones: bool,
	/// 視線（LeftEye / RightEye）の yaw/pitch クランプ角度（度）。
	/// `Some(deg)` のとき、VRM 1.0 LookAt curve の単純化として ±deg にクランプしてから書き込む。
	/// `None` のときクランプしない（従来動作）。VRM 1.0 標準のデフォルトは 30 度。
	pub eye_look_at_clamp_deg: Option<f32>,
	/// `pose.root` の **translation** を、腰の骨が入った root へ加算するか。既定 `false`。
	///
	/// VMC `/VMC/Ext/Root/Pos` は studio 空間でのアバター root の world transform を送る仕様だが、
	/// 顔だけ追従する Waidayo 系などが calibration の都合で非ゼロな translation を送ってくることがあり、
	/// `roots.first()` が実 armature root (model1.vrm の `Root` 等) のモデルではアバター全体が
	/// 前後にズレて表示される。Sender に依存しないデフォルトとして OFF にし、
	/// 体ごと位置を動かしたいユースケースで明示的に ON にする。肩幅の位置（U.N. Motion の乗り出し）は、これに関わらず動く。**rotation は常に適用する** (頭向きや
	/// 体全体の向きには元来必要)。
	pub apply_root_translation: bool,
}

impl Default for ApplyUnMotionFrameOpts {
	fn default() -> Self {
		Self {
			apply_expressions: true,
			apply_eye_bones: true,
			// LookAt クランプはユーザーの判断（"VRM 1.0 LookAt curve 簡易版"）で明示的に有効化する用途のため、
			// デフォルトでは OFF。manifest `[motion.look_at] enabled = true clamp_deg = 30` で明示的に ON にする。
			eye_look_at_clamp_deg: None,
			apply_root_translation: false,
		}
	}
}

/// [`HumanoidPose`] を、プロファイルとシーンに応じてノードの `transform` に書き込む。
///
/// - `humanoid.root` は（シーンに複数ルートがあっても）**腰の骨が入ったルート**（無ければ先頭）へ適用する。
/// - [`SampleState::Missing`] のボーンはスキップする。
/// - `skip_eye_bones` が `true` のとき LeftEye / RightEye は適用しない。
pub fn apply_humanoid_pose_to_scene(
	profile: &HumanoidProfile,
	nodes: &mut [UnaSceneNode],
	roots: &[usize],
	pose: &HumanoidPose,
	skip_eye_bones: bool,
) {
	apply_humanoid_pose_to_scene_with_rest(profile, nodes, roots, pose, skip_eye_bones, None);
}

/// [`HumanoidPose`] を rest pose を基準に適用する。
///
/// VMC の Humanoid bone rotation は、そのまま glTF node local rotation に置くと VRM/glTF 側の rest orientation を消してしまう。
/// そのため rest node の `rotation * vmc_rotation` として適用し、translation / scale は rest pose を保持する。
pub fn apply_humanoid_pose_to_scene_with_rest(
	profile: &HumanoidProfile,
	nodes: &mut [UnaSceneNode],
	roots: &[usize],
	pose: &HumanoidPose,
	skip_eye_bones: bool,
	rest_nodes: Option<&[UnaSceneNode]>,
) {
	apply_humanoid_pose_to_scene_with_rest_in_space(
		profile,
		nodes,
		roots,
		pose,
		skip_eye_bones,
		rest_nodes,
		CoordinateSpace::UNMotion,
		TargetHumanoidBasis::Native,
	);
}

/// VRM 1.0 LookAt curve の単純化として、視線 bone の yaw/pitch を `clamp_deg` に制限する。
///
/// 入力 rotation は VMC 由来の eye bone local rotation。`EulerRot::YXZ`（yaw → pitch → roll）で分解し、
/// yaw / pitch のみクランプして再合成する。実 VRM の curve は別途範囲設定が可能だが、ここでは
/// VRM 1.0 spec デフォルトの 30°（呼び出し側が指定する単一値）を採用する。
pub fn clamp_eye_rotation(rot: Quat, clamp_deg: f32) -> Quat {
	let max = clamp_deg.to_radians().abs();
	let (yaw, pitch, roll) = rot.to_euler(EulerRot::YXZ);
	let y = yaw.clamp(-max, max);
	let p = pitch.clamp(-max, max);
	Quat::from_euler(EulerRot::YXZ, y, p, roll)
}

#[allow(clippy::too_many_arguments)]
fn apply_humanoid_pose_to_scene_with_rest_in_space(
	profile: &HumanoidProfile,
	nodes: &mut [UnaSceneNode],
	roots: &[usize],
	pose: &HumanoidPose,
	skip_eye_bones: bool,
	rest_nodes: Option<&[UnaSceneNode]>,
	coordinate_space: CoordinateSpace,
	target_basis: TargetHumanoidBasis,
) {
	apply_humanoid_pose_to_scene_with_rest_in_space_full(
		profile,
		nodes,
		roots,
		pose,
		skip_eye_bones,
		rest_nodes,
		RetargetFrameContext::new(coordinate_space, 1.0, target_basis, None, None),
		None,
		// 旧来動作（テスト互換）。VMC 経由のドキュメント適用は新しい opts.apply_root_translation を経由する。
		true,
	);
}

#[allow(clippy::too_many_arguments)]
fn apply_humanoid_pose_to_scene_with_rest_in_space_full(
	profile: &HumanoidProfile,
	nodes: &mut [UnaSceneNode],
	roots: &[usize],
	pose: &HumanoidPose,
	skip_eye_bones: bool,
	rest_nodes: Option<&[UnaSceneNode]>,
	frame_ctx: RetargetFrameContext<'_>,
	eye_clamp_deg: Option<f32>,
	apply_root_translation: bool,
) {
	let root_index = frame_ctx
		.runtime
		.and_then(|runtime| runtime.root_base)
		.map(|base| base.node_index)
		.or_else(|| resolved_scene_roots(nodes, roots).first().copied());
	if let (Some(root_t), Some(ri)) = (&pose.root, root_index) {
		if let Some(node) = nodes.get_mut(ri) {
			if let Some(base) = root_base_transform(ri, node, rest_nodes, frame_ctx) {
				let sample_rotation = frame_ctx.transform_rotation(root_t);
				// translation は opt-in 時のみ rest に加算する。OFF 時は rest pose の base_translation を温存。
				let translation = if apply_root_translation {
					base.translation + frame_ctx.root_translation(root_t)
				} else {
					base.translation
				};
				node.transform =
					Mat4::from_scale_rotation_translation(base.scale, base.rotation * sample_rotation, translation).to_cols_array();
			} else if apply_root_translation {
				node.transform = Mat4::from_rotation_translation(frame_ctx.transform_rotation(root_t), frame_ctx.root_translation(root_t))
					.to_cols_array();
			} else {
				// rest_nodes が無く apply_root_translation OFF のときは、rotation のみ書き戻し translation は既存値を温存。
				let local = Mat4::from_cols_array(&node.transform);
				let (base_scale, _base_rot, base_translation) = local.to_scale_rotation_translation();
				let sample_rotation = frame_ctx.transform_rotation(root_t);
				node.transform = Mat4::from_scale_rotation_translation(base_scale, sample_rotation, base_translation).to_cols_array();
			}
		}
	}

	for sample in &pose.bones {
		if sample.state == SampleState::Missing {
			continue;
		}
		if skip_eye_bones && matches!(sample.bone, HumanoidBone::LeftEye | HumanoidBone::RightEye) {
			continue;
		}
		let binding = frame_ctx.body_bone_binding(sample.bone);
		let ni = frame_ctx.body_bone_node_index(profile, sample.bone);
		let Some(ni) = ni else {
			continue;
		};
		apply_humanoid_transform_to_node_index(
			profile,
			nodes,
			rest_nodes,
			frame_ctx,
			ni,
			&sample.transform,
			sample.bone,
			binding.map(|binding| binding.base),
			false,
			eye_clamp_deg.filter(|_| matches!(sample.bone, HumanoidBone::LeftEye | HumanoidBone::RightEye)),
		);
	}
}

/// [`UNMotionFrame`] のボディ／表情を [`UnaDocument`] に反映する（シーン・式ウェイト）。
pub fn apply_un_motion_frame_to_document(document: &mut UnaDocument, frame: &UNMotionFrame, opts: ApplyUnMotionFrameOpts) {
	apply_un_motion_frame_to_document_with_rest(document, frame, opts, None);
}

/// [`UNMotionFrame`] を rest pose を基準に [`UnaDocument`] へ反映する。
pub fn apply_un_motion_frame_to_document_with_rest(
	document: &mut UnaDocument,
	frame: &UNMotionFrame,
	opts: ApplyUnMotionFrameOpts,
	rest_nodes: Option<&[UnaSceneNode]>,
) {
	let context = HumanoidRetargetContext::for_document(document, rest_nodes);
	apply_un_motion_frame_to_document_with_context(document, frame, opts, rest_nodes, &context);
}

/// Precompiled retarget context を使って [`UNMotionFrame`] を [`UnaDocument`] へ反映する。
pub fn apply_un_motion_frame_to_document_with_context(
	document: &mut UnaDocument,
	frame: &UNMotionFrame,
	opts: ApplyUnMotionFrameOpts,
	rest_nodes: Option<&[UnaSceneNode]>,
	context: &HumanoidRetargetContext,
) {
	let frame_ctx = context.frame_context(frame.header.coordinate_space, frame.header.length_unit);
	let body_pose = frame.body.as_ref().and_then(|body| body.humanoid.as_ref());
	let body_pose_ownership = BodyPoseOwnership::from_pose(body_pose);
	{
		let mut runtime_model = document.runtime_model_mut();
		let Some((scene, profile)) = runtime_model.humanoid_scene_mut() else {
			return;
		};
		if let Some(ref body) = frame.body {
			if let Some(ref pose) = body.humanoid {
				apply_humanoid_pose_to_scene_with_rest_in_space_full(
					profile,
					&mut scene.nodes,
					&scene.roots,
					pose,
					!opts.apply_eye_bones,
					rest_nodes,
					frame_ctx,
					if opts.apply_eye_bones { opts.eye_look_at_clamp_deg } else { None },
					// 肩幅の位置は「いつもの座り位置からのずれ」なので、送り手の都合の値は混ざらない。
					opts.apply_root_translation || frame.header.length_unit == LengthUnit::ShoulderWidth,
				);
			}
		}
		if let Some(ref hand) = frame.left_hand {
			apply_hand_motion_to_scene(
				profile,
				&mut scene.nodes,
				hand,
				"left",
				rest_nodes,
				frame_ctx,
				!body_pose_ownership.left_hand,
			);
		}
		if let Some(ref hand) = frame.right_hand {
			apply_hand_motion_to_scene(
				profile,
				&mut scene.nodes,
				hand,
				"right",
				rest_nodes,
				frame_ctx,
				!body_pose_ownership.right_hand,
			);
		}
		if let Some(ref face) = frame.face {
			if let Some(ref head) = face.head {
				if let Some(binding) = frame_ctx.body_bone_binding(HumanoidBone::Head) {
					apply_humanoid_transform_to_node_index(
						profile,
						&mut scene.nodes,
						rest_nodes,
						frame_ctx,
						binding.node_index,
						head,
						HumanoidBone::Head,
						Some(binding.base),
						true,
						None,
					);
				} else {
					apply_humanoid_transform_to_profile_node(
						profile,
						&mut scene.nodes,
						rest_nodes,
						frame_ctx,
						HumanoidProfileTransformTarget {
							key: "head",
							transform: head,
							bone: HumanoidBone::Head,
						},
					);
				}
			}
		}
		if let Some(rest_nodes) = rest_nodes {
			let UnaSceneSnapshot {
				nodes,
				roots,
				node_constraints,
				..
			} = scene;
			apply_node_constraints_to_scene(nodes, roots, node_constraints, rest_nodes);
		}
	}
	if opts.apply_expressions {
		if let Some(ref face) = frame.face {
			if context.runtime.expression_lookup.is_empty() {
				return;
			}
			let mut runtime_model = document.runtime_model_mut();
			let lookup = &context.runtime.expression_lookup;
			if let Some(index) = lookup.bilateral_blink {
				let target = lookup.preset_names[index].as_str();
				let sample = |name: &str| face.expressions.iter().find(|s| s.name.eq_ignore_ascii_case(name));
				if let (Some(left), Some(right)) = (sample("EyeBlinkLeft"), sample("EyeBlinkRight"))
					&& !face.expressions.iter().any(|s| lookup.preset_name_for(&s.name) == Some(target))
				{
					let value = left.value.min(right.value).clamp(0.0, 1.0);
					let weights = &mut runtime_model.expression_weights_mut().preset_weights;
					if let Some(weight) = weights.get_mut(target) {
						*weight = value;
					} else {
						weights.insert(target.to_owned(), value);
					}
				}
			}
			for ex in &face.expressions {
				// 完全一致（ASCII case 無視）優先、見つからなければ ARKit BlendShape の表記揺れに耐性のある
				// 正規化マッチ（区切り文字除去 + 全部小文字）でリトライする。
				// 例: VMC `mouthSmileLeft` / `MouthSmileLeft` / `Mouth_Smile_Left` を同じ preset へ。
				let target = lookup.preset_name_for(&ex.name).or_else(|| {
					let (alias, index) = lookup.aliases.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(&ex.name))?;
					let shape = lookup.preset_names[*index].as_str();
					// Direct samples (including zero) win in either order. An explicit
					// vowel A also takes priority over amplitude on the same binding.
					(!face.expressions.iter().any(|s| {
						lookup.preset_name_for(&s.name) == Some(shape)
							|| (*alias == "JawOpen" && s.name.eq_ignore_ascii_case("a") && lookup.aliases.contains(&("a", *index)))
					}))
					.then_some(shape)
				});
				if let Some(preset_name) = target {
					let value = ex.value.clamp(0.0, 1.0);
					let ew = runtime_model.expression_weights_mut();
					if let Some(weight) = ew.preset_weights.get_mut(preset_name) {
						*weight = value;
					} else {
						ew.preset_weights.insert(preset_name.to_owned(), value);
					}
				}
			}
		}
	}
}

/// VRM/ARKit BlendShape 名のマッチング用キー正規化。
/// ASCII 英数字以外（`_`, `-`, 空白など）を全て削り、ASCII 小文字に揃える。
/// `MouthSmileLeft` / `mouthSmileLeft` / `Mouth_Smile_Left` / `Mouth Smile Left` を `mouthsmileleft` に揃え、
/// VRM 0 の PerfectSync 系（PascalCase）と Waidayo 等の ARKit camelCase 送信を相互適用可能にする。
pub fn normalize_expression_match_key(name: &str) -> String {
	name.chars()
		.filter(|c| c.is_ascii_alphanumeric())
		.map(|c| c.to_ascii_lowercase())
		.collect()
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
	use super::*;
	use un_avatar_types::HumanoidProfile;
	use un_motion_frame::{
		BoneSample, FaceMotion, Finger, FingerPose, HandMotion, Quatf, SampleState, TrackingState, UNMotionFrame, Vec3f,
	};

	#[test]
	fn the_same_face_is_found_in_the_other_vrm_version() {
		assert_eq!(super::vrm_expression_twin("Joy"), Some("happy"));
		assert_eq!(super::vrm_expression_twin("happy"), Some("joy"));
		assert_eq!(super::vrm_expression_twin("wink"), None);
	}

	#[test]
	fn clamp_eye_rotation_limits_yaw_and_pitch() {
		// 60° の yaw を 30° で頭打ちにする
		let yaw_60 = Quat::from_axis_angle(Vec3::Y, 60f32.to_radians());
		let clamped = clamp_eye_rotation(yaw_60, 30.0);
		let (yaw, pitch, roll) = clamped.to_euler(EulerRot::YXZ);
		assert!((yaw - 30f32.to_radians()).abs() < 1e-4, "yaw should be clamped to 30°, got {yaw}");
		assert!(pitch.abs() < 1e-4);
		assert!(roll.abs() < 1e-4);

		// -60° の pitch を ±30° でクランプ
		let pitch_neg60 = Quat::from_axis_angle(Vec3::X, -60f32.to_radians());
		let clamped = clamp_eye_rotation(pitch_neg60, 30.0);
		let (yaw, pitch, roll) = clamped.to_euler(EulerRot::YXZ);
		assert!(yaw.abs() < 1e-4);
		assert!(
			(pitch + 30f32.to_radians()).abs() < 1e-4,
			"pitch should be clamped to -30°, got {pitch}"
		);
		assert!(roll.abs() < 1e-4);

		// 範囲内（10°）はそのまま
		let yaw_10 = Quat::from_axis_angle(Vec3::Y, 10f32.to_radians());
		let clamped = clamp_eye_rotation(yaw_10, 30.0);
		let (yaw, _, _) = clamped.to_euler(EulerRot::YXZ);
		assert!((yaw - 10f32.to_radians()).abs() < 1e-4);
	}

	fn unknown_node() -> UnaSceneNode {
		UnaSceneNode {
			source_node_id: None,
			resolved_node_id: None,
			name: None,
			visible: true,
			transform: Mat4::IDENTITY.to_cols_array(),
			children: vec![],
			mesh: None,
			skin: None,
			probe_anchor_node: None,
			local_bounds: None,
		}
	}

	fn quatf(q: Quat) -> Quatf {
		Quatf {
			x: q.x,
			y: q.y,
			z: q.z,
			w: q.w,
		}
	}

	fn valid_bone_sample(bone: HumanoidBone, rotation: Quat) -> BoneSample {
		BoneSample {
			bone,
			transform: TransformSample {
				translation: None,
				rotation: Some(quatf(rotation)),
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			},
			confidence: 1.0,
			source_index: Some(0),
			state: SampleState::Valid,
		}
	}

	fn unmotion_body_frame(bone: HumanoidBone, rotation: Quat) -> UNMotionFrame {
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![valid_bone_sample(bone, rotation)],
			}),
		});
		frame
	}

	fn normalized_world_bone_axis(scene: &UnaSceneSnapshot, parent: usize, child: usize) -> Vec3 {
		let world = scene_world_matrices(&scene.nodes, &scene.roots);
		let from = world[parent].transform_point3(Vec3::ZERO);
		let to = world[child].transform_point3(Vec3::ZERO);
		(to - from).normalize()
	}

	fn apply_left_upper_arm_sample(mut document: UnaDocument, rest_nodes: Vec<UnaSceneNode>, source_rotation: Quat) -> UnaSceneSnapshot {
		let frame = unmotion_body_frame(HumanoidBone::LeftUpperArm, source_rotation);
		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));
		document.scene.unwrap()
	}

	fn apply_right_upper_arm_sample(mut document: UnaDocument, rest_nodes: Vec<UnaSceneNode>, source_rotation: Quat) -> UnaSceneSnapshot {
		let frame = unmotion_body_frame(HumanoidBone::RightUpperArm, source_rotation);
		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));
		document.scene.unwrap()
	}

	#[test]
	fn applies_bone_and_single_root() {
		let mut nodes = vec![unknown_node(); 3];
		nodes[2].name = Some("hips".into());
		let roots = vec![0usize];
		let profile = HumanoidProfile {
			bone_node_indices: [("hips".to_string(), 2)].into_iter().collect(),
		};
		let pose = HumanoidPose {
			root: Some(TransformSample {
				translation: Some(Vec3f { x: 1.0, y: 0.0, z: 0.0 }),
				rotation: None,
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			}),
			bones: vec![BoneSample {
				bone: HumanoidBone::Hips,
				transform: TransformSample {
					translation: Some(Vec3f { x: 0.0, y: 2.0, z: 0.0 }),
					rotation: Some(Quatf {
						x: 0.0,
						y: 0.0,
						z: 0.0,
						w: 1.0,
					}),
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				},
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			}],
		};
		apply_humanoid_pose_to_scene(&profile, &mut nodes, &roots, &pose, false);
		let m0 = Mat4::from_cols_array_2d(&[
			nodes[0].transform[0..4].try_into().unwrap(),
			nodes[0].transform[4..8].try_into().unwrap(),
			nodes[0].transform[8..12].try_into().unwrap(),
			nodes[0].transform[12..16].try_into().unwrap(),
		]);
		assert!((m0.w_axis.truncate() - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5);
		let m2 = Mat4::from_cols_array_2d(&[
			nodes[2].transform[0..4].try_into().unwrap(),
			nodes[2].transform[4..8].try_into().unwrap(),
			nodes[2].transform[8..12].try_into().unwrap(),
			nodes[2].transform[12..16].try_into().unwrap(),
		]);
		assert!(m2.w_axis.truncate().length() < 1e-5);
	}

	#[test]
	fn root_pose_falls_back_to_parentless_scene_root() {
		let mut nodes = vec![unknown_node(); 2];
		nodes[0].children.push(1);
		let profile = HumanoidProfile::default();
		let pose = HumanoidPose {
			root: Some(TransformSample {
				translation: Some(Vec3f { x: 1.0, y: 0.0, z: 0.0 }),
				rotation: None,
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			}),
			bones: Vec::new(),
		};

		apply_humanoid_pose_to_scene(&profile, &mut nodes, &[], &pose, false);

		let root = Mat4::from_cols_array(&nodes[0].transform);
		let child = Mat4::from_cols_array(&nodes[1].transform);
		assert!((root.w_axis.truncate() - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5);
		assert!(child.w_axis.truncate().length() < 1e-5);
	}

	#[test]
	fn skips_missing_sample() {
		let mut nodes = vec![unknown_node(); 2];
		let roots: Vec<usize> = vec![];
		let profile = HumanoidProfile {
			bone_node_indices: [("hips".to_string(), 1)].into_iter().collect(),
		};
		let before = nodes[1].transform;
		let pose = HumanoidPose {
			root: None,
			bones: vec![BoneSample {
				bone: HumanoidBone::Hips,
				transform: TransformSample {
					translation: Some(Vec3f { x: 99.0, y: 0.0, z: 0.0 }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				},
				confidence: 0.0,
				source_index: None,
				state: SampleState::Missing,
			}],
		};
		apply_humanoid_pose_to_scene(&profile, &mut nodes, &roots, &pose, false);
		assert_eq!(nodes[1].transform, before);
	}

	#[test]
	fn bone_pose_preserves_existing_local_translation() {
		let mut nodes = vec![unknown_node(); 2];
		nodes[1].transform = Mat4::from_translation(Vec3::new(0.25, 1.22, -0.03)).to_cols_array();
		let profile = HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		};
		let pose = HumanoidPose {
			root: None,
			bones: vec![BoneSample {
				bone: HumanoidBone::LeftLowerArm,
				transform: TransformSample {
					translation: Some(Vec3f { x: 0.0, y: 0.0, z: 0.0 }),
					rotation: Some(Quatf {
						x: 0.0,
						y: 0.0,
						z: 0.0,
						w: 1.0,
					}),
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				},
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			}],
		};

		apply_humanoid_pose_to_scene(&profile, &mut nodes, &[], &pose, false);

		let m = Mat4::from_cols_array(&nodes[1].transform);
		assert!((m.w_axis.truncate() - Vec3::new(0.25, 1.22, -0.03)).length() < 1e-5);
	}

	#[test]
	fn rest_pose_rotation_is_preserved_for_identity_vmc_rotation() {
		let rest_rotation = Quat::from_rotation_z(0.35) * Quat::from_rotation_y(-0.7);
		let rest_transform = Mat4::from_scale_rotation_translation(Vec3::ONE, rest_rotation, Vec3::new(0.25, 1.22, -0.03));
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: rest_transform.to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		let profile = HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		};
		let pose = HumanoidPose {
			root: None,
			bones: vec![BoneSample {
				bone: HumanoidBone::LeftLowerArm,
				transform: TransformSample {
					translation: Some(Vec3f { x: 0.0, y: 0.0, z: 0.0 }),
					rotation: Some(Quatf {
						x: 0.0,
						y: 0.0,
						z: 0.0,
						w: 1.0,
					}),
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				},
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			}],
		};

		apply_humanoid_pose_to_scene_with_rest(&profile, &mut nodes, &[], &pose, false, Some(&rest_nodes));

		let applied = Mat4::from_cols_array(&nodes[1].transform);
		assert!((applied - rest_transform).abs_diff_eq(Mat4::ZERO, 1e-5));
	}

	#[test]
	fn a_vmc_root_position_moves_a_vrm0_avatar_in_the_scene_axes() {
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: vec![unknown_node()],
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.header.length_unit = LengthUnit::Meter;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: Some(TransformSample {
					translation: Some(Vec3f { x: 1.0, y: 2.0, z: 3.0 }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				bones: vec![],
			}),
		});

		// 既定では apply_root_translation=false なので translation は反映されない (rest = identity)。
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		let scene = document.scene.clone().unwrap();
		let applied = Mat4::from_cols_array(&scene.nodes[0].transform);
		assert!(
			applied.w_axis.truncate().length() < 1e-5,
			"with apply_root_translation=false, root translation must be ignored; got {:?}",
			applied.w_axis.truncate()
		);

		// VRM 0 も読み込み時に +Z を向くので、本人の右は -X、前は +Z になる。
		apply_un_motion_frame_to_document(
			&mut document,
			&frame,
			ApplyUnMotionFrameOpts {
				apply_root_translation: true,
				..ApplyUnMotionFrameOpts::default()
			},
		);
		let scene = document.scene.unwrap();
		let applied = Mat4::from_cols_array(&scene.nodes[0].transform);
		assert!(
			(applied.w_axis.truncate() - Vec3::new(-1.0, 2.0, 3.0)).length() < 1e-5,
			"with apply_root_translation=true, root translation must be applied in the scene axes; got {:?}",
			applied.w_axis.truncate()
		);
	}

	/// The sample values of the UNMF 2 schema must reach the same place on every kind of model.
	#[test]
	fn fingers_and_wrists_follow_the_schema_on_every_model() {
		#[derive(Clone, Copy, PartialEq, Debug)]
		enum Part {
			Finger,
			Wrist,
			Hand,
		}
		let tip = |spec: &str, left: bool, part: Part, q: Quat| {
			let side = if left { 1.0 } else { -1.0 };
			// VRM 0 faces -Z and is turned around by its root, so the left hand is +X in the world for all.
			let (root, out) = match spec {
				"0.0" => (Mat4::from_rotation_y(std::f32::consts::PI), -side),
				_ => (Mat4::IDENTITY, side),
			};
			let node = |transform: Mat4, children| UnaSceneNode {
				transform: transform.to_cols_array(),
				children,
				..unknown_node()
			};
			let step = Mat4::from_translation(Vec3::X * out);
			let rest = vec![node(root, vec![1]), node(step, vec![2]), node(step, vec![])];
			let name = match (part, left) {
				(Part::Finger, true) => "leftindexproximal",
				(Part::Finger, false) => "rightindexproximal",
				(_, true) => "lefthand",
				(_, false) => "righthand",
			};
			let mut document = UnaDocument {
				scene: Some(UnaSceneSnapshot {
					nodes: rest.clone(),
					roots: vec![0],
					..Default::default()
				}),
				humanoid_profile: Some(HumanoidProfile {
					bone_node_indices: [(name.to_string(), 1)].into_iter().collect(),
				}),
				..Default::default()
			};
			if spec == "unavatar" {
				document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
					spec_version: "0.1-preview".to_string(),
					source: serde_json::Value::Null,
				});
			} else {
				document.vrm = Some(un_avatar_core::UnaVrmExtension {
					spec_version: spec.to_string(),
					meta: serde_json::Value::Null,
					humanoid_bones: Default::default(),
					mtoon_materials_v0: vec![],
					mtoon_material_indices_v1: vec![],
					source: serde_json::Value::Null,
				});
			}
			let transform = TransformSample {
				translation: None,
				rotation: Some(quatf(q)),
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			};
			let mut frame = UNMotionFrame::new(0);
			if part == Part::Hand {
				frame = unmotion_body_frame(if left { HumanoidBone::LeftHand } else { HumanoidBone::RightHand }, q);
			} else {
				frame.header.coordinate_space = CoordinateSpace::UNMotion;
				let hand = Some(HandMotion {
					tracking_state: TrackingState::Valid,
					confidence: 1.0,
					wrist: (part == Part::Wrist).then(|| transform.clone()),
					fingers: (part == Part::Finger)
						.then(|| FingerPose {
							finger: Finger::Index,
							joints: vec![transform],
							confidence: 1.0,
						})
						.into_iter()
						.collect(),
				});
				*if left { &mut frame.left_hand } else { &mut frame.right_hand } = hand;
			}
			apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest));
			normalized_world_bone_axis(document.scene.as_ref().unwrap(), 1, 2)
		};
		for left in [true, false] {
			let half = std::f32::consts::FRAC_1_SQRT_2;
			let curl = Quat::from_xyzw(0.0, 0.0, if left { half } else { -half }, half);
			let spread = Quat::from_rotation_y(0.3);
			for part in [Part::Finger, Part::Wrist, Part::Hand] {
				for spec in ["0.0", "1.0", "unavatar"] {
					let down = tip(spec, left, part, curl);
					assert!((down + Vec3::Y).length() < 1e-4, "{spec} {part:?} left={left}: {down:?}");
					let (a, b) = (tip(spec, left, part, spread), tip("1.0", left, Part::Hand, spread));
					assert!((a - b).length() < 1e-4, "{spec} {part:?} left={left}: {a:?} {b:?}");
				}
			}
		}
	}

	#[test]
	fn a_lean_goes_the_same_way_on_every_model() {
		let node = |transform: Mat4, children| UnaSceneNode {
			transform: transform.to_cols_array(),
			children,
			..unknown_node()
		};
		for spec in ["0.0", "1.0", "unavatar"] {
			// VRM 0 faces -Z in the file and is turned around by its roots.
			let (turn, left) = match spec {
				"0.0" => (Mat4::from_rotation_y(std::f32::consts::PI), -0.2),
				_ => (Mat4::IDENTITY, 0.2),
			};
			// A mesh comes before the bones, as in some exports.
			let rest = vec![
				node(turn, vec![]),
				node(turn * Mat4::from_translation(Vec3::Y), vec![2]),
				node(Mat4::IDENTITY, vec![3, 4]),
				node(Mat4::from_translation(Vec3::X * left), vec![]),
				node(Mat4::from_translation(Vec3::X * -left), vec![]),
			];
			let bones = [("hips", 2), ("leftupperarm", 3), ("rightupperarm", 4)];
			let mut document = UnaDocument {
				scene: Some(UnaSceneSnapshot {
					nodes: rest.clone(),
					roots: vec![0, 1],
					..Default::default()
				}),
				humanoid_profile: Some(HumanoidProfile {
					bone_node_indices: bones.map(|(k, i)| (k.to_string(), i)).into_iter().collect(),
				}),
				..Default::default()
			};
			if spec == "unavatar" {
				document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
					spec_version: "0.1-preview".to_string(),
					source: serde_json::Value::Null,
				});
			} else {
				document.vrm = Some(un_avatar_core::UnaVrmExtension {
					spec_version: spec.to_string(),
					meta: serde_json::Value::Null,
					humanoid_bones: Default::default(),
					mtoon_materials_v0: vec![],
					mtoon_material_indices_v1: vec![],
					source: serde_json::Value::Null,
				});
			}
			let mut frame = UNMotionFrame::new(0);
			frame.header.coordinate_space = CoordinateSpace::UNMotion;
			frame.header.length_unit = LengthUnit::ShoulderWidth;
			frame.body = Some(un_motion_frame::BodyMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				humanoid: Some(HumanoidPose {
					root: Some(TransformSample {
						translation: Some(un_motion_frame::Vec3f { x: 0.5, y: 0.0, z: 1.0 }),
						rotation: None,
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					}),
					bones: vec![],
				}),
			});
			let joints = |nodes: &[UnaSceneNode]| {
				let world = scene_world_matrices(nodes, &[0, 1]);
				[2, 3, 4].map(|i| world[i].w_axis.truncate())
			};
			apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest));
			let [hips, left_arm, right_arm] = joints(&rest);
			let moved = joints(&document.scene.as_ref().unwrap().nodes)[0] - hips;
			let right = (right_arm - left_arm).normalize();
			// Half a shoulder width (0.4 m) to the avatar's right, one to its front.
			let wanted = right * 0.2 + right.cross(Vec3::Y) * -0.4;
			assert!((moved - wanted).length() < 1e-5, "{spec}: {moved:?} {wanted:?}");
			assert!(moved.z > 0.0, "{spec} faces +Z");
		}
	}

	#[test]
	fn a_position_moves_the_avatar_only_in_a_known_unit() {
		let node = |x: f32, children| UnaSceneNode {
			transform: Mat4::from_translation(Vec3::X * x).to_cols_array(),
			children,
			..unknown_node()
		};
		let rest = vec![node(0.0, vec![1, 2, 3]), node(0.0, vec![]), node(0.15, vec![]), node(-0.15, vec![])];
		let bones = [("head", 1), ("leftupperarm", 2), ("rightupperarm", 3)];
		for (unit, wanted) in [
			(LengthUnit::Meter, 2.0),
			(LengthUnit::Centimeter, 0.02),
			(LengthUnit::Millimeter, 0.002),
			(LengthUnit::ShoulderWidth, 0.6),
			(LengthUnit::Normalized, 0.0),
			(LengthUnit::Unknown, 0.0),
		] {
			let mut document = UnaDocument {
				scene: Some(UnaSceneSnapshot {
					nodes: rest.clone(),
					roots: vec![0],
					..Default::default()
				}),
				humanoid_profile: Some(HumanoidProfile {
					bone_node_indices: bones.map(|(k, i)| (k.to_string(), i)).into_iter().collect(),
				}),
				..Default::default()
			};
			let mut frame = UNMotionFrame::new(0);
			frame.header.coordinate_space = CoordinateSpace::UNMotion;
			frame.header.length_unit = unit;
			frame.face = Some(un_motion_frame::FaceMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				head: Some(TransformSample {
					translation: Some(un_motion_frame::Vec3f { x: 0.0, y: 2.0, z: 0.0 }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				expressions: vec![],
			});
			apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest));
			let y = document.scene.as_ref().unwrap().nodes[1].transform[13];
			assert!((y - wanted).abs() < 1e-5, "{unit:?}: {y}");
		}
	}

	#[test]
	fn applies_typed_hand_finger_motion_to_profile_nodes() {
		let rest_nodes = vec![unknown_node()];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("rightindexintermediate".to_string(), 0)].into_iter().collect(),
			}),
			..Default::default()
		};
		let mut frame = UNMotionFrame::new(0);
		frame.right_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Index,
				joints: vec![
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.0,
							w: 1.0,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.24740396,
							w: 0.9689124,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
				],
				confidence: 1.0,
			}],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let node = &document.scene.as_ref().unwrap().nodes[0];
		let (_, rotation, _) = Mat4::from_cols_array(&node.transform).to_scale_rotation_translation();
		assert!(rotation.angle_between(Quat::from_rotation_z(0.5)) < 1e-4);
	}

	#[test]
	fn applies_typed_hand_finger_motion_to_normalized_profile_keys() {
		let rest_nodes = vec![unknown_node()];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("right_index_intermediate".to_string(), 0)].into_iter().collect(),
			}),
			..Default::default()
		};
		let mut frame = UNMotionFrame::new(0);
		frame.right_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Index,
				joints: vec![
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.0,
							w: 1.0,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.24740396,
							w: 0.9689124,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
				],
				confidence: 1.0,
			}],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let node = &document.scene.as_ref().unwrap().nodes[0];
		let (_, rotation, _) = Mat4::from_cols_array(&node.transform).to_scale_rotation_translation();
		assert!(rotation.angle_between(Quat::from_rotation_z(0.5)) < 1e-4);
	}

	#[test]
	fn applies_body_motion_to_normalized_profile_keys() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("left_upper_arm".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		let rotation = Quat::from_rotation_z(0.35);
		let frame = unmotion_body_frame(HumanoidBone::LeftUpperArm, rotation);

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let node = &document.scene.as_ref().unwrap().nodes[1];
		let (_, applied, _) = Mat4::from_cols_array(&node.transform).to_scale_rotation_translation();
		assert!(
			applied.angle_between(rotation) < 1e-4,
			"body motion should resolve normalized profile keys; got {applied:?}"
		);
	}

	#[test]
	fn body_motion_applies_parent_constraints_after_pose_update() {
		let rest_nodes = vec![
			UnaSceneNode {
				children: vec![1, 2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.5, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: rest_nodes.clone(),
				roots: vec![0],
				node_constraints: vec![un_avatar_core::UnaNodeConstraint {
					target_node: 2,
					source_node: 1,
					weight: 1.0,
					kind: un_avatar_core::UnaNodeConstraintKind::Parent {
						translate_x: false,
						translate_y: false,
						translate_z: false,
						rotate_x: true,
						rotate_y: true,
						rotate_z: true,
						translation_at_rest: [0.0; 3],
						rotation_at_rest: [0.0; 3],
					},
					sources: vec![un_avatar_core::UnaNodeConstraintSource {
						source_node: 1,
						weight: 1.0,
						translation_offset: [0.0; 3],
						rotation_offset: [0.0; 3],
					}],
				}],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("left_upper_arm".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		let frame = unmotion_body_frame(HumanoidBone::LeftUpperArm, Quat::from_rotation_z(0.45));

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.as_ref().expect("scene");
		let (_, source_rotation, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let (_, target_rotation, target_translation) = Mat4::from_cols_array(&scene.nodes[2].transform).to_scale_rotation_translation();
		assert!(target_rotation.angle_between(source_rotation) < 1e-4);
		assert!((target_translation - Vec3::new(0.5, 1.0, 0.0)).length() < 1e-5);
	}

	#[test]
	fn vmc_coordinate_space_converts_typed_hand_fingers() {
		// 読み込み後の VRM 0 と同じく、Y 回りに 180 度回した根。
		let flip = Quat::from_rotation_y(std::f32::consts::PI);
		let rest_rotation = flip * Quat::from_rotation_y(0.25);
		let rest_transform = Mat4::from_scale_rotation_translation(Vec3::ONE, rest_rotation, Vec3::new(0.2, 1.0, 0.0));
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: rest_transform.to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: rest_nodes.clone(),
				roots: vec![0, 1],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("rightindexintermediate".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		let vmc_rotation = Quat::from_rotation_x(0.5);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.right_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Index,
				joints: vec![
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.0,
							w: 1.0,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: vmc_rotation.x,
							y: vmc_rotation.y,
							z: vmc_rotation.z,
							w: vmc_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
				],
				confidence: 1.0,
			}],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let node = &document.scene.as_ref().unwrap().nodes[1];
		let (_, rotation, translation) = Mat4::from_cols_array(&node.transform).to_scale_rotation_translation();
		let expected_rotation = flip * Quat::from_rotation_x(-0.5) * flip.inverse() * rest_rotation;
		assert!(rotation.angle_between(expected_rotation) < 1e-4);
		assert!((translation - Vec3::new(0.2, 1.0, 0.0)).length() < 1e-5);
	}

	#[test]
	fn partial_unmotion_frames_compose_without_resetting_previous_bones() {
		// 読み込み後の VRM 0 と同じく、Y 回りに 180 度回した根。
		let flip = Quat::from_rotation_y(std::f32::consts::PI);
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::from_rotation_translation(flip, Vec3::new(0.0, 1.5, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.2, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: rest_nodes.clone(),
				roots: vec![0, 1],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("head".to_string(), 1), ("rightindexintermediate".to_string(), 2)]
					.into_iter()
					.collect(),
			}),
			..Default::default()
		};

		let mut head_frame = UNMotionFrame::new(1);
		head_frame.header.coordinate_space = CoordinateSpace::Vmc;
		let head_vmc_rotation = Quat::from_rotation_x(0.4);
		head_frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::Head,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: head_vmc_rotation.x,
							y: head_vmc_rotation.y,
							z: head_vmc_rotation.z,
							w: head_vmc_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		let mut hand_frame = UNMotionFrame::new(2);
		hand_frame.header.coordinate_space = CoordinateSpace::UNMotion;
		let finger_rotation = Quat::from_rotation_z(0.5);
		hand_frame.right_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Index,
				joints: vec![
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.0,
							w: 1.0,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: finger_rotation.x,
							y: finger_rotation.y,
							z: finger_rotation.z,
							w: finger_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
				],
				confidence: 1.0,
			}],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &head_frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));
		apply_un_motion_frame_to_document_with_rest(&mut document, &hand_frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.as_ref().unwrap();
		let (_, head_rotation, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let (_, finger_applied, _) = Mat4::from_cols_array(&scene.nodes[2].transform).to_scale_rotation_translation();
		let expected_head = flip * Quat::from_rotation_x(-0.4);
		let expected_finger = finger_rotation;
		assert!(
			(head_rotation.dot(expected_head).abs() - 1.0).abs() < 1e-5,
			"expected head {:?}, got {:?}",
			expected_head,
			head_rotation
		);
		assert!(
			(finger_applied.dot(expected_finger).abs() - 1.0).abs() < 1e-5,
			"expected finger {:?}, got {:?}",
			expected_finger,
			finger_applied
		);
	}

	#[test]
	fn hand_motion_without_wrist_preserves_body_hand_bone_rotation() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.2, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.25, 1.05, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				nodes: rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("righthand".to_string(), 1), ("rightindexintermediate".to_string(), 2)]
					.into_iter()
					.collect(),
			}),
			..Default::default()
		};
		let hand_bone_rotation = Quat::from_rotation_y(0.35);
		let finger_rotation = Quat::from_rotation_z(-0.45);
		let mut frame = UNMotionFrame::new(3);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::RightHand,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: hand_bone_rotation.x,
							y: hand_bone_rotation.y,
							z: hand_bone_rotation.z,
							w: hand_bone_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});
		frame.right_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Index,
				joints: vec![
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.0,
							w: 1.0,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: finger_rotation.x,
							y: finger_rotation.y,
							z: finger_rotation.z,
							w: finger_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
				],
				confidence: 1.0,
			}],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.as_ref().unwrap();
		let (_, hand_applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let (_, finger_applied, _) = Mat4::from_cols_array(&scene.nodes[2].transform).to_scale_rotation_translation();
		let expected_hand = Quat::from_xyzw(
			-hand_bone_rotation.x,
			-hand_bone_rotation.y,
			hand_bone_rotation.z,
			hand_bone_rotation.w,
		);
		let expected_finger = finger_rotation;
		assert!(
			(hand_applied.dot(expected_hand).abs() - 1.0).abs() < 1e-5,
			"hand motion without wrist must not reset body-owned RightHand rotation"
		);
		assert!(
			(finger_applied.dot(expected_finger).abs() - 1.0).abs() < 1e-5,
			"finger joints should still apply"
		);
	}

	/// 回帰テスト: VMC が non-zero な Root translation を送ってきても、
	/// `apply_root_translation = false` (既定) の場合は rest の base_translation を温存する。
	/// model1.vrm の "Root" ノードがアバター armature root のケースを再現する。
	#[test]
	fn vmc_root_translation_does_not_shift_avatar_by_default() {
		let rest_root = Mat4::IDENTITY;
		let rest_nodes = vec![UnaSceneNode {
			transform: rest_root.to_cols_array(),
			..unknown_node()
		}];
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: Some(TransformSample {
					translation: Some(Vec3f { x: 0.0, y: 0.0, z: -1.0 }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				bones: vec![],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));
		let scene = document.scene.unwrap();
		let applied = Mat4::from_cols_array(&scene.nodes[0].transform);
		let pos = applied.w_axis.truncate();
		assert!(
			pos.length() < 1e-5,
			"VMC Root.translation must NOT shift the avatar when apply_root_translation=false; got {:?}",
			pos
		);
	}

	#[test]
	fn vmc_root_motion_preserves_rest_root_rotation() {
		let rest_root = Mat4::from_rotation_y(std::f32::consts::PI);
		let rest_nodes = vec![UnaSceneNode {
			transform: rest_root.to_cols_array(),
			..unknown_node()
		}];
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: Some(TransformSample {
					translation: Some(Vec3f { x: 0.0, y: 0.0, z: 0.0 }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				bones: vec![],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let applied = Mat4::from_cols_array(&scene.nodes[0].transform);
		assert!(applied.abs_diff_eq(rest_root, 1e-5));
	}

	#[test]
	fn vmc_coordinate_space_converts_quaternion_before_rest_rotation() {
		// 読み込み後の VRM 0 と同じく、Y 回りに 180 度回した根。
		let flip = Quat::from_rotation_y(std::f32::consts::PI);
		let rest_rotation = flip * Quat::from_rotation_y(0.25);
		let rest_transform = Mat4::from_scale_rotation_translation(Vec3::ONE, rest_rotation, Vec3::new(0.2, 1.0, 0.0));
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: rest_transform.to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		});
		let vmc_rotation = Quat::from_rotation_x(0.5);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftLowerArm,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: vmc_rotation.x,
							y: vmc_rotation.y,
							z: vmc_rotation.z,
							w: vmc_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let applied = Mat4::from_cols_array(&scene.nodes[1].transform);
		let expected_rotation = flip * Quat::from_rotation_x(-0.5) * flip.inverse() * rest_rotation;
		let expected = Mat4::from_scale_rotation_translation(Vec3::ONE, expected_rotation, Vec3::new(0.2, 1.0, 0.0));
		assert!((applied - expected).abs_diff_eq(Mat4::ZERO, 1e-5));
	}

	#[test]
	fn vmc_coordinate_space_uses_vrm1_basis_when_document_is_vrm1() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.2, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.vrm = Some(un_avatar_core::UnaVrmExtension {
			spec_version: "1.0".to_string(),
			meta: serde_json::Value::Null,
			humanoid_bones: Default::default(),
			mtoon_materials_v0: vec![],
			mtoon_material_indices_v1: vec![],
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		});
		let vmc_rotation = Quat::from_rotation_x(0.5);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.header.length_unit = LengthUnit::Meter;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: Some(TransformSample {
					translation: Some(Vec3f { x: 1.0, y: 2.0, z: 3.0 }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftLowerArm,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: vmc_rotation.x,
							y: vmc_rotation.y,
							z: vmc_rotation.z,
							w: vmc_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(
			&mut document,
			&frame,
			ApplyUnMotionFrameOpts {
				apply_root_translation: true,
				..ApplyUnMotionFrameOpts::default()
			},
			Some(&rest_nodes),
		);

		let scene = document.scene.unwrap();
		let root_transform = Mat4::from_cols_array(&scene.nodes[0].transform);
		assert!((root_transform.w_axis.truncate() - Vec3::new(-1.0, 2.0, 3.0)).length() < 1e-5);
		let applied = Mat4::from_cols_array(&scene.nodes[1].transform);
		let expected = Mat4::from_scale_rotation_translation(Vec3::ONE, Quat::from_rotation_x(0.5), Vec3::new(0.2, 1.0, 0.0));
		assert!((applied - expected).abs_diff_eq(Mat4::ZERO, 1e-5));
	}

	/// 1.0.0 互換: VRM0 の Humanoid body/root へ入る UNMotion は VRM0 target basis へ変換して合成する。
	#[test]
	fn vrm0_unmotion_humanoid_body_uses_reference_target_basis() {
		let rest_rotation = Quat::from_rotation_y(0.25);
		let rest_transform = Mat4::from_scale_rotation_translation(Vec3::ONE, rest_rotation, Vec3::new(0.2, 1.0, 0.0));
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: rest_transform.to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		});
		let source_rotation = Quat::from_rotation_x(0.5);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.header.length_unit = LengthUnit::Meter;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: Some(TransformSample {
					translation: Some(Vec3f { x: 1.0, y: 2.0, z: 3.0 }),
					rotation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftLowerArm,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: source_rotation.x,
							y: source_rotation.y,
							z: source_rotation.z,
							w: source_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(
			&mut document,
			&frame,
			ApplyUnMotionFrameOpts {
				apply_root_translation: true,
				..ApplyUnMotionFrameOpts::default()
			},
			Some(&rest_nodes),
		);

		let scene = document.scene.unwrap();
		let root_transform = Mat4::from_cols_array(&scene.nodes[0].transform);
		assert!(
			(root_transform.w_axis.truncate() - Vec3::new(-1.0, 2.0, 3.0)).length() < 1e-5,
			"VRM0 UNMotion humanoid root translation must be in the scene axes; got {:?}",
			root_transform.w_axis.truncate()
		);
		let applied = Mat4::from_cols_array(&scene.nodes[1].transform);
		let expected_source = Quat::from_xyzw(-source_rotation.x, -source_rotation.y, source_rotation.z, source_rotation.w);
		let expected_rotation = rest_rotation * expected_source;
		let expected = Mat4::from_scale_rotation_translation(Vec3::ONE, expected_rotation, Vec3::new(0.2, 1.0, 0.0));
		assert!(
			(applied - expected).abs_diff_eq(Mat4::ZERO, 1e-5),
			"VRM0 UNMotion humanoid bone rotation must use the 1.0.0 target-basis conversion (got {:?}, expected {:?})",
			applied,
			expected
		);
	}

	#[test]
	fn unavatar_unmotion_arm_limb_uses_unity_limb_axis_basis() {
		let rest_rotation = Quat::from_rotation_y(0.25);
		let rest_transform = Mat4::from_scale_rotation_translation(Vec3::ONE, rest_rotation, Vec3::new(0.2, 1.0, 0.0));
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: rest_transform.to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		});
		let source_rotation = Quat::from_rotation_z(0.5);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftLowerArm,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: source_rotation.x,
							y: source_rotation.y,
							z: source_rotation.z,
							w: source_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let applied = Mat4::from_cols_array(&scene.nodes[1].transform);
		let source_in_limb_axis = Quat::from_xyzw(source_rotation.x, -source_rotation.y, -source_rotation.z, source_rotation.w);
		let expected_rotation = rest_rotation * source_in_limb_axis;
		let expected = Mat4::from_scale_rotation_translation(Vec3::ONE, expected_rotation, Vec3::new(0.2, 1.0, 0.0));
		assert!(
			(applied - expected).abs_diff_eq(Mat4::ZERO, 1e-5),
			".unavatar UNMotion arm limb rotation must use the Unity humanoid limb-axis correction"
		);
	}

	#[test]
	fn unavatar_unmotion_lower_arm_adapts_canonical_arm_axis_to_converted_rest_child_axis() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		});
		let source_rotation = Quat::from_rotation_arc(-Vec3::X, Vec3::Z);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftLowerArm,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: source_rotation.x,
							y: source_rotation.y,
							z: source_rotation.z,
							w: source_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let child_axis_after_rotation = applied * Vec3::Y;
		let expected_axis = Vec3::Z;
		assert!(
			(child_axis_after_rotation - expected_axis).length() < 1e-5,
			".unavatar lower arm rest child axis should follow the UNMotion canonical arm axis after target-basis conversion; got {:?}",
			child_axis_after_rotation
		);
	}

	#[test]
	fn unavatar_unmotion_arm_axis_adapter_includes_rest_rotation() {
		let rest_rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::from_rotation_translation(rest_rotation, Vec3::ZERO).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftupperarm".to_string(), 1)].into_iter().collect(),
		});
		let source_rotation = Quat::from_rotation_arc(-Vec3::X, Vec3::Z);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftUpperArm,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: source_rotation.x,
							y: source_rotation.y,
							z: source_rotation.z,
							w: source_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let child_axis_after_rotation = applied * Vec3::Y;
		assert!(
			(child_axis_after_rotation - Vec3::Z).length() < 1e-5,
			".unavatar arm axis adapter must account for rest rotation; got {:?}",
			child_axis_after_rotation
		);
	}

	#[test]
	fn unavatar_unmotion_shoulder_axis_uses_humanoid_successor_not_first_decoration_child() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2, 3],
				..unknown_node()
			},
			UnaSceneNode {
				name: Some("Shoulder_Ribbon_FrontRoot_L".to_string()),
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				name: Some("Upperarm_L".to_string()),
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftshoulder".to_string(), 1), ("leftupperarm".to_string(), 3)]
				.into_iter()
				.collect(),
		});
		let source_rotation = Quat::from_rotation_arc(-Vec3::X, Vec3::Z);
		let frame = unmotion_body_frame(HumanoidBone::LeftShoulder, source_rotation);

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let humanoid_child_axis_after_rotation = applied * Vec3::Y;
		assert!(
			(humanoid_child_axis_after_rotation - Vec3::Z).length() < 1e-5,
			".unavatar shoulder adapter must use the Humanoid successor child axis, not the first decoration child; got {:?}",
			humanoid_child_axis_after_rotation
		);
	}

	#[test]
	fn unmotion_left_upper_arm_matches_vrm0_vrm1_and_equivalent_unavatar_world_axis() {
		let source_rotation = Quat::from_rotation_arc(-Vec3::X, Vec3::Z);

		let vrm0_rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::from_rotation_y(std::f32::consts::PI).to_cols_array(),
				children: vec![1],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(-Vec3::X).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(-Vec3::X).to_cols_array(),
				..unknown_node()
			},
		];
		let mut vrm0_document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vrm0_rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("leftupperarm".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		vrm0_document.vrm = Some(un_avatar_core::UnaVrmExtension {
			spec_version: "0.0".to_string(),
			meta: serde_json::Value::Null,
			humanoid_bones: Default::default(),
			mtoon_materials_v0: vec![],
			mtoon_material_indices_v1: vec![],
			source: serde_json::Value::Null,
		});
		let vrm0_scene = apply_left_upper_arm_sample(vrm0_document, vrm0_rest_nodes, source_rotation);
		let vrm0_axis = normalized_world_bone_axis(&vrm0_scene, 1, 2);

		let vrm1_rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				..unknown_node()
			},
		];
		let vrm1_document = UnaDocument {
			vrm: Some(un_avatar_core::UnaVrmExtension {
				spec_version: "1.0".to_string(),
				meta: serde_json::Value::Null,
				humanoid_bones: Default::default(),
				mtoon_materials_v0: vec![],
				mtoon_material_indices_v1: vec![],
				source: serde_json::Value::Null,
			}),
			scene: Some(UnaSceneSnapshot {
				nodes: vrm1_rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("leftupperarm".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		let vrm1_scene = apply_left_upper_arm_sample(vrm1_document, vrm1_rest_nodes, source_rotation);
		let vrm1_axis = normalized_world_bone_axis(&vrm1_scene, 1, 2);

		let unavatar_rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_rotation_z(-std::f32::consts::FRAC_PI_2).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				children: vec![3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let unavatar_document = UnaDocument {
			unavatar: Some(un_avatar_core::UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::Value::Null,
			}),
			scene: Some(UnaSceneSnapshot {
				nodes: unavatar_rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("leftupperarm".to_string(), 2)].into_iter().collect(),
			}),
			..Default::default()
		};
		let unavatar_scene = apply_left_upper_arm_sample(unavatar_document, unavatar_rest_nodes, source_rotation);
		let unavatar_axis = normalized_world_bone_axis(&unavatar_scene, 2, 3);

		assert!(
			(vrm0_axis - vrm1_axis).length() < 1e-5,
			"VRM0 and VRM1 should agree in world space after root/basis normalization: vrm0={:?} vrm1={:?}",
			vrm0_axis,
			vrm1_axis
		);
		assert!(
			(unavatar_axis - vrm1_axis).length() < 1e-5,
			".unavatar +Y local arm chain equivalent to VRM1 +X should produce the same world axis: unavatar={:?} vrm1={:?}",
			unavatar_axis,
			vrm1_axis
		);
		assert!((vrm1_axis - Vec3::Z).length() < 1e-5);
	}

	#[test]
	fn unavatar_unmotion_upper_arm_raise_matches_vrm1_world_axis() {
		let source_rotation = Quat::from_rotation_arc(-Vec3::X, Vec3::Y);

		let vrm1_rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				..unknown_node()
			},
		];
		let vrm1_document = UnaDocument {
			vrm: Some(un_avatar_core::UnaVrmExtension {
				spec_version: "1.0".to_string(),
				meta: serde_json::Value::Null,
				humanoid_bones: Default::default(),
				mtoon_materials_v0: vec![],
				mtoon_material_indices_v1: vec![],
				source: serde_json::Value::Null,
			}),
			scene: Some(UnaSceneSnapshot {
				nodes: vrm1_rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("leftupperarm".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		let vrm1_scene = apply_left_upper_arm_sample(vrm1_document, vrm1_rest_nodes, source_rotation);
		let vrm1_axis = normalized_world_bone_axis(&vrm1_scene, 1, 2);

		let unavatar_rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				children: vec![3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let unavatar_document = UnaDocument {
			unavatar: Some(un_avatar_core::UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::Value::Null,
			}),
			scene: Some(UnaSceneSnapshot {
				nodes: unavatar_rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("leftupperarm".to_string(), 2)].into_iter().collect(),
			}),
			..Default::default()
		};
		let unavatar_scene = apply_left_upper_arm_sample(unavatar_document, unavatar_rest_nodes, source_rotation);
		let unavatar_axis = normalized_world_bone_axis(&unavatar_scene, 2, 3);

		assert!(
			(unavatar_axis - vrm1_axis).length() < 1e-5,
			".unavatar +Y upper-arm raise must match VRM1 +X upper-arm raise: unavatar={:?} vrm1={:?}",
			unavatar_axis,
			vrm1_axis
		);
		assert!((vrm1_axis - Vec3::Y).length() < 1e-5);
	}

	#[test]
	fn unmotion_right_upper_arm_matches_vrm1_and_equivalent_unavatar_world_axis() {
		let source_rotation = Quat::from_rotation_arc(Vec3::X, Vec3::Z);

		let vrm1_rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(-Vec3::X).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(-Vec3::X).to_cols_array(),
				..unknown_node()
			},
		];
		let vrm1_document = UnaDocument {
			vrm: Some(un_avatar_core::UnaVrmExtension {
				spec_version: "1.0".to_string(),
				meta: serde_json::Value::Null,
				humanoid_bones: Default::default(),
				mtoon_materials_v0: vec![],
				mtoon_material_indices_v1: vec![],
				source: serde_json::Value::Null,
			}),
			scene: Some(UnaSceneSnapshot {
				nodes: vrm1_rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("rightupperarm".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		let vrm1_scene = apply_right_upper_arm_sample(vrm1_document, vrm1_rest_nodes, source_rotation);
		let vrm1_axis = normalized_world_bone_axis(&vrm1_scene, 1, 2);

		let unavatar_rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				children: vec![3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let unavatar_document = UnaDocument {
			unavatar: Some(un_avatar_core::UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::Value::Null,
			}),
			scene: Some(UnaSceneSnapshot {
				nodes: unavatar_rest_nodes.clone(),
				roots: vec![0],
				..Default::default()
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("rightupperarm".to_string(), 2)].into_iter().collect(),
			}),
			..Default::default()
		};
		let unavatar_scene = apply_right_upper_arm_sample(unavatar_document, unavatar_rest_nodes, source_rotation);
		let unavatar_axis = normalized_world_bone_axis(&unavatar_scene, 2, 3);

		assert!(
			(unavatar_axis - vrm1_axis).length() < 1e-5,
			".unavatar +Y right upper-arm chain equivalent to VRM1 -X should produce the same world axis: unavatar={:?} vrm1={:?}",
			unavatar_axis,
			vrm1_axis
		);
		assert!((vrm1_axis - Vec3::Z).length() < 1e-5);
	}

	#[test]
	fn unavatar_unmotion_hand_axis_uses_middle_finger_not_first_decoration_child() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2, 3],
				..unknown_node()
			},
			UnaSceneNode {
				name: Some("coat_hand_root_L".to_string()),
				transform: Mat4::from_translation(-Vec3::Y).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				name: Some("Middle Proximal_L".to_string()),
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("lefthand".to_string(), 1), ("leftmiddleproximal".to_string(), 3)]
				.into_iter()
				.collect(),
		});
		let source_rotation = Quat::from_rotation_arc(-Vec3::X, Vec3::Z);
		let frame = unmotion_body_frame(HumanoidBone::LeftHand, source_rotation);

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let middle_axis_after_rotation = applied * Vec3::Y;
		assert!(
			(middle_axis_after_rotation - Vec3::Z).length() < 1e-5,
			".unavatar hand adapter must use the middle-finger Humanoid successor, not the first decoration child; got {:?}",
			middle_axis_after_rotation
		);
	}

	#[test]
	fn unavatar_unmotion_leg_axis_adapts_plus_y_chain_to_canonical_down_axis() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftupperleg".to_string(), 1), ("leftlowerleg".to_string(), 2)]
				.into_iter()
				.collect(),
		});
		let frame = unmotion_body_frame(HumanoidBone::LeftUpperLeg, Quat::IDENTITY);

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let lower_leg_axis = applied * Vec3::Y;
		assert!(
			(lower_leg_axis + Vec3::Y).length() < 1e-5,
			".unavatar +Y leg chain must match the canonical UNMotion down axis; got {:?}",
			lower_leg_axis
		);
	}

	#[test]
	fn unavatar_unmotion_foot_axis_uses_toe_child_not_first_decoration_child() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2, 3],
				..unknown_node()
			},
			UnaSceneNode {
				name: Some("Leg_frills_Root_L".to_string()),
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				name: Some("Toe_L".to_string()),
				transform: Mat4::from_translation(Vec3::new(0.8, -0.6, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftfoot".to_string(), 1)].into_iter().collect(),
		});
		let frame = unmotion_body_frame(HumanoidBone::LeftFoot, Quat::IDENTITY);

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let toe_axis = applied * Vec3::new(0.8, -0.6, 0.0);
		assert!(
			(toe_axis - Vec3::new(0.0, -0.6, 0.8)).length() < 1e-5,
			".unavatar foot adapter must turn the toe child forward and keep how far it goes down; got {:?}",
			toe_axis
		);
	}

	#[test]
	fn body_hand_rotation_is_not_overwritten_by_hand_wrist_when_body_owns_hand_bone() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("lefthand".to_string(), 1)].into_iter().collect(),
		});
		let body_hand_rotation = Quat::from_rotation_y(0.4);
		let wrist_rotation = Quat::from_rotation_y(-1.0);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftHand,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: body_hand_rotation.x,
							y: body_hand_rotation.y,
							z: body_hand_rotation.z,
							w: body_hand_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});
		frame.left_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: Some(TransformSample {
				translation: None,
				rotation: Some(Quatf {
					x: wrist_rotation.x,
					y: wrist_rotation.y,
					z: wrist_rotation.z,
					w: wrist_rotation.w,
				}),
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			}),
			fingers: Vec::new(),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let expected = Quat::from_xyzw(
			-body_hand_rotation.x,
			-body_hand_rotation.y,
			body_hand_rotation.z,
			body_hand_rotation.w,
		);
		assert!(
			(applied.dot(expected).abs() - 1.0).abs() < 1e-5,
			"body-owned LeftHand rotation must not be overwritten by HandMotion.wrist"
		);
	}

	#[test]
	fn unavatar_hand_wrist_fallback_uses_body_hand_axis_adapter_per_side() {
		for (side_prefix, hand_key, middle_key, source_axis) in [
			("left", "lefthand", "leftmiddleproximal", Vec3::X),
			("right", "righthand", "rightmiddleproximal", -Vec3::X),
		] {
			let rest_nodes = vec![
				unknown_node(),
				UnaSceneNode {
					transform: Mat4::IDENTITY.to_cols_array(),
					children: vec![2],
					..unknown_node()
				},
				UnaSceneNode {
					transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
					..unknown_node()
				},
			];
			let mut document = UnaDocument::default();
			document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::Value::Null,
			});
			document.scene = Some(un_avatar_core::UnaSceneSnapshot {
				meshes: vec![],
				materials: vec![],
				images: vec![],
				lighting: None,
				image_sources: vec![],
				skins: vec![],
				nodes: rest_nodes.clone(),
				roots: vec![0],
				node_constraints: vec![],
				asset_group_ownership: vec![],
			});
			document.humanoid_profile = Some(HumanoidProfile {
				bone_node_indices: [(hand_key.to_string(), 1), (middle_key.to_string(), 2)].into_iter().collect(),
			});
			let mut frame = UNMotionFrame::new(0);
			frame.header.coordinate_space = CoordinateSpace::UNMotion;
			let hand = HandMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				wrist: Some(TransformSample {
					translation: None,
					rotation: Some(quatf(Quat::IDENTITY)),
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				}),
				fingers: Vec::new(),
			};
			if side_prefix == "left" {
				frame.left_hand = Some(hand);
			} else {
				frame.right_hand = Some(hand);
			}

			apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

			let scene = document.scene.unwrap();
			let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
			let middle_axis = applied * Vec3::Y;
			assert!(
				(middle_axis - source_axis).length() < 1e-5,
				".unavatar HandMotion.wrist fallback must use the {side_prefix} hand axis adapter; got {:?}",
				middle_axis
			);
		}
	}

	#[test]
	fn unavatar_unmotion_hand_fingers_adapt_plus_y_chain_to_canonical_finger_axis() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("rightindexintermediate".to_string(), 1), ("rightindexdistal".to_string(), 2)]
				.into_iter()
				.collect(),
		});
		let source_rotation = Quat::from_rotation_z(-0.5);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.right_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Index,
				joints: vec![
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: 0.0,
							y: 0.0,
							z: 0.0,
							w: 1.0,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: source_rotation.x,
							y: source_rotation.y,
							z: source_rotation.z,
							w: source_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
				],
				confidence: 1.0,
			}],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let axis_after_curl = applied * Vec3::Y;
		let expected_axis = Quat::from_rotation_z(0.5) * -Vec3::X;
		assert!(
			(axis_after_curl - expected_axis).length() < 1e-5,
			".unavatar +Y finger chain must match the VRM0/1.0.0 right-finger curl axis; got {:?}, expected {:?}",
			axis_after_curl,
			expected_axis
		);
	}

	#[test]
	fn unavatar_thumb_proximal_applies_live_unmotion_relative_curl() {
		let rest_rotation = Quat::from_rotation_z(-0.5) * Quat::from_rotation_x(0.25);
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::from_quat(rest_rotation).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftthumbproximal".to_string(), 1), ("leftthumbintermediate".to_string(), 2)]
				.into_iter()
				.collect(),
		});
		let apply_thumb_rotation = |source_rotation: Quat| {
			let mut document = document.clone();
			let mut frame = UNMotionFrame::new(0);
			frame.header.coordinate_space = CoordinateSpace::UNMotion;
			frame.left_hand = Some(HandMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				wrist: None,
				fingers: vec![FingerPose {
					finger: Finger::Thumb,
					joints: vec![TransformSample {
						translation: None,
						rotation: Some(quatf(source_rotation)),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					}],
					confidence: 1.0,
				}],
			});
			apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));
			let scene = document.scene.unwrap();
			let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
			applied * Vec3::Y
		};
		let apply_thumb_y_curl = |curl: f32| apply_thumb_rotation(Quat::from_rotation_y(-curl));

		let neutral_axis = apply_thumb_y_curl(0.0);
		let rest_axis = rest_rotation * Vec3::Y;
		assert!(
			(neutral_axis - rest_axis).length() < 1e-5,
			".unavatar thumb proximal must keep Unity rest pose when live UNMotion sends identity; got {neutral_axis:?}"
		);
		let expected_axis = Quat::from_rotation_y(0.5) * rest_axis;
		let actual_axis = apply_thumb_y_curl(0.5);
		assert!(actual_axis.angle_between(expected_axis) < 1e-4);

		let z_curl_axis = apply_thumb_rotation(Quat::from_euler(EulerRot::XYZ, 0.0, 0.0, 0.5));
		assert!(
			z_curl_axis.y < neutral_axis.y,
			".unavatar thumb proximal Z curl must follow VRM0/1.0.0 curl direction instead of opening outward; neutral={neutral_axis:?} curled={z_curl_axis:?}"
		);
	}

	#[test]
	fn unavatar_thumb_intermediate_keeps_live_unmotion_y_sign() {
		let rest_rotation = Quat::from_rotation_z(-0.35) * Quat::from_rotation_x(0.2);
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_scale_rotation_translation(Vec3::ONE, rest_rotation, Vec3::Y).to_cols_array(),
				children: vec![3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::Y).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [
				("leftthumbproximal".to_string(), 1),
				("leftthumbintermediate".to_string(), 2),
				("leftthumbdistal".to_string(), 3),
			]
			.into_iter()
			.collect(),
		});
		let source_rotation = Quat::from_rotation_y(0.5);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.left_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: None,
			fingers: vec![FingerPose {
				finger: Finger::Thumb,
				joints: vec![
					TransformSample {
						translation: None,
						rotation: Some(quatf(Quat::IDENTITY)),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					TransformSample {
						translation: None,
						// UNMF 2 turns the other way about Y than the target.
						rotation: Some(quatf(source_rotation.inverse())),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
				],
				confidence: 1.0,
			}],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, _) = Mat4::from_cols_array(&scene.nodes[2].transform).to_scale_rotation_translation();
		let neutral_axis = rest_rotation * Vec3::Y;
		let actual_axis = applied * Vec3::Y;
		let expected_axis = source_rotation * neutral_axis;
		let reversed_axis = Quat::from_rotation_y(-0.5) * neutral_axis;
		assert!(
			actual_axis.angle_between(expected_axis) < actual_axis.angle_between(reversed_axis),
			".unavatar thumb intermediate must preserve live UNMotion Y curl sign; got {actual_axis:?}, expected-sign {expected_axis:?}, reversed-sign {reversed_axis:?}"
		);
	}

	/// VRM 1.0 の親指は付け根が metacarpal で、VRM 0.x の proximal に当たる。どちらも同じ骨が曲がる。
	#[test]
	fn a_vrm1_thumb_bends_the_same_joints_as_a_vrm0_thumb() {
		let bend = |names: [&str; 3]| {
			let node = |children: Vec<usize>| UnaSceneNode {
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				children,
				..unknown_node()
			};
			let rest_nodes = vec![node(vec![1]), node(vec![2]), node(vec![3]), node(vec![])];
			let mut document = UnaDocument::default();
			document.scene = Some(un_avatar_core::UnaSceneSnapshot {
				meshes: vec![],
				materials: vec![],
				images: vec![],
				lighting: None,
				image_sources: vec![],
				skins: vec![],
				nodes: rest_nodes.clone(),
				roots: vec![0],
				node_constraints: vec![],
				asset_group_ownership: vec![],
			});
			document.humanoid_profile = Some(HumanoidProfile {
				bone_node_indices: names.iter().zip(1..).map(|(name, i)| (name.to_string(), i)).collect(),
			});
			let joint = |angle: f32| TransformSample {
				translation: None,
				rotation: Some(quatf(Quat::from_rotation_y(angle))),
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			};
			let mut frame = UNMotionFrame::new(0);
			frame.header.coordinate_space = CoordinateSpace::UNMotion;
			frame.left_hand = Some(HandMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				wrist: None,
				fingers: vec![FingerPose {
					finger: Finger::Thumb,
					joints: vec![joint(0.2), joint(0.4), joint(0.6)],
					confidence: 1.0,
				}],
			});
			apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));
			document.scene.unwrap().nodes[1..]
				.iter()
				.map(|n| node_scale_rotation_translation(n).1.to_array())
				.collect::<Vec<_>>()
		};
		let old = bend(["leftthumbproximal", "leftthumbintermediate", "leftthumbdistal"]);
		assert!(old.iter().all(|q| q[3] < 0.999), "{old:?}");
		assert_eq!(bend(["leftThumbMetacarpal", "leftThumbProximal", "leftThumbDistal"]), old);
	}

	/// 骨に向きのあるモデルと無いモデルで、VMC の腕と指が同じ世界の姿勢になる。
	#[test]
	fn vmc_pose_does_not_depend_on_rest_bone_orientation() {
		let sample = |r: Quat| TransformSample {
			translation: None,
			rotation: Some(Quatf {
				x: r.x,
				y: r.y,
				z: r.z,
				w: r.w,
			}),
			scale: None,
			linear_velocity: None,
			angular_velocity: None,
		};
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: [
					(HumanoidBone::LeftUpperArm, Quat::from_rotation_z(1.1)),
					(HumanoidBone::LeftLowerArm, Quat::from_rotation_y(0.7)),
				]
				.map(|(bone, r)| BoneSample {
					bone,
					transform: sample(r),
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				})
				.to_vec(),
			}),
		});
		frame.left_hand = Some(HandMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			wrist: Some(sample(Quat::from_rotation_x(0.4))),
			fingers: vec![un_motion_frame::FingerPose {
				finger: Finger::Index,
				joints: vec![sample(Quat::from_rotation_z(0.9))],
				confidence: 1.0,
			}],
		});

		// 根 → 上腕 → 前腕 → 手 → 人差し指 → 指先。体の +X へまっすぐ伸びた左腕。
		let points = [0.0, 0.1, 0.4, 0.7, 0.8, 0.85].map(|x| Vec3::new(x, 1.0, 0.0));
		let pose = |file_rest: [Quat; 6], basis: TargetHumanoidBasis| {
			// VRM 0 は読み込み時に 180 度回るので、ファイルの中の向きもそれに合わせて回す。
			let flip = if basis == TargetHumanoidBasis::Vrm0 {
				std::f32::consts::PI
			} else {
				0.0
			};
			let world_rest = file_rest.map(|r| Quat::from_rotation_y(flip) * r);
			let world: Vec<Mat4> = points
				.iter()
				.zip(world_rest)
				.map(|(&p, r)| Mat4::from_rotation_translation(r, p))
				.collect();
			let nodes: Vec<UnaSceneNode> = (0..6)
				.map(|i| UnaSceneNode {
					transform: if i == 0 { world[0] } else { world[i - 1].inverse() * world[i] }.to_cols_array(),
					children: if i < 5 { vec![i + 1] } else { vec![] },
					..unknown_node()
				})
				.collect();
			let mut document = UnaDocument::default();
			if basis != TargetHumanoidBasis::UnavatarUnity {
				document.vrm = Some(un_avatar_core::UnaVrmExtension {
					spec_version: if flip == 0.0 { "1.0" } else { "0.0" }.to_string(),
					meta: serde_json::Value::Null,
					humanoid_bones: Default::default(),
					mtoon_materials_v0: vec![],
					mtoon_material_indices_v1: vec![],
					source: serde_json::Value::Null,
				});
			} else {
				document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
					spec_version: "0.1-preview".to_string(),
					source: serde_json::Value::Null,
				});
			}
			document.scene = Some(un_avatar_core::UnaSceneSnapshot {
				meshes: vec![],
				materials: vec![],
				images: vec![],
				lighting: None,
				image_sources: vec![],
				skins: vec![],
				nodes: nodes.clone(),
				roots: vec![0],
				node_constraints: vec![],
				asset_group_ownership: vec![],
			});
			document.humanoid_profile = Some(HumanoidProfile {
				bone_node_indices: [("leftupperarm", 1), ("leftlowerarm", 2), ("lefthand", 3), ("leftindexproximal", 4)]
					.map(|(k, i)| (k.to_string(), i))
					.into_iter()
					.collect(),
			});
			// 同じ姿勢を続けて受けても、前の姿勢に積み重ならない。
			let context = HumanoidRetargetContext::for_document(&document, Some(&nodes));
			assert_eq!(context.target_basis, basis);
			for _ in 0..2 {
				apply_un_motion_frame_to_document_with_context(
					&mut document,
					&frame,
					ApplyUnMotionFrameOpts::default(),
					Some(&nodes),
					&context,
				);
			}
			// 皮膚に掛かる動き = 今の世界 * 元の世界の逆
			scene_world_matrices(&document.scene.unwrap().nodes, &[0])
				.into_iter()
				.zip(world)
				.map(|(now, rest)| now * rest.inverse())
				.collect::<Vec<_>>()
		};
		let plain = [Quat::IDENTITY; 6];
		let turned = [
			Quat::from_rotation_x(-1.57),
			Quat::from_euler(EulerRot::XYZ, 0.3, -1.2, 2.0),
			Quat::from_euler(EulerRot::XYZ, -2.1, 0.4, 0.9),
			Quat::from_euler(EulerRot::XYZ, 1.0, 1.0, -1.0),
			Quat::from_euler(EulerRot::XYZ, 0.2, -0.8, -2.4),
			Quat::IDENTITY,
		];
		// 骨の向きの無い VRM 1.0 が基準。どの形式・どの骨の向きでも同じ姿勢になる。
		let expected = pose(plain, TargetHumanoidBasis::Vrm1);
		let elbow = expected[1].transform_point3(points[2]);
		assert!(
			elbow.y < points[1].y - 0.2 && elbow.x > points[1].x,
			"VMC(左手系)の +Z 回りは腕を下ろす: {elbow:?}"
		);
		for basis in [
			TargetHumanoidBasis::Vrm0,
			TargetHumanoidBasis::Vrm1,
			TargetHumanoidBasis::UnavatarUnity,
		] {
			for rest in [plain, turned] {
				for (i, (got, want)) in pose(rest, basis).iter().zip(&expected).enumerate() {
					assert!(got.abs_diff_eq(*want, 1e-4), "{basis:?} node {i}: {got:?} != {want:?}");
				}
			}
		}
	}

	#[test]
	fn unavatar_vmc_humanoid_uses_unity_to_gltf_basis() {
		let rest_rotation = Quat::from_rotation_y(0.25);
		let rest_transform = Mat4::from_scale_rotation_translation(Vec3::ONE, rest_rotation, Vec3::new(0.2, 1.0, 0.0));
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: rest_transform.to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0, 1],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("leftlowerarm".to_string(), 1)].into_iter().collect(),
		});
		let source_rotation = Quat::from_xyzw(0.1, 0.2, 0.3, 0.9).normalize();
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::Vmc;
		frame.body = Some(un_motion_frame::BodyMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			humanoid: Some(HumanoidPose {
				root: None,
				bones: vec![BoneSample {
					bone: HumanoidBone::LeftLowerArm,
					transform: TransformSample {
						translation: None,
						rotation: Some(Quatf {
							x: source_rotation.x,
							y: source_rotation.y,
							z: source_rotation.z,
							w: source_rotation.w,
						}),
						scale: None,
						linear_velocity: None,
						angular_velocity: None,
					},
					confidence: 1.0,
					source_index: Some(0),
					state: SampleState::Valid,
				}],
			}),
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let applied = Mat4::from_cols_array(&scene.nodes[1].transform);
		let unity_to_gltf_rotation = Quat::from_xyzw(source_rotation.x, -source_rotation.y, -source_rotation.z, source_rotation.w);
		let expected_rotation = unity_to_gltf_rotation * rest_rotation;
		let expected = Mat4::from_scale_rotation_translation(Vec3::ONE, expected_rotation, Vec3::new(0.2, 1.0, 0.0));
		assert!(
			(applied - expected).abs_diff_eq(Mat4::ZERO, 1e-5),
			".unavatar VMC bone rotation must use the Unity exporter's glTF basis conversion"
		);
	}

	#[test]
	fn face_head_transform_drives_head_bone() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument::default();
		document.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".to_string(),
			source: serde_json::Value::Null,
		});
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: rest_nodes.clone(),
			roots: vec![0],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile {
			bone_node_indices: [("head".to_string(), 1)].into_iter().collect(),
		});
		let head_rotation = Quat::from_rotation_y(0.3);
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: Some(TransformSample {
				translation: None,
				rotation: Some(Quatf {
					x: head_rotation.x,
					y: head_rotation.y,
					z: head_rotation.z,
					w: head_rotation.w,
				}),
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			}),
			expressions: vec![],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, translation) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let expected = Quat::from_xyzw(head_rotation.x, -head_rotation.y, -head_rotation.z, head_rotation.w);
		assert!((applied.dot(expected).abs() - 1.0).abs() < 1e-5);
		assert!((translation - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-5);
	}

	#[test]
	fn vrm0_face_head_transform_uses_reference_vmc_basis() {
		let rest_nodes = vec![
			unknown_node(),
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut document = UnaDocument {
			scene: Some(un_avatar_core::UnaSceneSnapshot {
				meshes: vec![],
				materials: vec![],
				images: vec![],
				lighting: None,
				image_sources: vec![],
				skins: vec![],
				nodes: rest_nodes.clone(),
				roots: vec![0],
				node_constraints: vec![],
				asset_group_ownership: vec![],
			}),
			humanoid_profile: Some(HumanoidProfile {
				bone_node_indices: [("head".to_string(), 1)].into_iter().collect(),
			}),
			..Default::default()
		};
		let head_rotation = Quat::from_xyzw(0.1, 0.2, 0.3, 0.9).normalize();
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.header.length_unit = LengthUnit::Meter;
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: Some(TransformSample {
				translation: Some(Vec3f { x: 1.0, y: 2.0, z: 3.0 }),
				rotation: Some(Quatf {
					x: head_rotation.x,
					y: head_rotation.y,
					z: head_rotation.z,
					w: head_rotation.w,
				}),
				scale: None,
				linear_velocity: None,
				angular_velocity: None,
			}),
			expressions: vec![],
		});

		apply_un_motion_frame_to_document_with_rest(&mut document, &frame, ApplyUnMotionFrameOpts::default(), Some(&rest_nodes));

		let scene = document.scene.unwrap();
		let (_, applied, translation) = Mat4::from_cols_array(&scene.nodes[1].transform).to_scale_rotation_translation();
		let expected = Quat::from_xyzw(-head_rotation.x, -head_rotation.y, head_rotation.z, head_rotation.w);
		assert!((applied.dot(expected).abs() - 1.0).abs() < 1e-5);
		assert!((translation - Vec3::new(1.0, 3.5, -3.0)).length() < 1e-5);
	}

	#[test]
	fn node_rotation_constraint_transfers_source_delta() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		nodes[1].transform = Mat4::from_rotation_z(0.5).to_cols_array();
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 2,
			source_node: 1,
			weight: 1.0,
			kind: un_avatar_core::UnaNodeConstraintKind::Rotation,
			sources: Vec::new(),
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let (_, applied_rotation, translation) = Mat4::from_cols_array(&nodes[2].transform).to_scale_rotation_translation();
		let expected = Quat::from_rotation_z(0.5);
		assert!(applied_rotation.abs_diff_eq(expected, 1e-5) || applied_rotation.abs_diff_eq(-expected, 1e-5));
		assert!((translation - Vec3::X).length() < 1e-5);
	}

	#[test]
	fn unity_aim_constraint_aligns_authored_aim_and_world_up_axes() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::X).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 1,
			source_node: 2,
			weight: 1.0,
			kind: un_avatar_core::UnaNodeConstraintKind::UnityAim {
				aim_vector: [0.0, 0.0, 1.0],
				up_vector: [0.0, 1.0, 0.0],
				world_up_vector: [0.0, 1.0, 0.0],
				world_up_type: un_avatar_core::UnaUnityConstraintWorldUpType::SceneUp,
				world_up_node: None,
				rotate_x: true,
				rotate_y: true,
				rotate_z: true,
				rotation_at_rest: [0.0, 0.0, 0.0, 1.0],
				rotation_offset: [0.0, 0.0, 0.0, 1.0],
			},
			sources: Vec::new(),
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let (_, rotation, _) = Mat4::from_cols_array(&nodes[1].transform).to_scale_rotation_translation();
		assert!((rotation * Vec3::Z - Vec3::X).length() < 1e-5);
		assert!((rotation * Vec3::Y - Vec3::Y).length() < 1e-5);
	}

	#[test]
	fn unity_rotation_constraint_blends_multiple_sources_and_applies_offset() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2, 3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_rotation_z(0.2).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_rotation_z(0.6).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		let offset = Quat::from_rotation_z(0.1);
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 1,
			source_node: 2,
			weight: 1.0,
			kind: un_avatar_core::UnaNodeConstraintKind::UnityRotation {
				rotate_x: true,
				rotate_y: true,
				rotate_z: true,
				rotation_at_rest: [0.0, 0.0, 0.0, 1.0],
				rotation_offset: offset.to_array(),
			},
			sources: vec![
				un_avatar_core::UnaNodeConstraintSource {
					source_node: 2,
					weight: 0.5,
					translation_offset: [0.0; 3],
					rotation_offset: [0.0; 3],
				},
				un_avatar_core::UnaNodeConstraintSource {
					source_node: 3,
					weight: 0.5,
					translation_offset: [0.0; 3],
					rotation_offset: [0.0; 3],
				},
			],
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let (_, rotation, _) = Mat4::from_cols_array(&nodes[1].transform).to_scale_rotation_translation();
		let expected = Quat::from_rotation_z(0.5);
		assert!((rotation.dot(expected).abs() - 1.0).abs() < 1e-5);
	}

	/// Unity 2022.3.22f1 に同じ拘束を作り、読み取った値と比べる。左右の軸は、書き出しと同じく裏返す。
	#[test]
	fn unity_constraints_land_where_unity_puts_them() {
		use un_avatar_core::{
			UnaNodeConstraint, UnaNodeConstraintKind as Kind, UnaNodeConstraintSource, UnaUnityConstraintWorldUpType as Up,
		};
		let place = |[x, y, z]: [f32; 3]| Vec3::new(-x, y, z);
		let turn = |[x, y, z]: [f32; 3]| Quat::from_euler(EulerRot::YXZ, -y.to_radians(), x.to_radians(), -z.to_radians());
		let node = |scale: [f32; 3], rotation: [f32; 3], position: [f32; 3], children: Vec<usize>| UnaSceneNode {
			transform: Mat4::from_scale_rotation_translation(Vec3::from(scale), turn(rotation), place(position)).to_cols_array(),
			children,
			..unknown_node()
		};
		let (zero, one) = ([0.0; 3], [1.0; 3]);
		// 親 1 の下の 2 が動かされる。3 から先が元。
		let run = |parent: UnaSceneNode, authored: [f32; 3], sources: &[(UnaSceneNode, f32)], weight: f32, kind: Kind| {
			let mut rest = vec![
				node(one, zero, zero, std::iter::once(1).chain(3..3 + sources.len()).collect()),
				parent,
			];
			rest.push(node(one, authored, [0.1, 0.2, 0.3], vec![]));
			rest.extend(sources.iter().map(|(node, _)| node.clone()));
			let sources = sources.iter().enumerate().map(|(i, (_, weight))| UnaNodeConstraintSource {
				source_node: 3 + i,
				weight: *weight,
				translation_offset: zero,
				rotation_offset: zero,
			});
			let constraint = UnaNodeConstraint {
				target_node: 2,
				source_node: 3,
				weight,
				kind,
				sources: sources.collect(),
			};
			let mut nodes = rest.clone();
			for _ in 0..3 {
				apply_node_constraints_to_scene(&mut nodes, &[0], std::slice::from_ref(&constraint), &rest);
			}
			Mat4::from_cols_array(&nodes[2].transform).to_scale_rotation_translation()
		};
		let parent = || node([1.5; 3], [20.0, 50.0, 10.0], [0.3, 0.5, -0.2], vec![2]);
		let same = |name: &str, got: Quat, [x, y, z, w]: [f32; 4]| {
			let want = Quat::from_xyzw(x, -y, -z, w);
			assert!(got.dot(want).abs() > 0.999_999, "{name}: {got} != {want}");
		};

		let source = || (node(one, zero, [1.0, 2.0, 3.0], vec![]), 1.0);
		let up_object = || (node(one, zero, [3.0, 1.0, 0.5], vec![]), 0.0);
		let aim = |up: Up, up_node: Option<usize>, roll: f32, still: bool, vectors: [[f32; 3]; 2], y_only: bool| Kind::UnityAim {
			aim_vector: place(vectors[0]).to_array(),
			up_vector: place(vectors[1]).to_array(),
			world_up_vector: [0.0, 1.0, 0.0],
			world_up_type: up,
			world_up_node: up_node,
			rotate_x: !y_only,
			rotate_y: true,
			rotate_z: !y_only,
			rotation_at_rest: turn(if still { zero } else { [10.0, 20.0, 30.0] }).to_array(),
			rotation_offset: (Quat::from_rotation_z(roll.to_radians()) * turn(if still { zero } else { [15.0, 25.0, 35.0] })).to_array(),
		};
		let ahead = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]];
		let aims = [
			(
				"roll",
				1.0,
				aim(Up::SceneUp, None, 30.0, true, ahead, false),
				[-0.278_200_6, -0.441_446_36, -0.306_601_23, 0.796_068_6],
			),
			(
				"up object",
				1.0,
				aim(Up::ObjectUp, Some(4), 0.0, true, ahead, false),
				[-0.028_201_55, -0.521_032_75, -0.655_256_6, 0.546_231_1],
			),
			(
				"half roll",
				0.4,
				aim(Up::SceneUp, None, 30.0, false, ahead, false),
				[0.006_198_568, -0.018_817_117, 0.133_261_43, 0.990_882_9],
			),
			(
				"no up object",
				1.0,
				aim(Up::ObjectUp, None, 0.0, false, ahead, false),
				[0.441_549_06, -0.504_710_5, -0.672_472_1, -0.313_182_1],
			),
			(
				"no up",
				1.0,
				aim(Up::None, None, 0.0, false, ahead, false),
				[-0.274_529_8, -0.110_035_42, 0.136_456_77, 0.945_465_56],
			),
			(
				"other axes",
				1.0,
				aim(Up::SceneUp, None, 0.0, false, [[1.0, 0.5, 0.0], [0.0, 1.0, 1.0]], false),
				[-0.411_571_86, -0.826_519_2, -0.009_732_408, 0.383_900_97],
			),
			(
				"y only",
				1.0,
				aim(Up::SceneUp, None, 0.0, false, ahead, true),
				[0.0, -0.161_296_9, 0.0, 0.986_905_93],
			),
		];
		for (name, weight, kind, want) in aims {
			same(name, run(parent(), zero, &[source(), up_object()], weight, kind).1, want);
		}

		let turned = |weights: &[f32]| -> Vec<(UnaSceneNode, f32)> {
			let angles = [[40.0, -60.0, 80.0], [-20.0, 30.0, 10.0], [70.0, 100.0, -40.0]];
			angles
				.iter()
				.zip(weights)
				.map(|(angles, weight)| (node(one, *angles, one, vec![]), *weight))
				.collect()
		};
		let rotation = |x: bool, y: bool, z: bool| Kind::UnityRotation {
			rotate_x: x,
			rotate_y: y,
			rotate_z: z,
			rotation_at_rest: turn([10.0, 20.0, 30.0]).to_array(),
			rotation_offset: turn([15.0, 25.0, 35.0]).to_array(),
		};
		let rotations = [
			(
				"two",
				1.0,
				rotation(true, true, true),
				&[1.0, 3.0][..],
				[-0.339_390_6, 0.049_485_907, 0.373_409_06, 0.861_934_36],
			),
			(
				"three",
				1.0,
				rotation(true, true, true),
				&[1.0, 2.0, 3.0],
				[-0.707_790_9, -0.256_501_05, 0.655_862_7, -0.055_527_97],
			),
			(
				"y of rotation",
				1.0,
				rotation(false, true, false),
				&[1.0],
				[-0.008_707_914, -0.671_728_85, 0.074_428_245, 0.736_997_3],
			),
			(
				"half of x and z",
				0.4,
				rotation(true, false, true),
				&[1.0],
				[-0.107_862_77, 0.136_510_5, 0.563_957_6, 0.807_268_44],
			),
		];
		for (name, weight, kind, weights, want) in rotations {
			same(name, run(parent(), [5.0, 6.0, 7.0], &turned(weights), weight, kind).1, want);
		}

		let position = |x: bool, z: bool| Kind::UnityPosition {
			translate_x: x,
			translate_y: true,
			translate_z: z,
			translation_at_rest: place([0.4, 0.5, 0.6]).to_array(),
			translation_offset: place([0.01, 0.02, 0.03]).to_array(),
		};
		for (all, want) in [(true, [-0.175_256_34, 1.003_759_6, 0.884_996_06]), (false, [0.1, 1.003_759_6, 0.3])] {
			let got = run(parent(), zero, &[source()], 0.4, position(all, all)).2;
			assert!((got - place(want)).length() < 1e-5, "position: {got}");
		}

		// Unity の掛け算の平均は速い近似で、0.7% ほどずれる。
		let sized = |scale: [f32; 3], weight: f32| (node(scale, zero, zero, vec![]), weight);
		let scale = |rest: [f32; 3], offset: [f32; 3], all: bool| Kind::UnityScale {
			scale_x: all,
			scale_y: true,
			scale_z: all,
			scale_at_rest: rest,
			scale_offset: offset,
		};
		let first = || sized([3.0, 6.0, 9.0], 1.0);
		let scales = [
			(
				1.0,
				scale(one, [2.0, 3.0, 4.0], true),
				vec![first()],
				[3.016_104, 18.193_766, 72.022_835],
			),
			(
				0.4,
				scale([1.5, 1.0, 2.0], [2.0, 3.0, 4.0], true),
				vec![first()],
				[2.106_441_5, 7.877_506, 30.009_134],
			),
			(
				1.0,
				scale(one, one, true),
				vec![first(), sized([4.0, 1.0, 2.0], 0.5)],
				[1.659_532_3, 3.319_77, 10.925_365],
			),
			(
				1.0,
				scale([1.5, 1.0, 2.0], [2.0, 3.0, 4.0], false),
				vec![first()],
				[1.0, 18.193_766, 1.0],
			),
		];
		for (weight, kind, sources, want) in scales {
			let got = run(node([2.0, 1.0, 0.5], zero, zero, vec![2]), zero, &sources, weight, kind).0;
			assert!(
				((got - Vec3::from(want)) / Vec3::from(want)).abs().max_element() < 0.015,
				"scale: {got}"
			);
		}
		let hidden = run(
			node(one, zero, zero, vec![2]),
			zero,
			&[sized([0.0; 3], 1.0)],
			1.0,
			scale(one, one, true),
		);
		assert!(hidden.0.max_element() < 1e-4 && hidden.2.is_finite());
	}

	#[test]
	fn what_follows_a_swaying_bone_keeps_up_with_it() {
		let node = |children: Vec<usize>| UnaSceneNode {
			transform: Mat4::IDENTITY.to_cols_array(),
			children,
			..unknown_node()
		};
		let follows = |target_node: usize, kind: UnaNodeConstraintKind| UnaNodeConstraint {
			target_node,
			source_node: 1,
			weight: 1.0,
			kind,
			sources: vec![un_avatar_core::UnaNodeConstraintSource {
				source_node: 1,
				weight: 1.0,
				translation_offset: [0.0; 3],
				rotation_offset: [0.0; 3],
			}],
		};
		let vrchat = UnaVrchatConstraint {
			rotation_axes: [true; 3],
			..Default::default()
		};
		let mut scene = UnaSceneSnapshot {
			nodes: vec![node(vec![1, 2, 3]), node(vec![]), node(vec![]), node(vec![])],
			roots: vec![0],
			node_constraints: vec![
				follows(2, UnaNodeConstraintKind::Vrchat(vrchat)),
				follows(3, UnaNodeConstraintKind::Rotation),
			],
			..Default::default()
		};
		let rest = scene.nodes.clone();
		let sway = Quat::from_rotation_x(0.5);
		scene.nodes[1].transform = Mat4::from_quat(sway).to_cols_array();
		apply_constraints_after_dynamics(&mut scene, &rest);
		let turn = |i: usize| Mat4::from_cols_array(&scene.nodes[i].transform).to_scale_rotation_translation().1;
		assert!(turn(2).dot(sway).abs() > 0.999_999);
		assert!(turn(3).dot(Quat::IDENTITY).abs() > 0.999_999);
	}

	/// VRCSDK 3.10.4 で記録した 73 通りと比べる。行は、名前と、親から見た位置・向き・大きさ（Unity の軸）。
	#[test]
	fn vrchat_constraints_land_where_vrchat_puts_them() {
		use un_avatar_core::{UnaNodeConstraintSource, UnaUnityConstraintWorldUpType as Up, UnaVrchatAim};
		let place = |[x, y, z]: [f32; 3]| Vec3::new(-x, y, z);
		let turn = |[x, y, z]: [f32; 3]| Quat::from_euler(EulerRot::YXZ, -y.to_radians(), x.to_radians(), -z.to_radians());
		let node = |position: [f32; 3], rotation: [f32; 3], scale: [f32; 3], children: Vec<usize>| UnaSceneNode {
			transform: Mat4::from_scale_rotation_translation(Vec3::from(scale), turn(rotation), place(position)).to_cols_array(),
			children,
			..unknown_node()
		};
		let (zero, one) = ([0.0; 3], [1.0; 3]);
		let (at, angles) = ([0.1, 0.2, 0.3], [5.0, 6.0, 7.0]);
		let rest = vec![
			node(zero, zero, one, vec![1, 3, 4, 5]),
			node([0.3, 0.5, -0.2], [20.0, 50.0, 10.0], [1.5; 3], vec![2]),
			node(at, angles, one, vec![]),
			node([1.0, 2.0, 3.0], [40.0, -60.0, 80.0], [3.0, 6.0, 9.0], vec![]),
			node(one, [-20.0, 30.0, 10.0], [4.0, 1.0, 2.0], vec![]),
			node([3.0, 1.0, 0.5], [10.0, 40.0, -20.0], one, vec![]),
		];
		let mut compared = 0;
		for line in include_str!("../tests/data/vrchat_constraints.csv").lines().skip(1) {
			let (name, numbers) = line.split_once(',').unwrap();
			let want: Vec<f32> = numbers.split(',').map(|n| n.parse().unwrap()).collect();
			let full = name.ends_with("_full") || name.starts_with("2_");
			let has = |part: &str| name.contains(part);
			let kind = name.split('_').nth(1).unwrap();
			let axes = if has("_Y") { [false, true, false] } else { [true; 3] };
			let on = |kinds: &[&str]| if kinds.contains(&kind) { axes } else { [false; 3] };
			let offset = if full { [0.01, 0.02, 0.03] } else { zero };
			let offset_turn = turn(if full { [15.0, 25.0, 35.0] } else { zero });
			let up = match name {
				_ if has("ObjectUp") || has("UseUp") => Up::ObjectUp,
				_ if has("ObjectRotationUp") => Up::ObjectRotationUp,
				_ if has("Vector") => Up::Vector,
				_ if has("Aim_None") => Up::None,
				_ => Up::SceneUp,
			};
			let roll = if has("Roll30") { 30.0_f32 } else { 0.0 };
			let settings = UnaVrchatConstraint {
				position_axes: on(&["Position", "Parent"]),
				rotation_axes: on(&["Rotation", "Parent", "Aim", "LookAt"]),
				scale_axes: on(&["Scale"]),
				position_at_rest: place(if full { [0.4, 0.5, 0.6] } else { at }).to_array(),
				rotation_at_rest: turn(if full { [10.0, 20.0, 30.0] } else { angles }).to_array(),
				scale_at_rest: if full { [1.5, 1.0, 2.0] } else { one },
				position_offset: if kind == "Position" { place(offset).to_array() } else { zero },
				rotation_offset: if kind == "Parent" {
					Quat::IDENTITY
				} else {
					Quat::from_rotation_z(roll.to_radians()) * offset_turn
				}
				.to_array(),
				scale_offset: if full || has("A1_") { [2.0, 3.0, 4.0] } else { one },
				solve_in_local_space: has("_Local"),
				freeze_to_world: has("_Freeze"),
				aim: ["Aim", "LookAt"].contains(&kind).then(|| UnaVrchatAim {
					aim_vector: place(if has("_axis") { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] }).to_array(),
					up_vector: place(if has("_axis") { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] }).to_array(),
					world_up_vector: place(if has("_axis") || has("_vec") {
						[0.3, 1.0, 0.2]
					} else {
						[0.0, 1.0, 0.0]
					})
					.to_array(),
					world_up_type: up,
					world_up_node: (!has("NoTransform")).then_some(5),
				}),
			};
			let written = |i: usize| name.split('_').skip(2).filter_map(|w| w.parse::<f32>().ok()).nth(i);
			// 負の重みは、その元を付けないこと。
			let weights = match name {
				_ if name.starts_with('A') => [written(0).unwrap_or(1.0), written(1).unwrap_or(-1.0)],
				_ if has("w0.5") => [0.5, -1.0],
				_ if has("SourceWeight0") => [0.0; 2],
				_ if full || has("TwoSources") => [1.0, 3.0],
				_ => [1.0, -1.0],
			};
			let source = |(i, weight)| UnaNodeConstraintSource {
				source_node: 3 + i,
				weight,
				translation_offset: if kind == "Parent" { place(offset).to_array() } else { zero },
				rotation_offset: if kind == "Parent" {
					<[f32; 3]>::from(offset_turn.to_euler(EulerRot::XYZ)).map(f32::to_degrees)
				} else {
					zero
				},
			};
			let constraint = UnaNodeConstraint {
				target_node: 2,
				source_node: 3,
				weight: if has("GlobalWeight0") {
					0.0
				} else if full {
					0.4
				} else {
					1.0
				},
				kind: UnaNodeConstraintKind::Vrchat(settings),
				sources: weights.into_iter().enumerate().filter(|w| w.1 >= 0.0).map(source).collect(),
			};
			let mut nodes = rest.clone();
			if has("_Moved") {
				nodes[0] = node([0.5, 0.0, 0.0], [0.0, 30.0, 0.0], one, nodes[0].children.clone());
			}
			for _ in 0..3 {
				apply_node_constraints_to_scene(&mut nodes, &[0], std::slice::from_ref(&constraint), &rest);
			}
			let (scale, rotation, translation) = Mat4::from_cols_array(&nodes[2].transform).to_scale_rotation_translation();
			let position = place([want[0], want[1], want[2]]);
			assert!((translation - position).length() < 1e-5, "{name}: {translation} != {position}");
			let turned = Quat::from_xyzw(want[3], -want[4], -want[5], want[6]);
			assert!(rotation.dot(turned).abs() > 0.999_999, "{name}: {rotation} != {turned}");
			let size = Vec3::new(want[7], want[8], want[9]);
			assert!((scale - size).length() < 2e-3, "{name}: {scale} != {size}");
			compared += 1;
		}
		assert_eq!(compared, 73);
	}

	#[test]
	fn unity_position_constraint_uses_parent_local_offset_and_axis_mask() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 4.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(2.0, 3.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 1,
			source_node: 2,
			weight: 1.0,
			kind: un_avatar_core::UnaNodeConstraintKind::UnityPosition {
				translate_x: true,
				translate_y: false,
				translate_z: false,
				translation_at_rest: [0.0, 4.0, 0.0],
				translation_offset: [0.5, 1.0, 0.0],
			},
			sources: Vec::new(),
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let (_, _, translation) = Mat4::from_cols_array(&nodes[1].transform).to_scale_rotation_translation();
		assert!((translation - Vec3::new(2.5, 4.0, 0.0)).length() < 1e-5);
	}

	#[test]
	fn unity_parent_blends_in_moving_parent_space_without_accumulation() {
		use un_avatar_core::{UnaNodeConstraint, UnaNodeConstraintKind, UnaNodeConstraintSource};
		let mut rest = vec![unknown_node(), unknown_node(), unknown_node()];
		for node in &mut rest {
			node.transform = Mat4::IDENTITY.to_cols_array();
		}
		rest[0].children = vec![1, 2];
		rest[2].transform = Mat4::from_translation(Vec3::X).to_cols_array();
		let mut nodes = rest.clone();
		nodes[0].transform = Mat4::from_rotation_translation(Quat::from_rotation_y(0.75), Vec3::Z).to_cols_array();
		nodes[1].transform = Mat4::from_rotation_z(1.0).to_cols_array();
		let constraint = UnaNodeConstraint {
			target_node: 2,
			source_node: 1,
			weight: 0.3,
			kind: UnaNodeConstraintKind::UnityParent,
			sources: vec![UnaNodeConstraintSource {
				source_node: 1,
				weight: 1.0,
				translation_offset: Vec3::X.to_array(),
				rotation_offset: [0.0; 3],
			}],
		};
		let q = Quat::from_rotation_z(1.0);
		let expected = Mat4::from_rotation_translation(Quat::IDENTITY.lerp(q, 0.3), Vec3::X.lerp(q * Vec3::X, 0.3));
		for _ in 0..3 {
			apply_node_constraints_to_scene(&mut nodes, &[0], std::slice::from_ref(&constraint), &rest);
			assert!(Mat4::from_cols_array(&nodes[2].transform).abs_diff_eq(expected, 1e-5));
		}
	}

	#[test]
	fn unity_parent_uses_ordered_normalized_rotation_weights() {
		use un_avatar_core::{UnaNodeConstraint, UnaNodeConstraintKind, UnaNodeConstraintSource};
		let mut nodes = vec![unknown_node(), unknown_node(), unknown_node(), unknown_node()];
		let q = [Quat::IDENTITY, Quat::from_rotation_y(0.7), Quat::from_rotation_x(-0.4)];
		for (node, rotation) in nodes.iter_mut().zip(q.into_iter().chain([Quat::IDENTITY])) {
			node.transform = Mat4::from_quat(rotation).to_cols_array();
		}
		let c = UnaNodeConstraint {
			target_node: 3,
			source_node: 0,
			weight: 1.0,
			kind: UnaNodeConstraintKind::UnityParent,
			sources: [5.0, 3.0, 2.0]
				.into_iter()
				.enumerate()
				.map(|(source_node, weight)| UnaNodeConstraintSource {
					source_node,
					weight,
					translation_offset: [0.0; 3],
					rotation_offset: [0.0; 3],
				})
				.collect(),
		};
		let rest = nodes.clone();
		apply_node_constraints_to_scene(&mut nodes, &[0, 1, 2, 3], &[c], &rest);
		let expected = q[0].lerp(q[1], 0.3).lerp(q[2], 0.2);
		assert!(Mat4::from_cols_array(&nodes[3].transform).abs_diff_eq(Mat4::from_quat(expected), 1e-5));
	}

	#[test]
	fn node_parent_constraint_preserves_target_rest_offset_from_source_delta() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		nodes[1].transform =
			Mat4::from_scale_rotation_translation(Vec3::ONE, Quat::from_rotation_z(0.25), Vec3::new(0.25, 1.5, 0.0)).to_cols_array();
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 2,
			source_node: 1,
			weight: 1.0,
			kind: un_avatar_core::UnaNodeConstraintKind::Parent {
				translate_x: true,
				translate_y: true,
				translate_z: true,
				rotate_x: true,
				rotate_y: true,
				rotate_z: true,
				translation_at_rest: [0.0; 3],
				rotation_at_rest: [0.0; 3],
			},
			sources: vec![un_avatar_core::UnaNodeConstraintSource {
				source_node: 1,
				weight: 1.0,
				translation_offset: [0.0; 3],
				rotation_offset: [0.0; 3],
			}],
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let (_, applied_rotation, translation) = Mat4::from_cols_array(&nodes[2].transform).to_scale_rotation_translation();
		let expected = Mat4::from_scale_rotation_translation(Vec3::ONE, Quat::from_rotation_z(0.25), Vec3::new(0.25, 1.5, 0.0))
			* Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0))
			* Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
		let (_, expected_rotation, expected_translation) = expected.to_scale_rotation_translation();
		assert!((translation - expected_translation).length() < 1e-5);
		assert!(applied_rotation.abs_diff_eq(expected_rotation, 1e-5) || applied_rotation.abs_diff_eq(-expected_rotation, 1e-5));
	}

	#[test]
	fn node_parent_constraint_uses_target_rest_world_when_parent_moves() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)).to_cols_array(),
				children: vec![2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		nodes[1].transform = Mat4::from_translation(Vec3::new(0.0, 10.0, 0.0)).to_cols_array();
		nodes[3].transform = Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0)).to_cols_array();
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 2,
			source_node: 3,
			weight: 1.0,
			kind: un_avatar_core::UnaNodeConstraintKind::Parent {
				translate_x: true,
				translate_y: true,
				translate_z: true,
				rotate_x: true,
				rotate_y: true,
				rotate_z: true,
				translation_at_rest: [0.0; 3],
				rotation_at_rest: [0.0; 3],
			},
			sources: vec![un_avatar_core::UnaNodeConstraintSource {
				source_node: 3,
				weight: 1.0,
				translation_offset: [0.0; 3],
				rotation_offset: [0.0; 3],
			}],
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let world = scene_world_matrices(&nodes, &[0]);
		let target_world_translation = world[2].transform_point3(Vec3::ZERO);
		assert!(
			(target_world_translation - Vec3::new(3.0, 1.0, 0.0)).length() < 1e-5,
			"target_world_translation={target_world_translation:?}"
		);
	}

	#[test]
	fn node_parent_constraint_blends_multiple_source_deltas() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2, 3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		nodes[1].transform = Mat4::from_translation(Vec3::new(-1.0, 1.0, 0.0)).to_cols_array();
		nodes[2].transform = Mat4::from_translation(Vec3::new(1.0, 3.0, 0.0)).to_cols_array();
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 3,
			source_node: 1,
			weight: 1.0,
			kind: un_avatar_core::UnaNodeConstraintKind::Parent {
				translate_x: true,
				translate_y: true,
				translate_z: true,
				rotate_x: true,
				rotate_y: true,
				rotate_z: true,
				translation_at_rest: [0.0; 3],
				rotation_at_rest: [0.0; 3],
			},
			sources: vec![
				un_avatar_core::UnaNodeConstraintSource {
					source_node: 1,
					weight: 0.25,
					translation_offset: [0.0; 3],
					rotation_offset: [0.0; 3],
				},
				un_avatar_core::UnaNodeConstraintSource {
					source_node: 2,
					weight: 0.75,
					translation_offset: [0.0; 3],
					rotation_offset: [0.0; 3],
				},
			],
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let (_, _, translation) = Mat4::from_cols_array(&nodes[3].transform).to_scale_rotation_translation();
		assert!((translation - Vec3::new(0.0, 4.5, 0.0)).length() < 1e-5);
	}

	#[test]
	fn node_parent_constraint_weight_is_not_accumulated_across_applications() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		nodes[1].transform = Mat4::from_translation(Vec3::new(0.0, 3.0, 0.0)).to_cols_array();
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 2,
			source_node: 1,
			weight: 0.5,
			kind: un_avatar_core::UnaNodeConstraintKind::Parent {
				translate_x: true,
				translate_y: true,
				translate_z: true,
				rotate_x: true,
				rotate_y: true,
				rotate_z: true,
				translation_at_rest: [0.0; 3],
				rotation_at_rest: [0.0; 3],
			},
			sources: vec![un_avatar_core::UnaNodeConstraintSource {
				source_node: 1,
				weight: 1.0,
				translation_offset: [0.0; 3],
				rotation_offset: [0.0; 3],
			}],
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);
		let first = nodes[2].transform;
		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		assert_eq!(nodes[2].transform, first);
		let (_, _, translation) = Mat4::from_cols_array(&nodes[2].transform).to_scale_rotation_translation();
		assert!((translation - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-5);
	}

	#[test]
	fn node_parent_constraint_zero_weight_keeps_target_transform() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		let before = nodes[2].transform;
		let constraints = vec![un_avatar_core::UnaNodeConstraint {
			target_node: 2,
			source_node: 1,
			weight: 0.0,
			kind: un_avatar_core::UnaNodeConstraintKind::Parent {
				translate_x: true,
				translate_y: true,
				translate_z: true,
				rotate_x: true,
				rotate_y: true,
				rotate_z: true,
				translation_at_rest: [0.0; 3],
				rotation_at_rest: [0.0; 3],
			},
			sources: Vec::new(),
		}];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		assert_eq!(nodes[2].transform, before);
	}

	#[test]
	fn node_parent_constraint_chain_uses_updated_subtree_world() {
		let rest_nodes = vec![
			UnaSceneNode {
				transform: Mat4::IDENTITY.to_cols_array(),
				children: vec![1, 2, 3],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)).to_cols_array(),
				children: vec![4],
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
			UnaSceneNode {
				transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)).to_cols_array(),
				..unknown_node()
			},
		];
		let mut nodes = rest_nodes.clone();
		nodes[2].transform = Mat4::from_translation(Vec3::new(3.0, 0.0, 0.0)).to_cols_array();
		let parent_kind = un_avatar_core::UnaNodeConstraintKind::Parent {
			translate_x: true,
			translate_y: true,
			translate_z: true,
			rotate_x: true,
			rotate_y: true,
			rotate_z: true,
			translation_at_rest: [0.0; 3],
			rotation_at_rest: [0.0; 3],
		};
		let constraints = vec![
			un_avatar_core::UnaNodeConstraint {
				target_node: 1,
				source_node: 2,
				weight: 1.0,
				kind: parent_kind.clone(),
				sources: vec![un_avatar_core::UnaNodeConstraintSource {
					source_node: 2,
					weight: 1.0,
					translation_offset: [0.0; 3],
					rotation_offset: [0.0; 3],
				}],
			},
			un_avatar_core::UnaNodeConstraint {
				target_node: 3,
				source_node: 4,
				weight: 1.0,
				kind: parent_kind,
				sources: vec![un_avatar_core::UnaNodeConstraintSource {
					source_node: 4,
					weight: 1.0,
					translation_offset: [0.0; 3],
					rotation_offset: [0.0; 3],
				}],
			},
		];

		apply_node_constraints_to_scene(&mut nodes, &[0], &constraints, &rest_nodes);

		let world = scene_world_matrices(&nodes, &[0]);
		let target_world_translation = world[3].transform_point3(Vec3::ZERO);
		assert!(
			(target_world_translation - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-5,
			"target_world_translation={target_world_translation:?}"
		);
	}

	#[test]
	fn bilateral_blink_tracks_common_closure_and_respects_direct_zero() {
		let mut document = UnaDocument {
			humanoid_profile: Some(HumanoidProfile::default()),
			scene: Some(UnaSceneSnapshot::default()),
			unavatar: Some(un_avatar_core::UnaUnavatarExtension {
				spec_version: "0.1-preview".into(),
				source: serde_json::json!({}),
			}),
			expression_catalog: Some(un_avatar_core::UnaExpressionCatalog {
				presets: vec![un_avatar_core::UnaExpressionPreset {
					name: "vrc.Blink".into(),
					binds: vec![],
					..Default::default()
				}],
			}),
			..Default::default()
		};
		for (right, direct, expected) in [(0.8, false, 0.8), (0., false, 0.), (1., true, 0.)] {
			let mut frame = UNMotionFrame::new(0);
			let mut values = vec![("EyeBlinkLeft", 1.), ("eyeBlinkRight", right)];
			if direct {
				values.push(("vrc.Blink", 0.));
			}
			frame.face = Some(FaceMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.,
				head: None,
				expressions: values
					.into_iter()
					.map(|(name, value)| un_motion_frame::ExpressionSample {
						name: name.into(),
						value,
						confidence: 1.,
						source_index: None,
						state: SampleState::Valid,
					})
					.collect(),
			});
			apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
			assert_eq!(document.expression_weights.as_ref().unwrap().preset_weights["vrc.Blink"], expected);
		}
	}

	#[test]
	fn descriptor_inputs_require_unique_target_and_prefer_direct_samples() {
		use un_avatar_core::{UnaExpressionCatalog, UnaExpressionPreset, UnaMorphTargetBind, UnaUnavatarExtension};
		let mut root = unknown_node();
		root.children = vec![1];
		let mut body = unknown_node();
		body.name = Some("Body".into());
		body.mesh = Some(0);
		let mut document = UnaDocument {
			humanoid_profile: Some(HumanoidProfile::default()),
			scene: Some(UnaSceneSnapshot {
				nodes: vec![root, body],
				roots: vec![0],
				..Default::default()
			}),
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".into(),
				source: serde_json::json!({"faceInputs":{
					"blink":{"path":"Body","shape":"CloseEyes"},
					"mouthOpen":{"path":"Body","shape":"Speak"}
				}}),
			}),
			expression_catalog: Some(UnaExpressionCatalog {
				presets: ["CloseEyes", "Speak"]
					.iter()
					.enumerate()
					.map(|(i, name)| UnaExpressionPreset {
						name: name.to_string(),
						binds: vec![UnaMorphTargetBind {
							mesh_index: 0,
							primitive_index: 0,
							morph_target_index: i,
							weight_scale: 1.0,
						}],
						..Default::default()
					})
					.collect(),
			}),
			..Default::default()
		};
		let mut frame = UNMotionFrame::new(0);
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: None,
			expressions: [("CloseEyes", 0.3), ("Blink", 1.0), ("A", 0.6)]
				.iter()
				.map(|&(name, value)| un_motion_frame::ExpressionSample {
					name: name.into(),
					value,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				})
				.collect(),
		});
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		let weights = &document.expression_weights.as_ref().unwrap().preset_weights;
		assert_eq!(weights["CloseEyes"], 0.3);
		assert_eq!(weights["Speak"], 0.6);
		frame.face.as_mut().unwrap().expressions.remove(0);
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		assert_eq!(document.expression_weights.as_ref().unwrap().preset_weights["CloseEyes"], 1.0);
		// The two eyelids of a face tracker close it too.
		let lids = &mut frame.face.as_mut().unwrap().expressions;
		lids[0].name = "EyeBlinkLeft".into();
		lids[1].name = "EyeBlinkRight".into();
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		assert_eq!(document.expression_weights.as_ref().unwrap().preset_weights["CloseEyes"], 0.6);
		document.expression_catalog.as_mut().unwrap().presets[0].binds[0].mesh_index = 1;
		assert!(document.runtime_model().humanoid_retarget_inputs().blink_shape.is_none());
		document.unavatar = None;
		assert!(document.runtime_model().humanoid_retarget_inputs().mouth_open_shape.is_none());
	}

	#[test]
	fn jaw_open_follows_verified_viseme_without_overriding_direct_inputs() {
		use un_avatar_core::{UnaExpressionCatalog, UnaExpressionPreset, UnaMorphTargetBind, UnaUnavatarExtension};
		let mut face = unknown_node();
		face.mesh = Some(0);
		let preset = |name: &str, index| UnaExpressionPreset {
			name: name.into(),
			binds: vec![UnaMorphTargetBind {
				mesh_index: 0,
				primitive_index: 0,
				morph_target_index: index,
				weight_scale: 1.0,
			}],
			..Default::default()
		};
		let mut doc = UnaDocument {
			humanoid_profile: Some(HumanoidProfile::default()),
			scene: Some(UnaSceneSnapshot {
				nodes: vec![face],
				roots: vec![0],
				..Default::default()
			}),
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".into(),
				source: serde_json::json!({"faceInputs":{"viseme10":{"path":"","shape":"Speech_AA"}}}),
			}),
			expression_catalog: Some(UnaExpressionCatalog {
				presets: vec![preset("Speech_AA", 0)],
			}),
			..Default::default()
		};
		let apply = |doc: &mut UnaDocument, samples: &[(&str, f32)]| {
			doc.expression_weights = None;
			let mut frame = UNMotionFrame::new(0);
			frame.face = Some(FaceMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				head: None,
				expressions: samples
					.iter()
					.map(|&(name, value)| un_motion_frame::ExpressionSample {
						name: name.into(),
						value,
						confidence: 1.0,
						source_index: None,
						state: SampleState::Valid,
					})
					.collect(),
			});
			apply_un_motion_frame_to_document(doc, &frame, ApplyUnMotionFrameOpts::default());
			doc.expression_weights.clone().unwrap_or_default().preset_weights
		};
		let jaw = ("JawOpen", 0.7);
		assert_eq!(apply(&mut doc, &[jaw])["Speech_AA"], 0.7);
		assert_eq!(apply(&mut doc, &[("jawOpen", 0.)])["Speech_AA"], 0.);
		for direct in [("Speech_AA", 0.), ("speech-aa", 0.2), ("A", 0.4)] {
			for samples in [[direct, jaw], [jaw, direct]] {
				assert_eq!(apply(&mut doc, &samples)["Speech_AA"], direct.1);
			}
		}
		doc.expression_catalog.as_mut().unwrap().presets.push(preset("jawOpen", 1));
		let native = apply(&mut doc, &[jaw]);
		assert_eq!(native["jawOpen"], 0.7);
		assert!(!native.contains_key("Speech_AA"));
		let presets = &mut doc.expression_catalog.as_mut().unwrap().presets;
		presets.pop();
		presets[0].binds[0].mesh_index = 1;
		assert!(!apply(&mut doc, &[jaw]).contains_key("Speech_AA"));
	}

	#[test]
	fn frame_updates_expression_weight() {
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		document.expression_catalog = Some(un_avatar_core::UnaExpressionCatalog {
			presets: vec![un_avatar_core::UnaExpressionPreset {
				name: "blink".to_string(),
				binds: vec![],
				..Default::default()
			}],
		});
		document.expression_weights = Some(un_avatar_core::UnaExpressionWeights::default());
		let mut frame = UNMotionFrame::new(0);
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: None,
			expressions: vec![un_motion_frame::ExpressionSample {
				name: "blink".to_string(),
				value: 0.7,
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			}],
		});
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		let ew = document.expression_weights.as_ref().unwrap();
		assert!((ew.preset_weights.get("blink").copied().unwrap_or(0.0) - 0.7).abs() < 1e-5);
	}

	#[test]
	fn expression_preset_match_is_ascii_case_insensitive() {
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		document.expression_catalog = Some(un_avatar_core::UnaExpressionCatalog {
			presets: vec![un_avatar_core::UnaExpressionPreset {
				name: "blink".to_string(),
				binds: vec![],
				..Default::default()
			}],
		});
		document.expression_weights = Some(un_avatar_core::UnaExpressionWeights::default());
		let mut frame = UNMotionFrame::new(0);
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: None,
			expressions: vec![un_motion_frame::ExpressionSample {
				name: "BLINK".to_string(),
				value: 0.4,
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			}],
		});
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		let ew = document.expression_weights.as_ref().unwrap();
		assert!((ew.preset_weights.get("blink").copied().unwrap_or(0.0) - 0.4).abs() < 1e-5);
	}

	#[test]
	fn expression_match_normalizes_perfect_sync_separator_and_case() {
		// VRM0 PerfectSync 用 BlendShape は PascalCase（"MouthSmileLeft"）で登録される一方、
		// Waidayo の Sub Send Motion は camelCase（"mouthSmileLeft"）、UNMotion 等は snake_case を
		// 送ってくる可能性もある。これらが同じ preset にマッチすることを保証する。
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		document.expression_catalog = Some(un_avatar_core::UnaExpressionCatalog {
			presets: vec![un_avatar_core::UnaExpressionPreset {
				name: "MouthSmileLeft".to_string(),
				binds: vec![],
				..Default::default()
			}],
		});
		document.expression_weights = Some(un_avatar_core::UnaExpressionWeights::default());
		for incoming in ["mouthSmileLeft", "MouthSmileLeft", "Mouth_Smile_Left", "MOUTH-SMILE-LEFT"] {
			let mut frame = UNMotionFrame::new(0);
			frame.face = Some(FaceMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				head: None,
				expressions: vec![un_motion_frame::ExpressionSample {
					name: incoming.to_string(),
					value: 0.5,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				}],
			});
			document.expression_weights = Some(un_avatar_core::UnaExpressionWeights::default());
			apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
			let ew = document.expression_weights.as_ref().unwrap();
			assert!(
				(ew.preset_weights.get("MouthSmileLeft").copied().unwrap_or(0.0) - 0.5).abs() < 1e-5,
				"incoming={incoming} should map to preset 'MouthSmileLeft'",
			);
		}
	}

	#[test]
	fn expression_normalized_lookup_keeps_first_matching_preset() {
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		document.expression_catalog = Some(un_avatar_core::UnaExpressionCatalog {
			presets: ["MouthSmileLeft", "mouth_smile_left"]
				.into_iter()
				.map(|name| un_avatar_core::UnaExpressionPreset {
					name: name.to_string(),
					binds: vec![],
					..Default::default()
				})
				.collect(),
		});
		document.expression_weights = Some(un_avatar_core::UnaExpressionWeights::default());
		let mut frame = UNMotionFrame::new(0);
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: None,
			expressions: vec![un_motion_frame::ExpressionSample {
				name: "MOUTH-SMILE-LEFT".to_string(),
				value: 0.6,
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			}],
		});

		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());

		let ew = document.expression_weights.as_ref().unwrap();
		assert!((ew.preset_weights.get("MouthSmileLeft").copied().unwrap_or(0.0) - 0.6).abs() < 1e-5);
		assert_eq!(ew.preset_weights.get("mouth_smile_left").copied().unwrap_or(0.0), 0.0);
	}

	#[test]
	fn perfect_sync_input_drives_only_the_eyelids_and_jaw_of_a_basic_vrm() {
		let mut document = UnaDocument::default();
		document.scene = Some(un_avatar_core::UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![],
			images: vec![],
			lighting: None,
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
		});
		document.humanoid_profile = Some(HumanoidProfile::default());
		document.expression_catalog = Some(un_avatar_core::UnaExpressionCatalog {
			presets: ["a", "i", "u", "e", "o", "blink_l", "blink_r", "joy", "angry", "sorrow", "Surprised"]
				.into_iter()
				.map(|name| un_avatar_core::UnaExpressionPreset {
					name: name.to_string(),
					binds: vec![],
					..Default::default()
				})
				.collect(),
		});
		document.expression_weights = Some(un_avatar_core::UnaExpressionWeights::default());
		let mut frame = UNMotionFrame::new(0);
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: None,
			expressions: vec![
				un_motion_frame::ExpressionSample {
					name: "jawOpen".to_string(),
					value: 0.6,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				},
				un_motion_frame::ExpressionSample {
					name: "mouthPucker".to_string(),
					value: 0.4,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				},
				un_motion_frame::ExpressionSample {
					name: "eyeBlinkLeft".to_string(),
					value: 0.7,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				},
				un_motion_frame::ExpressionSample {
					name: "mouthSmileRight".to_string(),
					value: 0.8,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				},
				un_motion_frame::ExpressionSample {
					name: "browDownLeft".to_string(),
					value: 0.5,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				},
			],
		});
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		let ew = document.expression_weights.as_ref().unwrap();
		assert_eq!(ew.preset_weights.get("a").copied(), Some(0.6));
		assert_eq!(ew.preset_weights.get("u").copied().unwrap_or(0.0), 0.0);
		assert_eq!(ew.preset_weights.get("blink_l").copied(), Some(0.7));
		assert_eq!(ew.preset_weights.get("joy").copied().unwrap_or(0.0), 0.0);
		assert_eq!(ew.preset_weights.get("angry").copied().unwrap_or(0.0), 0.0);

		let mut frame = UNMotionFrame::new(1);
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: None,
			expressions: vec![un_motion_frame::ExpressionSample {
				name: "jawOpen".to_string(),
				value: 0.2,
				confidence: 1.0,
				source_index: None,
				state: SampleState::Valid,
			}],
		});
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		let ew = document.expression_weights.as_ref().unwrap();
		assert_eq!(ew.preset_weights.get("a").copied(), Some(0.2));
		assert_eq!(ew.preset_weights.get("joy").copied().unwrap_or(0.0), 0.0);

		let mut frame = UNMotionFrame::new(2);
		frame.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.0,
			head: None,
			expressions: vec![
				un_motion_frame::ExpressionSample {
					name: "jawOpen".to_string(),
					value: 1.0,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				},
				un_motion_frame::ExpressionSample {
					name: "eyeBlinkLeft".to_string(),
					value: 1.0,
					confidence: 1.0,
					source_index: None,
					state: SampleState::Valid,
				},
			],
		});
		apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
		let ew = document.expression_weights.as_ref().unwrap();
		assert_eq!(ew.preset_weights.get("a").copied(), Some(1.0));
		assert_eq!(ew.preset_weights.get("blink_l").copied(), Some(1.0));
	}

	#[test]
	fn vrm_expression_names_of_either_version_reach_the_model() {
		let lookup_for = |names: &[&str]| {
			let catalog = un_avatar_core::UnaExpressionCatalog {
				presets: names
					.iter()
					.map(|name| un_avatar_core::UnaExpressionPreset {
						name: name.to_string(),
						..Default::default()
					})
					.collect(),
			};
			let mut lookup = precompute_expression_lookup(Some(&catalog));
			add_vrm_expression_aliases(&mut lookup);
			lookup
		};
		let target = |lookup: &ExpressionNameLookup, name: &str| {
			let alias = lookup.aliases.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(name));
			lookup
				.preset_index_for(name)
				.or(alias.map(|&(_, index)| index))
				.map(|index| lookup.preset_names[index].clone())
		};
		let v1 = lookup_for(&[
			"aa",
			"ih",
			"ou",
			"ee",
			"oh",
			"blink",
			"blinkLeft",
			"blinkRight",
			"happy",
			"sad",
			"relaxed",
		]);
		for (sent, shape) in [
			("A", "aa"),
			("O", "oh"),
			("Blink_L", "blinkLeft"),
			("Joy", "happy"),
			("Fun", "relaxed"),
			("EyeBlinkRight", "blinkRight"),
			("jawOpen", "aa"),
		] {
			assert_eq!(target(&v1, sent).as_deref(), Some(shape), "{sent}");
		}
		assert!(v1.bilateral_blink.is_none());
		let v0 = lookup_for(&["a", "i", "u", "e", "o", "blink", "joy"]);
		assert_eq!(target(&v0, "aa").as_deref(), Some("a"));
		assert_eq!(target(&v0, "happy").as_deref(), Some("joy"));
		assert_eq!(v0.bilateral_blink, Some(5));
		// 専用の形があるモデルと、VRM の口ではない1文字の形には、触らない。
		let tracked = lookup_for(&["a", "i", "u", "e", "o", "JawOpen", "blink", "EyeBlinkLeft", "EyeBlinkRight"]);
		assert_eq!(target(&tracked, "jawOpen").as_deref(), Some("JawOpen"));
		assert!(tracked.bilateral_blink.is_none());
		let letters = lookup_for(&["A", "B"]);
		assert_eq!((target(&letters, "jawOpen"), target(&letters, "aa")), (None, None));
	}

	#[test]
	fn sparse_emotion_alias_release_preserves_live_mouth_and_blink() {
		let mut document = UnaDocument::default();
		document.scene = Some(Default::default());
		document.humanoid_profile = Some(HumanoidProfile::default());
		document.expression_catalog = Some(un_avatar_core::UnaExpressionCatalog {
			presets: ["MouthSmileLeft", "JawOpen", "EyeBlinkLeft", "EyeBlinkRight"]
				.into_iter()
				.map(|name| un_avatar_core::UnaExpressionPreset {
					name: name.into(),
					binds: vec![],
					..Default::default()
				})
				.collect(),
		});
		document.expression_weights = Some(Default::default());
		for (sequence, samples) in [
			vec![
				("mouth_smile_left", 0.7),
				("jaw-open", 0.4),
				("eye blink left", 0.8),
				("EyeBlinkRight", 0.6),
			],
			vec![("MOUTH-SMILE-LEFT", 0.0)],
		]
		.into_iter()
		.enumerate()
		{
			let mut frame = UNMotionFrame::new(sequence as u64);
			frame.face = Some(FaceMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.0,
				head: None,
				expressions: samples
					.into_iter()
					.map(|(name, value)| un_motion_frame::ExpressionSample {
						name: name.into(),
						value,
						confidence: 1.0,
						source_index: None,
						state: SampleState::Valid,
					})
					.collect(),
			});
			apply_un_motion_frame_to_document(&mut document, &frame, ApplyUnMotionFrameOpts::default());
			let weights = &document.expression_weights.as_ref().unwrap().preset_weights;
			for (name, expected) in [
				("MouthSmileLeft", if sequence == 0 { 0.7 } else { 0.0 }),
				("JawOpen", 0.4),
				("EyeBlinkLeft", 0.8),
				("EyeBlinkRight", 0.6),
			] {
				assert!((weights[name] - expected).abs() < 1e-5, "{sequence}: {name}");
			}
		}
	}

	#[test]
	fn normalize_expression_match_key_strips_non_alpha() {
		assert_eq!(normalize_expression_match_key("MouthSmileLeft"), "mouthsmileleft");
		assert_eq!(normalize_expression_match_key("mouthSmileLeft"), "mouthsmileleft");
		assert_eq!(normalize_expression_match_key("Mouth_Smile_Left"), "mouthsmileleft");
		assert_eq!(normalize_expression_match_key("MOUTH-SMILE-LEFT"), "mouthsmileleft");
		assert_eq!(normalize_expression_match_key("blink"), "blink");
	}
}
