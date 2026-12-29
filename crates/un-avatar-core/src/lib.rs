//! UN Avatar — UNA 内部表現の中核（bootstrap）。
//!
//! 設計: `docs/crate-io-plugin-plan.md` §4.2

#![forbid(unsafe_code)]

use std::{borrow::Cow, collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use un_avatar_types::{FormatId, HumanoidProfile};

pub mod fidelity;

/// 設定の置き場所。窓とレンダラーの両方が使う。
pub fn config_dir() -> PathBuf {
	if let Some(appdata) = std::env::var_os("APPDATA") {
		return PathBuf::from(appdata).join("UN Avatar");
	}
	if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
		return PathBuf::from(xdg).join("un-avatar");
	}
	if let Some(home) = std::env::var_os("HOME") {
		return PathBuf::from(home).join(".config").join("un-avatar");
	}
	PathBuf::from(".")
}

/// Local arm fallback. Off preserves the sender's pose, including held samples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArmPoseMode {
	#[default]
	Off,
	Desk,
	Gamepad,
}

/// Adjustments are percentages of each arm's bind length.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArmPose {
	pub mode: ArmPoseMode,
	pub height: f32,
	pub depth: f32,
	pub width: f32,
	/// Degrees around the shoulder-to-wrist line. Positive opens both elbows.
	pub elbow: f32,
	/// Degrees of palm roll relative to the preset, positive towards the grip.
	pub roll: f32,
	/// Degrees of wrist pitch relative to the preset, positive raises the fingertips.
	pub pitch: f32,
}

/// マウスの入力を映す物の形。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointerShape {
	#[default]
	Mouse,
	/// 大きな玉を人差し指と中指で転がし、親指でボタンを押す、右手の物。
	Trackball,
}

/// 本物の入力に合わせて、手元に出す仮の機器。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputDevices {
	pub keyboard: bool,
	pub mouse: bool,
	/// マウスの代わりに置く物。
	pub pointer: PointerShape,
	pub gamepad: bool,
	/// 見え方の濃さ。1 で透けない。
	pub opacity: f32,
	/// 机の物を、見る人の側へ傾ける度。
	pub tilt: f32,
	/// 打ったキーとは別のキーを光らせる。
	pub shuffle: bool,
	/// カメラに映った手より、機器を使う手を優先する。
	pub over_camera: bool,
}

impl Default for InputDevices {
	fn default() -> Self {
		Self {
			keyboard: false,
			mouse: false,
			pointer: PointerShape::Mouse,
			gamepad: false,
			opacity: 1.,
			tilt: 20.,
			shuffle: true,
			over_camera: false,
		}
	}
}

impl InputDevices {
	pub fn any(&self) -> bool {
		self.keyboard || self.mouse || self.gamepad
	}
}

/// 材質のシェーディング種別（MaterialPolicy v0・レンダラーが解釈）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaShadingModel {
	/// 簡易ライト（Lambert）＋ベース色テクスチャ。
	#[default]
	LitLambert,
	/// `KHR_materials_unlit` 相当。
	Unlit,
	/// MToon/VRM source compatibility marker. Runtime rendering is v2-UNToon.
	MToonLike,
	/// v2-UNToon path for `.unavatar` / lilToon-compatible inputs.
	LilToonLike,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnaRuntimeToonModel {
	/// Independent v2-UNToon runtime. Source profiles are normalized before drawing.
	UNToon,
}

impl UnaShadingModel {
	/// WGSL `drawu.params.x` 用の判別子。
	pub fn as_draw_discriminant(self) -> f32 {
		match self {
			UnaShadingModel::LitLambert => 0.0,
			UnaShadingModel::Unlit => 1.0,
			UnaShadingModel::MToonLike => 2.0,
			UnaShadingModel::LilToonLike => 3.0,
		}
	}

	/// True only for normalized v2-UNToon material shading.
	///
	/// `MToonLike` is a source compatibility marker; importers should attach a
	/// `liltoon_like` semantic payload and normalize runtime rendering through
	/// `UnaMaterialPbr::liltoon_like_runtime()`.
	pub fn is_toon_like(self) -> bool {
		matches!(self, UnaShadingModel::LilToonLike)
	}
}

/// glTF `alphaMode` 相当（`MASK` は `alphaCutoff` による切り抜き）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaAlphaMode {
	#[default]
	Opaque,
	Mask,
	Blend,
}

impl UnaAlphaMode {
	/// WGSL `drawu.params.y`: `OPAQUE` = 0、`MASK` = 1（discard + 不透明出し）、`BLEND` = 2（テクスチャ α をそのまま出す・ブレンドパス用）。
	pub fn as_shader_alpha_kind(self) -> f32 {
		match self {
			UnaAlphaMode::Opaque => 0.0,
			UnaAlphaMode::Mask => 1.0,
			UnaAlphaMode::Blend => 2.0,
		}
	}
}

/// Material face culling. glTF only exposes `doubleSided`, but `.unavatar`
/// keeps Unity/lilToon `Cull Off / Front / Back` as a first-class value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaCullMode {
	Off,
	Front,
	#[default]
	Back,
}

/// 1 モーフターゲット分のデルタ（頂点数はベース `UnaMeshBuffers::positions` と一致）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaMorphTargetDeltas {
	pub position_deltas: Vec<[f32; 3]>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub normal_deltas: Option<Vec<[f32; 3]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tangent_deltas: Option<Vec<[f32; 3]>>,
}

/// VRM の式プリセット 1 件（BlendShapeClip / Expression に対応する正規化形）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaExpressionPreset {
	pub name: String,
	#[serde(default)]
	pub binds: Vec<UnaMorphTargetBind>,
	/// Material colours and texture placement this expression changes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub materials: Vec<UnaExpressionMaterialBind>,
	#[serde(default, skip_serializing_if = "UnaExpressionRule::is_default")]
	pub rule: UnaExpressionRule,
}

/// The value a material reaches when the expression weight is 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaExpressionMaterialBind {
	pub material_index: usize,
	pub target: UnaExpressionMaterialTarget,
	/// Linear RGBA, or `[offset_x, offset_y, scale_x, scale_y]` in glTF UV space.
	pub value: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaExpressionMaterialTarget {
	Color,
	EmissionColor,
	ShadeColor,
	MatcapColor,
	RimColor,
	OutlineColor,
	TextureTransform,
}

/// Moves `material` towards the bound values. Several expressions add up, each measured from the resting value.
pub fn apply_expression_material_binds(material: &mut UnaMaterialPbr, binds: impl IntoIterator<Item = (UnaExpressionMaterialBind, f32)>) {
	let mut sums: BTreeMap<UnaExpressionMaterialTarget, ([f32; 4], [f32; 4])> = BTreeMap::new();
	for (bind, weight) in binds {
		if weight == 0.0 {
			continue;
		}
		let (base, sum) = sums.entry(bind.target).or_insert_with(|| {
			let base = material.expression_value(bind.target);
			(base, base)
		});
		for i in 0..4 {
			sum[i] += (bind.value[i] - base[i]) * weight;
		}
	}
	for (target, (_, value)) in sums {
		material.set_expression_value(target, value);
	}
}

/// How a VRM expression rounds its own weight and holds back blinking, gaze and mouth shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaExpressionRule {
	/// Weights are 0 or 1, switching above one half.
	#[serde(default)]
	pub is_binary: bool,
	#[serde(default)]
	pub blink: UnaExpressionOverride,
	#[serde(default)]
	pub look_at: UnaExpressionOverride,
	#[serde(default)]
	pub mouth: UnaExpressionOverride,
}

impl UnaExpressionRule {
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaExpressionOverride {
	#[default]
	None,
	/// Any weight turns the other shapes off.
	Block,
	/// The other shapes fade as this weight rises.
	Blend,
}

impl UnaExpressionOverride {
	fn amount(self, weight: f32) -> f32 {
		match self {
			Self::None => 0.0,
			Self::Block => f32::from(weight > 0.0),
			Self::Blend => weight,
		}
	}
}

/// Rules of a whole catalog, ready to run on one weight per preset in catalog order.
#[derive(Clone, Debug)]
pub struct UnaExpressionRules {
	rules: Vec<UnaExpressionRule>,
	/// Index into the blink, gaze and mouth amounts for the standard VRM 1.0 shapes.
	kinds: Vec<Option<usize>>,
}

impl UnaExpressionRules {
	/// `None` when no preset has a rule, which is the usual case.
	pub fn new(catalog: &UnaExpressionCatalog) -> Option<Self> {
		catalog.presets.iter().any(|p| !p.rule.is_default()).then(|| Self {
			rules: catalog.presets.iter().map(|p| p.rule).collect(),
			kinds: catalog
				.presets
				.iter()
				.map(|p| match p.name.as_str() {
					"blink" | "blinkLeft" | "blinkRight" => Some(0),
					"lookUp" | "lookDown" | "lookLeft" | "lookRight" => Some(1),
					"aa" | "ih" | "ou" | "ee" | "oh" => Some(2),
					_ => None,
				})
				.collect(),
		})
	}

	/// How much of a look by eye bones the weights leave, from 0 to 1. Looks by expressions are held by [`Self::apply`].
	pub fn look_at_left(&self, weights: &[f32]) -> f32 {
		let held = weights
			.iter()
			.zip(&self.rules)
			.zip(&self.kinds)
			.filter(|(_, kind)| **kind != Some(1));
		let sum: f32 = held
			.map(|((&weight, rule), _)| {
				let weight = if rule.is_binary { f32::from(weight > 0.5) } else { weight };
				rule.look_at.amount(weight)
			})
			.sum();
		(1.0 - sum).clamp(0.0, 1.0)
	}

	pub fn apply(&self, weights: &mut [f32]) {
		let mut held = [0.0_f32; 3];
		for ((weight, rule), kind) in weights.iter_mut().zip(&self.rules).zip(&self.kinds) {
			if rule.is_binary {
				*weight = f32::from(*weight > 0.5);
			}
			for (index, by) in [rule.blink, rule.look_at, rule.mouth].into_iter().enumerate() {
				// A blink does not hold back blinking itself.
				if *kind != Some(index) {
					held[index] += by.amount(*weight);
				}
			}
		}
		for ((weight, rule), kind) in weights.iter_mut().zip(&self.rules).zip(&self.kinds) {
			if let Some(kind) = *kind {
				// VRM 1.0: an on-or-off expression has no value in between, so any effect turns it off.
				*weight *= if rule.is_binary {
					f32::from(held[kind] <= 0.0)
				} else {
					(1.0 - held[kind]).clamp(0.0, 1.0)
				};
			}
		}
	}
}

/// 式ウェイト 1.0 のときに効くモーフバインド（mesh / primitive / morph index）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaMorphTargetBind {
	pub mesh_index: usize,
	pub primitive_index: usize,
	pub morph_target_index: usize,
	#[serde(default = "one_f32")]
	pub weight_scale: f32,
}

/// VRM から構造化した式カタログ（`source` JSON からの投影。正本は引き続き `UnaVrmExtension::source`）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaExpressionCatalog {
	#[serde(default)]
	pub presets: Vec<UnaExpressionPreset>,
}

/// ランタイムの式プリセットウェイト（0..=1 推奨）。キーは `UnaExpressionPreset::name`。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaExpressionWeights {
	#[serde(default)]
	pub preset_weights: BTreeMap<String, f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeActionSet {
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub actions: Vec<UnaRuntimeAction>,
}

pub const UNA_RUNTIME_ACTION_PARAMETER_EPSILON: f32 = 0.005;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UnaRuntimeActionQuery<'a> {
	pub action_id: Option<&'a str>,
	pub supervisor_command: Option<&'a str>,
	pub expression_menu_path: Option<&'a str>,
	pub parameter_name: Option<&'a str>,
	pub parameter_value: Option<f32>,
}

impl UnaRuntimeActionSet {
	pub fn find_action(&self, query: UnaRuntimeActionQuery<'_>) -> Option<&UnaRuntimeAction> {
		self.actions.iter().find(|action| action.matches_query(query))
	}

	pub fn restore_effect_snapshot(&self) -> Self {
		let mut actions = Vec::with_capacity(self.actions.len());
		for action in &self.actions {
			let mut effects = None;
			for effect in &action.effects {
				if effect.is_restore_target() {
					effects
						.get_or_insert_with(|| Vec::with_capacity(action.effects.len()))
						.push(effect.clone());
				}
			}
			if let Some(effects) = effects {
				actions.push(UnaRuntimeAction {
					id: action.id.clone(),
					conditions: action.conditions.clone(),
					effects,
					..UnaRuntimeAction::default()
				});
			}
		}
		Self { actions }
	}

	pub fn evaluation_target_write_collisions(&self) -> Vec<UnaEvaluationTargetWriteCollision> {
		let mut writes_by_target: BTreeMap<(UnaEvaluationTargetKind, String), Vec<UnaEvaluationRuntimeActionTargetWrite>> = BTreeMap::new();
		for action in &self.actions {
			for write in action.evaluation_target_writes() {
				writes_by_target
					.entry((write.target_kind.clone(), write.target_key.clone()))
					.or_default()
					.push(write);
			}
		}
		writes_by_target
			.into_iter()
			.filter_map(|((target_kind, target_key), writes)| {
				let mut owner_keys = writes.iter().map(|write| write.owner_key.clone()).collect::<Vec<_>>();
				owner_keys.sort_unstable();
				owner_keys.dedup();
				if owner_keys.len() < 2 {
					return None;
				}
				let mut action_ids = writes.iter().map(|write| write.action_id.clone()).collect::<Vec<_>>();
				action_ids.sort_unstable();
				action_ids.dedup();
				Some(UnaEvaluationTargetWriteCollision {
					target_kind,
					target_key,
					owner_keys,
					action_ids,
					writes,
				})
			})
			.collect()
	}
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeAction {
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub id: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub label: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub triggers: Vec<UnaRuntimeActionTrigger>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub conditions: Vec<UnaRuntimeActionCondition>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub effects: Vec<UnaRuntimeActionEffect>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeParameterDefinition {
	pub name: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remap_to: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sync_type: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default_value: Option<f32>,
	#[serde(default, skip_serializing_if = "is_false")]
	pub has_explicit_default_value: bool,
	#[serde(default, skip_serializing_if = "is_false")]
	pub override_animator_defaults: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub local_only: Option<bool>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub saved: Option<bool>,
	#[serde(default, skip_serializing_if = "is_false")]
	pub internal_parameter: bool,
	#[serde(default, skip_serializing_if = "is_false")]
	pub is_prefix: bool,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub owner_keys: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub source_kinds: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub value_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub current_value: Option<f32>,
	#[serde(default, skip_serializing_if = "is_false")]
	pub transient: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeParameterConflict {
	pub name: String,
	pub reason: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub owner_keys: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub source_kinds: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub value_samples: Vec<f32>,
}

impl UnaRuntimeAction {
	pub fn matches_query(&self, query: UnaRuntimeActionQuery<'_>) -> bool {
		query.action_id.is_some_and(|id| self.id == id) || self.triggers.iter().any(|trigger| trigger.matches_query(query))
	}

	pub fn parameter_assignments(&self) -> BTreeMap<String, f32> {
		self.triggers
			.iter()
			.filter_map(|trigger| match trigger {
				UnaRuntimeActionTrigger::ParameterValue { name, value } if !name.is_empty() => Some((name.clone(), *value)),
				_ => None,
			})
			.collect()
	}

	pub fn parameter_condition_state(&self, name: &str, value: f32) -> Option<bool> {
		self.parameter_condition_state_in_scene(None, name, value)
	}

	pub fn parameter_condition_state_in_scene(&self, scene: Option<&UnaSceneSnapshot>, name: &str, value: f32) -> Option<bool> {
		let mut saw_parameter_condition = false;
		for condition in &self.conditions {
			if let Some(active) = condition.parameter_condition_matches_in_scene(scene, name, value) {
				saw_parameter_condition = true;
				if !active {
					return Some(false);
				}
			}
		}
		saw_parameter_condition.then_some(true)
	}

	pub fn condition_parameter_names(&self) -> Vec<String> {
		let mut names = Vec::new();
		for condition in &self.conditions {
			if let Some(name) = condition.parameter_name.as_deref().filter(|name| !name.is_empty()) {
				names.push(name.to_string());
			}
		}
		names.sort_unstable();
		names.dedup();
		names
	}

	pub fn current_parameter_condition_state(
		&self,
		scene: Option<&UnaSceneSnapshot>,
		parameter_values: &BTreeMap<String, f32>,
	) -> Option<&'static str> {
		let mut saw_condition = false;
		let mut saw_runtime_value = false;
		let mut saw_inactive = false;
		for condition in &self.conditions {
			let Some(name) = condition.parameter_name.as_deref() else {
				continue;
			};
			saw_condition = true;
			let Some(value) = parameter_values.get(name).copied() else {
				continue;
			};
			saw_runtime_value = true;
			match self.parameter_condition_state_in_scene(scene, name, value) {
				Some(true) => return Some("active"),
				Some(false) => saw_inactive = true,
				None => {}
			}
		}
		if saw_inactive {
			Some("inactive")
		} else if saw_condition && !saw_runtime_value {
			Some("missing_parameter")
		} else {
			None
		}
	}

	pub fn evaluation_target_writes(&self) -> Vec<UnaEvaluationRuntimeActionTargetWrite> {
		self.effects.iter().map(|effect| effect.evaluation_target_write(&self.id)).collect()
	}
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaEvaluationTargetKind {
	WardrobeSet,
	NodeVisibility,
	MaterialProperty,
	MaterialSlot,
	ExpressionWeight,
	DynamicsEnabled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaEvaluationRuntimeActionTargetWrite {
	pub owner_key: String,
	pub action_id: String,
	pub effect_kind: String,
	pub target_kind: UnaEvaluationTargetKind,
	pub target_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaEvaluationTargetWriteCollision {
	pub target_kind: UnaEvaluationTargetKind,
	pub target_key: String,
	pub owner_keys: Vec<String>,
	pub action_ids: Vec<String>,
	pub writes: Vec<UnaEvaluationRuntimeActionTargetWrite>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaEvaluationRestoreReadiness {
	pub owner_key: String,
	pub action_id: String,
	pub effect_kind: String,
	pub target_kind: UnaEvaluationTargetKind,
	pub target_key: String,
	pub restore_target: bool,
	pub current_value_available: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub current_value: Option<Value>,
	pub baseline_required: bool,
	pub ready: bool,
	pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaEvaluationRestoreBaselineCandidate {
	pub owner_key: String,
	pub action_id: String,
	pub effect_kind: String,
	pub target_kind: UnaEvaluationTargetKind,
	pub target_key: String,
	pub baseline_value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaEvaluationRestoreBaselineEntry {
	pub owner_key: String,
	pub target_kind: UnaEvaluationTargetKind,
	pub target_key: String,
	pub baseline_value: Value,
	pub source_action_ids: Vec<String>,
	pub source_effect_kinds: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaEvaluationRestoreApplyEntry {
	pub owner_key: String,
	pub action_id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub condition_state: Option<String>,
	pub target_kind: UnaEvaluationTargetKind,
	pub target_key: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub baseline_value: Option<Value>,
	pub current_value_available: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub current_value: Option<Value>,
	pub ready: bool,
	pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeActionCondition {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_component_id: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_node: Option<UnaRuntimeNodeTarget>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parameter_name: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parameter_value: Option<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub sub_parameter_names: Vec<String>,
	#[serde(default, skip_serializing_if = "is_false")]
	pub inverted: bool,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub active_parent_nodes: Vec<UnaRuntimeNodeTarget>,
}

impl UnaRuntimeActionCondition {
	pub fn parameter_condition_matches(&self, name: &str, value: f32) -> Option<bool> {
		let condition_name = self.parameter_name.as_deref()?;
		let condition_value = self.parameter_value?;
		let active = condition_name == name && (value - condition_value).abs() <= UNA_RUNTIME_ACTION_PARAMETER_EPSILON;
		Some(active ^ self.inverted)
	}

	pub fn parameter_condition_matches_in_scene(&self, scene: Option<&UnaSceneSnapshot>, name: &str, value: f32) -> Option<bool> {
		let active = self.parameter_condition_matches(name, value)?;
		Some(active && self.source_node_matches(scene) && self.active_parent_nodes_match(scene))
	}

	pub fn source_node_matches(&self, scene: Option<&UnaSceneSnapshot>) -> bool {
		let Some(target) = self.source_node.as_ref() else {
			return true;
		};
		let Some(scene) = scene else {
			return false;
		};
		resolve_runtime_node_target(scene, target).is_some_and(|index| scene.effective_node_visible(index))
	}

	pub fn active_parent_nodes_match(&self, scene: Option<&UnaSceneSnapshot>) -> bool {
		if self.active_parent_nodes.is_empty() {
			return true;
		}
		let Some(scene) = scene else {
			return false;
		};
		self.active_parent_nodes
			.iter()
			.all(|target| resolve_runtime_node_target(scene, target).is_some_and(|index| scene.effective_node_visible(index)))
	}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaModularAvatarVertexFilterGroup {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_component_id: Option<String>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub source_component_type: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub target: Option<UnaRuntimeNodeTarget>,
	pub combine: UnaVertexFilterCombineMode,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub filters: Vec<UnaVertexFilter>,
}

impl Default for UnaModularAvatarVertexFilterGroup {
	fn default() -> Self {
		Self {
			source_component_id: None,
			source_component_type: String::new(),
			target: None,
			combine: UnaVertexFilterCombineMode::Single,
			filters: Vec::new(),
		}
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaVertexFilterCombineMode {
	#[default]
	Single,
	Union,
	Intersection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnaVertexFilter {
	BlendShape {
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		shapes: Vec<String>,
		threshold: f32,
	},
	Bone {
		bone: UnaRuntimeNodeTarget,
		threshold: f32,
	},
	Axis {
		center: [f32; 3],
		axis: [f32; 3],
	},
	Mask {
		material_index: usize,
		#[serde(default, skip_serializing_if = "Option::is_none")]
		texture: Option<String>,
		mode: UnaVertexFilterMaskMode,
	},
	Unknown {
		#[serde(default, skip_serializing_if = "String::is_empty")]
		source_component_type: String,
	},
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaVertexFilterMaskMode {
	#[default]
	DeleteBlack,
	DeleteWhite,
}

/// A discrete GameObject activation key, relative to entry into a transition clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaVisibilityKey {
	pub seconds: f32,
	pub node_index: usize,
	pub visible: bool,
}

/// Animated distance-based emission, indexed in the resolved scene.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaDistanceEmitter {
	pub mask: Vec<u8>,
	pub parent: usize,
	pub sources: Vec<usize>,
	pub limit: usize,
	pub lifetime: f32,
	pub speed: f32,
	pub radius: f32,
	pub color: [f32; 4],
	pub emission: [f32; 3],
	/// Size over normalized lifetime.
	pub sizes: Vec<f32>,
	/// Active, particles per metre, uniform local scale, then source weights at 60 Hz.
	pub frames: Vec<Vec<f32>>,
}

/// Unity renderer-local _DissolveParams.z in a toggle transition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaDissolveTrack {
	pub node_index: usize,
	pub samples_60hz: Vec<f32>,
}

/// Local glTF-space transform samples including the loop endpoint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UnaAccessorySamples {
	Translation(Vec<[f32; 3]>),
	Rotation(Vec<[f32; 4]>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaAccessoryLoop {
	pub ancestors: Vec<usize>,
	pub node_index: usize,
	pub seconds: f32,
	pub samples: UnaAccessorySamples,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeState {
	/// Original triangle indices for reversible clothing cuts, keyed by mesh and primitive.
	#[serde(skip)]
	pub garment_indices: BTreeMap<(usize, usize), Option<Vec<u32>>>,
	#[serde(skip)]
	pub fitting: fitting::RuntimeFit,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub accessory_loops: Vec<UnaAccessoryLoop>,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub distance_emitters: BTreeMap<String, Vec<UnaDistanceEmitter>>,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub dissolve_sequences: BTreeMap<String, Vec<UnaDissolveTrack>>,
	/// Sorted transition keys by action ID. Actions themselves hold the stable endpoint.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub visibility_sequences: BTreeMap<String, Vec<UnaVisibilityKey>>,
	/// Currently resolved wardrobe set. Source package wardrobe metadata remains in `UnaUnavatarExtension`;
	/// this is runtime state so hot-switch clients can observe the active resolver choice.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub active_wardrobe_set: Option<String>,
	/// Resource residency groups required by the currently resolved single wardrobe set. This is not a list of
	/// wardrobe sets to compose; source declarations remain in `.unavatar`, and this records only the transient
	/// renderer cache/upload plan.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub active_asset_groups: Vec<String>,
	/// Last successfully activated runtime action. Action definitions remain in `UnaRuntimeActionSet`;
	/// this field only records transient runtime state for status/diagnostics.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub last_action_id: Option<String>,
	/// Runtime parameter values selected through action activation. Parameter definitions and menu metadata remain in
	/// `UnaRuntimeActionSet`; this map records only the current transient state.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub parameter_values: BTreeMap<String, f32>,
	/// Runtime dynamics enable overrides keyed by source id. Authored dynamics defaults remain on source groups; wardrobe
	/// and runtime actions write only this transient state.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub dynamics_enabled_overrides: BTreeMap<String, bool>,
	/// Captured inactive-restore baselines keyed by runtime action owner. These are runtime state snapshots, not source
	/// defaults; source package action definitions remain in `UnaRuntimeActionSet`.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub restore_baselines: BTreeMap<String, Vec<UnaEvaluationRestoreBaselineEntry>>,
	/// 小物の付け外し。衣装 ID ごとに、アバターのメニューの値を持つ。
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub prop_choices: BTreeMap<String, BTreeMap<String, f32>>,
	/// 小物が書き換えた所の、衣装を着ただけの時の値。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub prop_baseline: Vec<UnaPropBaseline>,
	/// 小物のために作った材質の写しが、材質の並びのどこから始まるか。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub prop_materials_from: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaPropBaseline {
	pub node_index: usize,
	/// 形状キーの名前。これも `slot` もなければ、見えるかどうか。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shape: Option<String>,
	/// 材質を替えた面の番号。`value` は元の材質の番号で、負なら材質なし。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub slot: Option<usize>,
	pub value: f32,
}

pub const UNA_RUNTIME_RESOLVER_VERSION: u32 = 4;

pub fn modular_avatar_component_support_kind(short_type: &str) -> &'static str {
	match short_type {
		"ModularAvatarBlendshapeSync"
		| "ModularAvatarMergeArmature"
		| "ModularAvatarMergeAnimator"
		| "ModularAvatarMeshCutter"
		| "ModularAvatarMeshSettings"
		| "ModularAvatarScaleAdjuster"
		| "ModularAvatarShapeChanger" => "approximate",
		"ModularAvatarBoneProxy" | "ModularAvatarRemoveVertexColor" | "ModularAvatarReplaceObject" => "resolver",
		"ModularAvatarMaterialSetter" | "ModularAvatarMaterialSwap" | "ModularAvatarObjectToggle" => "runtime_action",
		"ModularAvatarConvertConstraints"
		| "ModularAvatarFloorAdjuster"
		| "ModularAvatarMMDLayerControl"
		| "ModularAvatarMergeBlendTree"
		| "ModularAvatarPlatformFilter"
		| "ModularAvatarRenameVRChatCollisionTags"
		| "ModularAvatarVRChatSettings"
		| "ModularAvatarWorldFixedObject"
		| "ModularAvatarWorldScaleObject"
		| "MAMoveIndependently" => "unsupported",
		"ModularAvatarMenuItem"
		| "ModularAvatarMenuGroup"
		| "ModularAvatarMenuInstaller"
		| "ModularAvatarMenuInstallTarget"
		| "VRCExpressionsMenuControl"
		| "ModularAvatarParameters"
		| "ModularAvatarGlobalCollider"
		| "ModularAvatarPBBlocker"
		| "ModularAvatarSyncParameterSequence"
		| "ModularAvatarVisibleHeadAccessory"
		| "VertexFilterByAxisComponent"
		| "VertexFilterByBoneComponent"
		| "VertexFilterByMaskComponent"
		| "VertexFilterByShapeComponent" => "metadata",
		_ => "unsupported",
	}
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnaRuntimeResolverCacheKey {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub wardrobe_set: Option<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub active_asset_groups: Vec<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub modular_avatar_components_hash: Option<u64>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub material_source_hash: Option<u64>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mesh_source_hash: Option<u64>,
	pub resolver_version: u32,
}

impl UnaRuntimeResolverCacheKey {
	pub fn from_document(document: &UnaDocument) -> Self {
		let state = &document.runtime_state;
		Self {
			wardrobe_set: state.active_wardrobe_set.clone(),
			active_asset_groups: state.active_asset_groups.clone(),
			modular_avatar_components_hash: document.unavatar.as_ref().and_then(unavatar_modular_avatar_components_hash),
			material_source_hash: document.scene.as_ref().and_then(scene_material_source_hash),
			mesh_source_hash: document.scene.as_ref().and_then(scene_mesh_source_hash),
			resolver_version: UNA_RUNTIME_RESOLVER_VERSION,
		}
	}
}

fn scene_mesh_source_hash(scene: &UnaSceneSnapshot) -> Option<u64> {
	if scene.meshes.is_empty() {
		return None;
	}
	let meshes = scene
		.meshes
		.iter()
		.map(|primitives| {
			Value::Array(
				primitives
					.iter()
					.map(|primitive| {
						let mut out = serde_json::Map::new();
						if let Some(name) = &primitive.name {
							out.insert("name".to_string(), Value::String(name.clone()));
						}
						out.insert("positions".to_string(), Value::from(primitive.positions.len() as u64));
						out.insert("positionsHash".to_string(), Value::from(hash_f32_arrays(&primitive.positions)));
						out.insert(
							"normals".to_string(),
							primitive
								.normals
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"normalsHash".to_string(),
							primitive
								.normals
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"tangents".to_string(),
							primitive
								.tangents
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"tangentsHash".to_string(),
							primitive
								.tangents
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"texCoords0".to_string(),
							primitive
								.tex_coords_0
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"texCoords0Hash".to_string(),
							primitive
								.tex_coords_0
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"texCoords1".to_string(),
							primitive
								.tex_coords_1
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"texCoords1Hash".to_string(),
							primitive
								.tex_coords_1
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"texCoords2".to_string(),
							primitive
								.tex_coords_2
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"texCoords2Hash".to_string(),
							primitive
								.tex_coords_2
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"texCoords3".to_string(),
							primitive
								.tex_coords_3
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"texCoords3Hash".to_string(),
							primitive
								.tex_coords_3
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"colors0".to_string(),
							primitive
								.colors_0
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"colors0Hash".to_string(),
							primitive
								.colors_0
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"joints".to_string(),
							primitive
								.joints
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"jointsHash".to_string(),
							primitive
								.joints
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_u16_arrays(values))),
						);
						out.insert(
							"weights".to_string(),
							primitive
								.weights
								.as_ref()
								.map_or(Value::Null, |values| Value::from(values.len() as u64)),
						);
						out.insert(
							"weightsHash".to_string(),
							primitive
								.weights
								.as_ref()
								.map_or(Value::Null, |values| Value::from(hash_f32_arrays(values))),
						);
						out.insert(
							"indices".to_string(),
							primitive
								.indices
								.as_ref()
								.map_or(Value::Null, |indices| Value::from(indices.len() as u64)),
						);
						out.insert(
							"indicesHash".to_string(),
							primitive
								.indices
								.as_ref()
								.map_or(Value::Null, |indices| Value::from(hash_u32_values(indices))),
						);
						out.insert(
							"material".to_string(),
							primitive.material_index.map_or(Value::Null, |index| Value::from(index as u64)),
						);
						out.insert("morphTargets".to_string(), Value::from(primitive.morph_targets.len() as u64));
						out.insert(
							"morphTargetsHash".to_string(),
							Value::from(hash_morph_targets(&primitive.morph_targets)),
						);
						out.insert(
							"defaultMorphWeights".to_string(),
							Value::from(primitive.default_morph_weights.len() as u64),
						);
						out.insert(
							"defaultMorphWeightsHash".to_string(),
							Value::from(hash_f32_values(&primitive.default_morph_weights)),
						);
						out.insert(
							"morphTargetNames".to_string(),
							Value::Array(
								primitive
									.morph_target_names
									.iter()
									.map(|name| Value::String(name.clone()))
									.collect(),
							),
						);
						Value::Object(out)
					})
					.collect(),
			)
		})
		.collect();
	Some(stable_json_hash(&Value::Array(meshes)))
}

fn hash_f32_values(values: &[f32]) -> u64 {
	stable_json_hash(&Value::Array(
		values.iter().map(|value| Value::from(u64::from(value.to_bits()))).collect(),
	))
}

fn hash_f32_arrays<const N: usize>(values: &[[f32; N]]) -> u64 {
	stable_json_hash(&Value::Array(
		values
			.iter()
			.map(|items| Value::Array(items.iter().map(|value| Value::from(u64::from(value.to_bits()))).collect()))
			.collect(),
	))
}

fn hash_u16_arrays<const N: usize>(values: &[[u16; N]]) -> u64 {
	stable_json_hash(&Value::Array(
		values
			.iter()
			.map(|items| Value::Array(items.iter().map(|value| Value::from(u64::from(*value))).collect()))
			.collect(),
	))
}

fn hash_u32_values(values: &[u32]) -> u64 {
	stable_json_hash(&Value::Array(values.iter().map(|value| Value::from(u64::from(*value))).collect()))
}

fn hash_morph_targets(values: &[UnaMorphTargetDeltas]) -> u64 {
	let value = Value::Array(
		values
			.iter()
			.map(|target| {
				let mut out = serde_json::Map::new();
				out.insert("positions".to_string(), Value::from(hash_f32_arrays(&target.position_deltas)));
				out.insert(
					"normals".to_string(),
					target
						.normal_deltas
						.as_ref()
						.map_or(Value::Null, |normals| Value::from(hash_f32_arrays(normals))),
				);
				out.insert(
					"tangents".to_string(),
					target
						.tangent_deltas
						.as_ref()
						.map_or(Value::Null, |tangents| Value::from(hash_f32_arrays(tangents))),
				);
				Value::Object(out)
			})
			.collect(),
	);
	stable_json_hash(&value)
}

fn scene_material_source_hash(scene: &UnaSceneSnapshot) -> Option<u64> {
	if scene.materials.is_empty() {
		return None;
	}
	let materials = scene
		.materials
		.iter()
		.map(|material| {
			let mut out = serde_json::Map::new();
			if let Some(name) = &material.name {
				out.insert("name".to_string(), Value::String(name.clone()));
			}
			out.insert("shading".to_string(), serde_json::to_value(material.shading).unwrap_or(Value::Null));
			out.insert(
				"baseColorTexture".to_string(),
				material
					.base_color_texture_index
					.map_or(Value::Null, |index| Value::from(index as u64)),
			);
			out.insert(
				"normalTexture".to_string(),
				material.normal_texture_index.map_or(Value::Null, |index| Value::from(index as u64)),
			);
			out.insert(
				"emissiveTexture".to_string(),
				material
					.emissive_texture_index
					.map_or(Value::Null, |index| Value::from(index as u64)),
			);
			if let Some(unavatar_material) = &material.unavatar_material {
				out.insert("unavatarMaterial".to_string(), unavatar_material.clone());
			}
			if let Some(liltoon_like) = &material.liltoon_like {
				out.insert("liltoonLike".to_string(), serde_json::to_value(liltoon_like).unwrap_or(Value::Null));
			}
			if let Some(mtoon) = &material.mtoon {
				out.insert("mtoon".to_string(), serde_json::to_value(mtoon).unwrap_or(Value::Null));
			}
			Value::Object(out)
		})
		.collect();
	Some(stable_json_hash(&Value::Array(materials)))
}

pub fn unavatar_modular_avatar_value(source: &Value) -> Option<&Value> {
	source
		.get("modularAvatar")
		.or_else(|| source.get("source").and_then(|source| source.get("modularAvatar")))
}

pub fn unavatar_modular_avatar_components_value(source: &Value) -> Option<&Value> {
	unavatar_modular_avatar_value(source)?.get("components")
}

pub fn unavatar_modular_avatar_components_slice(source: &Value) -> &[Value] {
	unavatar_modular_avatar_components_value(source)
		.and_then(Value::as_array)
		.map(Vec::as_slice)
		.unwrap_or(&[])
}

fn unavatar_modular_avatar_components_hash(unavatar: &UnaUnavatarExtension) -> Option<u64> {
	let components = unavatar_modular_avatar_components_value(&unavatar.source)?;
	Some(stable_json_hash(components))
}

fn stable_json_hash(value: &Value) -> u64 {
	const FNV64_OFFSET: u64 = 0xcbf29ce484222325;
	const FNV64_PRIME: u64 = 0x100000001b3;

	fn update(mut hash: u64, bytes: &[u8]) -> u64 {
		for byte in bytes {
			hash ^= u64::from(*byte);
			hash = hash.wrapping_mul(FNV64_PRIME);
		}
		hash
	}

	fn visit(hash: u64, value: &Value) -> u64 {
		match value {
			Value::Null => update(hash, b"n"),
			Value::Bool(value) => update(update(hash, b"b"), if *value { b"1" } else { b"0" }),
			Value::Number(value) => update(update(hash, b"#"), value.to_string().as_bytes()),
			Value::String(value) => update(update(hash, b"s"), value.as_bytes()),
			Value::Array(values) => {
				let mut hash = update(hash, b"[");
				for value in values {
					hash = visit(hash, value);
					hash = update(hash, b",");
				}
				update(hash, b"]")
			}
			Value::Object(values) => {
				let mut hash = update(hash, b"{");
				let mut keys: Vec<_> = values.keys().collect();
				keys.sort();
				for key in keys {
					hash = update(update(hash, b"k"), key.as_bytes());
					hash = visit(hash, &values[key]);
					hash = update(hash, b",");
				}
				update(hash, b"}")
			}
		}
	}

	visit(FNV64_OFFSET, value)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnaRuntimeActionTrigger {
	ExpressionMenu {
		#[serde(default, skip_serializing_if = "String::is_empty")]
		path: String,
	},
	KeyboardShortcut {
		#[serde(default, skip_serializing_if = "String::is_empty")]
		key: String,
	},
	SupervisorCommand {
		#[serde(default, skip_serializing_if = "String::is_empty")]
		command: String,
	},
	AnimationEvent {
		#[serde(default, skip_serializing_if = "String::is_empty")]
		name: String,
	},
	ParameterValue {
		#[serde(default, skip_serializing_if = "String::is_empty")]
		name: String,
		value: f32,
	},
}

impl UnaRuntimeActionTrigger {
	pub fn matches_query(&self, query: UnaRuntimeActionQuery<'_>) -> bool {
		match self {
			UnaRuntimeActionTrigger::ExpressionMenu { path } => query.expression_menu_path.is_some_and(|query_path| path == query_path),
			UnaRuntimeActionTrigger::KeyboardShortcut { .. } => false,
			UnaRuntimeActionTrigger::SupervisorCommand { command } => {
				query.supervisor_command.is_some_and(|query_command| command == query_command)
			}
			UnaRuntimeActionTrigger::AnimationEvent { .. } => false,
			UnaRuntimeActionTrigger::ParameterValue { name, value } => query.parameter_name.is_some_and(|query_name| {
				name == query_name
					&& query
						.parameter_value
						.is_some_and(|query_value| (query_value - *value).abs() <= UNA_RUNTIME_ACTION_PARAMETER_EPSILON)
			}),
		}
	}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnaRuntimeActionEffect {
	WardrobeSet {
		set_id: String,
	},
	NodeVisibility {
		target: UnaRuntimeNodeTarget,
		visible: bool,
	},
	ExpressionWeight {
		name: String,
		weight: f32,
	},
	MaterialColor {
		target: UnaRuntimeMaterialTarget,
		#[serde(default, skip_serializing_if = "String::is_empty")]
		parameter: String,
		color: [f32; 4],
	},
	MaterialScalar {
		target: UnaRuntimeMaterialTarget,
		#[serde(default, skip_serializing_if = "String::is_empty")]
		parameter: String,
		value: f32,
	},
	MaterialSlot {
		target: UnaRuntimeMaterialSlotTarget,
		material: Option<UnaRuntimeMaterialTarget>,
	},
	DynamicsEnabled {
		source_id: String,
		enabled: bool,
	},
}

impl UnaRuntimeActionEffect {
	pub fn is_restore_target(&self) -> bool {
		matches!(
			self,
			UnaRuntimeActionEffect::NodeVisibility { .. }
				| UnaRuntimeActionEffect::MaterialColor { .. }
				| UnaRuntimeActionEffect::MaterialScalar { .. }
				| UnaRuntimeActionEffect::MaterialSlot { .. }
				| UnaRuntimeActionEffect::DynamicsEnabled { .. }
		)
	}

	pub fn evaluation_target_write(&self, action_id: &str) -> UnaEvaluationRuntimeActionTargetWrite {
		let owner_key = runtime_action_owner_key(action_id);
		let action_id = action_id.to_string();
		match self {
			UnaRuntimeActionEffect::WardrobeSet { set_id } => UnaEvaluationRuntimeActionTargetWrite {
				owner_key,
				action_id,
				effect_kind: "wardrobe_set".to_string(),
				target_kind: UnaEvaluationTargetKind::WardrobeSet,
				target_key: set_id.clone(),
			},
			UnaRuntimeActionEffect::NodeVisibility { target, .. } => UnaEvaluationRuntimeActionTargetWrite {
				owner_key,
				action_id,
				effect_kind: "node_visibility".to_string(),
				target_kind: UnaEvaluationTargetKind::NodeVisibility,
				target_key: runtime_node_target_key(target),
			},
			UnaRuntimeActionEffect::ExpressionWeight { name, .. } => UnaEvaluationRuntimeActionTargetWrite {
				owner_key,
				action_id,
				effect_kind: "expression_weight".to_string(),
				target_kind: UnaEvaluationTargetKind::ExpressionWeight,
				target_key: name.clone(),
			},
			UnaRuntimeActionEffect::MaterialColor { target, parameter, .. } => UnaEvaluationRuntimeActionTargetWrite {
				owner_key,
				action_id,
				effect_kind: "material_color".to_string(),
				target_kind: UnaEvaluationTargetKind::MaterialProperty,
				target_key: runtime_material_property_target_key(target, parameter),
			},
			UnaRuntimeActionEffect::MaterialScalar { target, parameter, .. } => UnaEvaluationRuntimeActionTargetWrite {
				owner_key,
				action_id,
				effect_kind: "material_scalar".to_string(),
				target_kind: UnaEvaluationTargetKind::MaterialProperty,
				target_key: runtime_material_property_target_key(target, parameter),
			},
			UnaRuntimeActionEffect::MaterialSlot { target, .. } => UnaEvaluationRuntimeActionTargetWrite {
				owner_key,
				action_id,
				effect_kind: "material_slot".to_string(),
				target_kind: UnaEvaluationTargetKind::MaterialSlot,
				target_key: runtime_material_slot_target_key(target),
			},
			UnaRuntimeActionEffect::DynamicsEnabled { source_id, .. } => UnaEvaluationRuntimeActionTargetWrite {
				owner_key,
				action_id,
				effect_kind: "dynamics_enabled".to_string(),
				target_kind: UnaEvaluationTargetKind::DynamicsEnabled,
				target_key: source_id.clone(),
			},
		}
	}
}

pub fn runtime_action_owner_key(action_id: &str) -> String {
	if action_id.is_empty() {
		"action:?".to_string()
	} else {
		format!("action:{action_id}")
	}
}

pub fn restore_baseline_capture_plan_from_candidates(
	candidates: Vec<UnaEvaluationRestoreBaselineCandidate>,
) -> Vec<UnaEvaluationRestoreBaselineEntry> {
	let mut entries: BTreeMap<(String, UnaEvaluationTargetKind, String, String), UnaEvaluationRestoreBaselineEntry> = BTreeMap::new();
	for candidate in candidates {
		let value_key = stable_json_key(&candidate.baseline_value);
		let key = (
			candidate.owner_key.clone(),
			candidate.target_kind.clone(),
			candidate.target_key.clone(),
			value_key,
		);
		let entry = entries.entry(key).or_insert_with(|| UnaEvaluationRestoreBaselineEntry {
			owner_key: candidate.owner_key.clone(),
			target_kind: candidate.target_kind.clone(),
			target_key: candidate.target_key.clone(),
			baseline_value: candidate.baseline_value.clone(),
			source_action_ids: Vec::new(),
			source_effect_kinds: Vec::new(),
		});
		if !entry.source_action_ids.contains(&candidate.action_id) {
			entry.source_action_ids.push(candidate.action_id);
		}
		if !entry.source_effect_kinds.contains(&candidate.effect_kind) {
			entry.source_effect_kinds.push(candidate.effect_kind);
		}
	}
	for entry in entries.values_mut() {
		entry.source_action_ids.sort();
		entry.source_effect_kinds.sort();
	}
	entries.into_values().collect()
}

fn stable_json_key(value: &Value) -> String {
	serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

fn runtime_node_target_key(target: &UnaRuntimeNodeTarget) -> String {
	target
		.resolved_node_id
		.as_deref()
		.or(target.source_node_id.as_deref())
		.or(target.path.as_deref())
		.map(str::to_string)
		.or_else(|| target.node_index.map(|index| format!("#{index}")))
		.unwrap_or_else(|| "?".to_string())
}

fn runtime_material_target_key(target: &UnaRuntimeMaterialTarget) -> String {
	target
		.name
		.as_deref()
		.map(str::to_string)
		.or_else(|| target.material_index.map(|index| format!("#{index}")))
		.unwrap_or_else(|| "?".to_string())
}

fn runtime_material_property_target_key(target: &UnaRuntimeMaterialTarget, parameter: &str) -> String {
	format!("{}:{parameter}", runtime_material_target_key(target))
}

fn runtime_material_slot_target_key(target: &UnaRuntimeMaterialSlotTarget) -> String {
	let primitive = target.primitive_index.map_or_else(|| "*".to_string(), |index| index.to_string());
	format!("{}[{primitive}]", runtime_node_target_key(&target.node))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeNodeTarget {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub node_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_node_id: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub resolved_node_id: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub path: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeMaterialTarget {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub material_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaRuntimeMaterialSlotTarget {
	pub node: UnaRuntimeNodeTarget,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub primitive_index: Option<usize>,
}

/// Source-normalized UNDynamics group stored in the document.
///
/// The historical Rust type name is retained for serde/API compatibility while
/// new code should use [`UnaDynamicsSourceGroup`].
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UnaSpringBoneGroup {
	#[serde(default, skip_serializing_if = "UnaDynamicsSourceKind::is_default")]
	pub source_kind: UnaDynamicsSourceKind,
	#[serde(default = "default_true")]
	pub enabled: bool,
	/// Source-side stable identifier, used by wardrobe / action state once dynamics toggles are resolved.
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub source_id: String,
	#[serde(default)]
	pub comment: String,
	/// UN Avatar 側で推定・編集する UNDynamics カテゴリ。
	///
	/// 永続 schema では固定 enum にしない。GUI の表示名変更やユーザー定義カテゴリ追加で
	/// 既存ファイルを壊さないため、文字列 ID を正本にする。
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub category: String,
	/// UNDynamics normalized local shape-preservation intent.
	///
	/// VRC PhysBone inputs lower authored Stiffness here. VRM SpringBone inputs
	/// usually lower authored stiffness into `pull` instead and leave this at 0,
	/// because VRM stiffness is a rest-pose pull term rather than a separate
	/// shape-preservation response.
	#[serde(default = "one_f32")]
	pub stiffness: f32,
	/// UNDynamics normalized pull toward the authored/rest pose.
	///
	/// VRM SpringBone inputs historically only provided `stiffness`; importers should mirror
	/// that value into `pull` when they want the v2 solver to treat it as a source-neutral
	/// rest-pose pull term. VRC PhysBone inputs lower the authored Pull field here.
	#[serde(default)]
	pub pull: f32,
	/// UNDynamics normalized spring acceleration term. VRC PhysBone inputs lower the authored
	/// Spring field here; legacy VRM inputs leave it at zero.
	#[serde(default)]
	pub spring: f32,
	/// UNDynamics integration semantics selected after source lowering.
	#[serde(default, skip_serializing_if = "UnaDynamicsIntegrationType::is_default")]
	pub integration_type: UnaDynamicsIntegrationType,
	#[serde(default)]
	pub gravity_power: f32,
	/// UNDynamics normalized gravity falloff. `0` means full authored gravity, `1` means gravity
	/// fades out when the chain points along the authored gravity direction.
	#[serde(default)]
	pub gravity_falloff: f32,
	/// UNDynamics normalized immobile factor. `0` follows parent motion normally, `1` damps out
	/// inertia from parent/world motion as much as the current solver backend can represent.
	#[serde(default)]
	pub immobile: f32,
	/// How `immobile` interprets parent/root motion.
	#[serde(default, skip_serializing_if = "UnaDynamicsImmobileType::is_default")]
	pub immobile_type: UnaDynamicsImmobileType,
	#[serde(default = "default_spring_gravity_dir")]
	pub gravity_dir: [f32; 3],
	#[serde(default = "default_spring_drag")]
	pub drag_force: f32,
	/// VRM 0 `center` が非負のときのノードインデックス。PhysBone では、枝から先の鎖が Immobile で付いて行く骨。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub center_node: Option<usize>,
	#[serde(default)]
	pub hit_radius: f32,
	/// Radius at the first turning joint. Tip samples begin one point later.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub first_anchor_radius: Option<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub hit_radius_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub stiffness_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub pull_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub spring_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub gravity_power_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub gravity_falloff_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub immobile_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub max_angle_x_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub max_angle_z_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "UnaDynamicsWritebackMode::is_default")]
	pub writeback_mode: UnaDynamicsWritebackMode,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub limit: Option<UnaDynamicsLimit>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub interaction: Option<UnaDynamicsInteraction>,
	/// First chain node index used by interaction/animator parameter measurement.
	///
	/// Solver/writeback may need an extra parent anchor before the authored
	/// dynamics root. That anchor must stay in `bone_node_indices`, but sensor
	/// parameters such as `*_Angle` should measure the authored chain.
	#[serde(default, skip_serializing_if = "usize_is_zero")]
	pub interaction_chain_start_index: usize,
	/// glTF ノードインデックスのチェーン（親→子）。
	pub bone_node_indices: Vec<usize>,
}

pub type UnaDynamicsSourceGroup = UnaSpringBoneGroup;

impl<'de> Deserialize<'de> for UnaSpringBoneGroup {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		#[derive(Deserialize)]
		struct SerdeGroup {
			#[serde(default, skip_serializing_if = "UnaDynamicsSourceKind::is_default")]
			source_kind: UnaDynamicsSourceKind,
			#[serde(default = "default_true")]
			enabled: bool,
			#[serde(default, skip_serializing_if = "String::is_empty")]
			source_id: String,
			#[serde(default)]
			comment: String,
			#[serde(default, skip_serializing_if = "String::is_empty")]
			category: String,
			#[serde(default = "one_f32")]
			stiffness: f32,
			#[serde(default)]
			pull: Option<f32>,
			#[serde(default)]
			spring: f32,
			#[serde(default, skip_serializing_if = "UnaDynamicsIntegrationType::is_default")]
			integration_type: UnaDynamicsIntegrationType,
			#[serde(default)]
			gravity_power: f32,
			#[serde(default)]
			gravity_falloff: f32,
			#[serde(default)]
			immobile: f32,
			#[serde(default, skip_serializing_if = "UnaDynamicsImmobileType::is_default")]
			immobile_type: UnaDynamicsImmobileType,
			#[serde(default = "default_spring_gravity_dir")]
			gravity_dir: [f32; 3],
			#[serde(default = "default_spring_drag")]
			drag_force: f32,
			#[serde(default, skip_serializing_if = "Option::is_none")]
			center_node: Option<usize>,
			#[serde(default)]
			hit_radius: f32,
			#[serde(default)]
			first_anchor_radius: Option<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			hit_radius_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			stiffness_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			pull_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			spring_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			gravity_power_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			gravity_falloff_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			immobile_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			max_angle_x_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "Vec::is_empty")]
			max_angle_z_samples: Vec<f32>,
			#[serde(default, skip_serializing_if = "UnaDynamicsWritebackMode::is_default")]
			writeback_mode: UnaDynamicsWritebackMode,
			#[serde(default, skip_serializing_if = "Option::is_none")]
			limit: Option<UnaDynamicsLimit>,
			#[serde(default, skip_serializing_if = "Option::is_none")]
			interaction: Option<UnaDynamicsInteraction>,
			#[serde(default, skip_serializing_if = "usize_is_zero")]
			interaction_chain_start_index: usize,
			bone_node_indices: Vec<usize>,
		}

		let mut group = SerdeGroup::deserialize(deserializer)?;
		let pull_was_missing = group.pull.is_none();
		let mut pull = group.pull.unwrap_or_default();
		let mut stiffness = group.stiffness;
		if pull_was_missing && group.source_kind == UnaDynamicsSourceKind::VrmSpringBone {
			pull = stiffness;
			stiffness = 0.0;
			if group.pull_samples.is_empty() && !group.stiffness_samples.is_empty() {
				group.pull_samples = group.stiffness_samples.clone();
				group.stiffness_samples.clear();
			}
		}

		Ok(Self {
			source_kind: group.source_kind,
			enabled: group.enabled,
			source_id: group.source_id,
			comment: group.comment,
			category: group.category,
			stiffness,
			pull,
			spring: group.spring,
			integration_type: group.integration_type,
			gravity_power: group.gravity_power,
			gravity_falloff: group.gravity_falloff,
			immobile: group.immobile,
			immobile_type: group.immobile_type,
			gravity_dir: group.gravity_dir,
			drag_force: group.drag_force,
			center_node: group.center_node,
			hit_radius: group.hit_radius,
			first_anchor_radius: group.first_anchor_radius,
			hit_radius_samples: group.hit_radius_samples,
			stiffness_samples: group.stiffness_samples,
			pull_samples: group.pull_samples,
			spring_samples: group.spring_samples,
			gravity_power_samples: group.gravity_power_samples,
			gravity_falloff_samples: group.gravity_falloff_samples,
			immobile_samples: group.immobile_samples,
			max_angle_x_samples: group.max_angle_x_samples,
			max_angle_z_samples: group.max_angle_z_samples,
			writeback_mode: group.writeback_mode,
			limit: group.limit,
			interaction: group.interaction,
			interaction_chain_start_index: group.interaction_chain_start_index.min(group.bone_node_indices.len()),
			bone_node_indices: group.bone_node_indices,
		})
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UnaDynamicsParameters {
	pub stiffness: f32,
	pub pull: f32,
	pub spring: f32,
	pub integration_type: UnaDynamicsIntegrationType,
	pub gravity_power: f32,
	pub gravity_falloff: f32,
	pub immobile: f32,
	pub immobile_type: UnaDynamicsImmobileType,
	pub gravity_dir: [f32; 3],
	pub drag_force: f32,
	pub center_node: Option<usize>,
	pub hit_radius: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UnaDynamicsChain<'a> {
	pub bone_node_indices: &'a [usize],
	pub interaction_start_index: usize,
	pub first_anchor_radius: Option<f32>,
	pub hit_radius_samples: &'a [f32],
	pub stiffness_samples: &'a [f32],
	pub pull_samples: &'a [f32],
	pub spring_samples: &'a [f32],
	pub gravity_power_samples: &'a [f32],
	pub gravity_falloff_samples: &'a [f32],
	pub immobile_samples: &'a [f32],
	pub max_angle_x_samples: &'a [f32],
	pub max_angle_z_samples: &'a [f32],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaDynamicsWritebackMode {
	#[default]
	RotationOnly,
	RotationTranslation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaDynamicsImmobileType {
	#[default]
	AllMotion,
	World,
}

impl UnaDynamicsImmobileType {
	pub fn is_default(&self) -> bool {
		matches!(self, Self::AllMotion)
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaDynamicsIntegrationType {
	#[default]
	Standard,
	VrcSimplified,
	VrcAdvanced,
	/// VRM 0.x SpringBone: `pull` is `stiffness`, and the end bone sways as if it were 7 cm long.
	Vrm0Spring,
	/// VRM 1.0 SpringBone: `pull` is `stiffness`, and the end joint only marks the tail.
	Vrm1Spring,
}

impl UnaDynamicsIntegrationType {
	pub fn is_vrm(&self) -> bool {
		matches!(self, Self::Vrm0Spring | Self::Vrm1Spring)
	}

	pub fn is_default(&self) -> bool {
		matches!(self, Self::Standard)
	}
}

impl UnaDynamicsWritebackMode {
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

pub fn una_dynamics_translation_writeback_candidate_count(
	scene: &UnaSceneSnapshot,
	writeback_mode: UnaDynamicsWritebackMode,
	bone_node_indices: &[usize],
) -> usize {
	if writeback_mode != UnaDynamicsWritebackMode::RotationTranslation {
		return 0;
	}
	let skinned_joint_nodes = skinned_joint_node_indices(scene);
	translation_writeback_candidate_count_for_skinned_nodes(&skinned_joint_nodes, bone_node_indices)
}

fn skinned_joint_node_indices(scene: &UnaSceneSnapshot) -> Vec<usize> {
	let mut nodes = scene
		.skins
		.iter()
		.flat_map(|skin| skin.joint_nodes.iter().copied())
		.collect::<Vec<_>>();
	sort_dedup(&mut nodes);
	nodes
}

fn translation_writeback_candidate_count_for_skinned_nodes(skinned_joint_nodes: &[usize], bone_node_indices: &[usize]) -> usize {
	bone_node_indices
		.iter()
		.skip(1)
		.filter(|node| skinned_joint_nodes.binary_search(node).is_err())
		.count()
}

pub fn una_dynamics_translation_writeback_target_count(
	scene: &UnaSceneSnapshot,
	writeback_mode: UnaDynamicsWritebackMode,
	bone_node_indices: &[usize],
) -> usize {
	if writeback_mode != UnaDynamicsWritebackMode::RotationTranslation || bone_node_indices.len() < 2 {
		return 0;
	}
	let skinned_joint_nodes = skinned_joint_node_indices(scene);
	let mut count = 0;
	for joint_index in 0..bone_node_indices.len() - 1 {
		if joint_index + 2 < bone_node_indices.len() {
			let anchor = bone_node_indices[joint_index + 1];
			let target = bone_node_indices[joint_index + 2];
			count += translation_writeback_candidate_count_for_skinned_nodes(&skinned_joint_nodes, &[anchor, target]);
		} else if bone_node_indices.len() == 2 {
			let anchor = bone_node_indices[joint_index];
			let target = bone_node_indices[joint_index + 1];
			count += translation_writeback_candidate_count_for_skinned_nodes(&skinned_joint_nodes, &[anchor, target]);
		}
	}
	count
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnaDynamicsGroup<'a> {
	pub source_kind: UnaDynamicsSourceKind,
	pub authored_enabled: bool,
	pub effective_enabled: bool,
	pub source_id: &'a str,
	pub comment: &'a str,
	pub category: &'a str,
	pub parameters: UnaDynamicsParameters,
	pub chain: UnaDynamicsChain<'a>,
	pub writeback_mode: UnaDynamicsWritebackMode,
	pub limit: Option<&'a UnaDynamicsLimit>,
	pub interaction: Option<&'a UnaDynamicsInteraction>,
}

impl<'a> UnaDynamicsGroup<'a> {
	fn from_source_group(group: &'a UnaDynamicsSourceGroup, effective_enabled: bool) -> Self {
		Self {
			source_kind: group.source_kind,
			authored_enabled: group.enabled,
			effective_enabled,
			source_id: &group.source_id,
			comment: &group.comment,
			category: &group.category,
			parameters: UnaDynamicsParameters {
				stiffness: group.stiffness,
				pull: group.pull,
				spring: group.spring,
				integration_type: group.integration_type,
				gravity_power: group.gravity_power,
				gravity_falloff: group.gravity_falloff,
				immobile: group.immobile,
				immobile_type: group.immobile_type,
				gravity_dir: group.gravity_dir,
				drag_force: group.drag_force,
				center_node: group.center_node,
				hit_radius: group.hit_radius,
			},
			chain: UnaDynamicsChain {
				bone_node_indices: &group.bone_node_indices,
				interaction_start_index: group.interaction_chain_start_index.min(group.bone_node_indices.len()),
				first_anchor_radius: group.first_anchor_radius,
				hit_radius_samples: &group.hit_radius_samples,
				stiffness_samples: &group.stiffness_samples,
				pull_samples: &group.pull_samples,
				spring_samples: &group.spring_samples,
				gravity_power_samples: &group.gravity_power_samples,
				gravity_falloff_samples: &group.gravity_falloff_samples,
				immobile_samples: &group.immobile_samples,
				max_angle_x_samples: &group.max_angle_x_samples,
				max_angle_z_samples: &group.max_angle_z_samples,
			},
			writeback_mode: group.writeback_mode,
			limit: group.limit.as_ref(),
			interaction: group.interaction.as_ref(),
		}
	}
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaDynamicsLimit {
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub limit_type: String,
	#[serde(default)]
	pub limit_rotation: [f32; 3],
	#[serde(default)]
	pub max_angle_x: f32,
	#[serde(default)]
	pub max_angle_z: f32,
	#[serde(default)]
	pub max_stretch: f32,
	#[serde(default)]
	pub max_squish: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub stretch_motion: Option<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub max_stretch_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub max_squish_samples: Vec<f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub stretch_motion_samples: Vec<f32>,
	/// PhysBone の Limit Rotation を関節ごとに持つ (骨の座標系、XYZ、度)。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub limit_rotation_samples: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaDynamicsInteraction {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub allow_grabbing: Option<bool>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub allow_posing: Option<bool>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub parameter: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaDynamicsContactKind {
	Sender,
	Receiver,
	#[default]
	Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaDynamicsColliderShape {
	Sphere,
	Capsule,
	Plane,
	#[default]
	Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaDynamicsCollider {
	#[serde(default, skip_serializing_if = "UnaDynamicsSourceKind::is_default")]
	pub source_kind: UnaDynamicsSourceKind,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub source_id: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub collider_path: String,
	pub node: usize,
	#[serde(default)]
	pub shape: UnaDynamicsColliderShape,
	#[serde(default)]
	pub radius: f32,
	#[serde(default)]
	pub height: f32,
	#[serde(default)]
	pub position: [f32; 3],
	#[serde(default = "identity_quat_array")]
	pub rotation: [f32; 4],
	#[serde(default)]
	pub inside_bounds: bool,
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub bones_as_sphere: bool,
}

impl Default for UnaDynamicsCollider {
	fn default() -> Self {
		Self {
			source_kind: UnaDynamicsSourceKind::default(),
			source_id: String::new(),
			collider_path: String::new(),
			node: 0,
			shape: UnaDynamicsColliderShape::default(),
			radius: 0.0,
			height: 0.0,
			position: [0.0; 3],
			rotation: identity_quat_array(),
			inside_bounds: false,
			bones_as_sphere: true,
		}
	}
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaDynamicsContact {
	#[serde(default, skip_serializing_if = "UnaDynamicsSourceKind::is_default")]
	pub source_kind: UnaDynamicsSourceKind,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub source_id: String,
	pub node: usize,
	#[serde(default)]
	pub kind: UnaDynamicsContactKind,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub parameter: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub collision_tags: Vec<String>,
	#[serde(default)]
	pub shape: UnaDynamicsColliderShape,
	#[serde(default)]
	pub radius: f32,
	#[serde(default)]
	pub height: f32,
	#[serde(default)]
	pub position: [f32; 3],
	#[serde(default = "identity_quat_array")]
	pub rotation: [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaEvaluationContactParameterDeclaration {
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub owner_key: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub source_id: String,
	pub node: usize,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub parameter: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub collision_tags: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaEvaluationContactProbe {
	pub receiver_index: usize,
	pub sender_index: usize,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub receiver_source_id: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub sender_source_id: String,
	pub receiver_node: usize,
	pub sender_node: usize,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub parameter: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub matched_tags: Vec<String>,
	pub tag_match: bool,
	pub overlap: bool,
	pub would_emit: bool,
	pub distance: f32,
	pub threshold: f32,
	pub receiver_radius: f32,
	pub sender_radius: f32,
	pub receiver_shape: UnaDynamicsColliderShape,
	pub sender_shape: UnaDynamicsColliderShape,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub approximation: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaEvaluationContactParameterEmission {
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub owner_key: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub source_id: String,
	pub receiver_index: usize,
	pub receiver_node: usize,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub parameter: String,
	pub value: f32,
	pub emitted: bool,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub sender_source_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaDynamicsConstraintRef {
	#[serde(default, skip_serializing_if = "UnaDynamicsSourceKind::is_default")]
	pub source_kind: UnaDynamicsSourceKind,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub source_id: String,
	pub target_node: usize,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub source_nodes: Vec<usize>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub constraint_type: String,
	#[serde(default = "one_f32")]
	pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaDynamicsSourceKind {
	#[default]
	VrmSpringBone,
	VrcPhysBone,
	Unknown,
}

impl UnaDynamicsSourceKind {
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

fn default_spring_gravity_dir() -> [f32; 3] {
	[0.0, -1.0, 0.0]
}

fn default_spring_drag() -> f32 {
	0.4
}

fn identity_quat_array() -> [f32; 4] {
	[0.0, 0.0, 0.0, 1.0]
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaSpringBoneSettings {
	#[serde(default)]
	pub groups: Vec<UnaSpringBoneGroup>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub colliders: Vec<UnaDynamicsCollider>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub contacts: Vec<UnaDynamicsContact>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub constraint_refs: Vec<UnaDynamicsConstraintRef>,
}

pub type UnaDynamicsSettings = UnaSpringBoneSettings;

#[derive(Clone, Copy, Debug, Default)]
pub struct UnaRuntimeDynamics<'a> {
	dynamics: Option<&'a UnaDynamicsSettings>,
	runtime_state: Option<&'a UnaRuntimeState>,
}

#[derive(Debug, Default)]
pub struct UnaRuntimeDynamicsMut<'a> {
	dynamics: Option<&'a mut UnaDynamicsSettings>,
	runtime_state: Option<&'a mut UnaRuntimeState>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnaRuntimeDynamicsCounts {
	pub groups: usize,
	pub enabled_groups: usize,
	pub source_enabled_groups: usize,
	pub runtime_enabled_overrides: usize,
	pub vrm_spring_bone_groups: usize,
	pub vrc_physbone_groups: usize,
	pub unknown_groups: usize,
	pub limit_groups: usize,
	pub angle_limit_groups: usize,
	pub stretch_limit_groups: usize,
	pub grabbing_enabled_groups: usize,
	pub posing_enabled_groups: usize,
	pub colliders: usize,
	pub vrm_spring_bone_colliders: usize,
	pub vrc_physbone_colliders: usize,
	pub unknown_colliders: usize,
	pub contacts: usize,
	pub vrc_contact_senders: usize,
	pub vrc_contact_receivers: usize,
	pub contact_parameter_declarations: usize,
	pub constraint_refs: usize,
	pub vrc_constraint_refs: usize,
}

impl<'a> UnaRuntimeDynamics<'a> {
	pub fn groups(self) -> &'a [UnaDynamicsSourceGroup] {
		self.dynamics.map(|settings| settings.groups.as_slice()).unwrap_or(&[])
	}

	pub fn group(self, index: usize) -> Option<&'a UnaDynamicsSourceGroup> {
		self.groups().get(index)
	}

	pub fn dynamics_group(self, index: usize) -> Option<UnaDynamicsGroup<'a>> {
		self.group(index)
			.map(|group| UnaDynamicsGroup::from_source_group(group, self.group_enabled(group)))
	}

	pub fn dynamics_groups(self) -> impl Iterator<Item = UnaDynamicsGroup<'a>> + 'a {
		self.groups()
			.iter()
			.map(move |group| UnaDynamicsGroup::from_source_group(group, self.group_enabled(group)))
	}

	pub fn has_groups(self) -> bool {
		!self.groups().is_empty()
	}

	pub fn group_count(self) -> usize {
		self.groups().len()
	}

	pub fn enabled_group_count(self) -> usize {
		self.groups().iter().filter(|group| self.group_enabled(group)).count()
	}

	pub fn group_enabled(self, group: &UnaDynamicsSourceGroup) -> bool {
		if let Some(enabled) = self.group_enabled_override(group) {
			return enabled;
		}
		group.enabled
	}

	pub fn group_enabled_override(self, group: &UnaDynamicsSourceGroup) -> Option<bool> {
		if group.source_id.is_empty() {
			return None;
		}
		self.runtime_state
			.and_then(|state| state.dynamics_enabled_overrides.get(&group.source_id))
			.copied()
	}

	pub fn source_id_resident_in_scene(self, scene: &UnaSceneSnapshot, source_id: &str) -> bool {
		let Some(runtime_state) = self.runtime_state else {
			return true;
		};
		if runtime_state.active_asset_groups.is_empty() || scene.asset_group_ownership.is_empty() || source_id.is_empty() {
			return true;
		}
		let mut owned_by_asset_group = false;
		for group in &scene.asset_group_ownership {
			if !group.dynamics_source_ids.iter().any(|owned| owned == source_id) {
				continue;
			}
			owned_by_asset_group = true;
			if runtime_state.active_asset_groups.iter().any(|active| active == &group.group_id) {
				return true;
			}
		}
		!owned_by_asset_group
	}

	pub fn source_group_count(self, source_kind: UnaDynamicsSourceKind) -> usize {
		self.groups().iter().filter(|group| group.source_kind == source_kind).count()
	}

	pub fn collider_count(self) -> usize {
		self.colliders().count()
	}

	pub fn dynamic_bone_node_indices(self) -> impl Iterator<Item = usize> + 'a {
		self.groups().iter().flat_map(|group| group.bone_node_indices.iter().copied())
	}

	pub fn reset_node_indices(self) -> Vec<usize> {
		let mut nodes = Vec::new();
		for node in self.dynamic_bone_node_indices() {
			nodes.push(node);
		}
		for constraint_ref in self.constraint_refs() {
			nodes.push(constraint_ref.target_node);
			nodes.extend(constraint_ref.source_nodes.iter().copied());
		}
		nodes.sort_unstable();
		nodes.dedup();
		nodes
	}

	pub fn reset_node_indices_for_source_id(self, source_id: &str) -> Vec<usize> {
		if source_id.is_empty() {
			return Vec::new();
		}
		let mut nodes = Vec::new();
		for group in self.groups().iter().filter(|group| group.source_id == source_id) {
			nodes.extend(group.bone_node_indices.iter().copied());
		}
		nodes.sort_unstable();
		nodes.dedup();
		if nodes.is_empty() {
			return Vec::new();
		}
		let source_nodes = nodes.clone();
		for constraint_ref in self.constraint_refs() {
			let overlaps = source_nodes.binary_search(&constraint_ref.target_node).is_ok()
				|| constraint_ref
					.source_nodes
					.iter()
					.any(|node| source_nodes.binary_search(node).is_ok());
			if overlaps {
				nodes.push(constraint_ref.target_node);
				nodes.extend(constraint_ref.source_nodes.iter().copied());
			}
		}
		nodes.sort_unstable();
		nodes.dedup();
		nodes
	}

	pub fn colliders(self) -> impl Iterator<Item = &'a UnaDynamicsCollider> {
		self.dynamics.into_iter().flat_map(|settings| settings.colliders.iter())
	}

	pub fn contacts(self) -> impl Iterator<Item = &'a UnaDynamicsContact> {
		self.dynamics.into_iter().flat_map(|settings| settings.contacts.iter())
	}

	pub fn contact_parameter_declarations(self) -> Vec<UnaEvaluationContactParameterDeclaration> {
		self.contacts()
			.enumerate()
			.filter_map(|(index, contact)| {
				if contact.kind != UnaDynamicsContactKind::Receiver || contact.parameter.is_empty() {
					return None;
				}
				Some(UnaEvaluationContactParameterDeclaration {
					owner_key: contact_owner_key(&contact.source_id, index),
					source_id: contact.source_id.clone(),
					node: contact.node,
					parameter: contact.parameter.clone(),
					collision_tags: contact.collision_tags.clone(),
				})
			})
			.collect()
	}

	pub fn constraint_refs(self) -> impl Iterator<Item = &'a UnaDynamicsConstraintRef> {
		self.dynamics.into_iter().flat_map(|settings| settings.constraint_refs.iter())
	}

	pub fn source_collider_count(self, source_kind: UnaDynamicsSourceKind) -> usize {
		self.colliders().filter(|collider| collider.source_kind == source_kind).count()
	}

	pub fn counts(self) -> UnaRuntimeDynamicsCounts {
		let mut counts = UnaRuntimeDynamicsCounts {
			runtime_enabled_overrides: self
				.runtime_state
				.map(|state| state.dynamics_enabled_overrides.len())
				.unwrap_or_default(),
			..Default::default()
		};
		for group in self.groups() {
			counts.groups += 1;
			if group.enabled {
				counts.source_enabled_groups += 1;
			}
			if self.group_enabled(group) {
				counts.enabled_groups += 1;
			}
			if let Some(limit) = group.limit.as_ref() {
				counts.limit_groups += 1;
				if !limit.limit_type.is_empty() || limit.max_angle_x.abs() > 0.0 || limit.max_angle_z.abs() > 0.0 {
					counts.angle_limit_groups += 1;
				}
				if dynamics_limit_has_stretch_range(limit) {
					counts.stretch_limit_groups += 1;
				}
			}
			if group.interaction.as_ref().and_then(|interaction| interaction.allow_grabbing) == Some(true) {
				counts.grabbing_enabled_groups += 1;
			}
			if group.interaction.as_ref().and_then(|interaction| interaction.allow_posing) == Some(true) {
				counts.posing_enabled_groups += 1;
			}
			match group.source_kind {
				UnaDynamicsSourceKind::VrmSpringBone => counts.vrm_spring_bone_groups += 1,
				UnaDynamicsSourceKind::VrcPhysBone => counts.vrc_physbone_groups += 1,
				UnaDynamicsSourceKind::Unknown => counts.unknown_groups += 1,
			}
		}
		for collider in self.colliders() {
			counts.colliders += 1;
			match collider.source_kind {
				UnaDynamicsSourceKind::VrmSpringBone => counts.vrm_spring_bone_colliders += 1,
				UnaDynamicsSourceKind::VrcPhysBone => counts.vrc_physbone_colliders += 1,
				UnaDynamicsSourceKind::Unknown => counts.unknown_colliders += 1,
			}
		}
		for contact in self.contacts() {
			counts.contacts += 1;
			if contact.kind == UnaDynamicsContactKind::Receiver && !contact.parameter.is_empty() {
				counts.contact_parameter_declarations += 1;
			}
			if contact.source_kind == UnaDynamicsSourceKind::VrcPhysBone {
				match contact.kind {
					UnaDynamicsContactKind::Sender => counts.vrc_contact_senders += 1,
					UnaDynamicsContactKind::Receiver => counts.vrc_contact_receivers += 1,
					UnaDynamicsContactKind::Unknown => {}
				}
			}
		}
		for constraint_ref in self.constraint_refs() {
			counts.constraint_refs += 1;
			if constraint_ref.source_kind == UnaDynamicsSourceKind::VrcPhysBone {
				counts.vrc_constraint_refs += 1;
			}
		}
		counts
	}
}

fn dynamics_limit_has_positive_sample(samples: &[f32]) -> bool {
	samples.iter().any(|value| value.is_finite() && *value > 0.0)
}

fn dynamics_limit_has_stretch_range(limit: &UnaDynamicsLimit) -> bool {
	(limit.max_stretch.is_finite() && limit.max_stretch > 0.0)
		|| (limit.max_squish.is_finite() && limit.max_squish > 0.0)
		|| dynamics_limit_has_positive_sample(&limit.max_stretch_samples)
		|| dynamics_limit_has_positive_sample(&limit.max_squish_samples)
}

fn contact_owner_key(source_id: &str, fallback_index: usize) -> String {
	if source_id.is_empty() {
		format!("contact:receiver:{fallback_index}")
	} else if source_id.starts_with("contact:") {
		source_id.to_string()
	} else {
		format!("contact:{source_id}")
	}
}

#[derive(Clone, Copy, Debug, Default)]
struct ContactProbeSphere {
	center: [f32; 3],
	radius: f32,
}

#[derive(Clone, Copy, Debug)]
enum ContactProbeShape {
	Sphere { center: [f32; 3], radius: f32 },
	Capsule { a: [f32; 3], b: [f32; 3], radius: f32 },
	BoundingSphere { center: [f32; 3], radius: f32 },
}

impl ContactProbeShape {
	fn bounding_sphere(self) -> ContactProbeSphere {
		match self {
			Self::Sphere { center, radius } | Self::BoundingSphere { center, radius } => ContactProbeSphere { center, radius },
			Self::Capsule { a, b, radius } => ContactProbeSphere {
				center: vec3_lerp(a, b, 0.5),
				radius: radius + vec3_distance(a, b) * 0.5,
			},
		}
	}
}

fn contact_probe_shape(contact: &UnaDynamicsContact, world: &[[f32; 16]]) -> Option<ContactProbeShape> {
	let matrix = world.get(contact.node).copied()?;
	let scale = mat4_max_scale(matrix);
	let radius = contact.radius.max(0.0) * scale;
	let center = mat4_transform_point3(matrix, contact.position);
	match contact.shape {
		UnaDynamicsColliderShape::Sphere => Some(ContactProbeShape::Sphere { center, radius }),
		UnaDynamicsColliderShape::Capsule => {
			let axis = quat_rotate_vec3(contact.rotation, [0.0, 1.0, 0.0]);
			let half_length = (contact.height.max(0.0) * 0.5 - contact.radius.max(0.0)).max(0.0);
			let half_vector = mat4_transform_vector3(matrix, vec3_scale(axis, half_length));
			Some(ContactProbeShape::Capsule {
				a: vec3_sub(center, half_vector),
				b: vec3_add(center, half_vector),
				radius,
			})
		}
		UnaDynamicsColliderShape::Plane => Some(ContactProbeShape::BoundingSphere {
			center,
			radius: contact_probe_local_radius(contact) * scale,
		}),
		UnaDynamicsColliderShape::Unknown => Some(ContactProbeShape::BoundingSphere {
			center,
			radius: contact_probe_local_radius(contact) * scale,
		}),
	}
}

fn contact_probe_local_radius(contact: &UnaDynamicsContact) -> f32 {
	let radius = contact.radius.max(0.0);
	match contact.shape {
		UnaDynamicsColliderShape::Capsule => radius + contact.height.max(0.0) * 0.5,
		UnaDynamicsColliderShape::Plane => radius.max(contact.height.max(0.0) * 0.5),
		UnaDynamicsColliderShape::Sphere | UnaDynamicsColliderShape::Unknown => radius,
	}
}

fn contact_probe_overlap(
	receiver: ContactProbeShape,
	sender: ContactProbeShape,
) -> (bool, f32, f32, ContactProbeSphere, ContactProbeSphere, String) {
	let receiver_sphere = receiver.bounding_sphere();
	let sender_sphere = sender.bounding_sphere();
	let (distance, threshold, approximation) = match (receiver, sender) {
		(ContactProbeShape::Sphere { center: a, radius: ar }, ContactProbeShape::Sphere { center: b, radius: br }) => {
			(vec3_distance(a, b), ar + br, "sphere")
		}
		(
			ContactProbeShape::Sphere { center, radius },
			ContactProbeShape::Capsule {
				a,
				b,
				radius: capsule_radius,
			},
		)
		| (
			ContactProbeShape::Capsule {
				a,
				b,
				radius: capsule_radius,
			},
			ContactProbeShape::Sphere { center, radius },
		) => (
			vec3_distance(center, closest_on_segment_array(center, a, b)),
			radius + capsule_radius,
			"sphere_capsule",
		),
		(ContactProbeShape::Capsule { a: a0, b: a1, radius: ar }, ContactProbeShape::Capsule { a: b0, b: b1, radius: br }) => {
			(segment_segment_distance(a0, a1, b0, b1), ar + br, "capsule")
		}
		_ => (
			vec3_distance(receiver_sphere.center, sender_sphere.center),
			receiver_sphere.radius + sender_sphere.radius,
			"bounding_sphere",
		),
	};
	(
		distance <= threshold,
		distance,
		threshold,
		receiver_sphere,
		sender_sphere,
		approximation.to_string(),
	)
}

fn quat_rotate_vec3(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
	let qv = [q[0], q[1], q[2]];
	let uv = vec3_cross(qv, v);
	let uuv = vec3_cross(qv, uv);
	vec3_add(v, vec3_add(vec3_scale(uv, 2.0 * q[3]), vec3_scale(uuv, 2.0)))
}

fn closest_on_segment_array(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
	let ab = vec3_sub(b, a);
	let denom = vec3_len_sq(ab);
	if denom <= 1e-12 {
		return a;
	}
	let t = (vec3_dot(vec3_sub(p, a), ab) / denom).clamp(0.0, 1.0);
	vec3_add(a, vec3_scale(ab, t))
}

fn segment_segment_distance(a0: [f32; 3], a1: [f32; 3], b0: [f32; 3], b1: [f32; 3]) -> f32 {
	let u = vec3_sub(a1, a0);
	let v = vec3_sub(b1, b0);
	let w = vec3_sub(a0, b0);
	let a = vec3_dot(u, u);
	let b = vec3_dot(u, v);
	let c = vec3_dot(v, v);
	let d = vec3_dot(u, w);
	let e = vec3_dot(v, w);
	let denom = a * c - b * b;
	let mut s_numer;
	let mut s_denom = denom;
	let mut t_numer;
	let mut t_denom = denom;
	if denom < 1e-12 {
		s_numer = 0.0;
		s_denom = 1.0;
		t_numer = e;
		t_denom = c;
	} else {
		s_numer = b * e - c * d;
		t_numer = a * e - b * d;
		if s_numer < 0.0 {
			s_numer = 0.0;
			t_numer = e;
			t_denom = c;
		} else if s_numer > s_denom {
			s_numer = s_denom;
			t_numer = e + b;
			t_denom = c;
		}
	}
	if t_numer < 0.0 {
		t_numer = 0.0;
		if -d < 0.0 {
			s_numer = 0.0;
		} else if -d > a {
			s_numer = s_denom;
		} else {
			s_numer = -d;
			s_denom = a;
		}
	} else if t_numer > t_denom {
		t_numer = t_denom;
		if -d + b < 0.0 {
			s_numer = 0.0;
		} else if -d + b > a {
			s_numer = s_denom;
		} else {
			s_numer = -d + b;
			s_denom = a;
		}
	}
	let sc = if s_numer.abs() < 1e-12 { 0.0 } else { s_numer / s_denom };
	let tc = if t_numer.abs() < 1e-12 { 0.0 } else { t_numer / t_denom };
	vec3_len(vec3_add(w, vec3_sub(vec3_scale(u, sc), vec3_scale(v, tc))))
}

fn contact_matched_tags(receiver_tags: &[String], sender_tags: &[String]) -> Vec<String> {
	let mut sender = sender_tags.iter().map(String::as_str).collect::<Vec<_>>();
	sender.sort_unstable();
	sender.dedup();
	let mut matched = receiver_tags
		.iter()
		.filter(|tag| sender.binary_search(&tag.as_str()).is_ok())
		.cloned()
		.collect::<Vec<_>>();
	matched.sort_unstable();
	matched.dedup();
	matched
}

fn contact_tags_match(receiver_tags: &[String], sender_tags: &[String]) -> bool {
	receiver_tags
		.iter()
		.any(|receiver_tag| sender_tags.iter().any(|sender_tag| sender_tag == receiver_tag))
}

fn scene_world_matrices(scene: &UnaSceneSnapshot) -> Vec<[f32; 16]> {
	fn visit(scene: &UnaSceneSnapshot, idx: usize, parent: [f32; 16], world: &mut [[f32; 16]], seen: &mut [bool]) {
		let Some(node) = scene.nodes.get(idx) else { return };
		if idx >= world.len() {
			return;
		}
		let current = mat4_mul(parent, node.transform);
		world[idx] = current;
		seen[idx] = true;
		for &child in &node.children {
			visit(scene, child, current, world, seen);
		}
	}

	let mut world = vec![identity_mat4(); scene.nodes.len().max(1)];
	let mut seen = vec![false; scene.nodes.len().max(1)];
	for &root in scene.resolved_roots().iter() {
		visit(scene, root, identity_mat4(), &mut world, &mut seen);
	}
	for index in 0..scene.nodes.len() {
		if !seen[index] {
			visit(scene, index, identity_mat4(), &mut world, &mut seen);
		}
	}
	world
}

fn identity_mat4() -> [f32; 16] {
	[
		1.0, 0.0, 0.0, 0.0, //
		0.0, 1.0, 0.0, 0.0, //
		0.0, 0.0, 1.0, 0.0, //
		0.0, 0.0, 0.0, 1.0,
	]
}

fn mat4_mul(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
	let mut out = [0.0; 16];
	for col in 0..4 {
		for row in 0..4 {
			out[col * 4 + row] =
				a[row] * b[col * 4] + a[4 + row] * b[col * 4 + 1] + a[8 + row] * b[col * 4 + 2] + a[12 + row] * b[col * 4 + 3];
		}
	}
	out
}

fn mat4_transform_point3(m: [f32; 16], p: [f32; 3]) -> [f32; 3] {
	[
		m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
		m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
		m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
	]
}

fn mat4_transform_vector3(m: [f32; 16], v: [f32; 3]) -> [f32; 3] {
	[
		m[0] * v[0] + m[4] * v[1] + m[8] * v[2],
		m[1] * v[0] + m[5] * v[1] + m[9] * v[2],
		m[2] * v[0] + m[6] * v[1] + m[10] * v[2],
	]
}

fn mat4_max_scale(m: [f32; 16]) -> f32 {
	let sx = vec3_len([m[0], m[1], m[2]]);
	let sy = vec3_len([m[4], m[5], m[6]]);
	let sz = vec3_len([m[8], m[9], m[10]]);
	sx.max(sy).max(sz).max(0.0)
}

fn vec3_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
	vec3_len([a[0] - b[0], a[1] - b[1], a[2] - b[2]])
}

fn vec3_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
	[a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn vec3_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
	[a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vec3_scale(v: [f32; 3], scale: f32) -> [f32; 3] {
	[v[0] * scale, v[1] * scale, v[2] * scale]
}

fn vec3_lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
	vec3_add(a, vec3_scale(vec3_sub(b, a), t))
}

fn vec3_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
	a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec3_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
	[a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn vec3_len_sq(v: [f32; 3]) -> f32 {
	vec3_dot(v, v)
}

fn vec3_len(v: [f32; 3]) -> f32 {
	(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

impl<'a> UnaRuntimeDynamicsMut<'a> {
	pub fn as_readonly(&self) -> UnaRuntimeDynamics<'_> {
		UnaRuntimeDynamics {
			dynamics: self.dynamics.as_deref(),
			runtime_state: self.runtime_state.as_deref(),
		}
	}

	pub fn groups_mut(&mut self) -> &mut [UnaDynamicsSourceGroup] {
		self.dynamics
			.as_deref_mut()
			.map(|settings| settings.groups.as_mut_slice())
			.unwrap_or(&mut [])
	}

	pub fn reset_enabled(&mut self) {
		if let Some(runtime_state) = self.runtime_state.as_deref_mut() {
			runtime_state.dynamics_enabled_overrides.clear();
		}
	}

	pub fn set_group_enabled_by_source_id(&mut self, source_id: &str, enabled: bool) -> bool {
		if source_id.is_empty() {
			return false;
		}
		let matches = self.groups_mut().iter().any(|group| group.source_id == source_id);
		if matches {
			if let Some(runtime_state) = self.runtime_state.as_deref_mut() {
				runtime_state.dynamics_enabled_overrides.insert(source_id.to_string(), enabled);
			}
		}
		matches
	}

	pub fn set_all_groups_enabled(&mut self, enabled: bool) -> usize {
		let mut source_ids = self
			.groups_mut()
			.iter()
			.filter_map(|group| (!group.source_id.is_empty()).then_some(group.source_id.clone()))
			.collect::<Vec<_>>();
		sort_dedup(&mut source_ids);
		let count = source_ids.len();
		if count > 0 {
			if let Some(runtime_state) = self.runtime_state.as_deref_mut() {
				for source_id in source_ids {
					runtime_state.dynamics_enabled_overrides.insert(source_id, enabled);
				}
			}
		}
		count
	}
}

impl UnaSpringBoneSettings {
	pub fn runtime_dynamics(&self) -> UnaRuntimeDynamics<'_> {
		UnaRuntimeDynamics {
			dynamics: Some(self),
			runtime_state: None,
		}
	}
}

/// glTF メッシュ default + 表情プリセットから、当該 primitive のモーフウェイトを合成する。
pub fn morph_weights_for_primitive(
	mesh_bufs: &UnaMeshBuffers,
	catalog: Option<&UnaExpressionCatalog>,
	w_expr: Option<&UnaExpressionWeights>,
	mesh_index: usize,
	primitive_index: usize,
) -> Vec<f32> {
	let n = mesh_bufs.morph_targets.len();
	if n == 0 {
		return Vec::new();
	}
	let mut w = Vec::with_capacity(n);
	w.extend(mesh_bufs.default_morph_weights.iter().take(n).copied());
	w.resize(n, 0.0);
	let Some(cat) = catalog else { return w };
	let Some(ew) = w_expr else { return w };
	let mut preset_weights = cat
		.presets
		.iter()
		.map(|preset| ew.preset_weights.get(&preset.name).copied().unwrap_or(0.0))
		.collect::<Vec<_>>();
	if let Some(rules) = UnaExpressionRules::new(cat) {
		rules.apply(&mut preset_weights);
	}
	for (preset, pw) in cat.presets.iter().zip(preset_weights) {
		if pw == 0.0 {
			continue;
		}
		for b in &preset.binds {
			if b.mesh_index != mesh_index || b.primitive_index != primitive_index {
				continue;
			}
			let Some(slot) = w.get_mut(b.morph_target_index) else {
				continue;
			};
			*slot = (*slot + pw * b.weight_scale).clamp(0.0, 1.0);
		}
	}
	w
}

/// UNA ドキュメント。`scene` はインポート済みシーンのスナップショット（スキーマは段階的に拡張）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaDocument {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub scene: Option<UnaSceneSnapshot>,
	/// `.unavatar` / glTF `extensions.UN_avatar` の正本。v2 では wardrobe / VRC 由来 metadata の入口になる。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub unavatar: Option<UnaUnavatarExtension>,
	/// VRM 0.x / VRM 1.0 拡張ブロック（インポート時のみ）。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub vrm: Option<UnaVrmExtension>,
	/// Humanoid ボーン → glTF ノードインデックス（リターゲット用・VRM 等が設定）。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub humanoid_profile: Option<HumanoidProfile>,
	/// VRM 式→モーフバインド（表示・VMC 先の参照用）。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub expression_catalog: Option<UnaExpressionCatalog>,
	/// 式プリセットの現在ウェイト。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub expression_weights: Option<UnaExpressionWeights>,
	/// VRC Expression Menu / shortcut / supervisor / animation 由来の軽量 runtime action model。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub runtime_actions: Option<UnaRuntimeActionSet>,
	/// Hot switch / action evaluation after source import. This is not persisted source data.
	#[serde(default, skip_serializing_if = "UnaRuntimeState::is_default")]
	pub runtime_state: UnaRuntimeState,
	/// Source-normalized UNDynamics data. Serialized as the historical
	/// `spring_bones` field for existing `.unavatar` compatibility.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub spring_bones: Option<UnaSpringBoneSettings>,
}

impl UnaRuntimeState {
	pub fn is_default(&self) -> bool {
		self == &Self::default()
	}
}

impl UnaDocument {
	pub fn dynamics(&self) -> Option<&UnaDynamicsSettings> {
		self.spring_bones.as_ref()
	}

	pub fn dynamics_mut(&mut self) -> Option<&mut UnaDynamicsSettings> {
		self.spring_bones.as_mut()
	}

	pub fn set_dynamics(&mut self, dynamics: Option<UnaDynamicsSettings>) {
		self.spring_bones = dynamics;
	}

	pub fn runtime_model(&self) -> UnaRuntimeModel<'_> {
		UnaRuntimeModel { document: self }
	}

	pub fn runtime_model_mut(&mut self) -> UnaRuntimeModelMut<'_> {
		UnaRuntimeModelMut { document: self }
	}

	pub fn runtime_scene_and_dynamics_mut(&mut self) -> Option<UnaRuntimeSceneDynamicsMut<'_>> {
		self.runtime_model_mut().scene_and_dynamics_mut()
	}

	pub fn scoped_asset_selection(&self) -> UnaSceneScopedAssetSelection {
		self.runtime_model().scoped_asset_selection()
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaRuntimeSourceKind {
	#[default]
	GltfLike,
	Vrm0,
	Vrm1,
	Unavatar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaHumanoidRuntimeBasis {
	#[default]
	Vrm0,
	Vrm1,
	UnavatarUnity,
	Native,
}

/// Runtime-facing normalized model view. This is intentionally a borrowed adapter
/// while the runtime model boundary is being introduced; format-specific import data
/// remains in [`UnaDocument`], but renderer/skeleton code can start depending on this
/// view instead of branching directly on source extensions.
#[derive(Clone, Copy, Debug)]
pub struct UnaRuntimeModel<'a> {
	document: &'a UnaDocument,
}

#[derive(Debug)]
pub struct UnaRuntimeModelMut<'a> {
	document: &'a mut UnaDocument,
}

#[derive(Clone, Copy, Debug)]
pub struct UnaRuntimeRetargetInputs<'a> {
	pub humanoid_basis: UnaHumanoidRuntimeBasis,
	pub profile: Option<&'a HumanoidProfile>,
	pub scene: Option<&'a UnaSceneSnapshot>,
	pub expression_catalog: Option<&'a UnaExpressionCatalog>,
	pub blink_shape: Option<&'a str>,
	pub mouth_open_shape: Option<&'a str>,
}

fn descriptor_face_shape<'a>(doc: &'a UnaDocument, key: &str) -> Option<&'a str> {
	let binding = doc.unavatar.as_ref()?.source.get("faceInputs")?.get(key)?;
	let name = binding.get("shape")?.as_str()?;
	let path = binding.get("path")?.as_str()?;
	let scene = doc.scene.as_ref()?;
	let [root] = scene.roots.as_slice() else { return None };
	let mut node = scene.nodes.get(*root)?;
	if !path.is_empty() {
		for part in path.split('/') {
			let mut found = node
				.children
				.iter()
				.filter_map(|&i| scene.nodes.get(i))
				.filter(|n| n.name.as_deref() == Some(part));
			node = found.next()?;
			if found.next().is_some() {
				return None;
			}
		}
	}
	let mesh = node.mesh?;
	let preset = doc.expression_catalog.as_ref()?.presets.iter().find(|p| p.name == name)?;
	// Global morph names can also belong to clothing. Never drive an ambiguous binding.
	(!preset.binds.is_empty() && preset.binds.iter().all(|b| b.mesh_index == mesh)).then_some(name)
}

#[derive(Clone, Copy, Debug)]
pub struct UnaRuntimeSceneDynamics<'a> {
	pub scene: &'a UnaSceneSnapshot,
	pub humanoid_profile: Option<&'a HumanoidProfile>,
	pub dynamics: UnaRuntimeDynamics<'a>,
}

pub const UNA_PHYSBONE_PARAMETER_SUFFIXES: &[&str] = &[
	"_IsGrabbed",
	"_Angle",
	"_Stretch",
	"_IsPosed",
	"_Squish",
	"_Hit",
	"_Ratio",
	"_Distance",
];

fn add_runtime_parameter_definition_source(
	definitions: &mut BTreeMap<String, UnaRuntimeParameterDefinition>,
	name: &str,
	owner_key: &str,
	source_kind: &str,
	value_sample: Option<f32>,
	transient: bool,
) {
	if name.is_empty() {
		return;
	}
	let definition = definitions
		.entry(name.to_string())
		.or_insert_with(|| UnaRuntimeParameterDefinition {
			name: name.to_string(),
			..Default::default()
		});
	if !owner_key.is_empty() && !definition.owner_keys.iter().any(|existing| existing == owner_key) {
		definition.owner_keys.push(owner_key.to_string());
	}
	if !source_kind.is_empty() && !definition.source_kinds.iter().any(|existing| existing == source_kind) {
		definition.source_kinds.push(source_kind.to_string());
	}
	if let Some(value) = value_sample {
		if value.is_finite()
			&& !definition
				.value_samples
				.iter()
				.any(|existing| (*existing - value).abs() <= f32::EPSILON)
		{
			definition.value_samples.push(value);
		}
	}
	definition.transient |= transient;
}

fn add_modular_avatar_parameter_definition(
	definitions: &mut BTreeMap<String, UnaRuntimeParameterDefinition>,
	component_index: usize,
	parameter: &Value,
) {
	if modular_avatar_parameter_is_prefix(parameter) {
		return;
	}
	let Some(name) = modular_avatar_parameter_name(parameter) else {
		return;
	};
	let owner_key = format!("modular_avatar_parameter:{component_index}:{name}");
	add_runtime_parameter_definition_source(definitions, name, &owner_key, "modular_avatar_parameter", None, false);
	let Some(definition) = definitions.get_mut(name) else {
		return;
	};
	definition.remap_to = parameter
		.get("remapTo")
		.or_else(|| parameter.get("remap_to"))
		.and_then(Value::as_str)
		.filter(|value| !value.is_empty())
		.map(str::to_string)
		.or(definition.remap_to.take());
	definition.sync_type = Some(modular_avatar_parameter_sync_type(parameter));
	let has_explicit_default_value = json_bool(
		parameter
			.get("hasExplicitDefaultValue")
			.or_else(|| parameter.get("has_explicit_default_value")),
	);
	definition.has_explicit_default_value |= has_explicit_default_value;
	if let Some(default_value) = modular_avatar_parameter_default_value(parameter) {
		definition.default_value = Some(default_value);
		if !definition
			.value_samples
			.iter()
			.any(|existing| (*existing - default_value).abs() <= f32::EPSILON)
		{
			definition.value_samples.push(default_value);
		}
	}
	definition.override_animator_defaults |= modular_avatar_parameter_override_animator_defaults(parameter);
	definition.local_only = Some(
		json_bool(parameter.get("localOnly").or_else(|| parameter.get("local_only")))
			|| modular_avatar_parameter_sync_type(parameter) == "NotSynced",
	);
	definition.saved = Some(json_bool(parameter.get("saved")));
	definition.internal_parameter |= json_bool(parameter.get("internalParameter").or_else(|| parameter.get("internal_parameter")));
}

fn modular_avatar_parameter_name(parameter: &Value) -> Option<&str> {
	parameter
		.get("nameOrPrefix")
		.or_else(|| parameter.get("name_or_prefix"))
		.or_else(|| parameter.get("name"))
		.and_then(Value::as_str)
		.filter(|value| !value.is_empty())
}

fn modular_avatar_parameter_sync_type(parameter: &Value) -> String {
	parameter
		.get("syncType")
		.or_else(|| parameter.get("sync_type"))
		.and_then(Value::as_str)
		.filter(|value| !value.is_empty())
		.unwrap_or("NotSynced")
		.to_string()
}

fn modular_avatar_parameter_default_value(parameter: &Value) -> Option<f32> {
	modular_avatar_parameter_has_default_value(parameter).then(|| modular_avatar_parameter_raw_default_value(parameter))
}

fn modular_avatar_parameter_raw_default_value(parameter: &Value) -> f32 {
	parameter
		.get("defaultValue")
		.or_else(|| parameter.get("default_value"))
		.and_then(json_number_f32)
		.unwrap_or(0.0)
}

fn modular_avatar_parameter_has_default_value(parameter: &Value) -> bool {
	const MODULAR_AVATAR_PARAMETER_VALUE_EPSILON: f32 = 0.000001;
	let has_explicit_default_value = json_bool(
		parameter
			.get("hasExplicitDefaultValue")
			.or_else(|| parameter.get("has_explicit_default_value")),
	);
	has_explicit_default_value || modular_avatar_parameter_raw_default_value(parameter).abs() > MODULAR_AVATAR_PARAMETER_VALUE_EPSILON
}

fn modular_avatar_parameter_override_animator_defaults(parameter: &Value) -> bool {
	json_bool(
		parameter
			.get("overrideAnimatorDefaults")
			.or_else(|| parameter.get("m_overrideAnimatorDefaults"))
			.or_else(|| parameter.get("override_animator_defaults")),
	) || modular_avatar_parameter_sync_type(parameter) == "NotSynced" && modular_avatar_parameter_has_default_value(parameter)
}

fn modular_avatar_parameter_is_prefix(parameter: &Value) -> bool {
	json_bool(parameter.get("isPrefix").or_else(|| parameter.get("is_prefix")))
}

fn modular_avatar_parameter_values(component: &Value) -> impl Iterator<Item = &Value> {
	component
		.get("fields")
		.and_then(|fields| fields.get("parameters"))
		.or_else(|| component.get("parameters"))
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
}

fn json_bool(value: Option<&Value>) -> bool {
	value.and_then(Value::as_bool).unwrap_or(false)
}

fn json_number_f32(value: &Value) -> Option<f32> {
	match value {
		Value::Number(number) => number.as_f64().map(|value| value as f32),
		Value::String(value) => value.parse::<f32>().ok(),
		_ => None,
	}
}

impl<'a> UnaRuntimeSceneDynamics<'a> {
	pub fn contact_probes(self) -> Vec<UnaEvaluationContactProbe> {
		let world = scene_world_matrices(self.scene);
		let contacts = self.dynamics.contacts().collect::<Vec<_>>();
		let mut probes = Vec::new();
		for (receiver_index, receiver) in contacts.iter().enumerate() {
			if receiver.kind != UnaDynamicsContactKind::Receiver || receiver.parameter.is_empty() {
				continue;
			}
			let Some(receiver_shape) = contact_probe_shape(receiver, &world) else {
				continue;
			};
			for (sender_index, sender) in contacts.iter().enumerate() {
				if sender.kind != UnaDynamicsContactKind::Sender {
					continue;
				}
				let Some(sender_shape) = contact_probe_shape(sender, &world) else {
					continue;
				};
				let matched_tags = contact_matched_tags(&receiver.collision_tags, &sender.collision_tags);
				let tag_match = !matched_tags.is_empty();
				let (overlap, distance, threshold, receiver_sphere, sender_sphere, approximation) =
					contact_probe_overlap(receiver_shape, sender_shape);
				probes.push(UnaEvaluationContactProbe {
					receiver_index,
					sender_index,
					receiver_source_id: receiver.source_id.clone(),
					sender_source_id: sender.source_id.clone(),
					receiver_node: receiver.node,
					sender_node: sender.node,
					parameter: receiver.parameter.clone(),
					matched_tags,
					tag_match,
					overlap,
					would_emit: tag_match && overlap,
					distance,
					threshold,
					receiver_radius: receiver_sphere.radius,
					sender_radius: sender_sphere.radius,
					receiver_shape: receiver.shape.clone(),
					sender_shape: sender.shape.clone(),
					approximation,
				});
			}
		}
		probes
	}

	pub fn contact_parameter_emissions(self) -> Vec<UnaEvaluationContactParameterEmission> {
		let contacts = self.dynamics.contacts().collect::<Vec<_>>();
		let world = scene_world_matrices(self.scene);
		let senders = contacts
			.iter()
			.filter_map(|sender| {
				if sender.kind != UnaDynamicsContactKind::Sender {
					return None;
				}
				Some((sender, contact_probe_shape(sender, &world)?))
			})
			.collect::<Vec<_>>();
		contacts
			.iter()
			.enumerate()
			.filter_map(|(receiver_index, receiver)| {
				if receiver.kind != UnaDynamicsContactKind::Receiver || receiver.parameter.is_empty() {
					return None;
				}
				let receiver_shape = contact_probe_shape(receiver, &world);
				let mut sender_source_ids = Vec::new();
				if let Some(receiver_shape) = receiver_shape {
					for (sender, sender_shape) in &senders {
						if !contact_tags_match(&receiver.collision_tags, &sender.collision_tags) {
							continue;
						}
						let (overlap, _, _, _, _, _) = contact_probe_overlap(receiver_shape, *sender_shape);
						if overlap {
							sender_source_ids.push(sender.source_id.clone());
						}
					}
				}
				sender_source_ids.sort_unstable();
				sender_source_ids.dedup();
				let emitted = !sender_source_ids.is_empty();
				Some(UnaEvaluationContactParameterEmission {
					owner_key: contact_owner_key(&receiver.source_id, receiver_index),
					source_id: receiver.source_id.clone(),
					receiver_index,
					receiver_node: receiver.node,
					parameter: receiver.parameter.clone(),
					value: if emitted { 1.0 } else { 0.0 },
					emitted,
					sender_source_ids,
				})
			})
			.collect()
	}

	pub fn contact_parameter_values(self) -> BTreeMap<String, f32> {
		self.contact_parameter_value_pairs().into_iter().collect()
	}

	pub fn contact_parameter_value_pairs(self) -> Vec<(String, f32)> {
		let world = scene_world_matrices(self.scene);
		let senders = self
			.dynamics
			.contacts()
			.filter_map(|sender| {
				if sender.kind != UnaDynamicsContactKind::Sender {
					return None;
				}
				Some((sender, contact_probe_shape(sender, &world)?))
			})
			.collect::<Vec<_>>();
		let mut values = Vec::<(String, f32)>::new();
		for receiver in self.dynamics.contacts() {
			if receiver.kind != UnaDynamicsContactKind::Receiver || receiver.parameter.is_empty() {
				continue;
			}
			let mut emitted = false;
			if let Some(receiver_shape) = contact_probe_shape(receiver, &world) {
				for (sender, sender_shape) in &senders {
					if !contact_tags_match(&receiver.collision_tags, &sender.collision_tags) {
						continue;
					}
					let (overlap, _, _, _, _, _) = contact_probe_overlap(receiver_shape, *sender_shape);
					if overlap {
						emitted = true;
						break;
					}
				}
			}
			let next_value = if emitted { 1.0 } else { 0.0 };
			if let Some((_, value)) = values.iter_mut().find(|(name, _)| name == &receiver.parameter) {
				*value = value.max(next_value);
			} else {
				values.push((receiver.parameter.clone(), next_value));
			}
		}
		values
	}
}

#[derive(Clone, Copy, Debug)]
pub struct UnaRuntimeSceneExpressions<'a> {
	pub scene: &'a UnaSceneSnapshot,
	pub expression_catalog: Option<&'a UnaExpressionCatalog>,
}

#[derive(Debug)]
pub struct UnaRuntimeSceneDynamicsMut<'a> {
	pub scene: &'a mut UnaSceneSnapshot,
	pub dynamics: UnaRuntimeDynamicsMut<'a>,
}

impl<'a> UnaRuntimeModel<'a> {
	pub fn source_kind(self) -> UnaRuntimeSourceKind {
		if self.document.unavatar.is_some() {
			return UnaRuntimeSourceKind::Unavatar;
		}
		if let Some(vrm) = self.document.vrm.as_ref() {
			return if vrm.is_vrm0() {
				UnaRuntimeSourceKind::Vrm0
			} else {
				UnaRuntimeSourceKind::Vrm1
			};
		}
		UnaRuntimeSourceKind::GltfLike
	}

	pub fn humanoid_basis(self) -> UnaHumanoidRuntimeBasis {
		match self.source_kind() {
			// .unavatar is exported from Unity as glTF-space local TRS:
			// position = (-x, y, z), rotation = (x, -y, -z, w).
			UnaRuntimeSourceKind::Unavatar => UnaHumanoidRuntimeBasis::UnavatarUnity,
			UnaRuntimeSourceKind::Vrm1 => UnaHumanoidRuntimeBasis::Vrm1,
			UnaRuntimeSourceKind::Vrm0 | UnaRuntimeSourceKind::GltfLike => UnaHumanoidRuntimeBasis::Vrm0,
		}
	}

	pub fn scene(self) -> Option<&'a UnaSceneSnapshot> {
		self.document.scene.as_ref()
	}

	pub fn scene_nodes(self) -> Option<&'a [UnaSceneNode]> {
		self.scene().map(|scene| scene.nodes.as_slice())
	}

	pub fn humanoid_profile(self) -> Option<&'a HumanoidProfile> {
		self.document.humanoid_profile.as_ref()
	}

	pub fn has_humanoid_scene(self) -> bool {
		self.humanoid_profile().is_some() && self.scene().is_some()
	}

	pub fn scene_profile_dynamics(self) -> Option<UnaRuntimeSceneDynamics<'a>> {
		Some(UnaRuntimeSceneDynamics {
			scene: self.scene()?,
			humanoid_profile: self.humanoid_profile(),
			dynamics: self.dynamics(),
		})
	}

	pub fn expression_catalog(self) -> Option<&'a UnaExpressionCatalog> {
		self.document.expression_catalog.as_ref()
	}

	pub fn expression_weights(self) -> Option<&'a UnaExpressionWeights> {
		self.document.expression_weights.as_ref()
	}

	pub fn runtime_actions(self) -> Option<&'a UnaRuntimeActionSet> {
		self.document.runtime_actions.as_ref()
	}

	pub fn runtime_state(self) -> &'a UnaRuntimeState {
		&self.document.runtime_state
	}

	pub fn contact_parameter_emission_enabled(self) -> bool {
		self.document
			.unavatar
			.as_ref()
			.is_some_and(UnaUnavatarExtension::contact_parameter_emission_enabled)
	}

	pub fn resolver_cache_key(self) -> UnaRuntimeResolverCacheKey {
		UnaRuntimeResolverCacheKey::from_document(self.document)
	}

	pub fn active_wardrobe_set(self) -> Option<&'a str> {
		self.runtime_state().active_wardrobe_set.as_deref()
	}

	pub fn active_asset_groups(self) -> &'a [String] {
		&self.runtime_state().active_asset_groups
	}

	pub fn scoped_asset_selection(self) -> UnaSceneScopedAssetSelection {
		let active_asset_groups = self.active_asset_groups();
		if active_asset_groups.is_empty() {
			return UnaSceneScopedAssetSelection::default();
		}
		let Some(scene) = self.scene() else {
			return UnaSceneScopedAssetSelection {
				missing_active_asset_groups: active_asset_groups.to_vec(),
				..Default::default()
			};
		};
		scene.scoped_asset_selection(active_asset_groups)
	}

	pub fn last_action_id(self) -> Option<&'a str> {
		self.runtime_state().last_action_id.as_deref()
	}

	pub fn runtime_parameter_values(self) -> &'a BTreeMap<String, f32> {
		&self.runtime_state().parameter_values
	}

	pub fn runtime_parameter_initial_values(self) -> BTreeMap<String, f32> {
		self.runtime_parameter_definitions()
			.into_iter()
			.filter_map(|definition| Some((definition.name, definition.default_value?)))
			.collect()
	}

	pub fn runtime_parameter_definitions(self) -> Vec<UnaRuntimeParameterDefinition> {
		let mut definitions = BTreeMap::<String, UnaRuntimeParameterDefinition>::new();
		if let Some(actions) = self.runtime_actions() {
			for action in &actions.actions {
				let owner_key = runtime_action_owner_key(&action.id);
				for trigger in &action.triggers {
					if let UnaRuntimeActionTrigger::ParameterValue { name, value } = trigger {
						add_runtime_parameter_definition_source(&mut definitions, name, &owner_key, "action_trigger", Some(*value), false);
					}
				}
				for condition in &action.conditions {
					if let Some(name) = condition.parameter_name.as_deref() {
						add_runtime_parameter_definition_source(
							&mut definitions,
							name,
							&owner_key,
							"action_condition",
							condition.parameter_value,
							false,
						);
					}
				}
			}
		}
		if let Some(unavatar) = self.document.unavatar.as_ref() {
			let components = unavatar_modular_avatar_components_slice(&unavatar.source);
			for (component_index, component) in components.iter().enumerate() {
				let short_type = component.get("shortType").and_then(Value::as_str).unwrap_or_default();
				if short_type != "ModularAvatarParameters" {
					continue;
				}
				for parameter in modular_avatar_parameter_values(component) {
					add_modular_avatar_parameter_definition(&mut definitions, component_index, parameter);
				}
			}
		}
		for declaration in self.dynamics().contact_parameter_declarations() {
			add_runtime_parameter_definition_source(
				&mut definitions,
				&declaration.parameter,
				&declaration.owner_key,
				"contact_receiver",
				Some(1.0),
				true,
			);
			add_runtime_parameter_definition_source(
				&mut definitions,
				&declaration.parameter,
				&declaration.owner_key,
				"contact_receiver",
				Some(0.0),
				true,
			);
		}
		for (group_index, group) in self.dynamics().groups().iter().enumerate() {
			let Some(interaction) = group.interaction.as_ref() else {
				continue;
			};
			if interaction.parameter.is_empty() {
				continue;
			}
			let owner_key = if group.source_id.is_empty() {
				format!("physbone_interaction:{group_index}:{}", interaction.parameter)
			} else {
				format!("physbone_interaction:{}", group.source_id)
			};
			for suffix in UNA_PHYSBONE_PARAMETER_SUFFIXES {
				add_runtime_parameter_definition_source(
					&mut definitions,
					&format!("{}{}", interaction.parameter, suffix),
					&owner_key,
					"physbone_interaction",
					None,
					true,
				);
			}
		}
		for (name, value) in self.runtime_parameter_values() {
			add_runtime_parameter_definition_source(
				&mut definitions,
				name,
				&format!("parameter:{name}"),
				"runtime_state",
				Some(*value),
				false,
			);
		}
		for definition in definitions.values_mut() {
			definition.current_value = self.runtime_parameter_values().get(&definition.name).copied();
			definition.owner_keys.sort();
			definition.source_kinds.sort();
			definition.value_samples.sort_by(|left, right| left.total_cmp(right));
		}
		definitions.into_values().collect()
	}

	pub fn runtime_parameter_conflicts(self) -> Vec<UnaRuntimeParameterConflict> {
		let mut conflicts = Vec::new();
		for definition in self.runtime_parameter_definitions() {
			let has_action = definition
				.source_kinds
				.iter()
				.any(|kind| kind == "action_trigger" || kind == "action_condition");
			if !has_action {
				continue;
			}
			let has_contact = definition.source_kinds.iter().any(|kind| kind == "contact_receiver");
			let has_physbone_interaction = definition.source_kinds.iter().any(|kind| kind == "physbone_interaction");
			if has_contact {
				conflicts.push(UnaRuntimeParameterConflict {
					name: definition.name.clone(),
					reason: "contact_transient_overlaps_action_parameter".to_string(),
					owner_keys: definition.owner_keys.clone(),
					source_kinds: definition.source_kinds.clone(),
					value_samples: definition.value_samples.clone(),
				});
			}
			if has_physbone_interaction {
				conflicts.push(UnaRuntimeParameterConflict {
					name: definition.name,
					reason: "physbone_interaction_overlaps_action_parameter".to_string(),
					owner_keys: definition.owner_keys,
					source_kinds: definition.source_kinds,
					value_samples: definition.value_samples,
				});
			}
		}
		conflicts.extend(self.modular_avatar_parameter_conflicts());
		conflicts
	}

	fn modular_avatar_parameter_conflicts(self) -> Vec<UnaRuntimeParameterConflict> {
		let mut parameters = BTreeMap::<String, Vec<(String, String, Option<f32>)>>::new();
		let Some(unavatar) = self.document.unavatar.as_ref() else {
			return Vec::new();
		};
		let components = unavatar_modular_avatar_components_slice(&unavatar.source);
		for (component_index, component) in components.iter().enumerate() {
			let short_type = component.get("shortType").and_then(Value::as_str).unwrap_or_default();
			if short_type != "ModularAvatarParameters" {
				continue;
			}
			for parameter in modular_avatar_parameter_values(component) {
				if modular_avatar_parameter_is_prefix(parameter) {
					continue;
				}
				let Some(name) = modular_avatar_parameter_name(parameter) else {
					continue;
				};
				parameters.entry(name.to_string()).or_default().push((
					format!("modular_avatar_parameter:{component_index}:{name}"),
					modular_avatar_parameter_sync_type(parameter),
					modular_avatar_parameter_default_value(parameter),
				));
			}
		}
		let mut conflicts = Vec::new();
		for (name, entries) in parameters {
			let owner_keys = entries.iter().map(|(owner_key, _, _)| owner_key.clone()).collect::<Vec<_>>();
			let mut sync_types = entries
				.iter()
				.filter_map(|(_, sync_type, _)| (sync_type != "NotSynced").then_some(sync_type.clone()))
				.collect::<Vec<_>>();
			sync_types.sort_unstable();
			sync_types.dedup();
			if sync_types.len() > 1 {
				conflicts.push(UnaRuntimeParameterConflict {
					name: name.clone(),
					reason: "modular_avatar_parameter_sync_type_conflict".to_string(),
					owner_keys: owner_keys.clone(),
					source_kinds: vec!["modular_avatar_parameter".to_string()],
					value_samples: Vec::new(),
				});
			}
			let mut default_values = Vec::<f32>::new();
			for (_, _, default_value) in &entries {
				let Some(default_value) = default_value else { continue };
				if !default_values
					.iter()
					.any(|existing| (*existing - *default_value).abs() <= f32::EPSILON)
				{
					default_values.push(*default_value);
				}
			}
			if default_values.len() > 1 {
				default_values.sort_by(|left, right| left.total_cmp(right));
				conflicts.push(UnaRuntimeParameterConflict {
					name,
					reason: "modular_avatar_parameter_default_value_conflict".to_string(),
					owner_keys,
					source_kinds: vec!["modular_avatar_parameter".to_string()],
					value_samples: default_values,
				});
			}
		}
		conflicts
	}

	pub fn contact_parameter_emissions(self) -> Vec<UnaEvaluationContactParameterEmission> {
		self.scene_profile_dynamics()
			.map(UnaRuntimeSceneDynamics::contact_parameter_emissions)
			.unwrap_or_default()
	}

	pub fn restore_baselines(self) -> &'a BTreeMap<String, Vec<UnaEvaluationRestoreBaselineEntry>> {
		&self.runtime_state().restore_baselines
	}

	pub fn restore_baseline(
		self,
		owner_key: &str,
		target_kind: &UnaEvaluationTargetKind,
		target_key: &str,
	) -> Option<&'a UnaEvaluationRestoreBaselineEntry> {
		self.runtime_state()
			.restore_baselines
			.get(owner_key)?
			.iter()
			.find(|entry| &entry.target_kind == target_kind && entry.target_key == target_key)
	}

	pub fn node_visible(self, target: &UnaRuntimeNodeTarget) -> Option<bool> {
		let scene = self.document.scene.as_ref()?;
		let index = resolve_runtime_node_target(scene, target)?;
		scene.nodes.get(index).map(|node| node.visible)
	}

	pub fn material_color(self, target: &UnaRuntimeMaterialTarget, parameter: &str) -> Option<[f32; 4]> {
		let material = self.resolve_material(target)?;
		read_runtime_material_color(material, parameter)
	}

	pub fn material_scalar(self, target: &UnaRuntimeMaterialTarget, parameter: &str) -> Option<f32> {
		let material = self.resolve_material(target)?;
		read_runtime_material_scalar(material, parameter)
	}

	pub fn material_slot(self, target: &UnaRuntimeMaterialSlotTarget) -> Option<Option<usize>> {
		let scene = self.document.scene.as_ref()?;
		let node_index = resolve_runtime_node_target(scene, &target.node)?;
		let mesh_index = scene.nodes.get(node_index).and_then(|node| node.mesh)?;
		let primitive_index = target.primitive_index.unwrap_or(0);
		scene
			.meshes
			.get(mesh_index)
			.and_then(|mesh| mesh.get(primitive_index))
			.map(|primitive| primitive.material_index)
	}

	pub fn dynamics_enabled(self, source_id: &str) -> Option<bool> {
		self.dynamics()
			.dynamics_groups()
			.find(|group| group.source_id == source_id)
			.map(|group| group.effective_enabled)
	}

	pub fn runtime_action_restore_readiness(self, action: &UnaRuntimeAction) -> Vec<UnaEvaluationRestoreReadiness> {
		self.runtime_action_effects_restore_readiness(&action.id, &action.effects)
	}

	pub fn runtime_action_effects_restore_readiness(
		self,
		action_id: &str,
		effects: &[UnaRuntimeActionEffect],
	) -> Vec<UnaEvaluationRestoreReadiness> {
		effects
			.iter()
			.map(|effect| self.runtime_action_effect_restore_readiness(action_id, effect))
			.collect()
	}

	pub fn runtime_action_set_restore_readiness(self, actions: &UnaRuntimeActionSet) -> Vec<UnaEvaluationRestoreReadiness> {
		actions
			.actions
			.iter()
			.flat_map(|action| self.runtime_action_restore_readiness(action))
			.collect()
	}

	pub fn runtime_action_set_restore_baseline_candidates(
		self,
		actions: &UnaRuntimeActionSet,
	) -> Vec<UnaEvaluationRestoreBaselineCandidate> {
		self.runtime_action_set_restore_readiness(actions)
			.into_iter()
			.filter_map(|readiness| {
				if !readiness.restore_target {
					return None;
				}
				let baseline_value = readiness.current_value?;
				Some(UnaEvaluationRestoreBaselineCandidate {
					owner_key: readiness.owner_key,
					action_id: readiness.action_id,
					effect_kind: readiness.effect_kind,
					target_kind: readiness.target_kind,
					target_key: readiness.target_key,
					baseline_value,
				})
			})
			.collect()
	}

	pub fn runtime_action_restore_baseline_candidates(self, action: &UnaRuntimeAction) -> Vec<UnaEvaluationRestoreBaselineCandidate> {
		self.runtime_action_effects_restore_baseline_candidates(&action.id, &action.effects)
	}

	pub fn runtime_action_effects_restore_baseline_candidates(
		self,
		action_id: &str,
		effects: &[UnaRuntimeActionEffect],
	) -> Vec<UnaEvaluationRestoreBaselineCandidate> {
		self.runtime_action_effects_restore_readiness(action_id, effects)
			.into_iter()
			.filter_map(|readiness| {
				if !readiness.restore_target {
					return None;
				}
				let baseline_value = readiness.current_value?;
				Some(UnaEvaluationRestoreBaselineCandidate {
					owner_key: readiness.owner_key,
					action_id: readiness.action_id,
					effect_kind: readiness.effect_kind,
					target_kind: readiness.target_kind,
					target_key: readiness.target_key,
					baseline_value,
				})
			})
			.collect()
	}

	pub fn runtime_action_set_restore_baseline_capture_plan(self, actions: &UnaRuntimeActionSet) -> Vec<UnaEvaluationRestoreBaselineEntry> {
		restore_baseline_capture_plan_from_candidates(self.runtime_action_set_restore_baseline_candidates(actions))
	}

	pub fn runtime_action_restore_baseline_capture_plan(self, action: &UnaRuntimeAction) -> Vec<UnaEvaluationRestoreBaselineEntry> {
		restore_baseline_capture_plan_from_candidates(self.runtime_action_restore_baseline_candidates(action))
	}

	pub fn runtime_action_effects_restore_baseline_capture_plan(
		self,
		action_id: &str,
		effects: &[UnaRuntimeActionEffect],
	) -> Vec<UnaEvaluationRestoreBaselineEntry> {
		restore_baseline_capture_plan_from_candidates(self.runtime_action_effects_restore_baseline_candidates(action_id, effects))
	}

	pub fn runtime_action_restore_apply_plan(self, action: &UnaRuntimeAction) -> Vec<UnaEvaluationRestoreApplyEntry> {
		let condition_state = action
			.current_parameter_condition_state(self.scene(), self.runtime_parameter_values())
			.map(str::to_string);
		self.runtime_action_restore_readiness(action)
			.into_iter()
			.filter(|readiness| readiness.restore_target)
			.map(|readiness| {
				let baseline = self
					.restore_baseline(&readiness.owner_key, &readiness.target_kind, &readiness.target_key)
					.map(|entry| entry.baseline_value.clone());
				let inactive = condition_state.as_deref() == Some("inactive");
				let ready = inactive && readiness.ready;
				let reason = if inactive {
					readiness.reason.clone()
				} else {
					match condition_state.as_deref() {
						Some("active") => "action_active".to_string(),
						Some("missing_parameter") => "condition_missing_parameter".to_string(),
						Some(other) => format!("condition_{other}"),
						None => "condition_unavailable".to_string(),
					}
				};
				UnaEvaluationRestoreApplyEntry {
					owner_key: readiness.owner_key,
					action_id: readiness.action_id,
					condition_state: condition_state.clone(),
					target_kind: readiness.target_kind,
					target_key: readiness.target_key,
					baseline_value: baseline,
					current_value_available: readiness.current_value_available,
					current_value: readiness.current_value,
					ready,
					reason,
				}
			})
			.collect()
	}

	pub fn runtime_action_set_restore_apply_plan(self, actions: &UnaRuntimeActionSet) -> Vec<UnaEvaluationRestoreApplyEntry> {
		actions
			.actions
			.iter()
			.flat_map(|action| self.runtime_action_restore_apply_plan(action))
			.collect()
	}

	fn resolve_material(self, target: &UnaRuntimeMaterialTarget) -> Option<&'a UnaMaterialPbr> {
		let scene = self.document.scene.as_ref()?;
		if let Some(index) = resolve_runtime_material_index(scene, target) {
			return scene.materials.get(index);
		}
		None
	}

	fn runtime_action_effect_restore_readiness(self, action_id: &str, effect: &UnaRuntimeActionEffect) -> UnaEvaluationRestoreReadiness {
		let write = effect.evaluation_target_write(action_id);
		let (restore_target, current_value, baseline_required, reason) = match effect {
			UnaRuntimeActionEffect::WardrobeSet { .. } => (false, None, false, "not_restore_target"),
			UnaRuntimeActionEffect::ExpressionWeight { .. } => (false, None, false, "not_restore_target"),
			UnaRuntimeActionEffect::NodeVisibility { target, .. } => {
				let current_value = self.node_visible(target).map(Value::from);
				let available = current_value.is_some();
				(
					true,
					current_value,
					true,
					if available { "baseline_not_captured" } else { "target_unresolved" },
				)
			}
			UnaRuntimeActionEffect::MaterialColor { target, parameter, .. } => {
				let current_value = self
					.material_color(target, parameter)
					.map(|color| Value::Array(color.into_iter().map(Value::from).collect()));
				let available = current_value.is_some();
				(
					true,
					current_value,
					true,
					if available {
						"baseline_not_captured"
					} else {
						"target_unresolved_or_unsupported_parameter"
					},
				)
			}
			UnaRuntimeActionEffect::MaterialScalar { target, parameter, .. } => {
				let current_value = self.material_scalar(target, parameter).map(Value::from);
				let available = current_value.is_some();
				(
					true,
					current_value,
					true,
					if available {
						"baseline_not_captured"
					} else {
						"target_unresolved_or_unsupported_parameter"
					},
				)
			}
			UnaRuntimeActionEffect::MaterialSlot { target, .. } => {
				let current_value = self
					.material_slot(target)
					.map(|slot| slot.map_or(Value::Null, |index| Value::from(index as u64)));
				let available = current_value.is_some();
				(
					true,
					current_value,
					true,
					if available { "baseline_not_captured" } else { "target_unresolved" },
				)
			}
			UnaRuntimeActionEffect::DynamicsEnabled { source_id, .. } => {
				let current_value = self.dynamics_enabled(source_id).map(Value::from);
				let available = current_value.is_some();
				(
					true,
					current_value,
					true,
					if available { "baseline_not_captured" } else { "target_unresolved" },
				)
			}
		};
		let current_value_available = current_value.is_some();
		let baseline_captured = restore_target
			&& self
				.restore_baseline(&write.owner_key, &write.target_kind, &write.target_key)
				.is_some();
		let ready = restore_target && current_value_available && (!baseline_required || baseline_captured);
		let reason = if ready {
			"ready"
		} else if restore_target && current_value_available && baseline_required && !baseline_captured {
			"baseline_not_captured"
		} else {
			reason
		};
		UnaEvaluationRestoreReadiness {
			owner_key: write.owner_key,
			action_id: write.action_id,
			effect_kind: write.effect_kind,
			target_kind: write.target_kind,
			target_key: write.target_key,
			restore_target,
			current_value_available,
			current_value,
			baseline_required,
			ready,
			reason: reason.to_string(),
		}
	}

	pub fn scene_expression_catalog(self) -> Option<UnaRuntimeSceneExpressions<'a>> {
		Some(UnaRuntimeSceneExpressions {
			scene: self.scene()?,
			expression_catalog: self.expression_catalog(),
		})
	}

	pub fn humanoid_retarget_inputs(self) -> UnaRuntimeRetargetInputs<'a> {
		UnaRuntimeRetargetInputs {
			humanoid_basis: self.humanoid_basis(),
			profile: self.humanoid_profile(),
			scene: self.scene(),
			expression_catalog: self.expression_catalog(),
			blink_shape: descriptor_face_shape(self.document, "blink"),
			// VRChat VisemeBlendShape uses slot 10 (aa) for an open mouth.
			// Resolve it through the same mesh/path checks as JawFlapBlendShape.
			mouth_open_shape: descriptor_face_shape(self.document, "mouthOpen")
				.or_else(|| descriptor_face_shape(self.document, "viseme10")),
		}
	}

	pub fn dynamics(self) -> UnaRuntimeDynamics<'a> {
		UnaRuntimeDynamics {
			dynamics: self.document.dynamics(),
			runtime_state: Some(&self.document.runtime_state),
		}
	}
}

impl<'a> UnaRuntimeModelMut<'a> {
	pub fn scene_and_dynamics_mut(self) -> Option<UnaRuntimeSceneDynamicsMut<'a>> {
		let UnaDocument {
			scene,
			spring_bones: dynamics,
			runtime_state,
			..
		} = self.document;
		Some(UnaRuntimeSceneDynamicsMut {
			scene: scene.as_mut()?,
			dynamics: UnaRuntimeDynamicsMut {
				dynamics: dynamics.as_mut(),
				runtime_state: Some(runtime_state),
			},
		})
	}

	pub fn humanoid_scene_mut(&mut self) -> Option<(&mut UnaSceneSnapshot, &HumanoidProfile)> {
		let UnaDocument {
			scene, humanoid_profile, ..
		} = self.document;
		Some((scene.as_mut()?, humanoid_profile.as_ref()?))
	}

	pub fn expression_weights_mut(&mut self) -> &mut UnaExpressionWeights {
		self.document.expression_weights.get_or_insert_with(Default::default)
	}

	pub fn runtime_state_mut(&mut self) -> &mut UnaRuntimeState {
		&mut self.document.runtime_state
	}

	pub fn set_active_wardrobe_set(&mut self, set_id: Option<String>) {
		self.runtime_state_mut().active_wardrobe_set = set_id;
	}

	pub fn set_active_asset_groups(&mut self, asset_groups: Vec<String>) {
		self.runtime_state_mut().active_asset_groups = asset_groups;
	}

	pub fn set_last_action_id(&mut self, action_id: Option<String>) {
		self.runtime_state_mut().last_action_id = action_id;
	}

	pub fn set_runtime_parameter_value(&mut self, name: impl Into<String>, value: f32) {
		self.runtime_state_mut().parameter_values.insert(name.into(), value);
	}

	pub fn set_runtime_parameter_values(&mut self, values: BTreeMap<String, f32>) {
		self.runtime_state_mut().parameter_values.extend(values);
	}

	pub fn apply_runtime_parameter_initial_values(&mut self) -> BTreeMap<String, f32> {
		let initial_values = self.document.runtime_model().runtime_parameter_initial_values();
		let runtime_state = self.runtime_state_mut();
		let mut applied = BTreeMap::new();
		for (name, value) in initial_values {
			if runtime_state.parameter_values.contains_key(&name) {
				continue;
			}
			runtime_state.parameter_values.insert(name.clone(), value);
			applied.insert(name, value);
		}
		applied
	}

	pub fn apply_contact_parameter_emissions(&mut self) -> Vec<UnaEvaluationContactParameterEmission> {
		self.apply_contact_parameter_emissions_with_changes().0
	}

	pub fn apply_contact_parameter_emissions_with_changes(
		&mut self,
	) -> (Vec<UnaEvaluationContactParameterEmission>, BTreeMap<String, f32>) {
		if !self.document.runtime_model().contact_parameter_emission_enabled() {
			return (Vec::new(), BTreeMap::new());
		}
		let emissions = self.document.runtime_model().contact_parameter_emissions();
		let mut contact_parameter_values = Vec::<(String, f32)>::new();
		for emission in &emissions {
			if let Some((_, value)) = contact_parameter_values.iter_mut().find(|(name, _)| name == &emission.parameter) {
				*value = value.max(emission.value);
			} else {
				contact_parameter_values.push((emission.parameter.clone(), emission.value));
			}
		}
		let changed = apply_runtime_parameter_value_pairs(self.runtime_state_mut(), contact_parameter_values);
		(emissions, changed)
	}

	pub fn apply_contact_parameter_values_with_changes(&mut self) -> BTreeMap<String, f32> {
		if !self.document.runtime_model().contact_parameter_emission_enabled() {
			return BTreeMap::new();
		}
		let Some(values) = self
			.document
			.runtime_model()
			.scene_profile_dynamics()
			.map(UnaRuntimeSceneDynamics::contact_parameter_value_pairs)
		else {
			return BTreeMap::new();
		};
		apply_runtime_parameter_value_pairs(self.runtime_state_mut(), values)
	}

	pub fn capture_runtime_action_restore_baselines(&mut self, actions: &UnaRuntimeActionSet) -> Vec<UnaEvaluationRestoreBaselineEntry> {
		let plan = self
			.document
			.runtime_model()
			.runtime_action_set_restore_baseline_capture_plan(actions);
		self.capture_runtime_action_restore_baseline_plan(plan)
	}

	pub fn capture_runtime_action_restore_baseline(&mut self, action: &UnaRuntimeAction) -> Vec<UnaEvaluationRestoreBaselineEntry> {
		let plan = self.document.runtime_model().runtime_action_restore_baseline_capture_plan(action);
		self.capture_runtime_action_restore_baseline_plan(plan)
	}

	pub fn capture_runtime_action_effect_restore_baseline(
		&mut self,
		action_id: &str,
		effects: &[UnaRuntimeActionEffect],
	) -> Vec<UnaEvaluationRestoreBaselineEntry> {
		let plan = self
			.document
			.runtime_model()
			.runtime_action_effects_restore_baseline_capture_plan(action_id, effects);
		self.capture_runtime_action_restore_baseline_plan(plan)
	}

	fn capture_runtime_action_restore_baseline_plan(
		&mut self,
		plan: Vec<UnaEvaluationRestoreBaselineEntry>,
	) -> Vec<UnaEvaluationRestoreBaselineEntry> {
		let runtime_state = self.runtime_state_mut();
		for entry in &plan {
			let owner_entries = runtime_state.restore_baselines.entry(entry.owner_key.clone()).or_default();
			if let Some(existing) = owner_entries
				.iter_mut()
				.find(|existing| existing.target_kind == entry.target_kind && existing.target_key == entry.target_key)
			{
				for action_id in &entry.source_action_ids {
					if !existing.source_action_ids.contains(action_id) {
						existing.source_action_ids.push(action_id.clone());
					}
				}
				for effect_kind in &entry.source_effect_kinds {
					if !existing.source_effect_kinds.contains(effect_kind) {
						existing.source_effect_kinds.push(effect_kind.clone());
					}
				}
				existing.source_action_ids.sort();
				existing.source_effect_kinds.sort();
				continue;
			}
			owner_entries.push(entry.clone());
			owner_entries.sort_by(|left, right| {
				(&left.target_kind, &left.target_key, stable_json_key(&left.baseline_value)).cmp(&(
					&right.target_kind,
					&right.target_key,
					stable_json_key(&right.baseline_value),
				))
			});
		}
		plan
	}

	pub fn restore_inactive_runtime_action_effects(
		&mut self,
		actions: &UnaRuntimeActionSet,
	) -> Result<Vec<UnaEvaluationRestoreApplyEntry>, String> {
		let plan = self.document.runtime_model().runtime_action_set_restore_apply_plan(actions);
		let ready_entries: BTreeMap<(String, UnaEvaluationTargetKind, String), UnaEvaluationRestoreApplyEntry> = plan
			.into_iter()
			.filter(|entry| entry.ready)
			.map(|entry| {
				(
					(entry.owner_key.clone(), entry.target_kind.clone(), entry.target_key.clone()),
					entry,
				)
			})
			.collect();
		let mut applied = Vec::new();
		for action in &actions.actions {
			for effect in &action.effects {
				let write = effect.evaluation_target_write(&action.id);
				let key = (write.owner_key, write.target_kind, write.target_key);
				let Some(entry) = ready_entries.get(&key) else {
					continue;
				};
				let Some(value) = entry.baseline_value.as_ref() else {
					continue;
				};
				self.restore_runtime_action_effect_baseline(effect, value)?;
				applied.push(entry.clone());
			}
		}
		Ok(applied)
	}

	pub fn set_node_visible(&mut self, target: &UnaRuntimeNodeTarget, visible: bool) -> bool {
		let Some(scene) = self.document.scene.as_mut() else {
			return false;
		};
		let Some(index) = resolve_runtime_node_target(scene, target) else {
			return false;
		};
		let Some(node) = scene.nodes.get_mut(index) else {
			return false;
		};
		node.visible = visible;
		true
	}

	pub fn set_material_color(&mut self, target: &UnaRuntimeMaterialTarget, parameter: &str, color: [f32; 4]) -> Result<(), String> {
		let Some(material) = self.resolve_material_mut(target) else {
			return Err(format!("runtime material target not found: {target:?}"));
		};
		apply_runtime_material_color(material, parameter, color)
	}

	pub fn set_material_scalar(&mut self, target: &UnaRuntimeMaterialTarget, parameter: &str, value: f32) -> Result<(), String> {
		let Some(material) = self.resolve_material_mut(target) else {
			return Err(format!("runtime material target not found: {target:?}"));
		};
		apply_runtime_material_scalar(material, parameter, value)
	}

	pub fn set_material_slot(
		&mut self,
		target: &UnaRuntimeMaterialSlotTarget,
		material: Option<&UnaRuntimeMaterialTarget>,
	) -> Result<(), String> {
		let Some(scene) = self.document.scene.as_mut() else {
			return Err("document has no scene".to_string());
		};
		let material_index = if let Some(material) = material {
			Some(
				resolve_runtime_material_index(scene, material)
					.ok_or_else(|| format!("runtime material target not found: {material:?}"))?,
			)
		} else {
			None
		};
		let Some(node_index) = resolve_runtime_node_target(scene, &target.node) else {
			return Err(format!("runtime node target not found: {:?}", target.node));
		};
		let Some(mesh_index) = scene.nodes.get(node_index).and_then(|node| node.mesh) else {
			return Err(format!("runtime node target has no mesh: {:?}", target.node));
		};
		let primitive_index = target.primitive_index.unwrap_or(0);
		let Some(primitive) = scene.meshes.get_mut(mesh_index).and_then(|mesh| mesh.get_mut(primitive_index)) else {
			return Err(format!(
				"runtime material slot target not found: node={:?}, primitive_index={primitive_index}",
				target.node
			));
		};
		primitive.material_index = material_index;
		Ok(())
	}

	fn set_material_slot_index(&mut self, target: &UnaRuntimeMaterialSlotTarget, material_index: Option<usize>) -> Result<(), String> {
		let Some(scene) = self.document.scene.as_mut() else {
			return Err("document has no scene".to_string());
		};
		if let Some(index) = material_index.filter(|index| *index >= scene.materials.len()) {
			return Err(format!("runtime material slot restore material index out of range: {index}"));
		}
		let Some(node_index) = resolve_runtime_node_target(scene, &target.node) else {
			return Err(format!("runtime node target not found: {:?}", target.node));
		};
		let Some(mesh_index) = scene.nodes.get(node_index).and_then(|node| node.mesh) else {
			return Err(format!("runtime node target has no mesh: {:?}", target.node));
		};
		let primitive_index = target.primitive_index.unwrap_or(0);
		let Some(primitive) = scene.meshes.get_mut(mesh_index).and_then(|mesh| mesh.get_mut(primitive_index)) else {
			return Err(format!(
				"runtime material slot target not found: node={:?}, primitive_index={primitive_index}",
				target.node
			));
		};
		primitive.material_index = material_index;
		Ok(())
	}

	fn restore_runtime_action_effect_baseline(&mut self, effect: &UnaRuntimeActionEffect, value: &Value) -> Result<(), String> {
		match effect {
			UnaRuntimeActionEffect::WardrobeSet { .. } | UnaRuntimeActionEffect::ExpressionWeight { .. } => Ok(()),
			UnaRuntimeActionEffect::NodeVisibility { target, .. } => {
				let visible = value
					.as_bool()
					.ok_or_else(|| format!("restore baseline is not a bool for node visibility: {value}"))?;
				if self.set_node_visible(target, visible) {
					Ok(())
				} else {
					Err(format!("runtime node target not found: {target:?}"))
				}
			}
			UnaRuntimeActionEffect::MaterialColor { target, parameter, .. } => {
				let values = value
					.as_array()
					.filter(|values| values.len() == 4)
					.ok_or_else(|| format!("restore baseline is not a vec4 for material color: {value}"))?;
				let mut color = [0.0_f32; 4];
				for (index, component) in values.iter().enumerate() {
					color[index] = component
						.as_f64()
						.ok_or_else(|| format!("restore baseline color component is not numeric: {value}"))?
						as f32;
				}
				self.set_material_color(target, parameter, color)
			}
			UnaRuntimeActionEffect::MaterialScalar { target, parameter, .. } => {
				let scalar = value
					.as_f64()
					.ok_or_else(|| format!("restore baseline is not numeric for material scalar: {value}"))?
					as f32;
				self.set_material_scalar(target, parameter, scalar)
			}
			UnaRuntimeActionEffect::MaterialSlot { target, .. } => {
				let material_index = if value.is_null() {
					None
				} else {
					Some(
						value
							.as_u64()
							.ok_or_else(|| format!("restore baseline is not an index/null for material slot: {value}"))?
							as usize,
					)
				};
				self.set_material_slot_index(target, material_index)
			}
			UnaRuntimeActionEffect::DynamicsEnabled { source_id, .. } => {
				let enabled = value
					.as_bool()
					.ok_or_else(|| format!("restore baseline is not a bool for dynamics enabled: {value}"))?;
				let matches = self
					.document
					.dynamics()
					.is_some_and(|settings| settings.groups.iter().any(|group| group.source_id == *source_id));
				if matches {
					self.document
						.runtime_state
						.dynamics_enabled_overrides
						.insert(source_id.clone(), enabled);
					Ok(())
				} else {
					Err(format!("runtime dynamics source not found: {source_id}"))
				}
			}
		}
	}

	fn resolve_material_mut(&mut self, target: &UnaRuntimeMaterialTarget) -> Option<&mut UnaMaterialPbr> {
		let scene = self.document.scene.as_mut()?;
		if let Some(index) = resolve_runtime_material_index(scene, target) {
			return scene.materials.get_mut(index);
		}
		None
	}
}

fn apply_runtime_parameter_value_pairs(runtime_state: &mut UnaRuntimeState, values: Vec<(String, f32)>) -> BTreeMap<String, f32> {
	let mut changed = BTreeMap::new();
	for (name, value) in values {
		if runtime_state.parameter_values.get(&name).copied() != Some(value) {
			changed.insert(name.clone(), value);
		}
		runtime_state.parameter_values.insert(name, value);
	}
	changed
}

fn resolve_runtime_material_index(scene: &UnaSceneSnapshot, target: &UnaRuntimeMaterialTarget) -> Option<usize> {
	if let Some(index) = target.material_index.filter(|index| *index < scene.materials.len()) {
		return Some(index);
	}
	let name = target.name.as_deref().filter(|name| !name.is_empty())?;
	scene.materials.iter().position(|material| material.name.as_deref() == Some(name))
}

fn resolve_runtime_node_target(scene: &UnaSceneSnapshot, target: &UnaRuntimeNodeTarget) -> Option<usize> {
	if let Some(source_node_id) = target.source_node_id.as_deref().filter(|value| !value.is_empty()) {
		if let Some((index, _)) = scene
			.nodes
			.iter()
			.enumerate()
			.find(|(_, node)| node.source_node_id.as_deref() == Some(source_node_id))
		{
			return Some(index);
		}
	}
	if let Some(resolved_node_id) = target.resolved_node_id.as_deref().filter(|value| !value.is_empty()) {
		if let Some((index, _)) = scene
			.nodes
			.iter()
			.enumerate()
			.find(|(_, node)| node.resolved_node_id.as_deref() == Some(resolved_node_id))
		{
			return Some(index);
		}
	}
	if let Some(path) = target.path.as_deref().filter(|value| !value.is_empty()) {
		if let Some(index) = runtime_scene_node_at_path(scene, path) {
			return Some(index);
		}
	}
	if let Some(index) = target.node_index.filter(|index| *index < scene.nodes.len()) {
		return Some(index);
	}
	None
}

// Resolve a single path without allocating a map of every node for each
// effect. Reverse traversal preserves the previous last-write-wins order.
fn runtime_scene_node_at_path(scene: &UnaSceneSnapshot, path: &str) -> Option<usize> {
	fn visit(scene: &UnaSceneSnapshot, index: usize, prefix: &str, path: &str, has_parent: bool) -> Option<usize> {
		let remaining = path.strip_prefix(prefix)?;
		let node = scene.nodes.get(index)?;
		let children = if !has_parent && prefix.is_empty() {
			Some(remaining)
		} else {
			remaining.strip_prefix('/')
		};
		if let Some(suffix) = children {
			for &child in node.children.iter().rev() {
				if let Some(next) = scene.nodes.get(child) {
					if let Some(found) = visit(
						scene,
						child,
						next.name.as_deref().unwrap_or(""),
						suffix,
						has_parent || !prefix.is_empty(),
					) {
						return Some(found);
					}
				}
			}
		}
		remaining.is_empty().then_some(index)
	}

	for &root in scene.roots.iter().rev() {
		if let Some(name) = scene
			.nodes
			.get(root)
			.and_then(|node| node.name.as_deref())
			.filter(|name| !name.is_empty())
		{
			if let Some(index) = visit(scene, root, name, path, false) {
				return Some(index);
			}
		}
		if let Some(index) = visit(scene, root, "", path, false) {
			return Some(index);
		}
	}
	None
}

fn runtime_material_parameter_key(parameter: &str) -> String {
	parameter
		.trim()
		.trim_start_matches('_')
		.chars()
		.filter(|ch| *ch != '_' && *ch != '-' && !ch.is_whitespace())
		.flat_map(char::to_lowercase)
		.collect()
}

pub fn apply_runtime_material_color(material: &mut UnaMaterialPbr, parameter: &str, color: [f32; 4]) -> Result<(), String> {
	let key = runtime_material_parameter_key(parameter);
	match key.as_str() {
		"" | "color" | "basecolor" | "maincolor" => {
			material.base_color_factor = color.map(|value| value.clamp(0.0, 1.0));
			Ok(())
		}
		"emissive" | "emission" | "emissivecolor" | "emissioncolor" => {
			material.emissive_factor = [color[0].max(0.0), color[1].max(0.0), color[2].max(0.0)];
			Ok(())
		}
		_ => Err(format!("runtime material color parameter `{parameter}` is not supported")),
	}
}

pub fn read_runtime_material_color(material: &UnaMaterialPbr, parameter: &str) -> Option<[f32; 4]> {
	let key = runtime_material_parameter_key(parameter);
	match key.as_str() {
		"" | "color" | "basecolor" | "maincolor" => Some(material.base_color_factor),
		"emissive" | "emission" | "emissivecolor" | "emissioncolor" => Some([
			material.emissive_factor[0],
			material.emissive_factor[1],
			material.emissive_factor[2],
			1.0,
		]),
		_ => None,
	}
}

pub fn apply_runtime_material_scalar(material: &mut UnaMaterialPbr, parameter: &str, value: f32) -> Result<(), String> {
	if !value.is_finite() {
		return Err(format!("runtime material scalar parameter `{parameter}` received non-finite value"));
	}
	let key = runtime_material_parameter_key(parameter);
	match key.as_str() {
		"alpha" | "opacity" => {
			material.base_color_factor[3] = value.clamp(0.0, 1.0);
			Ok(())
		}
		"metallic" | "metallicfactor" => {
			material.metallic_factor = value.clamp(0.0, 1.0);
			Ok(())
		}
		"roughness" | "roughnessfactor" => {
			material.roughness_factor = value.clamp(0.0, 1.0);
			Ok(())
		}
		"smoothness" | "smoothnessfactor" => {
			material.roughness_factor = 1.0 - value.clamp(0.0, 1.0);
			Ok(())
		}
		"cutoff" | "alphacutoff" | "alphacutofffactor" => {
			material.alpha_cutoff = value.clamp(0.0, 1.0);
			Ok(())
		}
		_ => Err(format!("runtime material scalar parameter `{parameter}` is not supported")),
	}
}

pub fn read_runtime_material_scalar(material: &UnaMaterialPbr, parameter: &str) -> Option<f32> {
	let key = runtime_material_parameter_key(parameter);
	match key.as_str() {
		"alpha" | "opacity" => Some(material.base_color_factor[3]),
		"metallic" | "metallicfactor" => Some(material.metallic_factor),
		"roughness" | "roughnessfactor" => Some(material.roughness_factor),
		"smoothness" | "smoothnessfactor" => Some(1.0 - material.roughness_factor),
		"cutoff" | "alphacutoff" | "alphacutofffactor" => Some(material.alpha_cutoff),
		_ => None,
	}
}

/// `.unavatar` 固有 metadata。現段階では raw JSON を正本として保持し、runtime 対応が進むごとに構造化する。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaUnavatarExtension {
	pub spec_version: String,
	pub source: Value,
}

impl UnaUnavatarExtension {
	pub fn contact_parameter_emission_enabled(&self) -> bool {
		unavatar_capability_enabled(&self.source, &["contact_parameter_emission", "contacts.parameter_emission"])
			|| self
				.source
				.get("contacts")
				.and_then(|contacts| {
					contacts
						.get("parameterEmissionEnabled")
						.or_else(|| contacts.get("parameter_emission_enabled"))
				})
				.and_then(Value::as_bool)
				.unwrap_or(false)
			|| self
				.source
				.get("runtime")
				.and_then(|runtime| runtime.get("contacts"))
				.and_then(|contacts| {
					contacts
						.get("parameterEmissionEnabled")
						.or_else(|| contacts.get("parameter_emission_enabled"))
				})
				.and_then(Value::as_bool)
				.unwrap_or(false)
	}

	pub fn enable_contact_parameter_emission_runtime_override(&mut self) {
		if !self.source.is_object() {
			self.source = serde_json::json!({});
		}
		let source = self.source.as_object_mut().expect("source object");
		let runtime = source.entry("runtime").or_insert_with(|| serde_json::json!({}));
		if !runtime.is_object() {
			*runtime = serde_json::json!({});
		}
		let runtime = runtime.as_object_mut().expect("runtime object");
		let contacts = runtime.entry("contacts").or_insert_with(|| serde_json::json!({}));
		if !contacts.is_object() {
			*contacts = serde_json::json!({});
		}
		contacts
			.as_object_mut()
			.expect("contacts object")
			.insert("parameter_emission_enabled".to_string(), Value::Bool(true));
	}
}

impl UnaDocument {
	pub fn enable_contact_parameter_emission_runtime_override(&mut self) {
		self.unavatar
			.get_or_insert_with(|| UnaUnavatarExtension {
				spec_version: "0.1".to_string(),
				source: serde_json::json!({}),
			})
			.enable_contact_parameter_emission_runtime_override();
	}
}

fn unavatar_capability_enabled(source: &Value, names: &[&str]) -> bool {
	fn array_has_name(array: Option<&Vec<Value>>, names: &[&str]) -> bool {
		array
			.into_iter()
			.flatten()
			.any(|value| value.as_str().is_some_and(|candidate| names.contains(&candidate)))
	}
	array_has_name(source.get("capabilities").and_then(Value::as_array), names)
		|| array_has_name(
			source
				.get("runtime")
				.and_then(|runtime| runtime.get("capabilities"))
				.and_then(Value::as_array),
			names,
		)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaNodeConstraintAxis {
	X,
	Y,
	Z,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaNodeConstraintAimAxis {
	PositiveX,
	NegativeX,
	PositiveY,
	NegativeY,
	PositiveZ,
	NegativeZ,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaUnityConstraintWorldUpType {
	SceneUp,
	ObjectUp,
	ObjectRotationUp,
	Vector,
	None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaNodeConstraintKind {
	Roll {
		axis: UnaNodeConstraintAxis,
	},
	Aim {
		axis: UnaNodeConstraintAimAxis,
	},
	Rotation,
	Parent {
		#[serde(default = "true_bool")]
		translate_x: bool,
		#[serde(default = "true_bool")]
		translate_y: bool,
		#[serde(default = "true_bool")]
		translate_z: bool,
		#[serde(default = "true_bool")]
		rotate_x: bool,
		#[serde(default = "true_bool")]
		rotate_y: bool,
		#[serde(default = "true_bool")]
		rotate_z: bool,
		#[serde(default)]
		translation_at_rest: [f32; 3],
		#[serde(default)]
		rotation_at_rest: [f32; 3],
	},
	/// All-axis Unity ParentConstraint. Sources carry local attachment offsets in
	/// runtime coordinates (XYZ degrees), not deltas from the target rest pose.
	UnityParent,
	/// Unity `AimConstraint` lowered without relying on model or bone names.
	UnityAim {
		#[serde(default)]
		aim_vector: [f32; 3],
		#[serde(default)]
		up_vector: [f32; 3],
		#[serde(default)]
		world_up_vector: [f32; 3],
		world_up_type: UnaUnityConstraintWorldUpType,
		#[serde(default, skip_serializing_if = "Option::is_none")]
		world_up_node: Option<usize>,
		#[serde(default = "true_bool")]
		rotate_x: bool,
		#[serde(default = "true_bool")]
		rotate_y: bool,
		#[serde(default = "true_bool")]
		rotate_z: bool,
		#[serde(default = "identity_quat_array")]
		rotation_at_rest: [f32; 4],
		#[serde(default = "identity_quat_array")]
		rotation_offset: [f32; 4],
	},
	/// Unity `RotationConstraint` with weighted sources and authored offsets.
	UnityRotation {
		#[serde(default = "true_bool")]
		rotate_x: bool,
		#[serde(default = "true_bool")]
		rotate_y: bool,
		#[serde(default = "true_bool")]
		rotate_z: bool,
		#[serde(default = "identity_quat_array")]
		rotation_at_rest: [f32; 4],
		#[serde(default = "identity_quat_array")]
		rotation_offset: [f32; 4],
	},
	/// Unity `PositionConstraint` with weighted sources and authored offset.
	UnityPosition {
		#[serde(default = "true_bool")]
		translate_x: bool,
		#[serde(default = "true_bool")]
		translate_y: bool,
		#[serde(default = "true_bool")]
		translate_z: bool,
		#[serde(default)]
		translation_at_rest: [f32; 3],
		#[serde(default)]
		translation_offset: [f32; 3],
	},
	/// Unity `ScaleConstraint` with weighted sources and authored offset.
	UnityScale {
		#[serde(default = "true_bool")]
		scale_x: bool,
		#[serde(default = "true_bool")]
		scale_y: bool,
		#[serde(default = "true_bool")]
		scale_z: bool,
		#[serde(default = "one_vec3")]
		scale_at_rest: [f32; 3],
		#[serde(default = "one_vec3")]
		scale_offset: [f32; 3],
	},
	/// One of VRChat's own constraints.
	Vrchat(UnaVrchatConstraint),
}

impl UnaNodeConstraintKind {
	pub fn is_parent(&self) -> bool {
		match self {
			Self::Parent { .. } | Self::UnityParent => true,
			Self::Vrchat(v) => v.position_axes != [false; 3] && v.rotation_axes != [false; 3],
			_ => false,
		}
	}

	/// The node that says where up is.
	pub fn world_up_node_mut(&mut self) -> Option<&mut usize> {
		match self {
			Self::UnityAim { world_up_node, .. } => world_up_node.as_mut(),
			Self::Vrchat(v) => v.aim.as_mut()?.world_up_node.as_mut(),
			_ => None,
		}
	}
}

/// What VRChat's Position, Rotation, Scale, Parent, Aim and Look At constraints do, in runtime coordinates.
/// The axes say which of them it is: one that leaves a part alone has all three off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UnaVrchatConstraint {
	pub position_axes: [bool; 3],
	pub rotation_axes: [bool; 3],
	pub scale_axes: [bool; 3],
	pub position_at_rest: [f32; 3],
	pub rotation_at_rest: [f32; 4],
	pub scale_at_rest: [f32; 3],
	pub position_offset: [f32; 3],
	pub rotation_offset: [f32; 4],
	pub scale_offset: [f32; 3],
	pub solve_in_local_space: bool,
	pub freeze_to_world: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub aim: Option<UnaVrchatAim>,
}

impl Default for UnaVrchatConstraint {
	fn default() -> Self {
		Self {
			position_axes: [false; 3],
			rotation_axes: [false; 3],
			scale_axes: [false; 3],
			position_at_rest: [0.0; 3],
			rotation_at_rest: identity_quat_array(),
			scale_at_rest: [1.0; 3],
			position_offset: [0.0; 3],
			rotation_offset: identity_quat_array(),
			scale_offset: [1.0; 3],
			solve_in_local_space: false,
			freeze_to_world: false,
			aim: None,
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnaVrchatAim {
	pub aim_vector: [f32; 3],
	pub up_vector: [f32; 3],
	pub world_up_vector: [f32; 3],
	pub world_up_type: UnaUnityConstraintWorldUpType,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub world_up_node: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaNodeConstraintSource {
	pub source_node: usize,
	#[serde(default = "one_f32")]
	pub weight: f32,
	#[serde(default)]
	pub translation_offset: [f32; 3],
	#[serde(default)]
	pub rotation_offset: [f32; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaNodeConstraint {
	pub target_node: usize,
	pub source_node: usize,
	#[serde(default = "one_f32")]
	pub weight: f32,
	pub kind: UnaNodeConstraintKind,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub sources: Vec<UnaNodeConstraintSource>,
}

/// VRM 固有メタ／Humanoid／MToon ヒントと、拡張 JSON 正本（ブレンドシェイプ・表情・SpringBone 等は `source` に完全保持）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaVrmExtension {
	pub spec_version: String,
	#[serde(default)]
	pub meta: Value,
	/// 正規化ボーン名（小文字）→ ノードインデックス。
	#[serde(default)]
	pub humanoid_bones: BTreeMap<String, usize>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub mtoon_materials_v0: Vec<UnaVrm0MtoonMaterialEntry>,
	/// glTF `materials` 配列インデックス（`VRMC_materials_mtoon` 付き）。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub mtoon_material_indices_v1: Vec<usize>,
	pub source: Value,
}

impl UnaVrmExtension {
	pub fn is_vrm0(&self) -> bool {
		self.spec_version.starts_with('0')
	}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaVrm0MtoonMaterialEntry {
	pub material_index: usize,
	pub shader_name: String,
	pub raw: Value,
}

/// シーンの読み取り専用スナップショット（glTF 等からの bootstrap 用）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnaSceneSnapshot {
	/// `nodes[*].mesh` が参照するメッシュ（1 要素 = glTF mesh、内側ベクトル = primitive）。
	pub meshes: Vec<Vec<UnaMeshBuffers>>,
	pub materials: Vec<UnaMaterialPbr>,
	pub images: Vec<UnaImageRgba>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub lighting: Option<UnaSceneLighting>,
	/// Source package metadata for `images`, without duplicating source bytes in memory.
	/// The binary itself remains owned by the `.unavatar` / glTF package layer.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub image_sources: Vec<Option<UnaImageSourceMetadata>>,
	/// glTF `skins` と同順。joint の番号はこの配列内のインデックス（頂点 JOINTS は 0 始まり・スキン局所）。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub skins: Vec<UnaSkin>,
	pub nodes: Vec<UnaSceneNode>,
	pub roots: Vec<usize>,
	/// VRM 1 `VRMC_node_constraint` 由来のノード拘束。target/source は `nodes` インデックス。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub node_constraints: Vec<UnaNodeConstraint>,
	/// Source asset group ownership used by wardrobe lazy upload planning.
	/// Runtime hot switch state remains in [`UnaRuntimeState::active_asset_groups`].
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub asset_group_ownership: Vec<UnaSceneAssetGroupOwnership>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaSceneLighting {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub environment: Option<UnaSceneEnvironmentLight>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub directional: Option<UnaSceneDirectionalLight>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaSceneEnvironmentLight {
	pub color: [f32; 3],
	pub intensity: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sky_color: Option<[f32; 3]>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub equator_color: Option<[f32; 3]>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ground_color: Option<[f32; 3]>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub spherical_harmonics: Option<UnaSceneSphericalHarmonics>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaSceneSphericalHarmonics {
	pub ar: [f32; 4],
	pub ag: [f32; 4],
	pub ab: [f32; 4],
	pub br: [f32; 4],
	pub bg: [f32; 4],
	pub bb: [f32; 4],
	pub c: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaSceneDirectionalLight {
	pub color: [f32; 3],
	pub intensity: f32,
	/// Direction from the shaded surface toward the light, in U.N. Avatar/glTF world axes.
	pub direction: [f32; 3],
	pub azimuth_deg: f32,
	pub elevation_deg: f32,
}

impl UnaSceneSnapshot {
	/// Runtime roots after import normalization. Authored `roots` are borrowed as-is;
	/// legacy or partial imports without roots fall back to parentless nodes.
	pub fn resolved_roots(&self) -> Cow<'_, [usize]> {
		resolved_scene_roots(&self.nodes, &self.roots)
	}

	pub fn effective_visibility(&self) -> Vec<bool> {
		fn visit(scene: &UnaSceneSnapshot, idx: usize, parent_visible: bool, out: &mut [bool]) {
			let Some(node) = scene.nodes.get(idx) else { return };
			let visible = parent_visible && node.visible;
			if let Some(slot) = out.get_mut(idx) {
				*slot = visible;
			}
			for &child in &node.children {
				visit(scene, child, visible, out);
			}
		}

		let mut out = vec![false; self.nodes.len()];
		for &root in self.resolved_roots().iter() {
			visit(self, root, true, &mut out);
		}
		out
	}

	pub fn effective_node_visible(&self, node_index: usize) -> bool {
		self.effective_visibility().get(node_index).copied().unwrap_or(false)
	}

	pub fn asset_group_ownership_counts(&self) -> UnaSceneAssetGroupOwnershipCounts {
		let mut counts = UnaSceneAssetGroupOwnershipCounts {
			groups: self.asset_group_ownership.len(),
			..Default::default()
		};
		for group in &self.asset_group_ownership {
			counts.mesh_primitives += group.mesh_primitives.len();
			counts.materials += group.materials.len();
			counts.images += group.images.len();
			counts.dynamics += group.dynamics_source_ids.len();
		}
		counts
	}

	pub fn scoped_asset_selection(&self, active_asset_groups: &[String]) -> UnaSceneScopedAssetSelection {
		if active_asset_groups.is_empty() {
			return UnaSceneScopedAssetSelection::default();
		}
		let mut active_groups = active_asset_groups.to_vec();
		sort_dedup(&mut active_groups);
		let mut owned_active_groups = Vec::new();
		let mut mesh_primitives = Vec::<(usize, usize)>::new();
		let mut materials = Vec::new();
		let mut images = Vec::new();
		let mut dynamics_source_ids = Vec::new();
		for group in &self.asset_group_ownership {
			if active_groups.binary_search(&group.group_id).is_err() {
				continue;
			}
			owned_active_groups.push(group.group_id.clone());
			mesh_primitives.extend(
				group
					.mesh_primitives
					.iter()
					.map(|primitive| (primitive.mesh_index, primitive.primitive_index)),
			);
			materials.extend(group.materials.iter().copied());
			images.extend(group.images.iter().copied());
			dynamics_source_ids.extend(group.dynamics_source_ids.iter().cloned());
		}
		sort_dedup(&mut owned_active_groups);
		let mut missing_active_asset_groups = active_groups
			.into_iter()
			.filter(|group| owned_active_groups.binary_search(group).is_err())
			.collect::<Vec<_>>();
		if let Ok(index) = missing_active_asset_groups.binary_search(&String::new()) {
			missing_active_asset_groups.remove(index);
			owned_active_groups.push(String::new());
		}
		sort_dedup(&mut owned_active_groups);
		sort_dedup(&mut mesh_primitives);
		sort_dedup(&mut materials);
		sort_dedup(&mut images);
		sort_dedup(&mut dynamics_source_ids);
		UnaSceneScopedAssetSelection {
			owned_active_groups,
			missing_active_asset_groups,
			mesh_primitives: mesh_primitives
				.into_iter()
				.map(|(mesh_index, primitive_index)| UnaMeshPrimitiveKey {
					mesh_index,
					primitive_index,
				})
				.collect(),
			materials,
			images,
			dynamics_source_ids,
		}
	}
}

fn sort_dedup<T: Ord>(values: &mut Vec<T>) {
	values.sort_unstable();
	values.dedup();
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaSceneAssetGroupOwnership {
	pub group_id: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub mesh_primitives: Vec<UnaMeshPrimitiveKey>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub materials: Vec<usize>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub images: Vec<usize>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub dynamics_source_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaMeshPrimitiveKey {
	pub mesh_index: usize,
	pub primitive_index: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnaSceneAssetGroupOwnershipCounts {
	pub groups: usize,
	pub mesh_primitives: usize,
	pub materials: usize,
	pub images: usize,
	pub dynamics: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnaSceneScopedAssetSelection {
	pub owned_active_groups: Vec<String>,
	pub missing_active_asset_groups: Vec<String>,
	pub mesh_primitives: Vec<UnaMeshPrimitiveKey>,
	pub materials: Vec<usize>,
	pub images: Vec<usize>,
	pub dynamics_source_ids: Vec<String>,
}

pub fn resolved_scene_roots<'a>(nodes: &[UnaSceneNode], roots: &'a [usize]) -> Cow<'a, [usize]> {
	if !roots.is_empty() {
		return Cow::Borrowed(roots);
	}
	let mut has_parent = vec![false; nodes.len()];
	for node in nodes {
		for &child in &node.children {
			if let Some(slot) = has_parent.get_mut(child) {
				*slot = true;
			}
		}
	}
	Cow::Owned(
		has_parent
			.iter()
			.enumerate()
			.filter_map(|(idx, has_parent)| (!*has_parent).then_some(idx))
			.collect(),
	)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaImageSourceMetadata {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mime_type: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub uri: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_pixel_format: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub channels: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub color_space: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_type: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_shape: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_layout: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub unity_generate_cubemap: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub srgb: Option<bool>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sampler: Option<UnaTextureSampler>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub width: Option<u32>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub height: Option<u32>,
	pub byte_length: u64,
	pub source_hash: u64,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub byte_offset: Option<u64>,
	/// Runtime-only path to the container file that owns `byte_offset` / `byte_length`.
	#[serde(default, skip_serializing, skip_deserializing)]
	pub source_file_path: Option<PathBuf>,
	/// Encoded source payload retained for runtime lazy decode. This is intentionally
	/// not serialized; package formats remain the durable source of truth.
	#[serde(default, skip_serializing, skip_deserializing)]
	pub encoded_bytes: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaTextureWrapMode {
	ClampToEdge,
	MirrorOnce,
	MirroredRepeat,
	#[default]
	Repeat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaTextureFilterMode {
	Nearest,
	#[default]
	Linear,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnaTextureSampler {
	pub mag_filter: UnaTextureFilterMode,
	pub min_filter: UnaTextureFilterMode,
	pub wrap_s: UnaTextureWrapMode,
	pub wrap_t: UnaTextureWrapMode,
}

/// 1 スキン分のジョイントノード（シーン `nodes` のインデックス）と逆バインド行列（列主序 16 floats・`transform` と同じ並び）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaSkin {
	pub joint_nodes: Vec<usize>,
	pub inverse_bind_matrices: Vec<[f32; 16]>,
	/// glTF `skin.skeleton` / Unity `SkinnedMeshRenderer.rootBone` に相当する root bone node。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub skeleton_node: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UnaBounds {
	pub center: [f32; 3],
	pub extents: [f32; 3],
}

/// ノード局所変換（列主序 4×4・WGSL / glTF と同趣）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaSceneNode {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	/// `.unavatar` exporter が付与する stable node id。wardrobe operations はこれを正本にし、
	/// path は表示と古いファイル向け fallback に使う。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_node_id: Option<String>,
	/// Runtime resolver が作る派生 graph node id。source id は authoring target として保持し、
	/// resolved id は cache/debug のために別管理する。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub resolved_node_id: Option<String>,
	/// Runtime visibility. `.unavatar` wardrobe base / set operations can turn whole subtrees off before upload/draw.
	#[serde(default = "default_true")]
	pub visible: bool,
	#[serde(with = "col16")]
	pub transform: [f32; 16],
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub children: Vec<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mesh: Option<usize>,
	/// glTF `skin` インデックス（`UnaSceneSnapshot::skins`）。メッシュ付きノードのみ。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub skin: Option<usize>,
	/// Unity `Renderer.probeAnchor` に相当する node。主に Modular Avatar Mesh Settings 由来。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub probe_anchor_node: Option<usize>,
	/// Unity `SkinnedMeshRenderer.localBounds` に相当する rootBone local bounds。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub local_bounds: Option<UnaBounds>,
}

fn default_true() -> bool {
	true
}

fn is_true(value: &bool) -> bool {
	*value
}

fn usize_is_zero(value: &usize) -> bool {
	*value == 0
}

fn is_false(value: &bool) -> bool {
	!*value
}

mod col16 {
	use serde::{Deserialize, Deserializer, Serialize, Serializer};

	pub fn serialize<S>(v: &[f32; 16], s: S) -> Result<S::Ok, S::Error>
	where
		S: Serializer,
	{
		v.as_slice().serialize(s)
	}

	pub fn deserialize<'de, D>(d: D) -> Result<[f32; 16], D::Error>
	where
		D: Deserializer<'de>,
	{
		<[f32; 16]>::deserialize(d)
	}
}

/// メッシュ 1 primitive 分。`joints` / `weights` が無い場合は剛体メッシュ（JOINTS_0 はパレット 0 のみ使用）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaMeshBuffers {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	/// 同一 vertex / morph payload 由来の primitive を renderer が共有最適化するための importer-local id。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub vertex_payload_id: Option<u64>,
	pub positions: Vec<[f32; 3]>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub normals: Option<Vec<[f32; 3]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tangents: Option<Vec<[f32; 4]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tex_coords_0: Option<Vec<[f32; 2]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tex_coords_1: Option<Vec<[f32; 2]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tex_coords_2: Option<Vec<[f32; 2]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tex_coords_3: Option<Vec<[f32; 2]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub colors_0: Option<Vec<[f32; 4]>>,
	/// スキン内ジョイントインデックス（頂点ごと 4 本）。未使用スロットは 0。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub joints: Option<Vec<[u16; 4]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub weights: Option<Vec<[f32; 4]>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub indices: Option<Vec<u32>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub material_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub morph_targets: Vec<UnaMorphTargetDeltas>,
	/// glTF `mesh.extras.targetNames` 由来のモーフターゲット名。`.unavatar` wardrobe の blendShapeWeight 解決に使う。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub morph_target_names: Vec<String>,
	/// glTF `mesh.weights` のコピー（長さは `morph_targets` と一致する想定）。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub default_morph_weights: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaMaterialPbr {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	#[serde(default)]
	pub double_sided: bool,
	#[serde(default)]
	pub cull_mode: UnaCullMode,
	pub base_color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub base_color_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub normal_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub normal_texture_scale: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub occlusion_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub occlusion_texture_strength: f32,
	#[serde(default)]
	pub emissive_factor: [f32; 3],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub emissive_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub metallic_factor: f32,
	#[serde(default = "one_f32")]
	pub roughness_factor: f32,
	#[serde(default)]
	pub shading: UnaShadingModel,
	#[serde(default)]
	pub alpha_mode: UnaAlphaMode,
	/// glTF `alphaCutoff`（`MASK` 時。未指定の既定は 0.5）。
	#[serde(default = "default_alpha_cutoff")]
	pub alpha_cutoff: f32,
	/// Base UV transform shared by the renderer for the primary material UV:
	/// `[offset_x, offset_y, scale_x, scale_y]`.
	#[serde(default = "default_uv_offset_scale")]
	pub uv_offset_scale: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mtoon: Option<UnaMtoonMaterial>,
	/// lilToon-like v2 material model. This is the primary runtime material for v2.
	/// lilToon inputs are imported here; MToon/VRM may be mapped later, but is
	/// not the design base.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub liltoon_like: Option<UnaLilToonLikeMaterial>,
	/// An expression changes the base colour, so the material is kept ready even while its alpha is 0.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub alpha_by_expression: bool,
	/// `.unavatar` material extension payload as authored/exported. Runtime
	/// material importers may read this for lilToon-like compatibility without
	/// reparsing the source glTF JSON.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub unavatar_material: Option<Value>,
}

impl UnaMaterialPbr {
	pub fn runtime_toon_model(&self) -> Option<UnaRuntimeToonModel> {
		self.liltoon_like_runtime().map(|_| UnaRuntimeToonModel::UNToon)
	}

	pub fn liltoon_like_runtime(&self) -> Option<&UnaLilToonLikeMaterial> {
		matches!(self.shading, UnaShadingModel::LilToonLike | UnaShadingModel::MToonLike)
			.then_some(self.liltoon_like.as_ref())
			.flatten()
	}

	pub fn liltoon_like_source_profile(&self) -> Option<&UnaLilToonLikeMaterial> {
		self.liltoon_like.as_ref()
	}

	pub fn mtoon_source_profile(&self) -> Option<&UnaMtoonMaterial> {
		self.mtoon.as_ref()
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum UnaMtoonOutlineWidthMode {
	#[default]
	None,
	WorldCoordinates,
	ScreenCoordinates,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaLilToonLikeSourceProfile {
	#[default]
	Unknown,
	Liltoon,
	LiltoonGem,
	LiltoonRefraction,
	MtoonConverted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaLilToonLikeRuntimeVariant {
	#[default]
	UNToon,
	Gem,
	Refraction,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaColorFactorColorSpace {
	#[default]
	Linear,
	Srgb,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaLilToonLikeBlendMode {
	Normal,
	#[default]
	Add,
	Screen,
	Multiply,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeMainColor {
	#[serde(default = "default_liltoon_main_texture_hsvg")]
	pub main_texture_hsvg_factor: [f32; 4],
	#[serde(default)]
	pub main_uv_scroll_rotate_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub uv_animation_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub main_color_adjust_mask_texture_index: Option<usize>,
	#[serde(default)]
	pub gradation_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub gradation_texture_index: Option<usize>,
	#[serde(default)]
	pub gradation_strength_factor: f32,
	#[serde(default)]
	pub second_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_blend_mask_texture_index: Option<usize>,
	#[serde(default = "one_vec4")]
	pub second_color_factor: [f32; 4],
	#[serde(default)]
	pub second_blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default = "one_f32")]
	pub second_enable_lighting_factor: f32,
	#[serde(default)]
	pub second_alpha_mode_factor: f32,
	#[serde(default)]
	pub second_cull_factor: f32,
	#[serde(default = "default_liltoon_layer_distance_fade")]
	pub second_distance_fade_factor: [f32; 4],
	#[serde(default)]
	pub second_decal_flags_factor: [f32; 4],
	#[serde(default)]
	pub second_decal_transform_factor: [f32; 4],
	#[serde(default)]
	pub second_decal_animation_factor: [f32; 4],
	#[serde(default)]
	pub second_decal_sub_param_factor: [f32; 4],
	#[serde(default)]
	pub second_dissolve: UnaLilToonLikeDissolve,
	#[serde(default)]
	pub third_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub third_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub third_blend_mask_texture_index: Option<usize>,
	#[serde(default = "one_vec4")]
	pub third_color_factor: [f32; 4],
	#[serde(default)]
	pub third_blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default = "one_f32")]
	pub third_enable_lighting_factor: f32,
	#[serde(default)]
	pub third_alpha_mode_factor: f32,
	#[serde(default)]
	pub third_cull_factor: f32,
	#[serde(default = "default_liltoon_layer_distance_fade")]
	pub third_distance_fade_factor: [f32; 4],
	#[serde(default)]
	pub third_decal_flags_factor: [f32; 4],
	#[serde(default)]
	pub third_decal_transform_factor: [f32; 4],
	#[serde(default)]
	pub third_decal_animation_factor: [f32; 4],
	#[serde(default)]
	pub third_decal_sub_param_factor: [f32; 4],
	#[serde(default)]
	pub third_dissolve: UnaLilToonLikeDissolve,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeShadow {
	#[serde(default = "one_f32")]
	pub enabled_factor: f32,
	#[serde(default)]
	pub color_factor: [f32; 3],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub color_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub strength_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub border_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub blur_mask_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub strength_factor: f32,
	#[serde(default = "default_liltoon_shadow_border")]
	pub border_factor: f32,
	#[serde(default = "default_liltoon_shadow_blur")]
	pub blur_factor: f32,
	#[serde(default)]
	pub border_range_factor: f32,
	#[serde(default = "default_liltoon_shadow_main_strength")]
	pub main_strength_factor: f32,
	#[serde(default = "default_liltoon_shadow_env_strength")]
	pub env_strength_factor: f32,
	#[serde(default = "default_liltoon_shadow_border_color")]
	pub border_color_factor: [f32; 3],
	#[serde(default)]
	pub post_ao_factor: f32,
	#[serde(default)]
	pub backface_force_shadow_factor: f32,
	#[serde(default)]
	pub mask_type: u32,
	#[serde(default = "one_f32")]
	pub flat_border_factor: f32,
	#[serde(default = "one_f32")]
	pub flat_blur_factor: f32,
	#[serde(default = "default_liltoon_shadow_ao_shift")]
	pub ao_shift_factor: [f32; 4],
	#[serde(default = "default_liltoon_shadow_ao_shift2")]
	pub ao_shift2_factor: [f32; 4],
	#[serde(default = "one_f32")]
	pub normal_strength_factor: f32,
	#[serde(default)]
	pub receive_factor: f32,
	#[serde(default)]
	pub second_color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_color_texture_index: Option<usize>,
	#[serde(default)]
	pub second_border_factor: f32,
	#[serde(default)]
	pub second_blur_factor: f32,
	#[serde(default = "one_f32")]
	pub second_normal_strength_factor: f32,
	#[serde(default)]
	pub second_receive_factor: f32,
	#[serde(default)]
	pub third_color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub third_color_texture_index: Option<usize>,
	#[serde(default)]
	pub third_border_factor: f32,
	#[serde(default)]
	pub third_blur_factor: f32,
	#[serde(default = "one_f32")]
	pub third_normal_strength_factor: f32,
	#[serde(default)]
	pub third_receive_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeNormal {
	#[serde(default)]
	pub second_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_scale_mask_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub second_scale_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeMatcap {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default = "one_vec3")]
	pub color_factor: [f32; 3],
	#[serde(default = "one_f32")]
	pub color_alpha_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub blend_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub bump_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub blend_factor: f32,
	#[serde(default)]
	pub main_strength_factor: f32,
	#[serde(default)]
	pub enable_lighting_factor: f32,
	#[serde(default)]
	pub blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default = "one_f32")]
	pub normal_strength_factor: f32,
	#[serde(default)]
	pub custom_normal_factor: f32,
	#[serde(default = "one_f32")]
	pub bump_scale_factor: f32,
	#[serde(default)]
	pub shadow_mask_factor: f32,
	#[serde(default = "one_f32")]
	pub apply_transparency_factor: f32,
	#[serde(default)]
	pub lod_factor: f32,
	#[serde(default)]
	pub backface_mask_factor: f32,
	#[serde(default = "one_f32")]
	pub perspective_factor: f32,
	#[serde(default = "one_f32")]
	pub z_rotation_cancel_factor: f32,
	#[serde(default = "one_f32")]
	pub vr_parallax_strength_factor: f32,
	#[serde(default)]
	pub blend_uv1_factor: [f32; 2],
	#[serde(default)]
	pub second_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_blend_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_bump_texture_index: Option<usize>,
	#[serde(default = "one_vec4")]
	pub second_color_factor: [f32; 4],
	#[serde(default)]
	pub second_main_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub second_blend_factor: f32,
	#[serde(default = "one_f32")]
	pub second_enable_lighting_factor: f32,
	#[serde(default)]
	pub second_shadow_mask_factor: f32,
	#[serde(default = "one_f32")]
	pub second_apply_transparency_factor: f32,
	#[serde(default)]
	pub second_blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default = "one_f32")]
	pub second_normal_strength_factor: f32,
	#[serde(default)]
	pub second_custom_normal_factor: f32,
	#[serde(default = "one_f32")]
	pub second_bump_scale_factor: f32,
	#[serde(default)]
	pub second_lod_factor: f32,
	#[serde(default)]
	pub second_backface_mask_factor: f32,
	#[serde(default = "one_f32")]
	pub second_perspective_factor: f32,
	#[serde(default = "one_f32")]
	pub second_z_rotation_cancel_factor: f32,
	#[serde(default = "one_f32")]
	pub second_vr_parallax_strength_factor: f32,
	#[serde(default)]
	pub second_blend_uv1_factor: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeReflection {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default = "one_vec4")]
	pub color_factor: [f32; 4],
	#[serde(default = "default_liltoon_smoothness")]
	pub smoothness_factor: f32,
	#[serde(default)]
	pub metallic_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub metallic_texture_index: Option<usize>,
	#[serde(default = "default_liltoon_reflectance")]
	pub reflectance_factor: f32,
	#[serde(default = "one_f32")]
	pub apply_specular_factor: f32,
	#[serde(default = "one_f32")]
	pub apply_specular_forward_add_factor: f32,
	#[serde(default = "one_f32")]
	pub apply_reflection_factor: f32,
	#[serde(default = "one_f32")]
	pub apply_transparency_factor: f32,
	#[serde(default = "one_f32")]
	pub specular_toon_factor: f32,
	#[serde(default = "default_liltoon_specular_border")]
	pub specular_border_factor: f32,
	#[serde(default)]
	pub specular_blur_factor: f32,
	#[serde(default = "one_f32")]
	pub specular_normal_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub reflection_normal_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub cube_enable_lighting_factor: f32,
	#[serde(default)]
	pub cube_color_factor: [f32; 4],
	#[serde(default)]
	pub cube_override_factor: f32,
	#[serde(default)]
	pub blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default)]
	pub anisotropy_enabled_factor: f32,
	#[serde(default = "one_f32")]
	pub anisotropy_scale_factor: f32,
	#[serde(default)]
	pub anisotropy_shift_factor: f32,
	#[serde(default)]
	pub anisotropy_shift_noise_scale_factor: f32,
	#[serde(default = "one_f32")]
	pub anisotropy_specular_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub anisotropy_tangent_width_factor: f32,
	#[serde(default = "one_f32")]
	pub anisotropy_bitangent_width_factor: f32,
	#[serde(default)]
	pub anisotropy_to_reflection_factor: f32,
	#[serde(default)]
	pub anisotropy_to_matcap_factor: f32,
	#[serde(default)]
	pub anisotropy_to_second_matcap_factor: f32,
	#[serde(default)]
	pub anisotropy_second_shift_factor: f32,
	#[serde(default)]
	pub anisotropy_second_shift_noise_scale_factor: f32,
	#[serde(default)]
	pub anisotropy_second_specular_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub anisotropy_second_tangent_width_factor: f32,
	#[serde(default = "one_f32")]
	pub anisotropy_second_bitangent_width_factor: f32,
	#[serde(default = "one_vec4")]
	pub gem_env_color_factor: [f32; 4],
	#[serde(default = "one_f32")]
	pub gem_env_contrast_factor: f32,
	#[serde(default = "default_liltoon_refraction_fresnel_power")]
	pub gem_refraction_fresnel_power_factor: f32,
	#[serde(default = "default_liltoon_gem_refraction_strength")]
	pub gem_refraction_strength_factor: f32,
	#[serde(default = "one_vec4")]
	pub refraction_color_factor: [f32; 4],
	#[serde(default)]
	pub refraction_color_from_main_factor: f32,
	#[serde(default = "default_liltoon_gem_chromatic_aberration")]
	pub gem_chromatic_aberration_factor: f32,
	#[serde(default = "default_liltoon_gem_particle_loop")]
	pub gem_particle_loop_factor: f32,
	#[serde(default = "default_liltoon_gem_particle_color")]
	pub gem_particle_color_factor: [f32; 4],
	#[serde(default = "one_f32")]
	pub gem_vr_parallax_strength_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cube_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub color_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub smoothness_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub anisotropy_tangent_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub anisotropy_scale_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub anisotropy_shift_noise_mask_texture_index: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeRim {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default = "one_vec4")]
	pub color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_index: Option<usize>,
	#[serde(default)]
	pub main_strength_factor: f32,
	#[serde(default = "default_liltoon_rim_border")]
	pub border_factor: f32,
	#[serde(default = "default_liltoon_rim_blur")]
	pub blur_factor: f32,
	#[serde(default = "default_liltoon_rim_fresnel_power")]
	pub fresnel_power_factor: f32,
	#[serde(default = "one_f32")]
	pub enable_lighting_factor: f32,
	#[serde(default)]
	pub blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default)]
	pub shadow_mask_factor: f32,
	#[serde(default = "one_f32")]
	pub apply_transparency_factor: f32,
	#[serde(default = "one_f32")]
	pub normal_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub backface_mask_factor: f32,
	#[serde(default)]
	pub directional_strength_factor: f32,
	#[serde(default)]
	pub directional_range_factor: f32,
	#[serde(default = "one_vec4")]
	pub indirect_color_factor: [f32; 4],
	#[serde(default)]
	pub indirect_range_factor: f32,
	#[serde(default = "default_liltoon_rim_border")]
	pub indirect_border_factor: f32,
	#[serde(default = "default_liltoon_rim_blur")]
	pub indirect_blur_factor: f32,
	#[serde(default)]
	pub shade_enabled_factor: f32,
	#[serde(default = "default_liltoon_rim_shade_color")]
	pub shade_color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shade_mask_texture_index: Option<usize>,
	#[serde(default = "default_liltoon_rim_border")]
	pub shade_border_factor: f32,
	#[serde(default = "default_liltoon_rim_blur")]
	pub shade_blur_factor: f32,
	#[serde(default = "default_liltoon_rim_fresnel_power")]
	pub shade_fresnel_power_factor: f32,
	#[serde(default = "one_f32")]
	pub shade_normal_strength_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeEmission {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default)]
	pub color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub blend_mask_texture_index: Option<usize>,
	#[serde(default)]
	pub main_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub blend_factor: f32,
	#[serde(default)]
	pub blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default = "default_liltoon_emission_blink")]
	pub blink_factor: [f32; 4],
	#[serde(default)]
	pub fluorescence_factor: f32,
	#[serde(default)]
	pub parallax_depth_factor: f32,
	#[serde(default)]
	pub uv_scroll_rotate_factor: [f32; 4],
	#[serde(default)]
	pub blend_mask_uv_scroll_rotate_factor: [f32; 4],
	#[serde(default)]
	pub gradation_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub gradation_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub gradation_speed_factor: f32,
	#[serde(default)]
	pub second_enabled_factor: f32,
	#[serde(default)]
	pub second_color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_blend_mask_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub second_blend_factor: f32,
	#[serde(default)]
	pub second_blend_mode: UnaLilToonLikeBlendMode,
	#[serde(default = "default_liltoon_emission_blink")]
	pub second_blink_factor: [f32; 4],
	#[serde(default)]
	pub second_fluorescence_factor: f32,
	#[serde(default)]
	pub second_parallax_depth_factor: f32,
	#[serde(default)]
	pub second_uv_scroll_rotate_factor: [f32; 4],
	#[serde(default)]
	pub second_blend_mask_uv_scroll_rotate_factor: [f32; 4],
	#[serde(default)]
	pub second_main_strength_factor: f32,
	#[serde(default)]
	pub second_gradation_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_gradation_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub second_gradation_speed_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeAudioLink {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default = "default_liltoon_audio_link_default_value")]
	pub default_value_factor: [f32; 4],
	#[serde(default = "one_f32")]
	pub uv_mode_factor: f32,
	#[serde(default = "default_liltoon_audio_link_uv_params")]
	pub uv_params_factor: [f32; 4],
	#[serde(default)]
	pub start_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mask_texture_index: Option<usize>,
	#[serde(default)]
	pub mask_uv_scroll_rotate_factor: [f32; 4],
	#[serde(default)]
	pub mask_uv_mode_factor: f32,
	#[serde(default)]
	pub to_main_second_factor: f32,
	#[serde(default)]
	pub to_main_third_factor: f32,
	#[serde(default)]
	pub to_emission_factor: f32,
	#[serde(default)]
	pub to_emission_gradation_factor: f32,
	#[serde(default)]
	pub to_emission_second_factor: f32,
	#[serde(default)]
	pub to_emission_second_gradation_factor: f32,
	#[serde(default)]
	pub to_vertex_factor: f32,
	#[serde(default = "one_f32")]
	pub vertex_uv_mode_factor: f32,
	#[serde(default = "default_liltoon_audio_link_uv_params")]
	pub vertex_uv_params_factor: [f32; 4],
	#[serde(default)]
	pub vertex_start_factor: [f32; 4],
	#[serde(default = "default_liltoon_audio_link_vertex_strength")]
	pub vertex_strength_factor: [f32; 4],
	#[serde(default)]
	pub as_local_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub local_map_texture_index: Option<usize>,
	#[serde(default = "default_liltoon_audio_link_local_map_params")]
	pub local_map_params_factor: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeOutline {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default)]
	pub color_factor: [f32; 4],
	#[serde(default)]
	pub lit_color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub width_mask_texture_index: Option<usize>,
	#[serde(default)]
	pub width_factor: f32,
	#[serde(default = "default_liltoon_outline_fix_width")]
	pub fix_width_factor: f32,
	#[serde(default = "one_f32")]
	pub enable_lighting_factor: f32,
	#[serde(default)]
	pub lit_scale_factor: f32,
	#[serde(default)]
	pub lit_offset_factor: f32,
	#[serde(default)]
	pub lit_apply_tex_factor: f32,
	#[serde(default)]
	pub lit_shadow_receive_factor: f32,
	/// Metres away from the camera.
	#[serde(default)]
	pub z_bias_factor: f32,
	/// Hue shift, saturation, value and gamma of the outline texture.
	#[serde(default = "default_hsvg")]
	pub texture_hsvg_factor: [f32; 4],
	/// `_OutlineVertexR2Width`: 1 scales the width by the red of the vertex color, 2 takes the direction from its
	/// color and the width from its alpha.
	#[serde(default)]
	pub vertex_width_mode_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeBacklight {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default)]
	pub color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_index: Option<usize>,
	#[serde(default)]
	pub main_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub normal_strength_factor: f32,
	#[serde(default = "default_liltoon_rim_border")]
	pub border_factor: f32,
	#[serde(default = "default_liltoon_rim_blur")]
	pub blur_factor: f32,
	#[serde(default)]
	pub directivity_factor: f32,
	#[serde(default = "one_f32")]
	pub view_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub receive_shadow_factor: f32,
	#[serde(default = "one_f32")]
	pub backface_mask_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeGlitter {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default = "one_vec4")]
	pub color_factor: [f32; 4],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub color_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shape_texture_index: Option<usize>,
	#[serde(default = "default_liltoon_glitter_params1")]
	pub params1_factor: [f32; 4],
	#[serde(default = "default_liltoon_glitter_params2")]
	pub params2_factor: [f32; 4],
	#[serde(default = "one_vec4")]
	pub atlas_factor: [f32; 4],
	#[serde(default)]
	pub main_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub normal_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub post_contrast_factor: f32,
	#[serde(default = "default_liltoon_glitter_sensitivity")]
	pub sensitivity_factor: f32,
	#[serde(default = "one_f32")]
	pub enable_lighting_factor: f32,
	#[serde(default)]
	pub shadow_mask_factor: f32,
	#[serde(default = "one_f32")]
	pub apply_transparency_factor: f32,
	#[serde(default)]
	pub backface_mask_factor: f32,
	#[serde(default)]
	pub scale_randomize_factor: f32,
	#[serde(default)]
	pub uv_mode_factor: f32,
	#[serde(default)]
	pub color_texture_uv_mode_factor: f32,
	#[serde(default)]
	pub apply_shape_factor: f32,
	#[serde(default)]
	pub angle_randomize_factor: f32,
	#[serde(default)]
	pub vr_parallax_strength_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeDissolve {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub noise_mask_texture_index: Option<usize>,
	#[serde(default = "default_liltoon_dissolve_color")]
	pub color_factor: [f32; 4],
	#[serde(default = "default_liltoon_dissolve_params")]
	pub params_factor: [f32; 4],
	#[serde(default)]
	pub position_factor: [f32; 4],
	#[serde(default = "default_liltoon_dissolve_noise_strength")]
	pub noise_strength_factor: f32,
	#[serde(default)]
	pub noise_uv_scroll_rotate_factor: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeParallax {
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default)]
	pub pom_enabled_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_index: Option<usize>,
	#[serde(default = "default_liltoon_parallax_scale")]
	pub scale_factor: f32,
	#[serde(default = "default_liltoon_parallax_offset")]
	pub offset_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeIdMask {
	#[serde(default)]
	pub compile_factor: f32,
	#[serde(default = "default_liltoon_id_mask_from")]
	pub from_factor: f32,
	#[serde(default)]
	pub is_bitmap_factor: f32,
	#[serde(default)]
	pub controls_dissolve_factor: f32,
	#[serde(default)]
	pub flags_factor: [f32; 8],
	#[serde(default)]
	pub prior_flags_factor: [f32; 8],
	#[serde(default)]
	pub indices_factor: [i32; 8],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeUdimDiscard {
	#[serde(default)]
	pub compile_factor: f32,
	#[serde(default)]
	pub mode_factor: f32,
	#[serde(default)]
	pub uv_factor: f32,
	#[serde(default)]
	pub row0_factor: [f32; 4],
	#[serde(default)]
	pub row1_factor: [f32; 4],
	#[serde(default)]
	pub row2_factor: [f32; 4],
	#[serde(default)]
	pub row3_factor: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeAlphaMask {
	#[serde(default)]
	pub mode_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub scale_factor: f32,
	#[serde(default)]
	pub value_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeFur {
	/// lilToon `_FurCull`: 0 = both sides, 1 = cull front, 2 = cull back. Separate from the base pass's `_Cull`.
	#[serde(default)]
	pub cull_factor: f32,
	#[serde(default)]
	pub enabled_factor: f32,
	#[serde(default)]
	pub layer_count_factor: f32,
	#[serde(default)]
	pub vector_factor: [f32; 4],
	#[serde(default)]
	pub vertex_color_to_vector_factor: f32,
	#[serde(default = "one_f32")]
	pub vector_scale_factor: f32,
	#[serde(default)]
	pub gravity_factor: f32,
	#[serde(default)]
	pub shell_ao_factor: f32,
	#[serde(default)]
	pub root_offset_factor: f32,
	#[serde(default = "default_liltoon_fur_cutout_length")]
	pub cutout_length_factor: f32,
	#[serde(default)]
	pub randomize_factor: f32,
	#[serde(default = "one_f32")]
	pub noise_tiling_factor: f32,
	#[serde(default)]
	pub noise_offset_factor: f32,
	#[serde(default = "default_liltoon_fur_rim_color")]
	pub rim_color_factor: [f32; 4],
	#[serde(default = "default_liltoon_fur_rim_fresnel_power")]
	pub rim_fresnel_power_factor: f32,
	#[serde(default = "default_liltoon_fur_rim_anti_light")]
	pub rim_anti_light_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub vector_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub length_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub noise_mask_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mask_texture_index: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeBlendState {
	#[serde(default = "one_f32")]
	pub source_factor: f32,
	#[serde(default)]
	pub destination_factor: f32,
	#[serde(default)]
	pub operation_factor: f32,
	#[serde(default = "one_f32")]
	pub alpha_source_factor: f32,
	#[serde(default = "default_liltoon_alpha_destination_factor")]
	pub alpha_destination_factor: f32,
	#[serde(default)]
	pub alpha_operation_factor: f32,
	#[serde(default)]
	pub forward_add_alpha_source_factor: f32,
	#[serde(default = "one_f32")]
	pub forward_add_alpha_destination_factor: f32,
	#[serde(default = "default_liltoon_forward_add_alpha_operation_factor")]
	pub forward_add_alpha_operation_factor: f32,
	#[serde(default = "one_f32")]
	pub alpha_boost_factor: f32,
	#[serde(default = "default_liltoon_subpass_cutoff")]
	pub subpass_cutoff_factor: f32,
	#[serde(default = "default_liltoon_pre_cutoff")]
	pub pre_cutoff_factor: f32,
	/// lilToon `_ZWrite`: whether the main color pass writes depth.
	#[serde(default = "one_f32")]
	pub zwrite_factor: f32,
	/// lilToon `_ZTest` as a Unity `CompareFunction` number.
	#[serde(default = "default_liltoon_ztest")]
	pub ztest: u8,
	/// Draw the FORWARD_BACK pass before the main one. In lilToon only the `TwoPassTransparent` shaders have it.
	#[serde(default = "default_true")]
	pub back_pass: bool,
	/// lilToon `_PreZWrite`: whether the FORWARD_BACK pass writes depth.
	#[serde(default = "one_f32")]
	pub pre_zwrite_factor: f32,
	/// lilToon `_PreZTest` as a Unity `CompareFunction` number.
	#[serde(default = "default_liltoon_ztest")]
	pub pre_ztest: u8,
	#[serde(default)]
	pub alpha_to_mask_factor: f32,
	/// lilToon `_PreCull` for transparent z-write/subpass rendering: 0 Off, 1 Front, 2 Back.
	#[serde(default = "default_liltoon_precull_factor")]
	pub pre_cull_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeStencilState {
	#[serde(default)]
	pub reference: u8,
	#[serde(default = "default_liltoon_stencil_mask")]
	pub read_mask: u8,
	#[serde(default = "default_liltoon_stencil_mask")]
	pub write_mask: u8,
	#[serde(default = "default_liltoon_stencil_compare")]
	pub compare: u8,
	#[serde(default)]
	pub pass_op: u8,
	#[serde(default)]
	pub fail_op: u8,
	#[serde(default)]
	pub depth_fail_op: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikePipelineState {
	#[serde(default)]
	pub stencil: UnaLilToonLikeStencilState,
	#[serde(default)]
	pub outline_stencil: UnaLilToonLikeStencilState,
	#[serde(default)]
	pub fur_stencil: UnaLilToonLikeStencilState,
	#[serde(default = "default_liltoon_color_mask")]
	pub color_mask: u8,
	#[serde(default = "default_liltoon_color_mask")]
	pub outline_color_mask: u8,
	#[serde(default = "default_liltoon_color_mask")]
	pub fur_color_mask: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeRendering {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub render_queue_number: Option<i32>,
	#[serde(default)]
	pub backface_color_factor: [f32; 4],
	#[serde(default = "default_liltoon_distance_fade")]
	pub distance_fade_factor: [f32; 4],
	#[serde(default = "default_liltoon_distance_fade_color")]
	pub distance_fade_color_factor: [f32; 4],
	#[serde(default)]
	pub distance_fade_rim_color_factor: [f32; 4],
	#[serde(default = "default_liltoon_distance_fade_rim_fresnel_power")]
	pub distance_fade_rim_fresnel_power_factor: f32,
	#[serde(default)]
	pub distance_fade_mode_factor: f32,
	#[serde(default)]
	pub light_direction_override_factor: [f32; 4],
	/// `_FakeShadowVector` of the FakeShadow shader: a flat copy of the mesh, moved away from the light.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fake_shadow_vector_factor: Option<[f32; 4]>,
	#[serde(default = "default_liltoon_light_min_limit")]
	pub light_min_limit_factor: f32,
	#[serde(default = "one_f32")]
	pub light_max_limit_factor: f32,
	#[serde(default)]
	pub monochrome_lighting_factor: f32,
	#[serde(default)]
	pub as_unlit_factor: f32,
	#[serde(default)]
	pub vertex_light_strength_factor: f32,
	#[serde(default = "one_f32")]
	pub aa_strength_factor: f32,
	#[serde(default)]
	pub gsaa_strength_factor: f32,
	#[serde(default)]
	pub pipeline_state: UnaLilToonLikePipelineState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaLilToonLikeMaterial {
	#[serde(default)]
	pub source_profile: UnaLilToonLikeSourceProfile,
	#[serde(default)]
	pub runtime_variant: UnaLilToonLikeRuntimeVariant,
	#[serde(default)]
	pub color_factor_color_space: UnaColorFactorColorSpace,
	#[serde(default)]
	pub flip_backface_normal_factor: f32,
	#[serde(default)]
	pub main_color: UnaLilToonLikeMainColor,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub texture_uv_offset_scales: BTreeMap<String, [f32; 4]>,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub texture_uv_mode_factors: BTreeMap<String, f32>,
	#[serde(default)]
	pub rendering: UnaLilToonLikeRendering,
	#[serde(default)]
	pub normal: UnaLilToonLikeNormal,
	#[serde(default)]
	pub shadow: UnaLilToonLikeShadow,
	#[serde(default)]
	pub matcap: UnaLilToonLikeMatcap,
	#[serde(default)]
	pub reflection: UnaLilToonLikeReflection,
	#[serde(default)]
	pub rim: UnaLilToonLikeRim,
	#[serde(default)]
	pub emission: UnaLilToonLikeEmission,
	#[serde(default)]
	pub audio_link: UnaLilToonLikeAudioLink,
	#[serde(default)]
	pub outline: UnaLilToonLikeOutline,
	#[serde(default)]
	pub backlight: UnaLilToonLikeBacklight,
	#[serde(default)]
	pub glitter: UnaLilToonLikeGlitter,
	#[serde(default)]
	pub dissolve: UnaLilToonLikeDissolve,
	#[serde(default)]
	pub parallax: UnaLilToonLikeParallax,
	#[serde(default)]
	pub id_mask: UnaLilToonLikeIdMask,
	#[serde(default)]
	pub udim_discard: UnaLilToonLikeUdimDiscard,
	#[serde(default)]
	pub alpha_mask: UnaLilToonLikeAlphaMask,
	#[serde(default)]
	pub fur: UnaLilToonLikeFur,
	#[serde(default)]
	pub blend_state: UnaLilToonLikeBlendState,
	/// Set when a VRM's MToon must be drawn with MToon's own formulas instead of lilToon's.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mtoon: Option<UnaMtoonShading>,
}

/// Which MToon a material was written for. The two versions light, add rims and read textures differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaMtoonVersion {
	/// `VRM/MToon`, stored in VRM 0.x `materialProperties`.
	V0,
	/// `VRMC_materials_mtoon`.
	V1,
}

/// MToon values that have no place among the lilToon ones.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaMtoonShading {
	pub version: UnaMtoonVersion,
	pub rim_lift_factor: f32,
	pub gi_equalization_factor: f32,
	/// 0.x: how much the shading grade texture darkens. 1.0: how far the shading shift texture moves the boundary.
	pub shade_texture_factor: f32,
	/// 0.x only: how far the light's color is taken away, leaving its brightness.
	pub light_color_attenuation_factor: f32,
	/// The outline width is a share of the picture's height instead of meters.
	pub outline_in_screen: bool,
	/// 0.x: the distance past which a screen outline gets thinner. `None` in 1.0, where the field of view decides.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub outline_max_distance: Option<f32>,
}

impl UnaLilToonLikeMaterial {
	pub fn is_gem_profile(&self) -> bool {
		self.runtime_variant == UnaLilToonLikeRuntimeVariant::Gem
	}

	pub fn is_refraction_profile(&self) -> bool {
		self.runtime_variant == UnaLilToonLikeRuntimeVariant::Refraction
	}

	pub fn needs_screen_refraction(&self) -> bool {
		self.is_gem_profile() || (self.is_refraction_profile() && self.reflection.gem_refraction_strength_factor.abs() > 0.00001)
	}

	pub fn uses_reflection_source_cube(&self) -> bool {
		self.reflection.cube_override_factor > 0.5 || self.is_gem_profile()
	}

	pub fn from_mtoon_compat(mtoon: &UnaMtoonMaterial, emissive_factor: [f32; 3], emissive_texture_index: Option<usize>) -> Self {
		let mut out = Self {
			source_profile: UnaLilToonLikeSourceProfile::Unknown,
			runtime_variant: UnaLilToonLikeRuntimeVariant::UNToon,
			..Default::default()
		};

		let toony = mtoon.shading_toony_factor.clamp(0.0, 1.0);
		let shift = mtoon.shading_shift_factor.clamp(-1.0, 1.0);
		out.shadow.enabled_factor = 1.0;
		out.shadow.strength_factor = 1.0;
		out.shadow.color_factor = mtoon.shade_color_factor;
		out.shadow.color_texture_index = mtoon.shade_multiply_texture_index;
		// MToon shadingShiftTexture shifts the shading threshold rather than scaling shadow strength.
		out.shadow.strength_mask_texture_index = None;
		if let Some(version) = mtoon.version {
			out.shadow.strength_mask_texture_index = mtoon.shading_shift_texture_index;
			out.mtoon = Some(UnaMtoonShading {
				version,
				rim_lift_factor: mtoon.parametric_rim_lift_factor,
				gi_equalization_factor: mtoon.gi_equalization_factor,
				shade_texture_factor: if mtoon.shading_shift_texture_index.is_some() {
					mtoon.shading_shift_texture_scale
				} else {
					0.0
				},
				light_color_attenuation_factor: mtoon.light_color_attenuation_factor,
				outline_in_screen: mtoon.outline_width_mode == UnaMtoonOutlineWidthMode::ScreenCoordinates,
				outline_max_distance: mtoon.outline_scaled_max_distance,
			});
		}
		// VRM 1.0 MToon: linearstep(-1 + toony, 1 - toony, dot(N, L) + shift)
		// in [0, 1] half-Lambert space: center = 0.5 - 0.5 * shift, width = 1.0 - toony.
		out.shadow.border_factor = (0.5 - 0.5 * shift).clamp(0.0, 1.0);
		out.shadow.blur_factor = (1.0 - toony).clamp(0.0, 1.0);
		// MToon shadeColorFactor * shadeMultiplyTexture already encodes the full shade albedo;
		// do not multiply baseColor a second time via lilToon _ShadowMainStrength.
		out.shadow.main_strength_factor = 0.0;
		// MToon has no lilToon colored shadow border band; clear the default reddish tint.
		out.shadow.border_range_factor = 0.0;
		out.shadow.border_color_factor = [0.0, 0.0, 0.0];

		out.matcap.enabled_factor = if mtoon.matcap_texture_index.is_some() { 1.0 } else { 0.0 };
		out.matcap.color_factor = [mtoon.matcap_factor[0], mtoon.matcap_factor[1], mtoon.matcap_factor[2]];
		out.matcap.texture_index = mtoon.matcap_texture_index;
		out.matcap.blend_factor = 1.0;
		out.matcap.main_strength_factor = 1.0;
		out.matcap.enable_lighting_factor = 0.0;

		out.rim.enabled_factor =
			if mtoon.rim_multiply_texture_index.is_some() || mtoon.parametric_rim_color_factor.iter().any(|value| value.abs() > 0.00001) {
				1.0
			} else {
				0.0
			};
		out.rim.color_factor = [
			mtoon.parametric_rim_color_factor[0],
			mtoon.parametric_rim_color_factor[1],
			mtoon.parametric_rim_color_factor[2],
			1.0,
		];
		out.rim.texture_index = mtoon.rim_multiply_texture_index;
		out.rim.fresnel_power_factor = mtoon.parametric_rim_fresnel_power_factor;
		out.rim.main_strength_factor = 1.0;
		out.rim.enable_lighting_factor = mtoon.rim_lighting_mix_factor.clamp(0.0, 1.0);

		out.reflection.enabled_factor = if mtoon.reflection_cube_texture_index.is_some() { 1.0 } else { 0.0 };
		out.reflection.cube_texture_index = mtoon.reflection_cube_texture_index;
		out.reflection.cube_override_factor = out.reflection.enabled_factor;
		out.reflection.apply_reflection_factor = out.reflection.enabled_factor;

		out.outline.enabled_factor = if mtoon.outline_width_factor > 0.0 && mtoon.outline_width_mode != UnaMtoonOutlineWidthMode::None {
			1.0
		} else {
			0.0
		};
		out.outline.width_factor = mtoon.outline_width_factor;
		out.outline.width_mask_texture_index = mtoon.outline_width_multiply_texture_index;
		out.outline.color_factor = [
			mtoon.outline_color_factor[0],
			mtoon.outline_color_factor[1],
			mtoon.outline_color_factor[2],
			1.0,
		];
		out.outline.enable_lighting_factor = mtoon.outline_lighting_mix_factor.clamp(0.0, 1.0);

		out.main_color.main_uv_scroll_rotate_factor = [
			mtoon.uv_animation_scroll_x_speed_factor,
			mtoon.uv_animation_scroll_y_speed_factor,
			mtoon.uv_animation_rotation_speed_factor,
			0.0,
		];
		out.main_color.uv_animation_mask_texture_index = mtoon.uv_animation_mask_texture_index;

		out.emission.enabled_factor = if emissive_texture_index.is_some() || emissive_factor.iter().any(|value| value.abs() > 0.00001) {
			1.0
		} else {
			0.0
		};
		out.emission.color_factor = [emissive_factor[0], emissive_factor[1], emissive_factor[2], 1.0];
		out.emission.texture_index = emissive_texture_index;
		out.emission.main_strength_factor = 1.0;
		out.emission.blend_factor = 1.0;
		if out.mtoon.is_some() {
			// An expression can light a rim or an emission that starts black.
			out.rim.enabled_factor = 1.0;
			out.emission.enabled_factor = 1.0;
		}
		out
	}
}

impl Default for UnaLilToonLikeShadow {
	fn default() -> Self {
		Self {
			enabled_factor: 1.0,
			color_factor: [0.0, 0.0, 0.0],
			color_texture_index: None,
			strength_mask_texture_index: None,
			border_mask_texture_index: None,
			blur_mask_texture_index: None,
			strength_factor: 1.0,
			border_factor: default_liltoon_shadow_border(),
			blur_factor: default_liltoon_shadow_blur(),
			border_range_factor: 0.0,
			main_strength_factor: default_liltoon_shadow_main_strength(),
			env_strength_factor: default_liltoon_shadow_env_strength(),
			border_color_factor: default_liltoon_shadow_border_color(),
			post_ao_factor: 0.0,
			backface_force_shadow_factor: 0.0,
			mask_type: 0,
			flat_border_factor: 1.0,
			flat_blur_factor: 1.0,
			ao_shift_factor: default_liltoon_shadow_ao_shift(),
			ao_shift2_factor: default_liltoon_shadow_ao_shift2(),
			normal_strength_factor: 1.0,
			receive_factor: 0.0,
			second_color_factor: [0.0, 0.0, 0.0, 0.0],
			second_color_texture_index: None,
			second_border_factor: 0.0,
			second_blur_factor: 0.0,
			second_normal_strength_factor: 1.0,
			second_receive_factor: 0.0,
			third_color_factor: [0.0, 0.0, 0.0, 0.0],
			third_color_texture_index: None,
			third_border_factor: 0.0,
			third_blur_factor: 0.0,
			third_normal_strength_factor: 1.0,
			third_receive_factor: 0.0,
		}
	}
}

impl Default for UnaLilToonLikeMainColor {
	fn default() -> Self {
		Self {
			main_texture_hsvg_factor: default_liltoon_main_texture_hsvg(),
			main_uv_scroll_rotate_factor: [0.0, 0.0, 0.0, 0.0],
			uv_animation_mask_texture_index: None,
			main_color_adjust_mask_texture_index: None,
			gradation_enabled_factor: 0.0,
			gradation_texture_index: None,
			gradation_strength_factor: 0.0,
			second_enabled_factor: 0.0,
			second_texture_index: None,
			second_blend_mask_texture_index: None,
			second_color_factor: [1.0, 1.0, 1.0, 1.0],
			second_blend_mode: UnaLilToonLikeBlendMode::default(),
			second_enable_lighting_factor: 1.0,
			second_alpha_mode_factor: 0.0,
			second_cull_factor: 0.0,
			second_distance_fade_factor: default_liltoon_layer_distance_fade(),
			second_decal_flags_factor: [0.0, 0.0, 0.0, 0.0],
			second_decal_transform_factor: [0.0, 0.0, 0.0, 0.0],
			second_decal_animation_factor: [0.0, 0.0, 0.0, 0.0],
			second_decal_sub_param_factor: [0.0, 0.0, 0.0, 0.0],
			second_dissolve: UnaLilToonLikeDissolve::default(),
			third_enabled_factor: 0.0,
			third_texture_index: None,
			third_blend_mask_texture_index: None,
			third_color_factor: [1.0, 1.0, 1.0, 1.0],
			third_blend_mode: UnaLilToonLikeBlendMode::default(),
			third_enable_lighting_factor: 1.0,
			third_alpha_mode_factor: 0.0,
			third_cull_factor: 0.0,
			third_distance_fade_factor: default_liltoon_layer_distance_fade(),
			third_decal_flags_factor: [0.0, 0.0, 0.0, 0.0],
			third_decal_transform_factor: [0.0, 0.0, 0.0, 0.0],
			third_decal_animation_factor: [0.0, 0.0, 0.0, 0.0],
			third_decal_sub_param_factor: [0.0, 0.0, 0.0, 0.0],
			third_dissolve: UnaLilToonLikeDissolve::default(),
		}
	}
}

impl Default for UnaLilToonLikeNormal {
	fn default() -> Self {
		Self {
			second_enabled_factor: 0.0,
			second_texture_index: None,
			second_scale_mask_texture_index: None,
			second_scale_factor: 1.0,
		}
	}
}

impl Default for UnaLilToonLikeMatcap {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			color_factor: [1.0, 1.0, 1.0],
			color_alpha_factor: 1.0,
			texture_index: None,
			blend_mask_texture_index: None,
			bump_texture_index: None,
			blend_factor: 1.0,
			main_strength_factor: 0.0,
			enable_lighting_factor: 0.0,
			blend_mode: UnaLilToonLikeBlendMode::default(),
			normal_strength_factor: 1.0,
			custom_normal_factor: 0.0,
			bump_scale_factor: 1.0,
			shadow_mask_factor: 0.0,
			apply_transparency_factor: 1.0,
			lod_factor: 0.0,
			backface_mask_factor: 0.0,
			perspective_factor: 1.0,
			z_rotation_cancel_factor: 1.0,
			vr_parallax_strength_factor: 1.0,
			blend_uv1_factor: [0.0, 0.0],
			second_enabled_factor: 0.0,
			second_texture_index: None,
			second_blend_mask_texture_index: None,
			second_bump_texture_index: None,
			second_color_factor: [1.0, 1.0, 1.0, 1.0],
			second_main_strength_factor: 0.0,
			second_blend_factor: 1.0,
			second_enable_lighting_factor: 1.0,
			second_shadow_mask_factor: 0.0,
			second_apply_transparency_factor: 1.0,
			second_blend_mode: UnaLilToonLikeBlendMode::default(),
			second_normal_strength_factor: 1.0,
			second_custom_normal_factor: 0.0,
			second_bump_scale_factor: 1.0,
			second_lod_factor: 0.0,
			second_backface_mask_factor: 0.0,
			second_perspective_factor: 1.0,
			second_z_rotation_cancel_factor: 1.0,
			second_vr_parallax_strength_factor: 1.0,
			second_blend_uv1_factor: [0.0, 0.0],
		}
	}
}

impl Default for UnaLilToonLikeReflection {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			color_factor: [1.0, 1.0, 1.0, 1.0],
			smoothness_factor: default_liltoon_smoothness(),
			metallic_factor: 0.0,
			metallic_texture_index: None,
			reflectance_factor: default_liltoon_reflectance(),
			apply_specular_factor: 1.0,
			apply_specular_forward_add_factor: 1.0,
			apply_reflection_factor: 1.0,
			apply_transparency_factor: 1.0,
			specular_toon_factor: 1.0,
			specular_border_factor: default_liltoon_specular_border(),
			specular_blur_factor: 0.0,
			specular_normal_strength_factor: 1.0,
			reflection_normal_strength_factor: 1.0,
			cube_enable_lighting_factor: 1.0,
			cube_color_factor: [0.0, 0.0, 0.0, 1.0],
			cube_override_factor: 0.0,
			blend_mode: UnaLilToonLikeBlendMode::default(),
			anisotropy_enabled_factor: 0.0,
			anisotropy_scale_factor: 1.0,
			anisotropy_shift_factor: 0.0,
			anisotropy_shift_noise_scale_factor: 0.0,
			anisotropy_specular_strength_factor: 1.0,
			anisotropy_tangent_width_factor: 1.0,
			anisotropy_bitangent_width_factor: 1.0,
			anisotropy_to_reflection_factor: 0.0,
			anisotropy_to_matcap_factor: 0.0,
			anisotropy_to_second_matcap_factor: 0.0,
			anisotropy_second_shift_factor: 0.0,
			anisotropy_second_shift_noise_scale_factor: 0.0,
			anisotropy_second_specular_strength_factor: 0.0,
			anisotropy_second_tangent_width_factor: 1.0,
			anisotropy_second_bitangent_width_factor: 1.0,
			gem_env_color_factor: [1.0, 1.0, 1.0, 1.0],
			gem_env_contrast_factor: 1.0,
			gem_refraction_fresnel_power_factor: default_liltoon_refraction_fresnel_power(),
			gem_refraction_strength_factor: default_liltoon_gem_refraction_strength(),
			refraction_color_factor: [1.0, 1.0, 1.0, 1.0],
			refraction_color_from_main_factor: 0.0,
			gem_chromatic_aberration_factor: default_liltoon_gem_chromatic_aberration(),
			gem_particle_loop_factor: default_liltoon_gem_particle_loop(),
			gem_particle_color_factor: default_liltoon_gem_particle_color(),
			gem_vr_parallax_strength_factor: 1.0,
			cube_texture_index: None,
			color_texture_index: None,
			smoothness_texture_index: None,
			anisotropy_tangent_texture_index: None,
			anisotropy_scale_mask_texture_index: None,
			anisotropy_shift_noise_mask_texture_index: None,
		}
	}
}

impl Default for UnaLilToonLikeRim {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			color_factor: [1.0, 1.0, 1.0, 1.0],
			texture_index: None,
			main_strength_factor: 0.0,
			border_factor: default_liltoon_rim_border(),
			blur_factor: default_liltoon_rim_blur(),
			fresnel_power_factor: default_liltoon_rim_fresnel_power(),
			enable_lighting_factor: 1.0,
			blend_mode: UnaLilToonLikeBlendMode::default(),
			shadow_mask_factor: 0.0,
			apply_transparency_factor: 1.0,
			normal_strength_factor: 1.0,
			backface_mask_factor: 1.0,
			directional_strength_factor: 0.0,
			directional_range_factor: 0.0,
			indirect_color_factor: [1.0, 1.0, 1.0, 1.0],
			indirect_range_factor: 0.0,
			indirect_border_factor: default_liltoon_rim_border(),
			indirect_blur_factor: default_liltoon_rim_blur(),
			shade_enabled_factor: 0.0,
			shade_color_factor: default_liltoon_rim_shade_color(),
			shade_mask_texture_index: None,
			shade_border_factor: default_liltoon_rim_border(),
			shade_blur_factor: default_liltoon_rim_blur(),
			shade_fresnel_power_factor: default_liltoon_rim_fresnel_power(),
			shade_normal_strength_factor: 1.0,
		}
	}
}

impl Default for UnaLilToonLikeEmission {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			color_factor: [0.0, 0.0, 0.0, 1.0],
			texture_index: None,
			blend_mask_texture_index: None,
			main_strength_factor: 0.0,
			blend_factor: 1.0,
			blend_mode: UnaLilToonLikeBlendMode::default(),
			blink_factor: default_liltoon_emission_blink(),
			fluorescence_factor: 0.0,
			parallax_depth_factor: 0.0,
			uv_scroll_rotate_factor: [0.0, 0.0, 0.0, 0.0],
			blend_mask_uv_scroll_rotate_factor: [0.0, 0.0, 0.0, 0.0],
			gradation_enabled_factor: 0.0,
			gradation_texture_index: None,
			gradation_speed_factor: 1.0,
			second_enabled_factor: 0.0,
			second_color_factor: [0.0, 0.0, 0.0, 0.0],
			second_texture_index: None,
			second_blend_mask_texture_index: None,
			second_blend_factor: 1.0,
			second_blend_mode: UnaLilToonLikeBlendMode::default(),
			second_blink_factor: default_liltoon_emission_blink(),
			second_fluorescence_factor: 0.0,
			second_parallax_depth_factor: 0.0,
			second_uv_scroll_rotate_factor: [0.0, 0.0, 0.0, 0.0],
			second_blend_mask_uv_scroll_rotate_factor: [0.0, 0.0, 0.0, 0.0],
			second_main_strength_factor: 0.0,
			second_gradation_enabled_factor: 0.0,
			second_gradation_texture_index: None,
			second_gradation_speed_factor: 1.0,
		}
	}
}

impl Default for UnaLilToonLikeAudioLink {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			default_value_factor: default_liltoon_audio_link_default_value(),
			uv_mode_factor: 1.0,
			uv_params_factor: default_liltoon_audio_link_uv_params(),
			start_factor: [0.0, 0.0, 0.0, 0.0],
			mask_texture_index: None,
			mask_uv_scroll_rotate_factor: [0.0, 0.0, 0.0, 0.0],
			mask_uv_mode_factor: 0.0,
			to_main_second_factor: 0.0,
			to_main_third_factor: 0.0,
			to_emission_factor: 0.0,
			to_emission_gradation_factor: 0.0,
			to_emission_second_factor: 0.0,
			to_emission_second_gradation_factor: 0.0,
			to_vertex_factor: 0.0,
			vertex_uv_mode_factor: 1.0,
			vertex_uv_params_factor: default_liltoon_audio_link_uv_params(),
			vertex_start_factor: [0.0, 0.0, 0.0, 0.0],
			vertex_strength_factor: default_liltoon_audio_link_vertex_strength(),
			as_local_factor: 0.0,
			local_map_texture_index: None,
			local_map_params_factor: default_liltoon_audio_link_local_map_params(),
		}
	}
}

impl Default for UnaLilToonLikeOutline {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			color_factor: [0.6, 0.56, 0.73, 1.0],
			lit_color_factor: [1.0, 0.2, 0.0, 0.0],
			texture_index: None,
			width_mask_texture_index: None,
			width_factor: 0.0,
			fix_width_factor: default_liltoon_outline_fix_width(),
			enable_lighting_factor: 1.0,
			lit_scale_factor: 10.0,
			lit_offset_factor: -8.0,
			lit_apply_tex_factor: 0.0,
			lit_shadow_receive_factor: 0.0,
			z_bias_factor: 0.0,
			texture_hsvg_factor: default_hsvg(),
			vertex_width_mode_factor: 0.0,
		}
	}
}

impl Default for UnaLilToonLikeBacklight {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			color_factor: [0.85, 0.8, 0.7, 1.0],
			texture_index: None,
			main_strength_factor: 0.0,
			normal_strength_factor: 1.0,
			border_factor: default_liltoon_rim_border(),
			blur_factor: default_liltoon_rim_blur(),
			directivity_factor: 5.0,
			view_strength_factor: 1.0,
			receive_shadow_factor: 1.0,
			backface_mask_factor: 1.0,
		}
	}
}

impl Default for UnaLilToonLikeGlitter {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			color_factor: [1.0, 1.0, 1.0, 1.0],
			color_texture_index: None,
			shape_texture_index: None,
			params1_factor: default_liltoon_glitter_params1(),
			params2_factor: default_liltoon_glitter_params2(),
			atlas_factor: [1.0, 1.0, 0.0, 0.0],
			main_strength_factor: 0.0,
			normal_strength_factor: 1.0,
			post_contrast_factor: 1.0,
			sensitivity_factor: default_liltoon_glitter_sensitivity(),
			enable_lighting_factor: 1.0,
			shadow_mask_factor: 0.0,
			apply_transparency_factor: 1.0,
			backface_mask_factor: 0.0,
			scale_randomize_factor: 0.0,
			uv_mode_factor: 0.0,
			color_texture_uv_mode_factor: 0.0,
			apply_shape_factor: 0.0,
			angle_randomize_factor: 0.0,
			vr_parallax_strength_factor: 0.0,
		}
	}
}

impl Default for UnaLilToonLikeAlphaMask {
	fn default() -> Self {
		Self {
			mode_factor: 0.0,
			texture_index: None,
			scale_factor: 1.0,
			value_factor: 0.0,
		}
	}
}

impl Default for UnaLilToonLikeDissolve {
	fn default() -> Self {
		Self {
			mask_texture_index: None,
			noise_mask_texture_index: None,
			color_factor: default_liltoon_dissolve_color(),
			params_factor: default_liltoon_dissolve_params(),
			position_factor: [0.0, 0.0, 0.0, 0.0],
			noise_strength_factor: default_liltoon_dissolve_noise_strength(),
			noise_uv_scroll_rotate_factor: [0.0, 0.0, 0.0, 0.0],
		}
	}
}

impl Default for UnaLilToonLikeParallax {
	fn default() -> Self {
		Self {
			enabled_factor: 0.0,
			pom_enabled_factor: 0.0,
			texture_index: None,
			scale_factor: default_liltoon_parallax_scale(),
			offset_factor: default_liltoon_parallax_offset(),
		}
	}
}

impl Default for UnaLilToonLikeIdMask {
	fn default() -> Self {
		Self {
			compile_factor: 0.0,
			from_factor: default_liltoon_id_mask_from(),
			is_bitmap_factor: 0.0,
			controls_dissolve_factor: 0.0,
			flags_factor: [0.0; 8],
			prior_flags_factor: [0.0; 8],
			indices_factor: [0; 8],
		}
	}
}

impl Default for UnaLilToonLikeUdimDiscard {
	fn default() -> Self {
		Self {
			compile_factor: 0.0,
			mode_factor: 0.0,
			uv_factor: 0.0,
			row0_factor: [0.0; 4],
			row1_factor: [0.0; 4],
			row2_factor: [0.0; 4],
			row3_factor: [0.0; 4],
		}
	}
}

impl Default for UnaLilToonLikeFur {
	fn default() -> Self {
		Self {
			cull_factor: 0.0,
			enabled_factor: 0.0,
			layer_count_factor: 0.0,
			vector_factor: [0.0, 0.0, 0.0, 0.0],
			vertex_color_to_vector_factor: 0.0,
			vector_scale_factor: 1.0,
			gravity_factor: 0.0,
			shell_ao_factor: 0.0,
			root_offset_factor: 0.0,
			cutout_length_factor: default_liltoon_fur_cutout_length(),
			randomize_factor: 0.0,
			noise_tiling_factor: 1.0,
			noise_offset_factor: 0.0,
			rim_color_factor: default_liltoon_fur_rim_color(),
			rim_fresnel_power_factor: default_liltoon_fur_rim_fresnel_power(),
			rim_anti_light_factor: default_liltoon_fur_rim_anti_light(),
			vector_texture_index: None,
			length_mask_texture_index: None,
			noise_mask_texture_index: None,
			mask_texture_index: None,
		}
	}
}

impl Default for UnaLilToonLikeBlendState {
	fn default() -> Self {
		Self {
			source_factor: 1.0,
			destination_factor: 0.0,
			operation_factor: 0.0,
			alpha_source_factor: 1.0,
			alpha_destination_factor: default_liltoon_alpha_destination_factor(),
			alpha_operation_factor: 0.0,
			forward_add_alpha_source_factor: 0.0,
			forward_add_alpha_destination_factor: 1.0,
			forward_add_alpha_operation_factor: default_liltoon_forward_add_alpha_operation_factor(),
			alpha_boost_factor: 1.0,
			subpass_cutoff_factor: default_liltoon_subpass_cutoff(),
			pre_cutoff_factor: default_liltoon_pre_cutoff(),
			zwrite_factor: 1.0,
			ztest: default_liltoon_ztest(),
			back_pass: true,
			pre_zwrite_factor: 1.0,
			pre_ztest: default_liltoon_ztest(),
			alpha_to_mask_factor: 0.0,
			pre_cull_factor: default_liltoon_precull_factor(),
		}
	}
}

fn default_liltoon_stencil_mask() -> u8 {
	255
}

fn default_liltoon_stencil_compare() -> u8 {
	8
}

fn default_liltoon_color_mask() -> u8 {
	15
}

impl Default for UnaLilToonLikeStencilState {
	fn default() -> Self {
		Self {
			reference: 0,
			read_mask: default_liltoon_stencil_mask(),
			write_mask: default_liltoon_stencil_mask(),
			compare: default_liltoon_stencil_compare(),
			pass_op: 0,
			fail_op: 0,
			depth_fail_op: 0,
		}
	}
}

impl Default for UnaLilToonLikePipelineState {
	fn default() -> Self {
		Self {
			stencil: UnaLilToonLikeStencilState::default(),
			outline_stencil: UnaLilToonLikeStencilState::default(),
			fur_stencil: UnaLilToonLikeStencilState::default(),
			color_mask: default_liltoon_color_mask(),
			outline_color_mask: default_liltoon_color_mask(),
			fur_color_mask: default_liltoon_color_mask(),
		}
	}
}

impl Default for UnaLilToonLikeRendering {
	fn default() -> Self {
		Self {
			render_queue_number: None,
			backface_color_factor: [0.0, 0.0, 0.0, 0.0],
			distance_fade_factor: default_liltoon_distance_fade(),
			distance_fade_color_factor: default_liltoon_distance_fade_color(),
			distance_fade_rim_color_factor: [0.0, 0.0, 0.0, 0.0],
			distance_fade_rim_fresnel_power_factor: default_liltoon_distance_fade_rim_fresnel_power(),
			distance_fade_mode_factor: 0.0,
			light_direction_override_factor: [0.0, 0.0, 0.0, 0.0],
			fake_shadow_vector_factor: None,
			light_min_limit_factor: default_liltoon_light_min_limit(),
			light_max_limit_factor: 1.0,
			monochrome_lighting_factor: 0.0,
			as_unlit_factor: 0.0,
			vertex_light_strength_factor: 0.0,
			aa_strength_factor: 1.0,
			gsaa_strength_factor: 0.0,
			pipeline_state: UnaLilToonLikePipelineState::default(),
		}
	}
}

impl Default for UnaLilToonLikeMaterial {
	fn default() -> Self {
		Self {
			source_profile: UnaLilToonLikeSourceProfile::Unknown,
			runtime_variant: UnaLilToonLikeRuntimeVariant::UNToon,
			color_factor_color_space: UnaColorFactorColorSpace::Linear,
			flip_backface_normal_factor: 0.0,
			main_color: UnaLilToonLikeMainColor::default(),
			texture_uv_offset_scales: BTreeMap::new(),
			texture_uv_mode_factors: BTreeMap::new(),
			rendering: UnaLilToonLikeRendering::default(),
			normal: UnaLilToonLikeNormal::default(),
			shadow: UnaLilToonLikeShadow::default(),
			matcap: UnaLilToonLikeMatcap::default(),
			reflection: UnaLilToonLikeReflection::default(),
			rim: UnaLilToonLikeRim::default(),
			emission: UnaLilToonLikeEmission::default(),
			audio_link: UnaLilToonLikeAudioLink::default(),
			outline: UnaLilToonLikeOutline::default(),
			backlight: UnaLilToonLikeBacklight::default(),
			glitter: UnaLilToonLikeGlitter::default(),
			dissolve: UnaLilToonLikeDissolve::default(),
			parallax: UnaLilToonLikeParallax::default(),
			id_mask: UnaLilToonLikeIdMask::default(),
			udim_discard: UnaLilToonLikeUdimDiscard::default(),
			alpha_mask: UnaLilToonLikeAlphaMask::default(),
			fur: UnaLilToonLikeFur::default(),
			blend_state: UnaLilToonLikeBlendState::default(),
			mtoon: None,
		}
	}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaMtoonMaterial {
	/// `None` for MToon values that did not come from a VRM; those keep the lilToon formulas.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub version: Option<UnaMtoonVersion>,
	#[serde(default)]
	pub transparent_with_z_write: bool,
	#[serde(default)]
	pub render_queue_offset_number: i32,
	#[serde(default)]
	pub shade_color_factor: [f32; 3],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shade_multiply_texture_index: Option<usize>,
	#[serde(default)]
	pub shading_shift_factor: f32,
	/// 1.0: the shading shift texture. 0.x: the shading grade texture.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shading_shift_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub shading_shift_texture_scale: f32,
	#[serde(default = "default_mtoon_shading_toony")]
	pub shading_toony_factor: f32,
	#[serde(default = "default_mtoon_gi_equalization")]
	pub gi_equalization_factor: f32,
	#[serde(default)]
	pub light_color_attenuation_factor: f32,
	#[serde(default = "one_vec3")]
	pub matcap_factor: [f32; 3],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub matcap_texture_index: Option<usize>,
	#[serde(default)]
	pub parametric_rim_color_factor: [f32; 3],
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub rim_multiply_texture_index: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reflection_cube_texture_index: Option<usize>,
	#[serde(default = "one_f32")]
	pub rim_lighting_mix_factor: f32,
	#[serde(default = "default_mtoon_rim_fresnel_power")]
	pub parametric_rim_fresnel_power_factor: f32,
	#[serde(default)]
	pub parametric_rim_lift_factor: f32,
	#[serde(default)]
	pub outline_width_mode: UnaMtoonOutlineWidthMode,
	#[serde(default)]
	pub outline_width_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub outline_scaled_max_distance: Option<f32>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub outline_width_multiply_texture_index: Option<usize>,
	#[serde(default)]
	pub outline_color_factor: [f32; 3],
	#[serde(default = "one_f32")]
	pub outline_lighting_mix_factor: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub uv_animation_mask_texture_index: Option<usize>,
	/// Base UV transform shared by the current toon compatibility paths:
	/// `[offset_x, offset_y, scale_x, scale_y]`.
	#[serde(default = "default_uv_offset_scale")]
	pub uv_offset_scale: [f32; 4],
	#[serde(default)]
	pub uv_animation_scroll_x_speed_factor: f32,
	#[serde(default)]
	pub uv_animation_scroll_y_speed_factor: f32,
	#[serde(default)]
	pub uv_animation_rotation_speed_factor: f32,
}

impl Default for UnaMtoonMaterial {
	fn default() -> Self {
		Self {
			version: None,
			transparent_with_z_write: false,
			render_queue_offset_number: 0,
			shade_color_factor: [0.0, 0.0, 0.0],
			shade_multiply_texture_index: None,
			shading_shift_factor: 0.0,
			shading_shift_texture_index: None,
			shading_shift_texture_scale: 1.0,
			shading_toony_factor: default_mtoon_shading_toony(),
			gi_equalization_factor: default_mtoon_gi_equalization(),
			light_color_attenuation_factor: 0.0,
			matcap_factor: one_vec3(),
			matcap_texture_index: None,
			parametric_rim_color_factor: [0.0, 0.0, 0.0],
			rim_multiply_texture_index: None,
			reflection_cube_texture_index: None,
			rim_lighting_mix_factor: 1.0,
			parametric_rim_fresnel_power_factor: default_mtoon_rim_fresnel_power(),
			parametric_rim_lift_factor: 0.0,
			outline_width_mode: UnaMtoonOutlineWidthMode::None,
			outline_width_factor: 0.0,
			outline_scaled_max_distance: None,
			outline_width_multiply_texture_index: None,
			outline_color_factor: [0.0, 0.0, 0.0],
			outline_lighting_mix_factor: 1.0,
			uv_animation_mask_texture_index: None,
			uv_offset_scale: default_uv_offset_scale(),
			uv_animation_scroll_x_speed_factor: 0.0,
			uv_animation_scroll_y_speed_factor: 0.0,
			uv_animation_rotation_speed_factor: 0.0,
		}
	}
}

fn one_f32() -> f32 {
	1.0
}

fn true_bool() -> bool {
	true
}

fn one_vec3() -> [f32; 3] {
	[1.0, 1.0, 1.0]
}

fn one_vec4() -> [f32; 4] {
	[1.0, 1.0, 1.0, 1.0]
}

fn default_uv_offset_scale() -> [f32; 4] {
	[0.0, 0.0, 1.0, 1.0]
}

fn default_mtoon_shading_toony() -> f32 {
	0.9
}

fn default_mtoon_gi_equalization() -> f32 {
	0.9
}

fn default_liltoon_shadow_border() -> f32 {
	0.5
}

fn default_liltoon_shadow_blur() -> f32 {
	0.1
}

fn default_liltoon_shadow_main_strength() -> f32 {
	0.0
}

fn default_liltoon_shadow_env_strength() -> f32 {
	0.0
}

fn default_liltoon_shadow_border_color() -> [f32; 3] {
	[1.0, 0.1, 0.0]
}

fn default_liltoon_shadow_ao_shift() -> [f32; 4] {
	[1.0, 0.0, 1.0, 0.0]
}

fn default_liltoon_shadow_ao_shift2() -> [f32; 4] {
	[1.0, 0.0, 0.0, 0.0]
}

fn default_liltoon_glitter_params1() -> [f32; 4] {
	[256.0, 256.0, 0.16, 50.0]
}

fn default_liltoon_glitter_params2() -> [f32; 4] {
	[0.25, 0.0, 0.0, 0.0]
}

fn default_liltoon_glitter_sensitivity() -> f32 {
	0.25
}

fn default_liltoon_dissolve_color() -> [f32; 4] {
	[1.0, 1.0, 1.0, 1.0]
}

fn default_liltoon_dissolve_params() -> [f32; 4] {
	[0.0, 0.0, 0.5, 0.1]
}

fn default_liltoon_dissolve_noise_strength() -> f32 {
	0.1
}

fn default_liltoon_layer_distance_fade() -> [f32; 4] {
	[0.0, 0.0, 0.0, 0.0]
}

fn default_liltoon_parallax_scale() -> f32 {
	0.02
}

fn default_liltoon_parallax_offset() -> f32 {
	0.5
}

fn default_liltoon_id_mask_from() -> f32 {
	8.0
}

fn default_liltoon_smoothness() -> f32 {
	0.5
}

fn default_liltoon_reflectance() -> f32 {
	0.5
}

fn default_liltoon_refraction_fresnel_power() -> f32 {
	5.0
}

fn default_liltoon_gem_refraction_strength() -> f32 {
	0.5
}

fn default_liltoon_gem_chromatic_aberration() -> f32 {
	0.02
}

fn default_liltoon_gem_particle_loop() -> f32 {
	8.0
}

fn default_liltoon_gem_particle_color() -> [f32; 4] {
	[4.0, 4.0, 4.0, 1.0]
}

fn default_liltoon_specular_border() -> f32 {
	0.5
}

fn default_liltoon_emission_blink() -> [f32; 4] {
	[0.0, 0.0, std::f32::consts::PI, 0.0]
}

fn default_liltoon_audio_link_default_value() -> [f32; 4] {
	[0.0, 0.0, 2.0, 0.75]
}

fn default_liltoon_audio_link_uv_params() -> [f32; 4] {
	[0.25, 0.0, 0.0, 0.125]
}

fn default_liltoon_audio_link_vertex_strength() -> [f32; 4] {
	[0.0, 0.0, 0.0, 1.0]
}

fn default_liltoon_audio_link_local_map_params() -> [f32; 4] {
	[120.0, 1.0, 0.0, 0.0]
}

fn default_liltoon_rim_border() -> f32 {
	0.5
}

fn default_liltoon_rim_blur() -> f32 {
	0.65
}

fn default_liltoon_rim_fresnel_power() -> f32 {
	3.5
}

fn default_liltoon_rim_shade_color() -> [f32; 4] {
	[0.5, 0.5, 0.5, 1.0]
}

fn default_liltoon_outline_fix_width() -> f32 {
	0.5
}

fn default_liltoon_subpass_cutoff() -> f32 {
	0.5
}

fn default_liltoon_pre_cutoff() -> f32 {
	0.5
}

fn default_liltoon_ztest() -> u8 {
	4
}

fn default_liltoon_precull_factor() -> f32 {
	2.0
}

fn default_hsvg() -> [f32; 4] {
	[0.0, 1.0, 1.0, 1.0]
}

fn default_liltoon_alpha_destination_factor() -> f32 {
	10.0
}

fn default_liltoon_forward_add_alpha_operation_factor() -> f32 {
	4.0
}

fn default_liltoon_fur_cutout_length() -> f32 {
	0.8
}

fn default_liltoon_fur_rim_color() -> [f32; 4] {
	[0.0, 0.0, 0.0, 1.0]
}

fn default_liltoon_fur_rim_fresnel_power() -> f32 {
	3.0
}

fn default_liltoon_fur_rim_anti_light() -> f32 {
	0.5
}

fn default_liltoon_main_texture_hsvg() -> [f32; 4] {
	[0.0, 1.0, 1.0, 1.0]
}

fn default_liltoon_light_min_limit() -> f32 {
	0.05
}

fn default_liltoon_distance_fade() -> [f32; 4] {
	[0.1, 0.01, 0.0, 0.0]
}

fn default_liltoon_distance_fade_color() -> [f32; 4] {
	[0.0, 0.0, 0.0, 1.0]
}

fn default_liltoon_distance_fade_rim_fresnel_power() -> f32 {
	5.0
}

fn default_mtoon_rim_fresnel_power() -> f32 {
	5.0
}

fn default_alpha_cutoff() -> f32 {
	0.5
}

impl UnaMaterialPbr {
	fn expression_value(&self, target: UnaExpressionMaterialTarget) -> [f32; 4] {
		let rgb = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
		let mtoon = |pick: fn(&UnaMtoonMaterial) -> [f32; 3]| rgb(self.mtoon.as_ref().map(pick).unwrap_or_default());
		match target {
			UnaExpressionMaterialTarget::Color => self.base_color_factor,
			UnaExpressionMaterialTarget::EmissionColor => rgb(self.emissive_factor),
			UnaExpressionMaterialTarget::ShadeColor => mtoon(|m| m.shade_color_factor),
			UnaExpressionMaterialTarget::MatcapColor => mtoon(|m| m.matcap_factor),
			UnaExpressionMaterialTarget::RimColor => mtoon(|m| m.parametric_rim_color_factor),
			UnaExpressionMaterialTarget::OutlineColor => mtoon(|m| m.outline_color_factor),
			UnaExpressionMaterialTarget::TextureTransform => self.uv_offset_scale,
		}
	}

	/// Writes both the MToon source values and the UNToon values the renderer reads.
	fn set_expression_value(&mut self, target: UnaExpressionMaterialTarget, value: [f32; 4]) {
		let rgb = [value[0].max(0.0), value[1].max(0.0), value[2].max(0.0)];
		match target {
			UnaExpressionMaterialTarget::Color => {
				self.base_color_factor = [rgb[0], rgb[1], rgb[2], value[3].clamp(0.0, 1.0)];
				return;
			}
			UnaExpressionMaterialTarget::TextureTransform => {
				self.uv_offset_scale = value;
				return;
			}
			UnaExpressionMaterialTarget::EmissionColor => {
				self.emissive_factor = rgb;
				if let Some(toon) = &mut self.liltoon_like {
					toon.emission.color_factor[..3].copy_from_slice(&rgb);
				}
				return;
			}
			_ => {}
		}
		let (Some(mtoon), Some(toon)) = (&mut self.mtoon, &mut self.liltoon_like) else {
			return;
		};
		match target {
			UnaExpressionMaterialTarget::ShadeColor => {
				mtoon.shade_color_factor = rgb;
				toon.shadow.color_factor = rgb;
			}
			UnaExpressionMaterialTarget::MatcapColor => {
				mtoon.matcap_factor = rgb;
				toon.matcap.color_factor = rgb;
			}
			UnaExpressionMaterialTarget::RimColor => {
				mtoon.parametric_rim_color_factor = rgb;
				toon.rim.color_factor[..3].copy_from_slice(&rgb);
			}
			UnaExpressionMaterialTarget::OutlineColor => {
				mtoon.outline_color_factor = rgb;
				toon.outline.color_factor[..3].copy_from_slice(&rgb);
			}
			_ => {}
		}
	}
}

impl Default for UnaMaterialPbr {
	fn default() -> Self {
		Self {
			name: None,
			double_sided: false,
			cull_mode: UnaCullMode::Back,
			base_color_factor: [1.0, 1.0, 1.0, 1.0],
			base_color_texture_index: None,
			normal_texture_index: None,
			normal_texture_scale: 1.0,
			occlusion_texture_index: None,
			occlusion_texture_strength: 1.0,
			emissive_factor: [0.0, 0.0, 0.0],
			emissive_texture_index: None,
			metallic_factor: 1.0,
			roughness_factor: 1.0,
			shading: UnaShadingModel::default(),
			alpha_mode: UnaAlphaMode::default(),
			alpha_cutoff: default_alpha_cutoff(),
			uv_offset_scale: default_uv_offset_scale(),
			mtoon: None,
			liltoon_like: None,
			alpha_by_expression: false,
			unavatar_material: None,
		}
	}
}

/// Decoded image pixel format as imported before renderer upload normalization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnaImagePixelFormat {
	R8,
	R8G8,
	R8G8B8,
	R8G8B8A8,
	R16,
	R16G16,
	R16G16B16,
	R16G16B16A16,
	R16G16B16Float,
	R16G16B16A16Float,
	R32G32B32Float,
	R32G32B32A32Float,
}

impl UnaImagePixelFormat {
	pub fn bytes_per_pixel(self) -> usize {
		match self {
			UnaImagePixelFormat::R8 => 1,
			UnaImagePixelFormat::R8G8 => 2,
			UnaImagePixelFormat::R8G8B8 => 3,
			UnaImagePixelFormat::R8G8B8A8 => 4,
			UnaImagePixelFormat::R16 => 2,
			UnaImagePixelFormat::R16G16 => 4,
			UnaImagePixelFormat::R16G16B16 => 6,
			UnaImagePixelFormat::R16G16B16A16 => 8,
			UnaImagePixelFormat::R16G16B16Float => 6,
			UnaImagePixelFormat::R16G16B16A16Float => 8,
			UnaImagePixelFormat::R32G32B32Float => 12,
			UnaImagePixelFormat::R32G32B32A32Float => 16,
		}
	}

	pub fn is_rgba8_upload_native(self) -> bool {
		matches!(
			self,
			UnaImagePixelFormat::R8 | UnaImagePixelFormat::R8G8 | UnaImagePixelFormat::R8G8B8 | UnaImagePixelFormat::R8G8B8A8
		)
	}
}

fn default_image_pixel_format() -> UnaImagePixelFormat {
	UnaImagePixelFormat::R8G8B8A8
}

/// Decoded image pixels. `pixel_format` + `pixels` is the single stored representation;
/// RGBA8 compatibility buffers are generated only at processing boundaries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnaImageRgba {
	pub width: u32,
	pub height: u32,
	#[serde(default = "default_image_pixel_format")]
	pub pixel_format: UnaImagePixelFormat,
	#[serde(alias = "rgba")]
	pub pixels: Vec<u8>,
}

impl UnaImageRgba {
	pub fn rgba8_compat_pixels(&self) -> Cow<'_, [u8]> {
		match self.pixel_format {
			UnaImagePixelFormat::R8G8B8A8 => Cow::Borrowed(&self.pixels),
			UnaImagePixelFormat::R8 => {
				let mut rgba = Vec::with_capacity(rgba8_capacity(self.pixels.len(), 1));
				for &r in &self.pixels {
					rgba.extend_from_slice(&[r, r, r, 255]);
				}
				Cow::Owned(rgba)
			}
			UnaImagePixelFormat::R8G8 => {
				let mut rgba = Vec::with_capacity(rgba8_capacity(self.pixels.len(), 2));
				for chunk in self.pixels.chunks_exact(2) {
					rgba.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
				}
				Cow::Owned(rgba)
			}
			UnaImagePixelFormat::R8G8B8 => {
				let mut rgba = Vec::with_capacity(rgba8_capacity(self.pixels.len(), 3));
				for chunk in self.pixels.chunks_exact(3) {
					rgba.extend_from_slice(chunk);
					rgba.push(255);
				}
				Cow::Owned(rgba)
			}
			UnaImagePixelFormat::R16 => Cow::Owned(rgba8_from_u16_channels(&self.pixels, 1)),
			UnaImagePixelFormat::R16G16 => Cow::Owned(rgba8_from_u16_channels(&self.pixels, 2)),
			UnaImagePixelFormat::R16G16B16 => Cow::Owned(rgba8_from_u16_channels(&self.pixels, 3)),
			UnaImagePixelFormat::R16G16B16A16 => Cow::Owned(rgba8_from_u16_channels(&self.pixels, 4)),
			UnaImagePixelFormat::R16G16B16Float => Cow::Owned(rgba8_from_f16_channels(&self.pixels, 3)),
			UnaImagePixelFormat::R16G16B16A16Float => Cow::Owned(rgba8_from_f16_channels(&self.pixels, 4)),
			UnaImagePixelFormat::R32G32B32Float => Cow::Owned(rgba8_from_f32_channels(&self.pixels, 3)),
			UnaImagePixelFormat::R32G32B32A32Float => Cow::Owned(rgba8_from_f32_channels(&self.pixels, 4)),
		}
	}
}

fn rgba8_capacity(pixel_bytes: usize, stride: usize) -> usize {
	pixel_bytes / stride.max(1) * 4
}

fn rgba8_from_f16_channels(pixels: &[u8], channels: usize) -> Vec<u8> {
	let stride = channels * 2;
	if stride == 0 {
		return Vec::new();
	}
	let mut rgba = Vec::with_capacity(rgba8_capacity(pixels.len(), stride));
	for chunk in pixels.chunks_exact(stride) {
		let channel = |index: usize| -> f32 {
			if index >= channels {
				return if index == 3 { 1.0 } else { 0.0 };
			}
			let offset = index * 2;
			half::f16::from_bits(u16::from_le_bytes([chunk[offset], chunk[offset + 1]])).to_f32()
		};
		let r = channel(0);
		let g = if channels == 1 { r } else { channel(1) };
		let b = if channels == 1 {
			r
		} else if channels == 2 {
			0.0
		} else {
			channel(2)
		};
		let a = if channels >= 4 { channel(3) } else { 1.0 };
		for value in [r, g, b, a] {
			rgba.push(float_to_u8(value));
		}
	}
	rgba
}

fn rgba8_from_u16_channels(pixels: &[u8], channels: usize) -> Vec<u8> {
	let stride = channels * 2;
	let mut rgba = Vec::with_capacity(rgba8_capacity(pixels.len(), stride));
	for pixel in pixels.chunks_exact(stride) {
		let channel = |index: usize| -> u8 {
			if index >= channels {
				return if index == 3 { 255 } else { 0 };
			}
			let offset = index * 2;
			(u16::from_ne_bytes([pixel[offset], pixel[offset + 1]]) >> 8) as u8
		};
		let r = channel(0);
		let g = if channels == 1 { r } else { channel(1) };
		let b = if channels == 1 {
			r
		} else if channels == 2 {
			0
		} else {
			channel(2)
		};
		let a = if channels >= 4 { channel(3) } else { 255 };
		rgba.extend_from_slice(&[r, g, b, a]);
	}
	rgba
}

fn float_to_u8(value: f32) -> u8 {
	(value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgba8_from_f32_channels(pixels: &[u8], channels: usize) -> Vec<u8> {
	let stride = channels * 4;
	let mut rgba = Vec::with_capacity(rgba8_capacity(pixels.len(), stride));
	for pixel in pixels.chunks_exact(stride) {
		let channel = |index: usize| -> u8 {
			if index >= channels {
				return if index == 3 { 255 } else { 0 };
			}
			let offset = index * 4;
			let value = f32::from_ne_bytes([pixel[offset], pixel[offset + 1], pixel[offset + 2], pixel[offset + 3]]);
			float_to_u8(value)
		};
		let r = channel(0);
		let g = channel(1);
		let b = if channels == 2 { 0 } else { channel(2) };
		let a = if channels >= 4 { channel(3) } else { 255 };
		rgba.extend_from_slice(&[r, g, b, a]);
	}
	rgba
}

/// レポート行の重大度（`crate-io-plugin-plan.md` §7.4 の分類）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportSeverity {
	Info,
	Warning,
	Error,
	Fatal,
}

/// 機械可読な 1 行（コード・重大度付き）。`messages` と併置し、段階的に移行する。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportMessage {
	pub severity: ReportSeverity,
	pub text: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub code: Option<String>,
}

impl ReportMessage {
	pub fn info(text: impl Into<String>) -> Self {
		Self {
			severity: ReportSeverity::Info,
			text: text.into(),
			code: None,
		}
	}

	pub fn warning(text: impl Into<String>) -> Self {
		Self {
			severity: ReportSeverity::Warning,
			text: text.into(),
			code: None,
		}
	}
}

/// import 全体の成否（`crate-io-plugin-plan.md` §7.4）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportStatus {
	#[default]
	Success,
	PartialSuccess,
	Failed,
}

/// 拡張ブロブとして保持した範囲（§7.4・フィールドは段階的に増やす）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreservedExtension {
	pub id: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub note: Option<String>,
}

/// 近似変換の記録（§7.4）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approximation {
	pub feature: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub detail: Option<String>,
}

/// 失われた機能の記録（§7.4）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostFeature {
	pub feature: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub detail: Option<String>,
}

/// import の集計レポート（§7.4。`messages` / `diagnostics` は運用上併用）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportReport {
	/// 人間向けフラットメッセージ（ログ・後方互換用）。
	pub messages: Vec<String>,
	/// 構造化診断（JSON レポート・ツール連携用）。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub diagnostics: Vec<ReportMessage>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_format: Option<FormatId>,
	#[serde(default, skip_serializing_if = "is_default_report_status")]
	pub status: ReportStatus,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub preserved_extensions: Vec<PreservedExtension>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub approximations: Vec<Approximation>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub lost_features: Vec<LostFeature>,
}

fn is_default_report_status(s: &ReportStatus) -> bool {
	matches!(s, ReportStatus::Success)
}

impl ImportReport {
	pub fn push_info(&mut self, text: impl Into<String>) {
		let t = text.into();
		self.messages.push(t.clone());
		self.diagnostics.push(ReportMessage::info(t));
	}

	pub fn push_warning(&mut self, text: impl Into<String>) {
		let t = text.into();
		self.messages.push(t.clone());
		self.diagnostics.push(ReportMessage::warning(t));
	}
}

/// export の集計レポート。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportReport {
	pub messages: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub diagnostics: Vec<ReportMessage>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub target_format: Option<FormatId>,
	#[serde(default, skip_serializing_if = "is_default_report_status")]
	pub status: ReportStatus,
}

impl ExportReport {
	pub fn push_info(&mut self, text: impl Into<String>) {
		let t = text.into();
		self.messages.push(t.clone());
		self.diagnostics.push(ReportMessage::info(t));
	}
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
	use super::*;

	#[test]
	fn scene_asset_group_ownership_counts_grouped_assets() {
		let scene = UnaSceneSnapshot {
			asset_group_ownership: vec![
				UnaSceneAssetGroupOwnership {
					group_id: "avatar:base".to_string(),
					mesh_primitives: vec![UnaMeshPrimitiveKey {
						mesh_index: 0,
						primitive_index: 0,
					}],
					materials: vec![0],
					images: vec![0, 1],
					dynamics_source_ids: Vec::new(),
				},
				UnaSceneAssetGroupOwnership {
					group_id: "physics:hair".to_string(),
					dynamics_source_ids: vec!["physbone:hair".to_string()],
					..Default::default()
				},
			],
			..Default::default()
		};

		assert_eq!(
			scene.asset_group_ownership_counts(),
			UnaSceneAssetGroupOwnershipCounts {
				groups: 2,
				mesh_primitives: 1,
				materials: 1,
				images: 2,
				dynamics: 1,
			}
		);
	}

	#[test]
	fn scene_scoped_asset_selection_lists_active_group_assets() {
		let scene = UnaSceneSnapshot {
			asset_group_ownership: vec![
				UnaSceneAssetGroupOwnership {
					group_id: "outfit:coat".to_string(),
					mesh_primitives: vec![
						UnaMeshPrimitiveKey {
							mesh_index: 2,
							primitive_index: 1,
						},
						UnaMeshPrimitiveKey {
							mesh_index: 2,
							primitive_index: 1,
						},
					],
					materials: vec![5, 3, 3],
					images: vec![7, 4, 7],
					dynamics_source_ids: vec!["physbone:coat".to_string()],
				},
				UnaSceneAssetGroupOwnership {
					group_id: "avatar:base".to_string(),
					mesh_primitives: vec![UnaMeshPrimitiveKey {
						mesh_index: 0,
						primitive_index: 0,
					}],
					materials: vec![0],
					images: vec![0],
					dynamics_source_ids: vec!["spring:base".to_string()],
				},
			],
			..Default::default()
		};

		let selection = scene.scoped_asset_selection(&["outfit:coat".to_string(), "missing:hat".to_string()]);
		assert_eq!(selection.owned_active_groups, vec!["outfit:coat".to_string()]);
		assert_eq!(selection.missing_active_asset_groups, vec!["missing:hat".to_string()]);
		assert_eq!(
			selection.mesh_primitives,
			vec![UnaMeshPrimitiveKey {
				mesh_index: 2,
				primitive_index: 1,
			}]
		);
		assert_eq!(selection.materials, vec![3, 5]);
		assert_eq!(selection.images, vec![4, 7]);
		assert_eq!(selection.dynamics_source_ids, vec!["physbone:coat".to_string()]);
	}

	#[test]
	fn document_scoped_asset_selection_reports_missing_groups_without_scene() {
		let mut document = UnaDocument::default();
		document
			.runtime_model_mut()
			.set_active_asset_groups(vec!["outfit:coat".to_string(), "physbone:coat".to_string()]);

		let selection = document.scoped_asset_selection();
		assert!(selection.owned_active_groups.is_empty());
		assert_eq!(
			selection.missing_active_asset_groups,
			vec!["outfit:coat".to_string(), "physbone:coat".to_string()]
		);
		assert!(selection.mesh_primitives.is_empty());
		assert!(selection.materials.is_empty());
		assert!(selection.images.is_empty());
		assert!(selection.dynamics_source_ids.is_empty());
	}

	#[test]
	fn runtime_model_scoped_asset_selection_uses_runtime_active_groups() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				asset_group_ownership: vec![UnaSceneAssetGroupOwnership {
					group_id: "outfit:coat".to_string(),
					materials: vec![3],
					images: vec![4],
					dynamics_source_ids: vec!["physbone:coat".to_string()],
					..Default::default()
				}],
				..Default::default()
			}),
			..Default::default()
		};
		document
			.runtime_model_mut()
			.set_active_asset_groups(vec!["outfit:coat".to_string(), "missing:hat".to_string()]);

		let selection = document.runtime_model().scoped_asset_selection();
		assert_eq!(selection.owned_active_groups, vec!["outfit:coat".to_string()]);
		assert_eq!(selection.missing_active_asset_groups, vec!["missing:hat".to_string()]);
		assert_eq!(selection.materials, vec![3]);
		assert_eq!(selection.images, vec![4]);
		assert_eq!(selection.dynamics_source_ids, vec!["physbone:coat".to_string()]);
	}

	#[test]
	fn morph_weights_merge_expression_preset() {
		let mesh = UnaMeshBuffers {
			name: None,
			vertex_payload_id: None,
			positions: vec![[0.0; 3]],
			normals: None,
			tangents: None,
			tex_coords_0: None,
			tex_coords_1: None,
			tex_coords_2: None,
			tex_coords_3: None,
			colors_0: None,
			joints: None,
			weights: None,
			indices: None,
			material_index: None,
			morph_targets: vec![UnaMorphTargetDeltas {
				position_deltas: vec![[0.0; 3]],
				normal_deltas: None,
				tangent_deltas: None,
			}],
			morph_target_names: vec![],
			default_morph_weights: vec![0.0],
		};
		let cat = UnaExpressionCatalog {
			presets: vec![UnaExpressionPreset {
				name: "smile".into(),
				binds: vec![UnaMorphTargetBind {
					mesh_index: 0,
					primitive_index: 0,
					morph_target_index: 0,
					weight_scale: 1.0,
				}],
				..Default::default()
			}],
		};
		let mut ew = UnaExpressionWeights::default();
		ew.preset_weights.insert("smile".into(), 0.5);
		let w = morph_weights_for_primitive(&mesh, Some(&cat), Some(&ew), 0, 0);
		assert_eq!(w.len(), 1);
		assert!((w[0] - 0.5).abs() < 1e-6);
	}

	#[test]
	fn morph_weights_clamp() {
		let mesh = UnaMeshBuffers {
			name: None,
			vertex_payload_id: None,
			positions: vec![[0.0; 3]],
			normals: None,
			tangents: None,
			tex_coords_0: None,
			tex_coords_1: None,
			tex_coords_2: None,
			tex_coords_3: None,
			colors_0: None,
			joints: None,
			weights: None,
			indices: None,
			material_index: None,
			morph_targets: vec![UnaMorphTargetDeltas {
				position_deltas: vec![[0.0; 3]],
				normal_deltas: None,
				tangent_deltas: None,
			}],
			morph_target_names: vec![],
			default_morph_weights: vec![0.8],
		};
		let cat = UnaExpressionCatalog {
			presets: vec![UnaExpressionPreset {
				name: "x".into(),
				binds: vec![UnaMorphTargetBind {
					mesh_index: 0,
					primitive_index: 0,
					morph_target_index: 0,
					weight_scale: 1.0,
				}],
				..Default::default()
			}],
		};
		let mut ew = UnaExpressionWeights::default();
		ew.preset_weights.insert("x".into(), 0.5);
		let w = morph_weights_for_primitive(&mesh, Some(&cat), Some(&ew), 0, 0);
		assert!((w[0] - 1.0).abs() < 1e-6);
	}

	fn test_node(children: Vec<usize>) -> UnaSceneNode {
		UnaSceneNode {
			name: None,
			source_node_id: None,
			resolved_node_id: None,
			visible: true,
			transform: [
				1.0, 0.0, 0.0, 0.0, //
				0.0, 1.0, 0.0, 0.0, //
				0.0, 0.0, 1.0, 0.0, //
				0.0, 0.0, 0.0, 1.0,
			],
			children,
			mesh: None,
			skin: None,
			probe_anchor_node: None,
			local_bounds: None,
		}
	}

	fn test_translation_node(x: f32, y: f32, z: f32) -> UnaSceneNode {
		let mut node = test_node(Vec::new());
		node.transform[12] = x;
		node.transform[13] = y;
		node.transform[14] = z;
		node
	}

	#[test]
	fn resolved_roots_borrows_explicit_roots() {
		let roots = vec![2usize];
		let scene = UnaSceneSnapshot {
			roots,
			..Default::default()
		};
		let resolved = scene.resolved_roots();

		assert!(matches!(resolved, Cow::Borrowed(_)));
		assert_eq!(&*resolved, &[2]);
	}

	#[test]
	fn resolved_roots_falls_back_to_parentless_nodes() {
		let scene = UnaSceneSnapshot {
			nodes: vec![test_node(vec![1]), test_node(Vec::new()), test_node(Vec::new())],
			roots: Vec::new(),
			..Default::default()
		};

		assert_eq!(&*scene.resolved_roots(), &[0, 2]);
	}

	#[test]
	fn effective_visibility_inherits_hidden_parent_state() {
		let mut scene = UnaSceneSnapshot {
			nodes: vec![test_node(vec![1]), test_node(Vec::new()), test_node(Vec::new())],
			roots: Vec::new(),
			..Default::default()
		};
		scene.nodes[0].visible = false;

		assert_eq!(scene.effective_visibility(), vec![false, false, true]);
		assert!(!scene.effective_node_visible(1));
		assert!(scene.effective_node_visible(2));
	}

	#[test]
	fn runtime_model_reports_unavatar_source() {
		let document = UnaDocument {
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "2.0".to_string(),
				source: serde_json::json!({}),
			}),
			..Default::default()
		};

		assert_eq!(document.runtime_model().source_kind(), UnaRuntimeSourceKind::Unavatar);
		assert_eq!(document.runtime_model().humanoid_basis(), UnaHumanoidRuntimeBasis::UnavatarUnity);
	}

	#[test]
	fn runtime_model_reports_vrm_source_version() {
		let mut document = UnaDocument {
			vrm: Some(UnaVrmExtension {
				spec_version: "0.0".to_string(),
				meta: serde_json::json!({}),
				humanoid_bones: BTreeMap::new(),
				mtoon_materials_v0: Vec::new(),
				mtoon_material_indices_v1: Vec::new(),
				source: serde_json::json!({}),
			}),
			..Default::default()
		};

		assert!(document.vrm.as_ref().unwrap().is_vrm0());
		assert_eq!(document.runtime_model().source_kind(), UnaRuntimeSourceKind::Vrm0);
		assert_eq!(document.runtime_model().humanoid_basis(), UnaHumanoidRuntimeBasis::Vrm0);
		document.vrm.as_mut().unwrap().spec_version = "1.0".to_string();
		assert!(!document.vrm.as_ref().unwrap().is_vrm0());
		assert_eq!(document.runtime_model().source_kind(), UnaRuntimeSourceKind::Vrm1);
		assert_eq!(document.runtime_model().humanoid_basis(), UnaHumanoidRuntimeBasis::Vrm1);
	}

	#[test]
	fn runtime_model_defaults_to_vrm0_humanoid_basis_for_gltf_like_sources() {
		let document = UnaDocument::default();

		assert_eq!(document.runtime_model().source_kind(), UnaRuntimeSourceKind::GltfLike);
		assert_eq!(document.runtime_model().humanoid_basis(), UnaHumanoidRuntimeBasis::Vrm0);
	}

	#[test]
	fn runtime_model_reports_humanoid_scene_only_when_both_exist() {
		let mut document = UnaDocument::default();
		assert!(document.runtime_model().scene_nodes().is_none());
		assert!(!document.runtime_model().has_humanoid_scene());
		assert!(document.runtime_model().humanoid_retarget_inputs().profile.is_none());
		assert!(document.runtime_model().humanoid_retarget_inputs().scene.is_none());

		document.scene = Some(UnaSceneSnapshot::default());
		assert!(document.runtime_model().scene_nodes().is_some());
		assert!(!document.runtime_model().has_humanoid_scene());
		assert!(document.runtime_model().humanoid_retarget_inputs().profile.is_none());
		assert!(document.runtime_model().humanoid_retarget_inputs().scene.is_some());

		document.humanoid_profile = Some(HumanoidProfile::default());
		document.expression_weights = Some(UnaExpressionWeights::default());
		assert!(document.runtime_model().has_humanoid_scene());
		assert!(document.runtime_model().expression_weights().is_some());
		let retarget_inputs = document.runtime_model().humanoid_retarget_inputs();
		assert_eq!(retarget_inputs.humanoid_basis, UnaHumanoidRuntimeBasis::Vrm0);
		assert!(retarget_inputs.profile.is_some());
		assert!(retarget_inputs.scene.is_some());
		let scene_expressions = document.runtime_model().scene_expression_catalog().unwrap();
		assert!(scene_expressions.expression_catalog.is_none());
		let scene_dynamics = document.runtime_model().scene_profile_dynamics().unwrap();
		assert!(scene_dynamics.humanoid_profile.is_some());
		assert_eq!(scene_dynamics.dynamics.group_count(), 0);
	}

	#[test]
	fn runtime_model_mut_exposes_mutable_runtime_scene_views() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot::default()),
			humanoid_profile: Some(HumanoidProfile::default()),
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![UnaSpringBoneGroup::default()],
				colliders: Vec::new(),
				..Default::default()
			}),
			..Default::default()
		};

		{
			let mut runtime_model = document.runtime_model_mut();
			let (scene, profile) = runtime_model.humanoid_scene_mut().unwrap();
			scene.roots.push(7);
			assert!(profile.bone_node_indices.is_empty());
			runtime_model
				.expression_weights_mut()
				.preset_weights
				.insert("Blink".to_string(), 0.5);
		}
		{
			let runtime = document.runtime_scene_and_dynamics_mut().unwrap();
			assert_eq!(runtime.scene.roots, vec![7]);
			assert_eq!(runtime.dynamics.as_readonly().group_count(), 1);
		}
		assert_eq!(
			document
				.expression_weights
				.as_ref()
				.and_then(|weights| weights.preset_weights.get("Blink").copied()),
			Some(0.5)
		);
	}

	#[test]
	fn runtime_model_mut_sets_node_visibility_by_runtime_target() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vec![
					UnaSceneNode {
						name: Some("Root".to_string()),
						children: vec![1],
						..test_node(Vec::new())
					},
					UnaSceneNode {
						name: Some("Child".to_string()),
						source_node_id: Some("node_child".to_string()),
						resolved_node_id: Some("runtime:child".to_string()),
						..test_node(Vec::new())
					},
					UnaSceneNode {
						name: Some("Fallback".to_string()),
						source_node_id: Some("node_fallback".to_string()),
						resolved_node_id: None,
						..test_node(Vec::new())
					},
				],
				roots: vec![0, 2],
				..Default::default()
			}),
			..Default::default()
		};

		assert!(document.runtime_model_mut().set_node_visible(
			&UnaRuntimeNodeTarget {
				node_index: Some(2),
				source_node_id: Some("node_child".to_string()),
				resolved_node_id: None,
				path: None,
			},
			false,
		));
		assert!(!document.scene.as_ref().unwrap().nodes[1].visible);
		assert!(document.scene.as_ref().unwrap().nodes[2].visible);

		assert!(document.runtime_model_mut().set_node_visible(
			&UnaRuntimeNodeTarget {
				node_index: None,
				source_node_id: None,
				resolved_node_id: Some("runtime:child".to_string()),
				path: None,
			},
			false,
		));
		assert!(!document.scene.as_ref().unwrap().nodes[1].visible);

		assert!(document.runtime_model_mut().set_node_visible(
			&UnaRuntimeNodeTarget {
				node_index: None,
				source_node_id: None,
				resolved_node_id: None,
				path: Some("Root/Child".to_string()),
			},
			true,
		));
		assert!(document.scene.as_ref().unwrap().nodes[1].visible);

		assert!(document.runtime_model_mut().set_node_visible(
			&UnaRuntimeNodeTarget {
				node_index: Some(2),
				source_node_id: None,
				resolved_node_id: None,
				path: Some("missing".to_string()),
			},
			false,
		));
		assert!(!document.scene.as_ref().unwrap().nodes[2].visible);
		assert_eq!(
			document.runtime_model().node_visible(&UnaRuntimeNodeTarget {
				node_index: None,
				source_node_id: Some("node_fallback".to_string()),
				resolved_node_id: None,
				path: None,
			}),
			Some(false)
		);

		assert!(!document.runtime_model_mut().set_node_visible(
			&UnaRuntimeNodeTarget {
				node_index: Some(99),
				source_node_id: None,
				resolved_node_id: None,
				path: None,
			},
			true,
		));
	}

	#[test]
	fn runtime_model_mut_applies_basic_material_overrides() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				materials: vec![
					UnaMaterialPbr {
						name: Some("Body".to_string()),
						..Default::default()
					},
					UnaMaterialPbr {
						name: Some("Accent".to_string()),
						..Default::default()
					},
				],
				..Default::default()
			}),
			..Default::default()
		};

		document
			.runtime_model_mut()
			.set_material_color(
				&UnaRuntimeMaterialTarget {
					material_index: Some(0),
					name: Some("Accent".to_string()),
				},
				"_Color",
				[1.2, 0.5, -0.1, 0.25],
			)
			.unwrap();
		assert_eq!(
			document.scene.as_ref().unwrap().materials[0].base_color_factor,
			[1.0, 0.5, 0.0, 0.25]
		);
		assert_eq!(
			document.scene.as_ref().unwrap().materials[1].base_color_factor,
			[1.0, 1.0, 1.0, 1.0]
		);

		document
			.runtime_model_mut()
			.set_material_color(
				&UnaRuntimeMaterialTarget {
					material_index: None,
					name: Some("Accent".to_string()),
				},
				"_EmissionColor",
				[2.0, 1.0, -1.0, 0.5],
			)
			.unwrap();
		assert_eq!(document.scene.as_ref().unwrap().materials[1].emissive_factor, [2.0, 1.0, 0.0]);
		assert_eq!(
			document.runtime_model().material_color(
				&UnaRuntimeMaterialTarget {
					material_index: None,
					name: Some("Accent".to_string()),
				},
				"_EmissionColor",
			),
			Some([2.0, 1.0, 0.0, 1.0])
		);

		document
			.runtime_model_mut()
			.set_material_scalar(
				&UnaRuntimeMaterialTarget {
					material_index: None,
					name: Some("Accent".to_string()),
				},
				"_Smoothness",
				0.75,
			)
			.unwrap();
		assert_eq!(document.scene.as_ref().unwrap().materials[1].roughness_factor, 0.25);
		assert_eq!(
			document.runtime_model().material_scalar(
				&UnaRuntimeMaterialTarget {
					material_index: None,
					name: Some("Accent".to_string()),
				},
				"_Smoothness",
			),
			Some(0.75)
		);

		let err = document
			.runtime_model_mut()
			.set_material_scalar(
				&UnaRuntimeMaterialTarget {
					material_index: None,
					name: Some("Accent".to_string()),
				},
				"_Unsupported",
				1.0,
			)
			.expect_err("unsupported material scalar should fail");
		assert!(err.contains("not supported"));
	}

	#[test]
	fn runtime_model_mut_replaces_material_slots() {
		let primitive = UnaMeshBuffers {
			name: None,
			vertex_payload_id: None,
			positions: vec![[0.0; 3]],
			normals: None,
			tangents: None,
			tex_coords_0: None,
			tex_coords_1: None,
			tex_coords_2: None,
			tex_coords_3: None,
			colors_0: None,
			joints: None,
			weights: None,
			indices: None,
			material_index: Some(0),
			morph_targets: Vec::new(),
			morph_target_names: Vec::new(),
			default_morph_weights: Vec::new(),
		};
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				meshes: vec![vec![primitive.clone(), primitive]],
				materials: vec![
					UnaMaterialPbr {
						name: Some("Base".to_string()),
						..Default::default()
					},
					UnaMaterialPbr {
						name: Some("Alt".to_string()),
						..Default::default()
					},
				],
				nodes: vec![
					UnaSceneNode {
						name: Some("Root".to_string()),
						source_node_id: None,
						resolved_node_id: None,
						visible: true,
						transform: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
						children: vec![1],
						mesh: None,
						skin: None,
						probe_anchor_node: None,
						local_bounds: None,
					},
					UnaSceneNode {
						name: Some("Renderer".to_string()),
						source_node_id: Some("node_renderer".to_string()),
						resolved_node_id: None,
						visible: true,
						transform: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
						children: Vec::new(),
						mesh: Some(0),
						skin: None,
						probe_anchor_node: None,
						local_bounds: None,
					},
				],
				roots: vec![0],
				..Default::default()
			}),
			..Default::default()
		};

		document
			.runtime_model_mut()
			.set_material_slot(
				&UnaRuntimeMaterialSlotTarget {
					node: UnaRuntimeNodeTarget {
						node_index: None,
						source_node_id: Some("node_renderer".to_string()),
						resolved_node_id: None,
						path: None,
					},
					primitive_index: Some(1),
				},
				Some(&UnaRuntimeMaterialTarget {
					material_index: None,
					name: Some("Alt".to_string()),
				}),
			)
			.unwrap();
		assert_eq!(document.scene.as_ref().unwrap().meshes[0][0].material_index, Some(0));
		assert_eq!(document.scene.as_ref().unwrap().meshes[0][1].material_index, Some(1));

		document
			.runtime_model_mut()
			.set_material_slot(
				&UnaRuntimeMaterialSlotTarget {
					node: UnaRuntimeNodeTarget {
						node_index: None,
						source_node_id: None,
						resolved_node_id: None,
						path: Some("Root/Renderer".to_string()),
					},
					primitive_index: None,
				},
				Some(&UnaRuntimeMaterialTarget {
					material_index: Some(0),
					name: None,
				}),
			)
			.unwrap();
		assert_eq!(document.scene.as_ref().unwrap().meshes[0][0].material_index, Some(0));
		assert_eq!(
			document.runtime_model().material_slot(&UnaRuntimeMaterialSlotTarget {
				node: UnaRuntimeNodeTarget {
					node_index: None,
					source_node_id: None,
					resolved_node_id: None,
					path: Some("Root/Renderer".to_string()),
				},
				primitive_index: None,
			}),
			Some(Some(0))
		);

		document
			.runtime_model_mut()
			.set_material_slot(
				&UnaRuntimeMaterialSlotTarget {
					node: UnaRuntimeNodeTarget {
						node_index: None,
						source_node_id: None,
						resolved_node_id: None,
						path: Some("Root/Renderer".to_string()),
					},
					primitive_index: Some(1),
				},
				None,
			)
			.unwrap();
		assert_eq!(document.scene.as_ref().unwrap().meshes[0][1].material_index, None);
	}

	#[test]
	fn runtime_dynamics_mut_sets_runtime_enabled_overrides_by_source_id() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot::default()),
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![
					UnaSpringBoneGroup {
						source_id: "physbone:hair".to_string(),
						enabled: true,
						..Default::default()
					},
					UnaSpringBoneGroup {
						source_id: "physbone:hair".to_string(),
						enabled: true,
						..Default::default()
					},
					UnaSpringBoneGroup {
						source_id: "physbone:tail".to_string(),
						enabled: true,
						..Default::default()
					},
				],
				colliders: Vec::new(),
				..Default::default()
			}),
			..Default::default()
		};

		{
			let mut runtime = document.runtime_scene_and_dynamics_mut().unwrap();
			assert!(runtime.dynamics.set_group_enabled_by_source_id("physbone:hair", false));
			assert!(!runtime.dynamics.set_group_enabled_by_source_id("physbone:missing", false));
			let readonly = runtime.dynamics.as_readonly();
			let groups = readonly.groups();
			assert!(!readonly.group_enabled(&groups[0]));
			assert!(!readonly.group_enabled(&groups[1]));
			assert!(readonly.group_enabled(&groups[2]));
			assert_eq!(readonly.group_enabled_override(&groups[0]), Some(false));
			assert_eq!(readonly.group_enabled_override(&groups[1]), Some(false));
			assert_eq!(readonly.group_enabled_override(&groups[2]), None);
			assert!(groups.iter().all(|group| group.enabled));
			let counts = readonly.counts();
			assert_eq!(counts.enabled_groups, 1);
			assert_eq!(counts.source_enabled_groups, 3);
			assert_eq!(counts.runtime_enabled_overrides, 1);
		}
		assert_eq!(
			document.runtime_state.dynamics_enabled_overrides,
			BTreeMap::from([("physbone:hair".to_string(), false)])
		);
		assert_eq!(document.runtime_model().dynamics_enabled("physbone:hair"), Some(false));
		assert_eq!(document.runtime_model().dynamics_enabled("physbone:tail"), Some(true));
		assert_eq!(document.runtime_model().dynamics_enabled("physbone:missing"), None);
	}

	#[test]
	fn runtime_dynamics_reset_clears_runtime_enabled_overrides() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot::default()),
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![
					UnaSpringBoneGroup {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "physbone:hair".to_string(),
						enabled: false,
						..Default::default()
					},
					UnaSpringBoneGroup {
						source_kind: UnaDynamicsSourceKind::VrmSpringBone,
						source_id: "spring:tail".to_string(),
						enabled: true,
						..Default::default()
					},
				],
				colliders: Vec::new(),
				..Default::default()
			}),
			..Default::default()
		};

		{
			let mut runtime = document.runtime_scene_and_dynamics_mut().unwrap();
			assert!(runtime.dynamics.set_group_enabled_by_source_id("physbone:hair", true));
			assert!(runtime.dynamics.set_group_enabled_by_source_id("spring:tail", false));
			runtime.dynamics.reset_enabled();
		}

		let dynamics = document.runtime_model().dynamics();
		let groups = dynamics.groups();
		assert!(!dynamics.group_enabled(&groups[0]));
		assert!(dynamics.group_enabled(&groups[1]));
		assert_eq!(dynamics.counts().runtime_enabled_overrides, 0);
		assert!(document.runtime_state.dynamics_enabled_overrides.is_empty());
	}

	#[test]
	fn runtime_dynamics_mut_sets_all_runtime_enabled_overrides() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot::default()),
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![
					UnaSpringBoneGroup {
						source_id: "physbone:hair".to_string(),
						enabled: false,
						..Default::default()
					},
					UnaSpringBoneGroup {
						source_id: "physbone:hair".to_string(),
						enabled: false,
						..Default::default()
					},
					UnaSpringBoneGroup {
						source_id: "physbone:tail".to_string(),
						enabled: true,
						..Default::default()
					},
					UnaSpringBoneGroup {
						source_id: String::new(),
						enabled: true,
						..Default::default()
					},
				],
				colliders: Vec::new(),
				..Default::default()
			}),
			..Default::default()
		};

		{
			let mut runtime = document.runtime_scene_and_dynamics_mut().unwrap();
			assert_eq!(runtime.dynamics.set_all_groups_enabled(true), 2);
			let readonly = runtime.dynamics.as_readonly();
			let groups = readonly.groups();
			assert!(readonly.group_enabled(&groups[0]));
			assert!(readonly.group_enabled(&groups[1]));
			assert!(readonly.group_enabled(&groups[2]));
			assert!(readonly.group_enabled(&groups[3]));
			assert_eq!(readonly.group_enabled_override(&groups[0]), Some(true));
			assert_eq!(readonly.group_enabled_override(&groups[1]), Some(true));
			assert_eq!(readonly.group_enabled_override(&groups[2]), Some(true));
			assert_eq!(readonly.group_enabled_override(&groups[3]), None);
			assert!(!groups[0].enabled);
			assert!(!groups[1].enabled);
			assert!(groups[2].enabled);
			assert_eq!(readonly.counts().runtime_enabled_overrides, 2);
		}
		assert_eq!(
			document.runtime_state.dynamics_enabled_overrides,
			BTreeMap::from([("physbone:hair".to_string(), true), ("physbone:tail".to_string(), true),])
		);
	}

	#[test]
	fn runtime_dynamics_exposes_source_neutral_group_views() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot::default()),
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![UnaSpringBoneGroup {
					source_kind: UnaDynamicsSourceKind::VrcPhysBone,
					source_id: "physbone:hair".to_string(),
					comment: "Hair".to_string(),
					category: "hair".to_string(),
					enabled: false,
					stiffness: 0.7,
					pull: 0.7,
					spring: 0.0,
					integration_type: Default::default(),
					gravity_power: 0.2,
					gravity_falloff: 0.0,
					immobile: 0.0,
					immobile_type: Default::default(),
					gravity_dir: [0.0, -1.0, 0.0],
					drag_force: 0.3,
					center_node: Some(10),
					hit_radius: 0.04,
					first_anchor_radius: None,
					hit_radius_samples: Vec::new(),
					stiffness_samples: Vec::new(),
					pull_samples: Vec::new(),
					spring_samples: Vec::new(),
					gravity_power_samples: Vec::new(),
					gravity_falloff_samples: Vec::new(),
					immobile_samples: Vec::new(),
					max_angle_x_samples: Vec::new(),
					max_angle_z_samples: Vec::new(),
					writeback_mode: Default::default(),
					limit: Some(UnaDynamicsLimit {
						limit_type: "angle".to_string(),
						limit_rotation: [0.0, 0.0, 0.0],
						max_angle_x: 45.0,
						max_angle_z: 25.0,
						max_stretch: 0.1,
						max_squish: 0.0,
						stretch_motion: None,
						max_stretch_samples: Vec::new(),
						max_squish_samples: Vec::new(),
						limit_rotation_samples: Vec::new(),
						stretch_motion_samples: Vec::new(),
					}),
					interaction: Some(UnaDynamicsInteraction {
						allow_grabbing: Some(true),
						allow_posing: Some(false),
						parameter: "HairPB".to_string(),
					}),
					interaction_chain_start_index: 0,
					bone_node_indices: vec![1, 2, 3],
				}],
				colliders: Vec::new(),
				..Default::default()
			}),
			..Default::default()
		};
		document
			.runtime_state
			.dynamics_enabled_overrides
			.insert("physbone:hair".to_string(), true);

		let dynamics = document.runtime_model().dynamics();
		let groups = dynamics.dynamics_groups().collect::<Vec<_>>();
		assert_eq!(groups.len(), 1);
		let group = groups[0];
		assert_eq!(group.source_kind, UnaDynamicsSourceKind::VrcPhysBone);
		assert!(!group.authored_enabled);
		assert!(group.effective_enabled);
		assert_eq!(group.source_id, "physbone:hair");
		assert_eq!(group.comment, "Hair");
		assert_eq!(group.category, "hair");
		assert_eq!(group.parameters.stiffness, 0.7);
		assert_eq!(group.parameters.gravity_power, 0.2);
		assert_eq!(group.parameters.drag_force, 0.3);
		assert_eq!(group.parameters.center_node, Some(10));
		assert_eq!(group.parameters.hit_radius, 0.04);
		assert_eq!(group.chain.bone_node_indices, &[1, 2, 3]);
		assert_eq!(group.limit.unwrap().limit_type, "angle");
		assert_eq!(group.interaction.unwrap().allow_grabbing, Some(true));
		assert_eq!(group.interaction.unwrap().parameter, "HairPB");
		let counts = dynamics.counts();
		assert_eq!(counts.limit_groups, 1);
		assert_eq!(counts.angle_limit_groups, 1);
		assert_eq!(counts.stretch_limit_groups, 1);
		assert_eq!(counts.grabbing_enabled_groups, 1);
		assert_eq!(counts.posing_enabled_groups, 0);
	}

	#[test]
	fn runtime_dynamics_exposes_contact_and_constraint_metadata() {
		let settings = UnaSpringBoneSettings {
			groups: Vec::new(),
			colliders: Vec::new(),
			contacts: vec![
				UnaDynamicsContact {
					source_kind: UnaDynamicsSourceKind::VrcPhysBone,
					source_id: "contact:hand".to_string(),
					node: 3,
					kind: UnaDynamicsContactKind::Receiver,
					parameter: "ContactHand".to_string(),
					collision_tags: vec!["Hand".to_string(), "Interact".to_string()],
					shape: UnaDynamicsColliderShape::Sphere,
					radius: 0.05,
					..Default::default()
				},
				UnaDynamicsContact {
					source_kind: UnaDynamicsSourceKind::VrcPhysBone,
					source_id: "contact:sender".to_string(),
					node: 4,
					kind: UnaDynamicsContactKind::Sender,
					collision_tags: vec!["Interact".to_string()],
					..Default::default()
				},
			],
			constraint_refs: vec![UnaDynamicsConstraintRef {
				source_kind: UnaDynamicsSourceKind::VrcPhysBone,
				source_id: "constraint:world-fixed".to_string(),
				target_node: 8,
				source_nodes: vec![1, 2],
				constraint_type: "parent".to_string(),
				weight: 0.75,
			}],
		};

		let dynamics = settings.runtime_dynamics();
		let contacts = dynamics.contacts().collect::<Vec<_>>();
		assert_eq!(contacts.len(), 2);
		assert_eq!(contacts[0].parameter, "ContactHand");
		assert_eq!(contacts[0].collision_tags, vec!["Hand", "Interact"]);
		let constraint_refs = dynamics.constraint_refs().collect::<Vec<_>>();
		assert_eq!(constraint_refs.len(), 1);
		assert_eq!(constraint_refs[0].constraint_type, "parent");
		assert_eq!(constraint_refs[0].source_nodes, vec![1, 2]);
		let counts = dynamics.counts();
		assert_eq!(counts.contacts, 2);
		assert_eq!(counts.vrc_contact_receivers, 1);
		assert_eq!(counts.vrc_contact_senders, 1);
		assert_eq!(counts.contact_parameter_declarations, 1);
		assert_eq!(counts.constraint_refs, 1);
		assert_eq!(counts.vrc_constraint_refs, 1);
		let contact_parameters = dynamics.contact_parameter_declarations();
		assert_eq!(contact_parameters.len(), 1);
		assert_eq!(contact_parameters[0].owner_key, "contact:hand");
		assert_eq!(contact_parameters[0].source_id, "contact:hand");
		assert_eq!(contact_parameters[0].node, 3);
		assert_eq!(contact_parameters[0].parameter, "ContactHand");
		assert_eq!(contact_parameters[0].collision_tags, vec!["Hand", "Interact"]);
	}

	#[test]
	fn runtime_scene_dynamics_reports_diagnostics_only_contact_probes() {
		let document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vec![
					test_node(vec![1, 2]),
					test_translation_node(0.0, 0.0, 0.0),
					test_translation_node(0.07, 0.0, 0.0),
				],
				roots: vec![0],
				..Default::default()
			}),
			spring_bones: Some(UnaSpringBoneSettings {
				contacts: vec![
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:hand".to_string(),
						node: 1,
						kind: UnaDynamicsContactKind::Receiver,
						parameter: "ContactHand".to_string(),
						collision_tags: vec!["Hand".to_string(), "Interact".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.05,
						..Default::default()
					},
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:sender".to_string(),
						node: 2,
						kind: UnaDynamicsContactKind::Sender,
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.04,
						..Default::default()
					},
				],
				..Default::default()
			}),
			..Default::default()
		};

		let probes = document.runtime_model().scene_profile_dynamics().unwrap().contact_probes();
		assert_eq!(probes.len(), 1);
		assert_eq!(probes[0].receiver_source_id, "contact:hand");
		assert_eq!(probes[0].sender_source_id, "contact:sender");
		assert_eq!(probes[0].parameter, "ContactHand");
		assert_eq!(probes[0].matched_tags, vec!["Hand"]);
		assert!(probes[0].tag_match);
		assert!(probes[0].overlap);
		assert!(probes[0].would_emit);
		assert_eq!(probes[0].approximation, "sphere");
	}

	#[test]
	fn contact_probe_uses_exact_capsule_overlap_when_available() {
		let document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vec![
					test_node(vec![1, 2]),
					test_translation_node(0.0, 0.0, 0.0),
					test_translation_node(0.28, 0.20, 0.0),
				],
				roots: vec![0],
				..Default::default()
			}),
			spring_bones: Some(UnaSpringBoneSettings {
				contacts: vec![
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:receiver".to_string(),
						node: 1,
						kind: UnaDynamicsContactKind::Receiver,
						parameter: "ContactHand".to_string(),
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Capsule,
						radius: 0.05,
						height: 0.6,
						..Default::default()
					},
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:sender".to_string(),
						node: 2,
						kind: UnaDynamicsContactKind::Sender,
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.05,
						..Default::default()
					},
				],
				..Default::default()
			}),
			..Default::default()
		};

		let probes = document.runtime_model().scene_profile_dynamics().unwrap().contact_probes();
		assert_eq!(probes.len(), 1);
		assert_eq!(probes[0].approximation, "sphere_capsule");
		assert!(probes[0].tag_match);
		assert!(!probes[0].overlap);
		assert!(!probes[0].would_emit);
		assert!(probes[0].distance > probes[0].threshold);
		assert!(vec3_distance([0.0, 0.0, 0.0], [0.28, 0.20, 0.0]) < probes[0].receiver_radius + probes[0].sender_radius);
	}

	#[test]
	fn runtime_action_model_roundtrips_optional_effects() {
		let document = UnaDocument {
			runtime_actions: Some(UnaRuntimeActionSet {
				actions: vec![UnaRuntimeAction {
					id: "field-drape".to_string(),
					label: "Field Drape".to_string(),
					triggers: vec![UnaRuntimeActionTrigger::SupervisorCommand {
						command: "field_drape".to_string(),
					}],
					conditions: Vec::new(),
					effects: vec![
						UnaRuntimeActionEffect::WardrobeSet {
							set_id: "field_drape".to_string(),
						},
						UnaRuntimeActionEffect::DynamicsEnabled {
							source_id: "physbone:hair".to_string(),
							enabled: false,
						},
					],
				}],
			}),
			..Default::default()
		};

		let json = serde_json::to_string(&document).unwrap();
		let decoded: UnaDocument = serde_json::from_str(&json).unwrap();
		let actions = decoded.runtime_model().runtime_actions().unwrap();
		assert_eq!(actions.actions.len(), 1);
		assert_eq!(actions.actions[0].effects.len(), 2);
	}

	#[test]
	fn runtime_parameter_definitions_include_physbone_interaction_suffixes() {
		let document = UnaDocument {
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![UnaSpringBoneGroup {
					source_kind: UnaDynamicsSourceKind::VrcPhysBone,
					source_id: "physbone:hair".to_string(),
					interaction: Some(UnaDynamicsInteraction {
						parameter: "HairPB".to_string(),
						allow_grabbing: Some(true),
						allow_posing: Some(true),
					}),
					..Default::default()
				}],
				..Default::default()
			}),
			..Default::default()
		};

		let definitions = document.runtime_model().runtime_parameter_definitions();
		assert_eq!(definitions.len(), UNA_PHYSBONE_PARAMETER_SUFFIXES.len());
		let names = definitions.iter().map(|definition| definition.name.as_str()).collect::<Vec<_>>();
		assert!(names.contains(&"HairPB_IsGrabbed"));
		assert!(names.contains(&"HairPB_IsPosed"));
		assert!(names.contains(&"HairPB_Angle"));
		for definition in definitions {
			assert_eq!(definition.owner_keys, vec!["physbone_interaction:physbone:hair".to_string()]);
			assert_eq!(definition.source_kinds, vec!["physbone_interaction".to_string()]);
			assert!(definition.value_samples.is_empty());
			assert_eq!(definition.current_value, None);
			assert!(definition.transient);
		}
	}

	#[test]
	fn runtime_parameter_definitions_merge_action_and_contact_sources() {
		let mut document = UnaDocument {
			runtime_actions: Some(UnaRuntimeActionSet {
				actions: vec![
					UnaRuntimeAction {
						id: "hat:on".to_string(),
						triggers: vec![UnaRuntimeActionTrigger::ParameterValue {
							name: "Hat".to_string(),
							value: 1.0,
						}],
						conditions: vec![UnaRuntimeActionCondition {
							parameter_name: Some("Hat".to_string()),
							parameter_value: Some(1.0),
							..Default::default()
						}],
						..Default::default()
					},
					UnaRuntimeAction {
						id: "hat:off".to_string(),
						triggers: vec![UnaRuntimeActionTrigger::ParameterValue {
							name: "Hat".to_string(),
							value: 0.0,
						}],
						conditions: vec![UnaRuntimeActionCondition {
							parameter_name: Some("Hat".to_string()),
							parameter_value: Some(0.0),
							..Default::default()
						}],
						..Default::default()
					},
				],
			}),
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({
					"modularAvatar": {
						"components": [{
							"shortType": "ModularAvatarParameters",
							"fields": {
								"parameters": [{
									"nameOrPrefix": "Hat",
									"remapTo": "Hat_Remapped",
									"syncType": "Bool",
									"defaultValue": 1.0,
									"localOnly": false,
									"saved": true
								}, {
									"nameOrPrefix": "PB/",
									"isPrefix": true,
									"syncType": "NotSynced",
									"defaultValue": 0.5
								}]
							}
						}]
					}
				}),
			}),
			spring_bones: Some(UnaSpringBoneSettings {
				contacts: vec![UnaDynamicsContact {
					source_kind: UnaDynamicsSourceKind::VrcPhysBone,
					source_id: "contact:hat".to_string(),
					node: 1,
					kind: UnaDynamicsContactKind::Receiver,
					parameter: "Hat".to_string(),
					..Default::default()
				}],
				..Default::default()
			}),
			..Default::default()
		};
		document.runtime_model_mut().set_runtime_parameter_value("Hat", 1.0);

		let definitions = document.runtime_model().runtime_parameter_definitions();
		assert_eq!(definitions.len(), 1);
		assert_eq!(definitions[0].name, "Hat");
		assert_eq!(definitions[0].current_value, Some(1.0));
		assert_eq!(
			definitions[0].source_kinds,
			vec![
				"action_condition".to_string(),
				"action_trigger".to_string(),
				"contact_receiver".to_string(),
				"modular_avatar_parameter".to_string(),
				"runtime_state".to_string()
			]
		);
		assert_eq!(definitions[0].value_samples, vec![0.0, 1.0]);
		assert_eq!(definitions[0].remap_to.as_deref(), Some("Hat_Remapped"));
		assert_eq!(definitions[0].sync_type.as_deref(), Some("Bool"));
		assert_eq!(definitions[0].default_value, Some(1.0));
		assert!(!definitions[0].has_explicit_default_value);
		assert_eq!(definitions[0].local_only, Some(false));
		assert_eq!(definitions[0].saved, Some(true));
		assert!(definitions[0].transient);
		let conflicts = document.runtime_model().runtime_parameter_conflicts();
		assert_eq!(conflicts.len(), 1);
		assert_eq!(conflicts[0].name, "Hat");
		assert_eq!(conflicts[0].reason, "contact_transient_overlaps_action_parameter");
	}

	#[test]
	fn runtime_parameter_conflicts_report_physbone_interaction_action_overlap() {
		let document = UnaDocument {
			runtime_actions: Some(UnaRuntimeActionSet {
				actions: vec![UnaRuntimeAction {
					id: "hair:grabbed".to_string(),
					conditions: vec![UnaRuntimeActionCondition {
						parameter_name: Some("HairPB_IsGrabbed".to_string()),
						parameter_value: Some(1.0),
						..Default::default()
					}],
					..Default::default()
				}],
			}),
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![UnaSpringBoneGroup {
					source_kind: UnaDynamicsSourceKind::VrcPhysBone,
					source_id: "physbone:hair".to_string(),
					interaction: Some(UnaDynamicsInteraction {
						parameter: "HairPB".to_string(),
						allow_grabbing: Some(true),
						allow_posing: Some(true),
					}),
					..Default::default()
				}],
				..Default::default()
			}),
			..Default::default()
		};

		let conflicts = document.runtime_model().runtime_parameter_conflicts();
		assert_eq!(conflicts.len(), 1);
		assert_eq!(conflicts[0].name, "HairPB_IsGrabbed");
		assert_eq!(conflicts[0].reason, "physbone_interaction_overlaps_action_parameter");
		assert_eq!(
			conflicts[0].owner_keys,
			vec!["action:hair:grabbed".to_string(), "physbone_interaction:physbone:hair".to_string()]
		);
		assert_eq!(
			conflicts[0].source_kinds,
			vec!["action_condition".to_string(), "physbone_interaction".to_string()]
		);
		assert_eq!(conflicts[0].value_samples, vec![1.0]);
	}

	#[test]
	fn runtime_parameter_initial_values_apply_missing_modular_avatar_defaults() {
		let mut document = UnaDocument {
			runtime_state: UnaRuntimeState {
				parameter_values: BTreeMap::from([("Existing".to_string(), 4.0)]),
				..Default::default()
			},
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({
					"modularAvatar": {
						"components": [{
							"shortType": "ModularAvatarParameters",
							"fields": {
								"parameters": [
									{
										"nameOrPrefix": "Existing",
										"syncType": "Float",
										"defaultValue": 2.0
									},
									{
										"nameOrPrefix": "ExplicitZero",
										"syncType": "Float",
										"defaultValue": 0.0,
										"hasExplicitDefaultValue": true
									},
									{
										"nameOrPrefix": "LocalDefault",
										"syncType": "NotSynced",
										"defaultValue": 0.25
									},
									{
										"nameOrPrefix": "PB/",
										"isPrefix": true,
										"syncType": "NotSynced",
										"defaultValue": 0.5
									}
								]
							}
						}]
					}
				}),
			}),
			..Default::default()
		};

		assert_eq!(
			document.runtime_model().runtime_parameter_initial_values(),
			BTreeMap::from([
				("Existing".to_string(), 2.0),
				("ExplicitZero".to_string(), 0.0),
				("LocalDefault".to_string(), 0.25)
			])
		);
		assert_eq!(
			document.runtime_model_mut().apply_runtime_parameter_initial_values(),
			BTreeMap::from([("ExplicitZero".to_string(), 0.0), ("LocalDefault".to_string(), 0.25)])
		);
		assert_eq!(document.runtime_model().runtime_parameter_values().get("Existing"), Some(&4.0));
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ExplicitZero"), Some(&0.0));
		assert_eq!(document.runtime_model().runtime_parameter_values().get("LocalDefault"), Some(&0.25));
		let local_default = document
			.runtime_model()
			.runtime_parameter_definitions()
			.into_iter()
			.find(|definition| definition.name == "LocalDefault")
			.expect("LocalDefault runtime parameter definition");
		assert_eq!(local_default.local_only, Some(true));
		assert!(local_default.override_animator_defaults);
	}

	#[test]
	fn runtime_parameter_conflicts_report_modular_avatar_type_and_default_conflicts() {
		let document = UnaDocument {
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({
					"modularAvatar": {
						"components": [
							{
								"shortType": "ModularAvatarParameters",
								"fields": {
									"parameters": [
										{
											"nameOrPrefix": "Shared",
											"syncType": "Bool",
											"defaultValue": 1.0
										},
										{
											"nameOrPrefix": "LocalOnly",
											"syncType": "NotSynced"
										}
									]
								}
							},
							{
								"shortType": "ModularAvatarParameters",
								"fields": {
									"parameters": [
										{
											"nameOrPrefix": "Shared",
											"syncType": "Float",
											"defaultValue": 0.0,
											"hasExplicitDefaultValue": true
										},
										{
											"nameOrPrefix": "LocalOnly",
											"syncType": "Bool"
										}
									]
								}
							}
						]
					}
				}),
			}),
			..Default::default()
		};

		let conflicts = document.runtime_model().runtime_parameter_conflicts();

		assert_eq!(conflicts.len(), 2);
		assert_eq!(conflicts[0].name, "Shared");
		assert_eq!(conflicts[0].reason, "modular_avatar_parameter_sync_type_conflict");
		assert_eq!(conflicts[1].name, "Shared");
		assert_eq!(conflicts[1].reason, "modular_avatar_parameter_default_value_conflict");
		assert_eq!(conflicts[1].value_samples, vec![0.0, 1.0]);
	}

	#[test]
	fn runtime_action_conditions_use_effective_node_visibility() {
		let mut scene = UnaSceneSnapshot {
			nodes: vec![test_node(vec![1]), test_node(Vec::new())],
			roots: vec![0],
			..Default::default()
		};
		let action = UnaRuntimeAction {
			id: "hat:on".to_string(),
			conditions: vec![UnaRuntimeActionCondition {
				source_node: Some(UnaRuntimeNodeTarget {
					node_index: Some(1),
					..Default::default()
				}),
				parameter_name: Some("Hat".to_string()),
				parameter_value: Some(1.0),
				active_parent_nodes: vec![UnaRuntimeNodeTarget {
					node_index: Some(1),
					..Default::default()
				}],
				..Default::default()
			}],
			..Default::default()
		};

		assert_eq!(action.parameter_condition_state_in_scene(Some(&scene), "Hat", 1.0), Some(true));
		scene.nodes[0].visible = false;
		assert_eq!(action.parameter_condition_state_in_scene(Some(&scene), "Hat", 1.0), Some(false));
	}

	#[test]
	fn runtime_action_reports_evaluation_target_writes() {
		let action = UnaRuntimeAction {
			id: "variant:coat".to_string(),
			effects: vec![
				UnaRuntimeActionEffect::NodeVisibility {
					target: UnaRuntimeNodeTarget {
						resolved_node_id: Some("node:coat".to_string()),
						path: Some("Root/Coat".to_string()),
						..Default::default()
					},
					visible: true,
				},
				UnaRuntimeActionEffect::MaterialScalar {
					target: UnaRuntimeMaterialTarget {
						material_index: Some(2),
						name: Some("Coat".to_string()),
					},
					parameter: "_Cutoff".to_string(),
					value: 0.4,
				},
				UnaRuntimeActionEffect::MaterialSlot {
					target: UnaRuntimeMaterialSlotTarget {
						node: UnaRuntimeNodeTarget {
							path: Some("Root/Coat".to_string()),
							..Default::default()
						},
						primitive_index: Some(1),
					},
					material: None,
				},
				UnaRuntimeActionEffect::ExpressionWeight {
					name: "Smile".to_string(),
					weight: 0.75,
				},
				UnaRuntimeActionEffect::DynamicsEnabled {
					source_id: "physbone:hair".to_string(),
					enabled: false,
				},
			],
			..Default::default()
		};

		let writes = action.evaluation_target_writes();

		assert_eq!(writes.len(), 5);
		assert!(writes.iter().all(|write| write.owner_key == "action:variant:coat"));
		assert_eq!(writes[0].target_kind, UnaEvaluationTargetKind::NodeVisibility);
		assert_eq!(writes[0].target_key, "node:coat");
		assert_eq!(writes[1].target_kind, UnaEvaluationTargetKind::MaterialProperty);
		assert_eq!(writes[1].target_key, "Coat:_Cutoff");
		assert_eq!(writes[2].target_kind, UnaEvaluationTargetKind::MaterialSlot);
		assert_eq!(writes[2].target_key, "Root/Coat[1]");
		assert_eq!(writes[3].target_kind, UnaEvaluationTargetKind::ExpressionWeight);
		assert_eq!(writes[3].target_key, "Smile");
		assert_eq!(writes[4].target_kind, UnaEvaluationTargetKind::DynamicsEnabled);
		assert_eq!(writes[4].target_key, "physbone:hair");
	}

	#[test]
	fn runtime_action_restore_effect_snapshot_keeps_only_restore_inputs() {
		let actions = UnaRuntimeActionSet {
			actions: vec![UnaRuntimeAction {
				id: "variant:coat".to_string(),
				label: "Coat".to_string(),
				triggers: vec![UnaRuntimeActionTrigger::SupervisorCommand {
					command: "coat".to_string(),
				}],
				conditions: vec![UnaRuntimeActionCondition {
					parameter_name: Some("Coat".to_string()),
					parameter_value: Some(1.0),
					..Default::default()
				}],
				effects: vec![
					UnaRuntimeActionEffect::WardrobeSet {
						set_id: "coat".to_string(),
					},
					UnaRuntimeActionEffect::ExpressionWeight {
						name: "Smile".to_string(),
						weight: 1.0,
					},
					UnaRuntimeActionEffect::NodeVisibility {
						target: UnaRuntimeNodeTarget {
							path: Some("Root/Coat".to_string()),
							..Default::default()
						},
						visible: true,
					},
				],
			}],
		};

		let snapshot = actions.restore_effect_snapshot();

		assert_eq!(snapshot.actions.len(), 1);
		assert_eq!(snapshot.actions[0].id, "variant:coat");
		assert!(snapshot.actions[0].label.is_empty());
		assert!(snapshot.actions[0].triggers.is_empty());
		assert_eq!(snapshot.actions[0].conditions.len(), 1);
		assert_eq!(snapshot.actions[0].effects.len(), 1);
		assert!(matches!(
			snapshot.actions[0].effects[0],
			UnaRuntimeActionEffect::NodeVisibility { .. }
		));
	}

	#[test]
	fn runtime_action_set_reports_target_write_collisions_between_actions() {
		let actions = UnaRuntimeActionSet {
			actions: vec![
				UnaRuntimeAction {
					id: "hat:on".to_string(),
					effects: vec![UnaRuntimeActionEffect::NodeVisibility {
						target: UnaRuntimeNodeTarget {
							path: Some("Root/Hat".to_string()),
							..Default::default()
						},
						visible: true,
					}],
					..Default::default()
				},
				UnaRuntimeAction {
					id: "hat:off".to_string(),
					effects: vec![UnaRuntimeActionEffect::NodeVisibility {
						target: UnaRuntimeNodeTarget {
							path: Some("Root/Hat".to_string()),
							..Default::default()
						},
						visible: false,
					}],
					..Default::default()
				},
				UnaRuntimeAction {
					id: "coat:multi".to_string(),
					effects: vec![
						UnaRuntimeActionEffect::MaterialScalar {
							target: UnaRuntimeMaterialTarget {
								name: Some("Coat".to_string()),
								..Default::default()
							},
							parameter: "_Cutoff".to_string(),
							value: 0.4,
						},
						UnaRuntimeActionEffect::MaterialScalar {
							target: UnaRuntimeMaterialTarget {
								name: Some("Coat".to_string()),
								..Default::default()
							},
							parameter: "_Cutoff".to_string(),
							value: 0.6,
						},
					],
					..Default::default()
				},
			],
		};

		let collisions = actions.evaluation_target_write_collisions();

		assert_eq!(collisions.len(), 1);
		assert_eq!(collisions[0].target_kind, UnaEvaluationTargetKind::NodeVisibility);
		assert_eq!(collisions[0].target_key, "Root/Hat");
		assert_eq!(collisions[0].owner_keys, vec!["action:hat:off", "action:hat:on"]);
		assert_eq!(collisions[0].action_ids, vec!["hat:off", "hat:on"]);
		assert_eq!(collisions[0].writes.len(), 2);
	}

	#[test]
	fn runtime_action_restore_readiness_reports_baseline_requirements() {
		let primitive = UnaMeshBuffers {
			name: None,
			vertex_payload_id: None,
			positions: vec![[0.0; 3]],
			normals: None,
			tangents: None,
			tex_coords_0: None,
			tex_coords_1: None,
			tex_coords_2: None,
			tex_coords_3: None,
			colors_0: None,
			joints: None,
			weights: None,
			indices: None,
			material_index: Some(0),
			morph_targets: Vec::new(),
			morph_target_names: Vec::new(),
			default_morph_weights: Vec::new(),
		};
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vec![UnaSceneNode {
					name: Some("Renderer".to_string()),
					source_node_id: Some("node_renderer".to_string()),
					visible: true,
					mesh: Some(0),
					..test_node(Vec::new())
				}],
				meshes: vec![vec![primitive]],
				materials: vec![UnaMaterialPbr {
					name: Some("Mat".to_string()),
					..Default::default()
				}],
				roots: vec![0],
				..Default::default()
			}),
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![UnaSpringBoneGroup {
					source_id: "physbone:hair".to_string(),
					enabled: true,
					..Default::default()
				}],
				..Default::default()
			}),
			..Default::default()
		};
		let action = UnaRuntimeAction {
			id: "variant:coat".to_string(),
			conditions: vec![UnaRuntimeActionCondition {
				parameter_name: Some("Coat".to_string()),
				parameter_value: Some(1.0),
				..Default::default()
			}],
			effects: vec![
				UnaRuntimeActionEffect::NodeVisibility {
					target: UnaRuntimeNodeTarget {
						source_node_id: Some("node_renderer".to_string()),
						..Default::default()
					},
					visible: false,
				},
				UnaRuntimeActionEffect::MaterialScalar {
					target: UnaRuntimeMaterialTarget {
						name: Some("Mat".to_string()),
						..Default::default()
					},
					parameter: "_Smoothness".to_string(),
					value: 0.5,
				},
				UnaRuntimeActionEffect::MaterialSlot {
					target: UnaRuntimeMaterialSlotTarget {
						node: UnaRuntimeNodeTarget {
							source_node_id: Some("node_renderer".to_string()),
							..Default::default()
						},
						primitive_index: None,
					},
					material: None,
				},
				UnaRuntimeActionEffect::DynamicsEnabled {
					source_id: "physbone:hair".to_string(),
					enabled: false,
				},
				UnaRuntimeActionEffect::NodeVisibility {
					target: UnaRuntimeNodeTarget {
						source_node_id: Some("missing".to_string()),
						..Default::default()
					},
					visible: true,
				},
				UnaRuntimeActionEffect::ExpressionWeight {
					name: "Smile".to_string(),
					weight: 1.0,
				},
			],
			..Default::default()
		};

		let readiness = document.runtime_model().runtime_action_restore_readiness(&action);

		assert_eq!(readiness.len(), 6);
		assert!(readiness[0].restore_target);
		assert!(readiness[0].current_value_available);
		assert_eq!(readiness[0].current_value, Some(Value::from(true)));
		assert!(readiness[0].baseline_required);
		assert!(!readiness[0].ready);
		assert_eq!(readiness[0].reason, "baseline_not_captured");
		assert_eq!(readiness[1].reason, "baseline_not_captured");
		assert_eq!(readiness[1].current_value, Some(Value::from(0.0)));
		assert_eq!(readiness[2].reason, "baseline_not_captured");
		assert_eq!(readiness[2].current_value, Some(Value::from(0_u64)));
		assert_eq!(readiness[3].reason, "baseline_not_captured");
		assert_eq!(readiness[3].current_value, Some(Value::from(true)));
		assert!(readiness[4].restore_target);
		assert!(!readiness[4].current_value_available);
		assert_eq!(readiness[4].reason, "target_unresolved");
		assert!(!readiness[5].restore_target);
		assert_eq!(readiness[5].reason, "not_restore_target");

		let candidates = document
			.runtime_model()
			.runtime_action_set_restore_baseline_candidates(&UnaRuntimeActionSet {
				actions: vec![action.clone()],
			});
		assert_eq!(candidates.len(), 4);
		assert_eq!(candidates[0].target_key, "node_renderer");
		assert_eq!(candidates[0].baseline_value, Value::from(true));
		assert_eq!(candidates[1].baseline_value, Value::from(0.0));
		assert_eq!(candidates[2].baseline_value, Value::from(0_u64));
		assert_eq!(candidates[3].baseline_value, Value::from(true));

		let plan = restore_baseline_capture_plan_from_candidates(candidates);
		assert_eq!(plan.len(), 4);
		assert_eq!(plan[0].owner_key, "action:variant:coat");
		assert_eq!(plan[0].source_action_ids, vec!["variant:coat"]);
		assert_eq!(plan[0].source_effect_kinds, vec!["node_visibility"]);

		let actions = UnaRuntimeActionSet { actions: vec![action] };
		let captured = document.runtime_model_mut().capture_runtime_action_restore_baselines(&actions);
		assert_eq!(captured.len(), 4);
		assert_eq!(
			document
				.runtime_model()
				.restore_baseline("action:variant:coat", &UnaEvaluationTargetKind::NodeVisibility, "node_renderer")
				.map(|entry| &entry.baseline_value),
			Some(&Value::from(true))
		);
		let captured_readiness = document.runtime_model().runtime_action_set_restore_readiness(&actions);
		assert!(captured_readiness[0].ready);
		assert_eq!(captured_readiness[0].reason, "ready");
		assert!(captured_readiness[1].ready);
		assert_eq!(captured_readiness[1].reason, "ready");
		assert!(captured_readiness[2].ready);
		assert_eq!(captured_readiness[2].reason, "ready");
		assert!(captured_readiness[3].ready);
		assert_eq!(captured_readiness[3].reason, "ready");
		assert!(!captured_readiness[4].ready);
		assert_eq!(captured_readiness[4].reason, "target_unresolved");

		assert!(document.runtime_model_mut().set_node_visible(
			&UnaRuntimeNodeTarget {
				source_node_id: Some("node_renderer".to_string()),
				..Default::default()
			},
			false
		));
		let recaptured = document.runtime_model_mut().capture_runtime_action_restore_baselines(&actions);
		assert_eq!(recaptured.len(), 4);
		assert_eq!(
			document
				.runtime_model()
				.restore_baseline("action:variant:coat", &UnaEvaluationTargetKind::NodeVisibility, "node_renderer")
				.map(|entry| &entry.baseline_value),
			Some(&Value::from(true))
		);
		document.runtime_model_mut().set_runtime_parameter_value("Coat", 0.0);
		let apply_plan = document.runtime_model().runtime_action_set_restore_apply_plan(&actions);
		assert_eq!(apply_plan.len(), 5);
		assert_eq!(apply_plan[0].condition_state.as_deref(), Some("inactive"));
		assert!(apply_plan[0].ready);
		assert_eq!(apply_plan[0].reason, "ready");
		assert_eq!(apply_plan[0].baseline_value, Some(Value::from(true)));
		assert_eq!(apply_plan[0].current_value, Some(Value::from(false)));
		document
			.runtime_model_mut()
			.set_material_scalar(
				&UnaRuntimeMaterialTarget {
					name: Some("Mat".to_string()),
					..Default::default()
				},
				"_Smoothness",
				0.5,
			)
			.unwrap();
		document
			.runtime_model_mut()
			.set_material_slot(
				&UnaRuntimeMaterialSlotTarget {
					node: UnaRuntimeNodeTarget {
						source_node_id: Some("node_renderer".to_string()),
						..Default::default()
					},
					primitive_index: None,
				},
				None,
			)
			.unwrap();
		assert!(
			document
				.runtime_model_mut()
				.scene_and_dynamics_mut()
				.unwrap()
				.dynamics
				.set_group_enabled_by_source_id("physbone:hair", false)
		);

		let restored = document
			.runtime_model_mut()
			.restore_inactive_runtime_action_effects(&actions)
			.unwrap();
		assert_eq!(restored.len(), 4);
		assert_eq!(
			document.runtime_model().node_visible(&UnaRuntimeNodeTarget {
				source_node_id: Some("node_renderer".to_string()),
				..Default::default()
			}),
			Some(true)
		);
		assert_eq!(
			document.runtime_model().material_scalar(
				&UnaRuntimeMaterialTarget {
					name: Some("Mat".to_string()),
					..Default::default()
				},
				"_Smoothness"
			),
			Some(0.0)
		);
		assert_eq!(
			document.runtime_model().material_slot(&UnaRuntimeMaterialSlotTarget {
				node: UnaRuntimeNodeTarget {
					source_node_id: Some("node_renderer".to_string()),
					..Default::default()
				},
				primitive_index: None,
			}),
			Some(Some(0))
		);
		assert_eq!(document.runtime_model().dynamics_enabled("physbone:hair"), Some(true));
	}

	#[test]
	fn runtime_action_model_defaults_to_absent_for_legacy_documents() {
		let decoded: UnaDocument = serde_json::from_str("{}").unwrap();
		assert!(decoded.runtime_model().runtime_actions().is_none());
	}

	#[test]
	fn runtime_action_query_matches_ids_and_triggers() {
		let actions = UnaRuntimeActionSet {
			actions: vec![UnaRuntimeAction {
				id: "wardrobe:field_drape".to_string(),
				label: "Field Drape".to_string(),
				triggers: vec![
					UnaRuntimeActionTrigger::ExpressionMenu {
						path: "Wardrobe/Field Drape".to_string(),
					},
					UnaRuntimeActionTrigger::ParameterValue {
						name: "Outfit".to_string(),
						value: 2.0,
					},
				],
				conditions: Vec::new(),
				effects: vec![UnaRuntimeActionEffect::WardrobeSet {
					set_id: "field_drape".to_string(),
				}],
			}],
		};

		assert!(
			actions
				.find_action(UnaRuntimeActionQuery {
					action_id: Some("wardrobe:field_drape"),
					..Default::default()
				})
				.is_some()
		);
		assert!(
			actions
				.find_action(UnaRuntimeActionQuery {
					expression_menu_path: Some("Wardrobe/Field Drape"),
					..Default::default()
				})
				.is_some()
		);
		assert!(
			actions
				.find_action(UnaRuntimeActionQuery {
					parameter_name: Some("Outfit"),
					parameter_value: Some(2.004),
					..Default::default()
				})
				.is_some()
		);
		assert!(
			actions
				.find_action(UnaRuntimeActionQuery {
					parameter_name: Some("Outfit"),
					parameter_value: Some(2.006),
					..Default::default()
				})
				.is_none()
		);
		assert_eq!(
			actions.actions[0].parameter_assignments(),
			BTreeMap::from([("Outfit".to_string(), 2.0)])
		);
	}

	#[test]
	fn runtime_action_condition_matches_parameter_with_inversion() {
		let condition = UnaRuntimeActionCondition {
			parameter_name: Some("Hat".to_string()),
			parameter_value: Some(1.0),
			..Default::default()
		};
		assert_eq!(condition.parameter_condition_matches("Hat", 1.004), Some(true));
		assert_eq!(condition.parameter_condition_matches("Hat", 1.006), Some(false));
		assert_eq!(condition.parameter_condition_matches("Other", 1.0), Some(false));

		let inverted = UnaRuntimeActionCondition {
			inverted: true,
			..condition
		};
		assert_eq!(inverted.parameter_condition_matches("Hat", 1.004), Some(false));
		assert_eq!(inverted.parameter_condition_matches("Hat", 1.006), Some(true));
		assert_eq!(UnaRuntimeActionCondition::default().parameter_condition_matches("Hat", 1.0), None);
	}

	#[test]
	fn runtime_action_reports_parameter_condition_state() {
		let action = UnaRuntimeAction {
			conditions: vec![UnaRuntimeActionCondition {
				parameter_name: Some("Hat".to_string()),
				parameter_value: Some(1.0),
				..Default::default()
			}],
			..Default::default()
		};
		assert_eq!(action.parameter_condition_state("Hat", 1.0), Some(true));
		assert_eq!(action.parameter_condition_state("Hat", 0.0), Some(false));
		assert_eq!(action.parameter_condition_state("Other", 1.0), Some(false));

		let inverted = UnaRuntimeAction {
			conditions: vec![UnaRuntimeActionCondition {
				parameter_name: Some("Hat".to_string()),
				parameter_value: Some(1.0),
				inverted: true,
				..Default::default()
			}],
			..Default::default()
		};
		assert_eq!(inverted.parameter_condition_state("Hat", 1.0), Some(false));
		assert_eq!(inverted.parameter_condition_state("Hat", 0.0), Some(true));
		assert_eq!(UnaRuntimeAction::default().parameter_condition_state("Hat", 1.0), None);
	}

	#[test]
	fn runtime_action_reports_current_parameter_condition_state() {
		let action = UnaRuntimeAction {
			conditions: vec![UnaRuntimeActionCondition {
				parameter_name: Some("Hat".to_string()),
				parameter_value: Some(1.0),
				..Default::default()
			}],
			..Default::default()
		};
		assert_eq!(action.condition_parameter_names(), vec!["Hat"]);
		assert_eq!(
			action.current_parameter_condition_state(None, &BTreeMap::from([("Hat".to_string(), 1.0)])),
			Some("active")
		);
		assert_eq!(
			action.current_parameter_condition_state(None, &BTreeMap::from([("Hat".to_string(), 0.0)])),
			Some("inactive")
		);
		assert_eq!(
			action.current_parameter_condition_state(None, &BTreeMap::new()),
			Some("missing_parameter")
		);
		assert_eq!(
			UnaRuntimeAction::default().current_parameter_condition_state(None, &BTreeMap::from([("Hat".to_string(), 1.0)])),
			None
		);
	}

	#[test]
	fn runtime_node_path_preserves_root_variants_duplicates_and_empty_segments() {
		let mut scene = UnaSceneSnapshot {
			nodes: vec![
				test_node(vec![1, 2, 3]),
				test_node(vec![]),
				test_node(vec![]),
				test_node(vec![4]),
				test_node(vec![]),
			],
			roots: vec![0],
			..Default::default()
		};
		for (node, name) in scene.nodes.iter_mut().zip(["root", "hat", "hat", "", "a/b"]) {
			node.name = Some(name.into());
		}
		for (path, expected) in [
			("hat", Some(2)),
			("root/hat", Some(2)),
			("root//a/b", Some(4)),
			("a/b", Some(4)),
			("ha", None),
		] {
			assert_eq!(runtime_scene_node_at_path(&scene, path), expected);
		}
	}

	#[test]
	fn runtime_action_condition_checks_active_parent_nodes() {
		let mut scene = UnaSceneSnapshot {
			nodes: vec![test_node(vec![1]), test_node(Vec::new())],
			roots: vec![0],
			..Default::default()
		};
		let action = UnaRuntimeAction {
			conditions: vec![UnaRuntimeActionCondition {
				parameter_name: Some("Hat".to_string()),
				parameter_value: Some(1.0),
				active_parent_nodes: vec![UnaRuntimeNodeTarget {
					node_index: Some(0),
					..Default::default()
				}],
				..Default::default()
			}],
			..Default::default()
		};

		assert_eq!(action.parameter_condition_state_in_scene(Some(&scene), "Hat", 1.0), Some(true));
		scene.nodes[0].visible = false;
		assert_eq!(action.parameter_condition_state_in_scene(Some(&scene), "Hat", 1.0), Some(false));
		assert_eq!(action.parameter_condition_state_in_scene(None, "Hat", 1.0), Some(false));
	}

	#[test]
	fn runtime_action_condition_checks_source_node_active_state() {
		let mut scene = UnaSceneSnapshot {
			nodes: vec![test_node(Vec::new())],
			roots: vec![0],
			..Default::default()
		};
		let action = UnaRuntimeAction {
			conditions: vec![UnaRuntimeActionCondition {
				source_node: Some(UnaRuntimeNodeTarget {
					node_index: Some(0),
					..Default::default()
				}),
				parameter_name: Some("Hat".to_string()),
				parameter_value: Some(1.0),
				..Default::default()
			}],
			..Default::default()
		};

		assert_eq!(action.parameter_condition_state_in_scene(Some(&scene), "Hat", 1.0), Some(true));
		scene.nodes[0].visible = false;
		assert_eq!(action.parameter_condition_state_in_scene(Some(&scene), "Hat", 1.0), Some(false));
		assert_eq!(action.parameter_condition_state_in_scene(None, "Hat", 1.0), Some(false));
	}

	#[test]
	fn runtime_state_tracks_active_wardrobe_set() {
		let mut document = UnaDocument::default();
		assert_eq!(document.runtime_model().active_wardrobe_set(), None);
		assert_eq!(document.runtime_model().last_action_id(), None);

		document
			.runtime_model_mut()
			.set_active_wardrobe_set(Some("field_drape".to_string()));
		document
			.runtime_model_mut()
			.set_active_asset_groups(vec!["".to_string(), "outfit:field_drape".to_string()]);
		document
			.runtime_model_mut()
			.set_last_action_id(Some("wardrobe:field_drape".to_string()));
		document.runtime_model_mut().set_runtime_parameter_value("Outfit", 2.0);
		assert_eq!(document.runtime_model().active_wardrobe_set(), Some("field_drape"));
		assert_eq!(
			document.runtime_model().active_asset_groups(),
			&["".to_string(), "outfit:field_drape".to_string()]
		);
		assert_eq!(
			document.runtime_model().resolver_cache_key(),
			UnaRuntimeResolverCacheKey {
				wardrobe_set: Some("field_drape".to_string()),
				active_asset_groups: vec!["".to_string(), "outfit:field_drape".to_string()],
				modular_avatar_components_hash: None,
				material_source_hash: None,
				mesh_source_hash: None,
				resolver_version: UNA_RUNTIME_RESOLVER_VERSION,
			}
		);
		assert_eq!(document.runtime_model().last_action_id(), Some("wardrobe:field_drape"));
		assert_eq!(document.runtime_model().runtime_parameter_values().get("Outfit"), Some(&2.0));

		document.runtime_model_mut().set_runtime_parameter_value("Outfit", 3.0);
		assert_eq!(
			document.runtime_model().resolver_cache_key(),
			UnaRuntimeResolverCacheKey {
				wardrobe_set: Some("field_drape".to_string()),
				active_asset_groups: vec!["".to_string(), "outfit:field_drape".to_string()],
				modular_avatar_components_hash: None,
				material_source_hash: None,
				mesh_source_hash: None,
				resolver_version: UNA_RUNTIME_RESOLVER_VERSION,
			}
		);

		let json = serde_json::to_string(&document).unwrap();
		let decoded: UnaDocument = serde_json::from_str(&json).unwrap();
		assert_eq!(decoded.runtime_model().active_wardrobe_set(), Some("field_drape"));
		assert_eq!(
			decoded.runtime_model().active_asset_groups(),
			&["".to_string(), "outfit:field_drape".to_string()]
		);
		assert_eq!(decoded.runtime_model().last_action_id(), Some("wardrobe:field_drape"));
		assert_eq!(decoded.runtime_model().runtime_parameter_values().get("Outfit"), Some(&3.0));
	}

	#[test]
	fn runtime_state_serializes_restore_baselines() {
		let mut document = UnaDocument::default();
		document
			.runtime_state
			.restore_baselines
			.entry("action:hat:on".to_string())
			.or_default()
			.push(UnaEvaluationRestoreBaselineEntry {
				owner_key: "action:hat:on".to_string(),
				target_kind: UnaEvaluationTargetKind::NodeVisibility,
				target_key: "Root/Hat".to_string(),
				baseline_value: Value::from(true),
				source_action_ids: vec!["hat:on".to_string()],
				source_effect_kinds: vec!["node_visibility".to_string()],
			});

		let json = serde_json::to_string(&document).unwrap();
		assert!(json.contains("restore_baselines"));
		let decoded: UnaDocument = serde_json::from_str(&json).unwrap();
		assert_eq!(
			decoded
				.runtime_model()
				.restore_baseline("action:hat:on", &UnaEvaluationTargetKind::NodeVisibility, "Root/Hat")
				.map(|entry| &entry.baseline_value),
			Some(&Value::from(true))
		);
	}

	#[test]
	fn unavatar_contact_parameter_emission_is_explicit_opt_in() {
		let mut document = UnaDocument {
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({}),
			}),
			..Default::default()
		};
		assert!(!document.runtime_model().contact_parameter_emission_enabled());

		document.unavatar.as_mut().unwrap().source = serde_json::json!({
			"runtime": {"capabilities": ["contacts.parameter_emission"]}
		});
		assert!(document.runtime_model().contact_parameter_emission_enabled());

		document.unavatar.as_mut().unwrap().source = serde_json::json!({
			"contacts": {"parameterEmissionEnabled": true}
		});
		assert!(document.runtime_model().contact_parameter_emission_enabled());
	}

	#[test]
	fn contact_parameter_emission_runtime_override_sets_runtime_contacts_flag() {
		let mut document = UnaDocument {
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({"contacts": {"parameterEmissionEnabled": false}}),
			}),
			..Default::default()
		};
		assert!(!document.runtime_model().contact_parameter_emission_enabled());

		document.enable_contact_parameter_emission_runtime_override();
		assert!(document.runtime_model().contact_parameter_emission_enabled());
		assert_eq!(
			document
				.unavatar
				.as_ref()
				.and_then(|unavatar| unavatar.source.get("runtime"))
				.and_then(|runtime| runtime.get("contacts"))
				.and_then(|contacts| contacts.get("parameter_emission_enabled"))
				.and_then(Value::as_bool),
			Some(true)
		);
	}

	#[test]
	fn contact_parameter_emission_applies_only_when_opted_in() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vec![
					test_node(vec![1, 2, 3]),
					test_translation_node(0.0, 0.0, 0.0),
					test_translation_node(0.07, 0.0, 0.0),
					test_translation_node(10.0, 0.0, 0.0),
				],
				roots: vec![0],
				..Default::default()
			}),
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({}),
			}),
			spring_bones: Some(UnaSpringBoneSettings {
				contacts: vec![
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:hand".to_string(),
						node: 1,
						kind: UnaDynamicsContactKind::Receiver,
						parameter: "ContactHand".to_string(),
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.05,
						..Default::default()
					},
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:near-sender".to_string(),
						node: 2,
						kind: UnaDynamicsContactKind::Sender,
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.04,
						..Default::default()
					},
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:far".to_string(),
						node: 3,
						kind: UnaDynamicsContactKind::Receiver,
						parameter: "ContactFar".to_string(),
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.05,
						..Default::default()
					},
				],
				..Default::default()
			}),
			..Default::default()
		};

		let emissions = document.runtime_model().contact_parameter_emissions();
		assert_eq!(emissions.len(), 2);
		assert_eq!(emissions[0].owner_key, "contact:hand");
		assert_eq!(emissions[0].value, 1.0);
		assert!(emissions[0].emitted);
		assert_eq!(emissions[1].owner_key, "contact:far");
		assert_eq!(emissions[1].value, 0.0);
		assert!(!emissions[1].emitted);
		assert!(document.runtime_model_mut().apply_contact_parameter_emissions().is_empty());
		assert!(document.runtime_model().runtime_parameter_values().is_empty());

		document.unavatar.as_mut().unwrap().source = serde_json::json!({
			"runtime": {"capabilities": ["contacts.parameter_emission"]}
		});
		document.runtime_model_mut().set_runtime_parameter_value("MenuToggle", 1.0);
		let applied = document.runtime_model_mut().apply_contact_parameter_emissions();
		assert_eq!(applied.len(), 2);
		assert_eq!(document.runtime_model().runtime_parameter_values().get("MenuToggle"), Some(&1.0));
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactHand"), Some(&1.0));
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactFar"), Some(&0.0));

		document.runtime_state.parameter_values.clear();
		let changed = document.runtime_model_mut().apply_contact_parameter_values_with_changes();
		assert_eq!(
			changed,
			BTreeMap::from([("ContactFar".to_string(), 0.0), ("ContactHand".to_string(), 1.0)])
		);
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactHand"), Some(&1.0));
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactFar"), Some(&0.0));
	}

	#[test]
	fn contact_parameter_emission_tracks_current_scene_pose() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vec![
					test_node(vec![1, 2]),
					test_translation_node(0.0, 0.0, 0.0),
					test_translation_node(1.0, 0.0, 0.0),
				],
				roots: vec![0],
				..Default::default()
			}),
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({
					"runtime": {"capabilities": ["contacts.parameter_emission"]}
				}),
			}),
			spring_bones: Some(UnaSpringBoneSettings {
				contacts: vec![
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:receiver".to_string(),
						node: 1,
						kind: UnaDynamicsContactKind::Receiver,
						parameter: "ContactHand".to_string(),
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.05,
						..Default::default()
					},
					UnaDynamicsContact {
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						source_id: "contact:sender".to_string(),
						node: 2,
						kind: UnaDynamicsContactKind::Sender,
						collision_tags: vec!["Hand".to_string()],
						shape: UnaDynamicsColliderShape::Sphere,
						radius: 0.05,
						..Default::default()
					},
				],
				..Default::default()
			}),
			..Default::default()
		};

		let initial = document.runtime_model_mut().apply_contact_parameter_emissions();
		assert_eq!(initial.len(), 1);
		assert!(!initial[0].emitted);
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactHand"), Some(&0.0));

		document.scene.as_mut().unwrap().nodes[2].transform[12] = 0.08;
		let moved = document.runtime_model_mut().apply_contact_parameter_emissions();
		assert_eq!(moved.len(), 1);
		assert!(moved[0].emitted);
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactHand"), Some(&1.0));

		document.scene.as_mut().unwrap().nodes[2].transform[12] = 1.0;
		let separated = document.runtime_model_mut().apply_contact_parameter_emissions();
		assert_eq!(separated.len(), 1);
		assert!(!separated[0].emitted);
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactHand"), Some(&0.0));

		document.scene.as_mut().unwrap().nodes[2].transform[12] = 0.08;
		let changed = document.runtime_model_mut().apply_contact_parameter_values_with_changes();
		assert_eq!(changed, BTreeMap::from([("ContactHand".to_string(), 1.0)]));
		assert_eq!(document.runtime_model().runtime_parameter_values().get("ContactHand"), Some(&1.0));
	}

	#[test]
	fn runtime_resolver_cache_key_hashes_modular_avatar_components() {
		let mut document = UnaDocument {
			unavatar: Some(UnaUnavatarExtension {
				spec_version: "0.1-preview".to_string(),
				source: serde_json::json!({
					"modularAvatar": {
						"components": [{
							"shortType": "ModularAvatarMaterialSetter",
							"id": "mat-setter",
							"fields": {
								"objects": [{"slot": 0, "material": "Red"}]
							}
						}]
					}
				}),
			}),
			..Default::default()
		};
		let first = document.runtime_model().resolver_cache_key();
		assert!(first.modular_avatar_components_hash.is_some());

		document.unavatar.as_mut().unwrap().source = serde_json::json!({
			"modularAvatar": {
				"components": [{
					"fields": {
						"objects": [{"material": "Red", "slot": 0}]
					},
					"id": "mat-setter",
					"shortType": "ModularAvatarMaterialSetter"
				}]
			}
		});
		assert_eq!(
			document.runtime_model().resolver_cache_key().modular_avatar_components_hash,
			first.modular_avatar_components_hash
		);

		document.unavatar.as_mut().unwrap().source["modularAvatar"]["components"][0]["id"] = Value::String("other".to_string());
		assert_ne!(
			document.runtime_model().resolver_cache_key().modular_avatar_components_hash,
			first.modular_avatar_components_hash
		);
	}

	#[test]
	fn runtime_resolver_cache_key_hashes_material_payload_metadata() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				materials: vec![UnaMaterialPbr {
					name: Some("Jacket".to_string()),
					shading: UnaShadingModel::LilToonLike,
					base_color_texture_index: Some(3),
					unavatar_material: Some(serde_json::json!({
						"shader": "lilToon",
						"floatParams": {"_Cutoff": 0.5}
					})),
					..Default::default()
				}],
				..Default::default()
			}),
			..Default::default()
		};
		let first = document.runtime_model().resolver_cache_key();
		assert!(first.material_source_hash.is_some());

		apply_runtime_material_color(&mut document.scene.as_mut().unwrap().materials[0], "_Color", [0.2, 0.3, 0.4, 0.5]).unwrap();
		assert_eq!(
			document.runtime_model().resolver_cache_key().material_source_hash,
			first.material_source_hash
		);

		document.scene.as_mut().unwrap().materials[0].unavatar_material = Some(serde_json::json!({
			"shader": "lilToon",
			"floatParams": {"_Cutoff": 0.1}
		}));
		assert_ne!(
			document.runtime_model().resolver_cache_key().material_source_hash,
			first.material_source_hash
		);
	}

	#[test]
	fn runtime_resolver_cache_key_hashes_mesh_render_identity() {
		let mut document = UnaDocument {
			scene: Some(UnaSceneSnapshot {
				meshes: vec![vec![UnaMeshBuffers {
					name: Some("Body".to_string()),
					vertex_payload_id: None,
					positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
					normals: None,
					tangents: None,
					tex_coords_0: None,
					tex_coords_1: None,
					tex_coords_2: None,
					tex_coords_3: None,
					colors_0: None,
					joints: None,
					weights: None,
					indices: Some(vec![0, 1]),
					material_index: Some(0),
					morph_targets: Vec::new(),
					morph_target_names: vec!["Smile".to_string()],
					default_morph_weights: Vec::new(),
				}]],
				..Default::default()
			}),
			..Default::default()
		};
		let first = document.runtime_model().resolver_cache_key();
		assert!(first.mesh_source_hash.is_some());

		document.scene.as_mut().unwrap().meshes[0][0].material_index = Some(1);
		assert_ne!(
			document.runtime_model().resolver_cache_key().mesh_source_hash,
			first.mesh_source_hash
		);

		document.scene.as_mut().unwrap().meshes[0][0].material_index = Some(0);
		document.scene.as_mut().unwrap().meshes[0][0]
			.morph_target_names
			.push("Blink".to_string());
		assert_ne!(
			document.runtime_model().resolver_cache_key().mesh_source_hash,
			first.mesh_source_hash
		);

		document.scene.as_mut().unwrap().meshes[0][0].morph_target_names = vec!["Smile".to_string()];
		document.scene.as_mut().unwrap().meshes[0][0].colors_0 = Some(vec![[1.0, 1.0, 1.0, 1.0]; 2]);
		assert_ne!(
			document.runtime_model().resolver_cache_key().mesh_source_hash,
			first.mesh_source_hash
		);

		document.scene.as_mut().unwrap().meshes[0][0].colors_0 = None;
		document.scene.as_mut().unwrap().meshes[0][0].positions[1] = [2.0, 0.0, 0.0];
		assert_ne!(
			document.runtime_model().resolver_cache_key().mesh_source_hash,
			first.mesh_source_hash
		);

		document.scene.as_mut().unwrap().meshes[0][0].positions[1] = [1.0, 0.0, 0.0];
		document.scene.as_mut().unwrap().meshes[0][0].indices = Some(vec![1, 0]);
		assert_ne!(
			document.runtime_model().resolver_cache_key().mesh_source_hash,
			first.mesh_source_hash
		);
	}

	#[test]
	fn modular_avatar_component_support_kind_classifies_known_runtime_features() {
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarBoneProxy"), "resolver");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarBlendshapeSync"), "approximate");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarRemoveVertexColor"), "resolver");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMaterialSwap"), "runtime_action");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarObjectToggle"), "runtime_action");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMenuItem"), "metadata");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarParameters"), "metadata");
		assert_eq!(
			modular_avatar_component_support_kind("ModularAvatarSyncParameterSequence"),
			"metadata"
		);
		assert_eq!(
			modular_avatar_component_support_kind("ModularAvatarVisibleHeadAccessory"),
			"metadata"
		);
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMergeArmature"), "approximate");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMeshCutter"), "approximate");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMeshSettings"), "approximate");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarShapeChanger"), "approximate");
		assert_eq!(
			modular_avatar_component_support_kind("ModularAvatarConvertConstraints"),
			"unsupported"
		);
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarFloorAdjuster"), "unsupported");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarGlobalCollider"), "metadata");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMMDLayerControl"), "unsupported");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMergeAnimator"), "approximate");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarMergeBlendTree"), "unsupported");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarPBBlocker"), "metadata");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarPlatformFilter"), "unsupported");
		assert_eq!(
			modular_avatar_component_support_kind("ModularAvatarRenameVRChatCollisionTags"),
			"unsupported"
		);
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarScaleAdjuster"), "approximate");
		assert_eq!(modular_avatar_component_support_kind("ModularAvatarVRChatSettings"), "unsupported");
		assert_eq!(
			modular_avatar_component_support_kind("ModularAvatarWorldFixedObject"),
			"unsupported"
		);
		assert_eq!(
			modular_avatar_component_support_kind("ModularAvatarWorldScaleObject"),
			"unsupported"
		);
		assert_eq!(modular_avatar_component_support_kind("MAMoveIndependently"), "unsupported");
		assert_eq!(modular_avatar_component_support_kind("VertexFilterByShapeComponent"), "metadata");
		assert_eq!(modular_avatar_component_support_kind("SomethingElse"), "unsupported");
	}

	#[test]
	fn modular_avatar_vertex_filter_group_serializes_common_filter_representation() {
		let group = UnaModularAvatarVertexFilterGroup {
			source_component_id: Some("mesh-cutter".to_string()),
			source_component_type: "ModularAvatarMeshCutter".to_string(),
			combine: UnaVertexFilterCombineMode::Intersection,
			filters: vec![UnaVertexFilter::BlendShape {
				shapes: vec!["Sleeve".to_string()],
				threshold: 0.001,
			}],
			..Default::default()
		};
		let value = serde_json::to_value(&group).unwrap();
		assert_eq!(value["source_component_id"], "mesh-cutter");
		assert_eq!(value["source_component_type"], "ModularAvatarMeshCutter");
		assert_eq!(value["combine"], "Intersection");
		assert_eq!(value["filters"][0]["kind"], "blend_shape");
		assert_eq!(value["filters"][0]["shapes"][0], "Sleeve");
	}

	#[test]
	fn material_runtime_toon_view_respects_shading_model() {
		let mut material = UnaMaterialPbr {
			liltoon_like: Some(UnaLilToonLikeMaterial::default()),
			mtoon: Some(UnaMtoonMaterial::default()),
			..Default::default()
		};
		assert_eq!(material.runtime_toon_model(), None);
		assert!(material.liltoon_like_runtime().is_none());

		material.shading = UnaShadingModel::LilToonLike;
		assert_eq!(material.runtime_toon_model(), Some(UnaRuntimeToonModel::UNToon));
		assert!(material.liltoon_like_runtime().is_some());
		assert!(material.liltoon_like_source_profile().is_some());

		material.shading = UnaShadingModel::MToonLike;
		assert_eq!(material.runtime_toon_model(), Some(UnaRuntimeToonModel::UNToon));
		assert!(material.liltoon_like_runtime().is_some());
		assert!(material.mtoon_source_profile().is_some());

		material.liltoon_like = None;
		assert_eq!(material.runtime_toon_model(), None);
		assert!(material.liltoon_like_runtime().is_none());
		assert!(
			material.mtoon_source_profile().is_some(),
			"MToon provenance may remain, but runtime UNToon requires importer-normalized semantic material"
		);
	}

	#[test]
	fn mtoon_compat_loader_maps_source_texture_slots_to_untoon_profile() {
		let mtoon = UnaMtoonMaterial {
			shade_multiply_texture_index: Some(10),
			shading_shift_texture_index: Some(11),
			matcap_texture_index: Some(12),
			rim_multiply_texture_index: Some(13),
			reflection_cube_texture_index: Some(14),
			outline_width_multiply_texture_index: Some(15),
			uv_animation_mask_texture_index: Some(16),
			uv_animation_scroll_x_speed_factor: 0.25,
			uv_animation_scroll_y_speed_factor: -0.5,
			uv_animation_rotation_speed_factor: 0.75,
			..Default::default()
		};

		let compat = UnaLilToonLikeMaterial::from_mtoon_compat(&mtoon, [0.1, 0.2, 0.3], Some(17));

		assert_eq!(compat.shadow.color_texture_index, Some(10));
		assert_eq!(compat.shadow.strength_mask_texture_index, None);
		assert_eq!(compat.matcap.texture_index, Some(12));
		assert_eq!(compat.rim.texture_index, Some(13));
		assert_eq!(compat.reflection.cube_texture_index, Some(14));
		assert_eq!(compat.outline.width_mask_texture_index, Some(15));
		assert_eq!(compat.main_color.uv_animation_mask_texture_index, Some(16));
		assert_eq!(compat.main_color.main_uv_scroll_rotate_factor, [0.25, -0.5, 0.75, 0.0]);
		assert_eq!(compat.emission.texture_index, Some(17));
	}

	#[test]
	fn mtoon_from_a_vrm_keeps_the_values_lil_toon_has_no_place_for() {
		let mtoon = UnaMtoonMaterial {
			version: Some(UnaMtoonVersion::V1),
			shading_shift_texture_index: Some(3),
			shading_shift_texture_scale: 0.4,
			parametric_rim_lift_factor: 0.1,
			gi_equalization_factor: 0.7,
			outline_width_mode: UnaMtoonOutlineWidthMode::ScreenCoordinates,
			..Default::default()
		};
		let toon = UnaLilToonLikeMaterial::from_mtoon_compat(&mtoon, [0.0; 3], None);
		assert_eq!(toon.shadow.strength_mask_texture_index, Some(3));
		assert_eq!((toon.rim.enabled_factor, toon.emission.enabled_factor), (1.0, 1.0));
		assert_eq!(
			toon.mtoon,
			Some(UnaMtoonShading {
				version: UnaMtoonVersion::V1,
				rim_lift_factor: 0.1,
				gi_equalization_factor: 0.7,
				shade_texture_factor: 0.4,
				light_color_attenuation_factor: 0.0,
				outline_in_screen: true,
				outline_max_distance: None,
			})
		);
		let elsewhere = UnaMtoonMaterial { version: None, ..mtoon };
		assert_eq!(UnaLilToonLikeMaterial::from_mtoon_compat(&elsewhere, [0.0; 3], None).mtoon, None);
	}

	#[test]
	fn mtoon_compat_maps_toony_shift_and_avoids_double_multiply_or_border_tint() {
		let eps = 1e-5;
		let default_compat = UnaLilToonLikeMaterial::from_mtoon_compat(
			&UnaMtoonMaterial {
				shading_toony_factor: 0.9,
				shading_shift_factor: 0.0,
				gi_equalization_factor: 0.9,
				..Default::default()
			},
			[0.0; 3],
			None,
		);
		assert!((default_compat.shadow.border_factor - 0.5).abs() < eps);
		assert!((default_compat.shadow.blur_factor - 0.1).abs() < eps);
		assert_eq!(default_compat.shadow.main_strength_factor, 0.0);
		assert_eq!(default_compat.shadow.border_range_factor, 0.0);
		assert_eq!(default_compat.shadow.border_color_factor, [0.0, 0.0, 0.0]);

		let soft_compat = UnaLilToonLikeMaterial::from_mtoon_compat(
			&UnaMtoonMaterial {
				shading_toony_factor: 0.1,
				shading_shift_factor: -0.15,
				gi_equalization_factor: 0.9,
				..Default::default()
			},
			[0.0; 3],
			None,
		);
		assert!((soft_compat.shadow.border_factor - 0.575).abs() < eps);
		assert!((soft_compat.shadow.blur_factor - 0.9).abs() < eps);
		assert_eq!(soft_compat.shadow.main_strength_factor, 0.0);
		assert_eq!(soft_compat.shadow.border_color_factor, [0.0, 0.0, 0.0]);

		let shifted_compat = UnaLilToonLikeMaterial::from_mtoon_compat(
			&UnaMtoonMaterial {
				shading_toony_factor: 0.5,
				shading_shift_factor: 0.4,
				..Default::default()
			},
			[0.0; 3],
			None,
		);
		assert!((shifted_compat.shadow.border_factor - 0.3).abs() < eps);
		assert!((shifted_compat.shadow.blur_factor - 0.5).abs() < eps);
	}

	#[test]
	fn liltoon_runtime_variant_helpers_capture_special_runtime_semantics() {
		let mut material = UnaLilToonLikeMaterial::default();
		assert!(!material.is_gem_profile());
		assert!(!material.is_refraction_profile());
		assert!(!material.needs_screen_refraction());
		assert!(!material.uses_reflection_source_cube());

		material.source_profile = UnaLilToonLikeSourceProfile::Liltoon;
		material.runtime_variant = UnaLilToonLikeRuntimeVariant::Gem;
		assert!(material.is_gem_profile());
		assert!(!material.is_refraction_profile());
		assert!(material.uses_reflection_source_cube());
		assert!(material.needs_screen_refraction());

		material.reflection.gem_refraction_strength_factor = 0.0;
		assert!(material.needs_screen_refraction());

		material.runtime_variant = UnaLilToonLikeRuntimeVariant::Refraction;
		assert!(!material.is_gem_profile());
		assert!(material.is_refraction_profile());
		assert!(!material.needs_screen_refraction());
		material.reflection.gem_refraction_strength_factor = 0.25;
		assert!(material.needs_screen_refraction());
	}

	#[test]
	fn runtime_dynamics_reports_source_group_counts() {
		let document = UnaDocument {
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![
					UnaSpringBoneGroup {
						enabled: true,
						bone_node_indices: vec![0, 1],
						..Default::default()
					},
					UnaSpringBoneGroup {
						enabled: true,
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						bone_node_indices: vec![2, 3],
						..Default::default()
					},
				],
				colliders: vec![
					UnaDynamicsCollider {
						node: 4,
						source_kind: UnaDynamicsSourceKind::VrcPhysBone,
						..Default::default()
					},
					UnaDynamicsCollider {
						node: 5,
						..Default::default()
					},
				],
				constraint_refs: vec![UnaDynamicsConstraintRef {
					target_node: 6,
					source_nodes: vec![2, 7],
					..Default::default()
				}],
				..Default::default()
			}),
			..Default::default()
		};
		let dynamics = document.runtime_model().dynamics();

		assert!(dynamics.has_groups());
		assert_eq!(dynamics.group_count(), 2);
		assert_eq!(dynamics.enabled_group_count(), 2);
		assert_eq!(dynamics.source_group_count(UnaDynamicsSourceKind::VrmSpringBone), 1);
		assert_eq!(dynamics.source_group_count(UnaDynamicsSourceKind::VrcPhysBone), 1);

		let counts = dynamics.counts();
		assert_eq!(counts.groups, 2);
		assert_eq!(counts.enabled_groups, 2);
		assert_eq!(counts.vrm_spring_bone_groups, 1);
		assert_eq!(counts.vrc_physbone_groups, 1);
		assert_eq!(counts.unknown_groups, 0);
		assert_eq!(counts.colliders, 2);
		assert_eq!(counts.vrm_spring_bone_colliders, 1);
		assert_eq!(counts.vrc_physbone_colliders, 1);
		assert_eq!(dynamics.dynamic_bone_node_indices().collect::<Vec<_>>(), vec![0, 1, 2, 3]);
		assert_eq!(dynamics.reset_node_indices(), vec![0, 1, 2, 3, 6, 7]);
		assert_eq!(dynamics.colliders().map(|collider| collider.node).collect::<Vec<_>>(), vec![4, 5]);
	}

	#[test]
	fn legacy_vrm_spring_bone_stiffness_deserializes_to_runtime_pull() {
		let document: UnaDocument = serde_json::from_str(
			r#"{
				"spring_bones": {
					"groups": [{
						"source_kind": "vrm_spring_bone",
						"enabled": true,
						"stiffness": 0.75,
						"stiffness_samples": [0.25, 0.5, 0.75],
						"bone_node_indices": [0, 1]
					}]
				}
			}"#,
		)
		.expect("legacy document");
		let group = document.runtime_model().dynamics().dynamics_group(0).expect("dynamics group");
		assert_eq!(group.parameters.stiffness, 0.0);
		assert!((group.parameters.pull - 0.75).abs() < 1e-6);
		assert!(group.chain.stiffness_samples.is_empty());
		assert_eq!(group.chain.pull_samples, &[0.25, 0.5, 0.75]);
	}

	#[test]
	fn runtime_dynamics_resets_nodes_by_source_id_with_linked_constraints() {
		let document = UnaDocument {
			spring_bones: Some(UnaSpringBoneSettings {
				groups: vec![
					UnaSpringBoneGroup {
						source_id: "physbone:hair".to_string(),
						bone_node_indices: vec![1, 2],
						..Default::default()
					},
					UnaSpringBoneGroup {
						source_id: "physbone:tail".to_string(),
						bone_node_indices: vec![5],
						..Default::default()
					},
				],
				constraint_refs: vec![
					UnaDynamicsConstraintRef {
						target_node: 3,
						source_nodes: vec![2, 4],
						..Default::default()
					},
					UnaDynamicsConstraintRef {
						target_node: 6,
						source_nodes: vec![7],
						..Default::default()
					},
				],
				..Default::default()
			}),
			..Default::default()
		};
		let dynamics = document.runtime_model().dynamics();

		assert_eq!(dynamics.reset_node_indices_for_source_id("physbone:hair"), vec![1, 2, 3, 4]);
		assert_eq!(dynamics.reset_node_indices_for_source_id("physbone:tail"), vec![5]);
		assert!(dynamics.reset_node_indices_for_source_id("").is_empty());
		assert!(dynamics.reset_node_indices_for_source_id("physbone:missing").is_empty());
	}

	#[test]
	fn spring_bone_group_source_kind_defaults_for_legacy_json() {
		let group: UnaSpringBoneGroup = serde_json::from_str(
			r#"{
				"comment": "legacy",
				"stiffness": 1.0,
				"gravity_power": 0.0,
				"drag_force": 0.4,
				"hit_radius": 0.02,
				"bone_node_indices": [0, 1]
			}"#,
		)
		.expect("legacy spring bone group");

		assert_eq!(group.source_kind, UnaDynamicsSourceKind::VrmSpringBone);
	}

	#[test]
	fn spring_bone_group_writeback_mode_defaults_and_deserializes() {
		let default_group: UnaSpringBoneGroup = serde_json::from_str(
			r#"{
				"bone_node_indices": [0, 1]
			}"#,
		)
		.expect("default writeback mode");
		assert_eq!(default_group.writeback_mode, UnaDynamicsWritebackMode::RotationOnly);

		let group: UnaSpringBoneGroup = serde_json::from_str(
			r#"{
				"writeback_mode": "rotation_translation",
				"bone_node_indices": [0, 1]
			}"#,
		)
		.expect("explicit writeback mode");
		assert_eq!(group.writeback_mode, UnaDynamicsWritebackMode::RotationTranslation);
	}

	#[test]
	fn dynamics_translation_writeback_candidates_exclude_skinned_joints() {
		let scene = UnaSceneSnapshot {
			skins: vec![UnaSkin {
				joint_nodes: vec![1, 3],
				..Default::default()
			}],
			..Default::default()
		};

		assert_eq!(
			una_dynamics_translation_writeback_candidate_count(&scene, UnaDynamicsWritebackMode::RotationTranslation, &[0, 1, 2, 3, 4],),
			2
		);
		assert_eq!(
			una_dynamics_translation_writeback_candidate_count(&scene, UnaDynamicsWritebackMode::RotationOnly, &[0, 2, 4]),
			0
		);
	}

	#[test]
	fn dynamics_translation_writeback_targets_follow_tail_mapping() {
		let unskinned_scene = UnaSceneSnapshot::default();
		assert_eq!(
			una_dynamics_translation_writeback_target_count(&unskinned_scene, UnaDynamicsWritebackMode::RotationTranslation, &[0, 1, 2],),
			1
		);
		assert_eq!(
			una_dynamics_translation_writeback_target_count(&unskinned_scene, UnaDynamicsWritebackMode::RotationTranslation, &[0, 1],),
			1
		);
		assert_eq!(
			una_dynamics_translation_writeback_target_count(&unskinned_scene, UnaDynamicsWritebackMode::RotationOnly, &[0, 1, 2]),
			0
		);

		let skinned_target_scene = UnaSceneSnapshot {
			skins: vec![UnaSkin {
				joint_nodes: vec![2],
				..Default::default()
			}],
			..Default::default()
		};
		assert_eq!(
			una_dynamics_translation_writeback_target_count(
				&skinned_target_scene,
				UnaDynamicsWritebackMode::RotationTranslation,
				&[0, 1, 2],
			),
			0
		);
		assert_eq!(
			una_dynamics_translation_writeback_target_count(&skinned_target_scene, UnaDynamicsWritebackMode::RotationTranslation, &[0, 2],),
			0
		);
	}

	#[test]
	fn import_report_serializes_source_format_when_set() {
		let mut r = ImportReport::default();
		r.source_format = Some(FormatId::new("io.un-avatar.gltf"));
		r.status = ReportStatus::PartialSuccess;
		r.preserved_extensions.push(PreservedExtension {
			id: "ext".into(),
			note: Some("blob".into()),
		});
		let v = serde_json::to_value(&r).unwrap();
		assert_eq!(v["source_format"], "io.un-avatar.gltf");
		assert_eq!(v["status"], "partial_success");
		assert!(v["preserved_extensions"].is_array());
	}

	#[test]
	fn import_report_serializes_diagnostics() {
		let mut r = ImportReport::default();
		r.push_info("loaded");
		r.push_warning("partial");
		let v = serde_json::to_value(&r).unwrap();
		assert_eq!(v["messages"], serde_json::json!(["loaded", "partial"]));
		let d = v["diagnostics"].as_array().expect("diagnostics");
		assert_eq!(d.len(), 2);
		assert_eq!(d[0]["severity"], "info");
		assert_eq!(d[0]["text"], "loaded");
		assert_eq!(d[1]["severity"], "warning");
		assert_eq!(d[1]["text"], "partial");
	}

	#[test]
	fn expression_material_binds_add_up_from_the_resting_value() {
		let mtoon = UnaMtoonMaterial {
			shade_color_factor: [0.5, 0.5, 0.5],
			..Default::default()
		};
		let rest = UnaMaterialPbr {
			base_color_factor: [1.0, 1.0, 1.0, 0.0],
			liltoon_like: Some(UnaLilToonLikeMaterial::from_mtoon_compat(&mtoon, [0.0; 3], None)),
			mtoon: Some(mtoon),
			..Default::default()
		};
		let bind = |target, value| UnaExpressionMaterialBind {
			material_index: 0,
			target,
			value,
		};
		use UnaExpressionMaterialTarget::*;
		let mut moved = rest.clone();
		apply_expression_material_binds(
			&mut moved,
			[
				(bind(Color, [1.0, 0.0, 0.0, 1.0]), 0.5),
				(bind(Color, [0.0, 1.0, 1.0, 0.0]), 0.25),
				(bind(ShadeColor, [1.0, 0.5, 0.0, 1.0]), 1.0),
				(bind(EmissionColor, [2.0, 0.0, 0.0, 1.0]), 1.0),
				(bind(TextureTransform, [0.5, 0.0, 1.0, 1.0]), 0.5),
			],
		);
		assert_eq!(moved.base_color_factor, [0.75, 0.5, 0.5, 0.5]);
		assert_eq!(moved.uv_offset_scale, [0.25, 0.0, 1.0, 1.0]);
		let toon = moved.liltoon_like.as_ref().unwrap();
		assert_eq!(toon.shadow.color_factor, [1.0, 0.5, 0.0]);
		assert_eq!(toon.emission.color_factor, [2.0, 0.0, 0.0, 1.0]);
		let mut still = rest.clone();
		apply_expression_material_binds(&mut still, [(bind(Color, [0.0; 4]), 0.0)]);
		assert_eq!(still, rest);
	}
}

pub mod fitting;
