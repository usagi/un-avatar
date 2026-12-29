//! VRM 0.x / VRM 1.0 インポート（glTF 本体は [`un_avatar_io_gltf::scene_snapshot_from_gltf`]、拡張は JSON から完全抽出）。
//!
//! 設計正本: `docs/development-plan.md` Commit 1.5

#![forbid(unsafe_code)]

pub mod vrma;

use std::{
	collections::BTreeMap,
	fs::File,
	io::{Read, Seek, SeekFrom},
	path::Path,
	time::Instant,
};

use glam::{Mat4, Quat, Vec3};
use serde_json::Value;
use un_avatar_core::{
	ReportStatus, UnaAlphaMode, UnaCullMode, UnaDocument, UnaDynamicsCollider, UnaDynamicsColliderShape, UnaDynamicsIntegrationType,
	UnaDynamicsSourceKind, UnaExpressionCatalog, UnaExpressionMaterialBind, UnaExpressionMaterialTarget, UnaExpressionOverride,
	UnaExpressionPreset, UnaExpressionRule, UnaExpressionWeights, UnaImageRgba, UnaLilToonLikeMaterial, UnaMaterialPbr, UnaMorphTargetBind,
	UnaMtoonMaterial, UnaMtoonOutlineWidthMode, UnaMtoonVersion, UnaNodeConstraint, UnaNodeConstraintAimAxis, UnaNodeConstraintAxis,
	UnaNodeConstraintKind, UnaSceneSnapshot, UnaShadingModel, UnaSpringBoneGroup, UnaSpringBoneSettings, UnaVrm0MtoonMaterialEntry,
	UnaVrmExtension,
};
use un_avatar_io::{
	AvatarImporter, Capability, FormatCapabilities, FormatDescriptor, FormatDirection, FormatId, ImportContext, ImportError, ImportInput,
	ImportOptions, ImportProbe, ImportProbeResult, ImportReport, ImportResult, IoRegistry, PluginStability,
};
use un_avatar_io_gltf::{scene_snapshot_from_gltf, scene_snapshot_from_gltf_profiled};
use un_avatar_types::HumanoidProfile;

const GLB_MAGIC: u32 = 0x46546C67;
const GLB_VERSION_2: u32 = 2;
const JSON_CHUNK_TYPE: u32 = 0x4E4F534A;

fn read_le_u32(bytes: &[u8; 4]) -> u32 {
	u32::from_le_bytes(*bytes)
}

pub fn gltf_root_json_from_bytes(bytes: &[u8]) -> Result<Value, ImportError> {
	if bytes.starts_with(b"glTF") {
		let glb = gltf::Glb::from_slice(bytes).map_err(|e| ImportError::Message(format!("GLB 解析: {e}")))?;
		serde_json::from_slice(glb.json.as_ref()).map_err(|e| ImportError::Message(format!("GLB JSON: {e}")))
	} else {
		serde_json::from_slice(bytes).map_err(|e| ImportError::Message(format!("glTF JSON: {e}")))
	}
}

pub fn gltf_root_json_from_path(path: &Path) -> Result<Value, ImportError> {
	let mut file = File::open(path).map_err(|e| ImportError::Message(format!("read {}: {e}", path.display())))?;
	let mut header = [0u8; 12];
	let header_len = file
		.read(&mut header)
		.map_err(|e| ImportError::Message(format!("read {} header: {e}", path.display())))?;
	if header_len == header.len()
		&& read_le_u32(header[0..4].try_into().expect("slice length")) == GLB_MAGIC
		&& read_le_u32(header[4..8].try_into().expect("slice length")) == GLB_VERSION_2
	{
		loop {
			let mut chunk_header = [0u8; 8];
			file.read_exact(&mut chunk_header)
				.map_err(|e| ImportError::Message(format!("GLB JSON chunk is missing in {}: {e}", path.display())))?;
			let length = read_le_u32(chunk_header[0..4].try_into().expect("slice length")) as usize;
			let chunk_type = read_le_u32(chunk_header[4..8].try_into().expect("slice length"));
			if chunk_type == JSON_CHUNK_TYPE {
				// The length is only a promise of the file; take memory for what is there.
				let mut json = Vec::new();
				(&mut file)
					.take(length as u64)
					.read_to_end(&mut json)
					.map_err(|e| ImportError::Message(format!("read {} GLB JSON chunk: {e}", path.display())))?;
				let end = json.iter().position(|byte| *byte == 0).unwrap_or(json.len());
				return serde_json::from_slice(&json[..end]).map_err(|e| ImportError::Message(format!("GLB JSON: {e}")));
			}
			file.seek(SeekFrom::Current(length as i64))
				.map_err(|e| ImportError::Message(format!("skip {} GLB chunk: {e}", path.display())))?;
		}
	}

	let mut bytes = Vec::new();
	file.seek(SeekFrom::Start(0))
		.map_err(|e| ImportError::Message(format!("seek {}: {e}", path.display())))?;
	file.read_to_end(&mut bytes)
		.map_err(|e| ImportError::Message(format!("read {}: {e}", path.display())))?;
	gltf_root_json_from_bytes(&bytes)
}

fn take_vrm_extension(root: &Value) -> Result<(VrmFlavor, Value), ImportError> {
	let Some(ext) = root.get("extensions").and_then(|e| e.as_object()) else {
		return Err(ImportError::Message("glTF に extensions がありません".into()));
	};
	if let Some(v) = ext.get("VRM") {
		return Ok((VrmFlavor::Vrm0, v.clone()));
	}
	if let Some(v) = ext.get("VRMC_vrm") {
		return Ok((VrmFlavor::Vrm1, v.clone()));
	}
	Err(ImportError::Message("extensions に VRM または VRMC_vrm がありません".into()))
}

pub fn has_vrm_extension(root: &Value) -> bool {
	take_vrm_extension(root).is_ok()
}

#[derive(Clone, Copy, Debug)]
enum VrmFlavor {
	Vrm0,
	Vrm1,
}

fn spec_version_string(vrm: &Value, flavor: VrmFlavor) -> String {
	vrm.get("specVersion")
		.or_else(|| vrm.get("spec_version"))
		.and_then(|v| v.as_str())
		.map(String::from)
		.unwrap_or_else(|| match flavor {
			VrmFlavor::Vrm0 => "0.0".into(),
			VrmFlavor::Vrm1 => "1.0".into(),
		})
}

/// VRM 1 形式の `humanBones` 配列（`{ bone, node }`）をパース。VRM 0 の一部エクスポータも同形で書き出す。
fn humanoid_bones_from_bone_array(arr: &[Value]) -> Result<BTreeMap<String, usize>, ImportError> {
	let mut out = BTreeMap::new();
	for b in arr {
		let bone = b
			.get("bone")
			.and_then(|x| x.as_str())
			.or_else(|| b.get("name").and_then(|x| x.as_str()))
			.ok_or_else(|| ImportError::Message("humanBones[]: bone / name がありません".into()))?;
		let node = b
			.get("node")
			.and_then(|n| n.as_u64())
			.ok_or_else(|| ImportError::Message(format!("humanBones[] bone={bone}: node がありません")))? as usize;
		out.insert(bone.to_ascii_lowercase(), node);
	}
	Ok(out)
}

fn humanoid_bones_from_bone_object(obj: &serde_json::Map<String, Value>) -> Result<BTreeMap<String, usize>, ImportError> {
	let mut out = BTreeMap::new();
	for (k, b) in obj {
		let node = b
			.get("node")
			.and_then(|n| n.as_u64())
			.ok_or_else(|| ImportError::Message(format!("humanBones.{k}: node がありません")))? as usize;
		out.insert(k.to_ascii_lowercase(), node);
	}
	Ok(out)
}

fn humanoid_vrm0(vrm: &Value) -> Result<BTreeMap<String, usize>, ImportError> {
	let Some(hb) = vrm.get("humanoid").and_then(|h| h.get("humanBones")) else {
		return Ok(BTreeMap::new());
	};
	if hb.is_null() {
		return Ok(BTreeMap::new());
	}
	if let Some(obj) = hb.as_object() {
		humanoid_bones_from_bone_object(obj)
	} else if let Some(arr) = hb.as_array() {
		humanoid_bones_from_bone_array(arr)
	} else {
		Err(ImportError::Message(
			"VRM 0 humanoid.humanBones はオブジェクトまたは配列である必要があります".into(),
		))
	}
}

fn humanoid_vrm1(vrm: &Value) -> Result<BTreeMap<String, usize>, ImportError> {
	let Some(hb) = vrm.get("humanoid").and_then(|h| h.get("humanBones")) else {
		return Ok(BTreeMap::new());
	};
	if hb.is_null() {
		return Ok(BTreeMap::new());
	}
	if let Some(obj) = hb.as_object() {
		humanoid_bones_from_bone_object(obj)
	} else if let Some(arr) = hb.as_array() {
		humanoid_bones_from_bone_array(arr)
	} else {
		Err(ImportError::Message(
			"VRM 1 humanoid.humanBones はオブジェクトまたは配列である必要があります".into(),
		))
	}
}

fn mtoon_materials_v0(vrm: &Value) -> Vec<UnaVrm0MtoonMaterialEntry> {
	let Some(arr) = vrm.get("materialProperties").and_then(|x| x.as_array()) else {
		return Vec::new();
	};
	let mut out = Vec::with_capacity(arr.len());
	for (i, item) in arr.iter().enumerate() {
		// 旧 UniVRM: `material` 整数。省かれている書き出しは **materialProperties の並び = materials[] と同順** とみなす。
		let mi = item.get("material").and_then(|x| x.as_u64()).map(|x| x as usize).unwrap_or(i);
		let shader_name = item.get("shader").and_then(|s| s.as_str()).unwrap_or("").to_string();
		out.push(UnaVrm0MtoonMaterialEntry {
			material_index: mi,
			shader_name,
			raw: item.clone(),
		});
	}
	out
}

fn mtoon_material_indices_v1(root: &Value) -> Vec<usize> {
	let Some(mats) = root.get("materials").and_then(|x| x.as_array()) else {
		return Vec::new();
	};
	let mut indices = Vec::with_capacity(mats.len());
	indices.extend(
		mats.iter()
			.enumerate()
			.filter_map(|(i, m)| m.get("extensions").and_then(|e| e.get("VRMC_materials_mtoon")).map(|_| i)),
	);
	indices
}

fn normalize_scene_basis_for_vrm(scene: &mut UnaSceneSnapshot, flavor: VrmFlavor) {
	match flavor {
		VrmFlavor::Vrm0 => rotate_scene_roots_y_pi(scene),
		VrmFlavor::Vrm1 => {}
	}
}

fn rotate_scene_roots_y_pi(scene: &mut UnaSceneSnapshot) {
	let basis = Mat4::from_rotation_y(std::f32::consts::PI);
	for &root in &scene.roots {
		let Some(node) = scene.nodes.get_mut(root) else {
			continue;
		};
		node.transform = (basis * Mat4::from_cols_array(&node.transform)).to_cols_array();
	}
}

fn parse_constraint_axis(s: &str) -> Option<UnaNodeConstraintAxis> {
	match s {
		"X" => Some(UnaNodeConstraintAxis::X),
		"Y" => Some(UnaNodeConstraintAxis::Y),
		"Z" => Some(UnaNodeConstraintAxis::Z),
		_ => None,
	}
}

fn parse_constraint_aim_axis(s: &str) -> Option<UnaNodeConstraintAimAxis> {
	match s {
		"PositiveX" => Some(UnaNodeConstraintAimAxis::PositiveX),
		"NegativeX" => Some(UnaNodeConstraintAimAxis::NegativeX),
		"PositiveY" => Some(UnaNodeConstraintAimAxis::PositiveY),
		"NegativeY" => Some(UnaNodeConstraintAimAxis::NegativeY),
		"PositiveZ" => Some(UnaNodeConstraintAimAxis::PositiveZ),
		"NegativeZ" => Some(UnaNodeConstraintAimAxis::NegativeZ),
		_ => None,
	}
}

fn constraint_weight(v: &Value) -> f32 {
	v.get("weight")
		.and_then(|x| x.as_f64())
		.map(|x| x as f32)
		.unwrap_or(1.0)
		.clamp(0.0, 1.0)
}

fn node_constraints_from_root(root: &Value) -> Vec<UnaNodeConstraint> {
	let Some(nodes) = root.get("nodes").and_then(|x| x.as_array()) else {
		return Vec::new();
	};
	let mut out = Vec::with_capacity(nodes.len());
	for (target_node, node) in nodes.iter().enumerate() {
		let Some(c) = node
			.get("extensions")
			.and_then(|x| x.get("VRMC_node_constraint"))
			.and_then(|x| x.get("constraint"))
		else {
			continue;
		};
		if let Some(v) = c.get("roll") {
			let Some(source_node) = v.get("source").and_then(|x| x.as_u64()).map(|x| x as usize) else {
				continue;
			};
			let Some(axis) = v.get("rollAxis").and_then(|x| x.as_str()).and_then(parse_constraint_axis) else {
				continue;
			};
			out.push(UnaNodeConstraint {
				target_node,
				source_node,
				weight: constraint_weight(v),
				kind: UnaNodeConstraintKind::Roll { axis },
				sources: Vec::new(),
			});
		} else if let Some(v) = c.get("aim") {
			let Some(source_node) = v.get("source").and_then(|x| x.as_u64()).map(|x| x as usize) else {
				continue;
			};
			let Some(axis) = v.get("aimAxis").and_then(|x| x.as_str()).and_then(parse_constraint_aim_axis) else {
				continue;
			};
			out.push(UnaNodeConstraint {
				target_node,
				source_node,
				weight: constraint_weight(v),
				kind: UnaNodeConstraintKind::Aim { axis },
				sources: Vec::new(),
			});
		} else if let Some(v) = c.get("rotation") {
			let Some(source_node) = v.get("source").and_then(|x| x.as_u64()).map(|x| x as usize) else {
				continue;
			};
			out.push(UnaNodeConstraint {
				target_node,
				source_node,
				weight: constraint_weight(v),
				kind: UnaNodeConstraintKind::Rotation,
				sources: Vec::new(),
			});
		}
	}
	out
}

fn build_vrm_extension(root: &Value, flavor: VrmFlavor, vrm_obj: Value) -> Result<UnaVrmExtension, ImportError> {
	let spec_version = spec_version_string(&vrm_obj, flavor);
	let meta = vrm_obj.get("meta").cloned().unwrap_or(Value::Null);

	let humanoid_bones = match flavor {
		VrmFlavor::Vrm0 => humanoid_vrm0(&vrm_obj)?,
		VrmFlavor::Vrm1 => humanoid_vrm1(&vrm_obj)?,
	};

	let mtoon_materials_v0 = match flavor {
		VrmFlavor::Vrm0 => mtoon_materials_v0(&vrm_obj),
		VrmFlavor::Vrm1 => Vec::new(),
	};

	let mtoon_material_indices_v1 = match flavor {
		VrmFlavor::Vrm1 => mtoon_material_indices_v1(root),
		VrmFlavor::Vrm0 => Vec::new(),
	};

	Ok(UnaVrmExtension {
		spec_version,
		meta,
		humanoid_bones,
		mtoon_materials_v0,
		mtoon_material_indices_v1,
		source: vrm_obj,
	})
}

/// VRM 0 MToon `floatProperties._BlendMode`（UniVRM）: 0 = Opaque, 1 = Cutout, 2/3 = Transparent 系。
const VRM0_MTOON_BLENDMODE_CUTOUT: f32 = 1.0;
const VRM0_MTOON_BLENDMODE_TRANSPARENT: f32 = 2.0;
const VRM0_MTOON_BLENDMODE_TRANSPARENT_ZW: f32 = 3.0;
const VRM0_MTOON_OUTLINE_WIDTH_TO_METERS: f32 = 0.01;

/// `materialProperties` に `_BlendMode` があるときだけ Some。
fn vrm0_mtoon_blend_mode_explicit(raw: &Value) -> Option<f32> {
	let v = raw.get("floatProperties")?.as_object()?.get("_BlendMode")?;
	v.as_f64().map(|x| x as f32)
}

fn vrm0_mtoon_has_float_properties(raw: &Value) -> bool {
	raw.get("floatProperties").and_then(|x| x.as_object()).is_some()
}

/// UniVRM の MToon カスタム切断（`_ALPHATEST_ON` 等）。
fn vrm0_mtoon_raw_implies_cutout(raw: &Value) -> bool {
	let Some(km) = raw.get("keywordMap").and_then(|v| v.as_object()) else {
		return false;
	};
	for (k, v) in km {
		if !vrm0_keyword_truthy(v) {
			continue;
		}
		let ku = k.to_ascii_uppercase();
		if ku.contains("ALPHATEST") || ku.contains("ALPHA_TEST") {
			return true;
		}
		if ku.contains("MTOON_RENDERING_CUTOUT") {
			return true;
		}
	}
	false
}

fn vrm0_mtoon_cutoff_optional(raw: &Value) -> f32 {
	let Some(floats) = raw.get("floatProperties").and_then(|x| x.as_object()) else {
		return 0.5;
	};
	floats
		.get("_Cutoff")
		.or_else(|| floats.get("_AlphaCutoff"))
		.and_then(|v| v.as_f64())
		.map(|x| x as f32)
		.unwrap_or(0.5)
		.clamp(0.0, 1.0)
}

fn vrm0_keyword_truthy(v: &Value) -> bool {
	match v {
		Value::Bool(b) => *b,
		Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
		Value::String(s) => !s.is_empty() && s != "0" && s != "false",
		_ => false,
	}
}

fn obj_f32(obj: &serde_json::Map<String, Value>, keys: &[&str], default: f32) -> f32 {
	keys.iter()
		.find_map(|k| obj.get(*k).and_then(|v| v.as_f64()).map(|x| x as f32))
		.unwrap_or(default)
}

fn obj_i32(obj: &serde_json::Map<String, Value>, key: &str, default: i32) -> i32 {
	obj.get(key).and_then(|v| v.as_i64()).map(|x| x as i32).unwrap_or(default)
}

fn obj_bool(obj: &serde_json::Map<String, Value>, key: &str, default: bool) -> bool {
	obj.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

fn obj_vec3(obj: &serde_json::Map<String, Value>, key: &str, default: [f32; 3]) -> [f32; 3] {
	let Some(arr) = obj.get(key).and_then(|v| v.as_array()) else {
		return default;
	};
	[
		arr.first().and_then(|v| v.as_f64()).map(|x| x as f32).unwrap_or(default[0]),
		arr.get(1).and_then(|v| v.as_f64()).map(|x| x as f32).unwrap_or(default[1]),
		arr.get(2).and_then(|v| v.as_f64()).map(|x| x as f32).unwrap_or(default[2]),
	]
}

fn srgb_channel_to_linear(c: f32) -> f32 {
	let c = c.clamp(0.0, 1.0);
	if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// VRM 0.x の色は、Unity の画面に出る sRGB の値で書かれている。
fn obj_vrm0_color(obj: &serde_json::Map<String, Value>, key: &str, default: [f32; 3]) -> [f32; 3] {
	let v = obj_vec3(obj, key, default);
	[
		srgb_channel_to_linear(v[0]),
		srgb_channel_to_linear(v[1]),
		srgb_channel_to_linear(v[2]),
	]
}

fn obj_texture_index(obj: &serde_json::Map<String, Value>, key: &str) -> Option<usize> {
	let v = obj.get(key)?;
	if let Some(u) = v.as_u64() {
		return Some(u as usize);
	}
	v.get("index").and_then(|x| x.as_u64()).map(|x| x as usize)
}

fn value_texture_index(v: &Value, key: &str) -> Option<usize> {
	let t = v.get(key)?;
	if let Some(u) = t.as_u64() {
		return Some(u as usize);
	}
	t.get("index").and_then(|x| x.as_u64()).map(|x| x as usize)
}

fn texture_source_index(root: &Value, texture_index: usize) -> Option<usize> {
	root.get("textures")?
		.as_array()?
		.get(texture_index)?
		.get("source")?
		.as_u64()
		.map(|x| x as usize)
}

fn map_texture_to_image_index(root: &Value, texture_index: usize) -> usize {
	texture_source_index(root, texture_index).unwrap_or(texture_index)
}

fn obj_mtoon_texture_index(obj: &serde_json::Map<String, Value>, key: &str, root: &Value) -> Option<usize> {
	obj_texture_index(obj, key).map(|idx| map_texture_to_image_index(root, idx))
}

fn value_mtoon_texture_index(v: &Value, key: &str, root: &Value) -> Option<usize> {
	value_texture_index(v, key).map(|idx| map_texture_to_image_index(root, idx))
}

fn value_texture_scale(v: &Value, key: &str, default: f32) -> f32 {
	v.get(key)
		.and_then(|x| x.get("scale"))
		.and_then(|x| x.as_f64())
		.map(|x| x as f32)
		.unwrap_or(default)
}

/// The shader draws outlines by keyword. The number is only what the material editor shows, and some files disagree.
fn vrm0_outline_width_mode(raw: &Value, mode: f32) -> UnaMtoonOutlineWidthMode {
	if let Some(keywords) = raw.get("keywordMap").and_then(|v| v.as_object()) {
		let on = |name: &str| keywords.get(name).is_some_and(vrm0_keyword_truthy);
		return if on("MTOON_OUTLINE_WIDTH_WORLD") {
			UnaMtoonOutlineWidthMode::WorldCoordinates
		} else if on("MTOON_OUTLINE_WIDTH_SCREEN") {
			UnaMtoonOutlineWidthMode::ScreenCoordinates
		} else {
			UnaMtoonOutlineWidthMode::None
		};
	}
	if (mode - 1.0).abs() < 0.5 {
		UnaMtoonOutlineWidthMode::WorldCoordinates
	} else if (mode - 2.0).abs() < 0.5 {
		UnaMtoonOutlineWidthMode::ScreenCoordinates
	} else {
		UnaMtoonOutlineWidthMode::None
	}
}

fn vrm1_outline_width_mode(mode: &str) -> UnaMtoonOutlineWidthMode {
	match mode {
		"worldCoordinates" => UnaMtoonOutlineWidthMode::WorldCoordinates,
		"screenCoordinates" => UnaMtoonOutlineWidthMode::ScreenCoordinates,
		_ => UnaMtoonOutlineWidthMode::None,
	}
}

fn vrm0_shading_to_mtoon1_shift_toony(shade_shift: f32, shade_toony: f32) -> (f32, f32) {
	// VRM0/Santarh MToon uses:
	// min = _ShadeShift
	// max = lerp(1, _ShadeShift, _ShadeToony)
	// light = saturate((dotNL - min) / (max - min))
	//
	// The VRMC_materials_mtoon-1.0 style shader path uses:
	// light = linearstep(-1 + toony, 1 - toony, dotNL + shift)
	//
	// Convert the authored VRM0 transition interval into equivalent center/width
	// parameters so VRM0 face materials such as _ShadeShift=-0.8 remain mostly lit.
	let min_edge = shade_shift;
	let max_edge = 1.0 + (shade_shift - 1.0) * shade_toony.clamp(0.0, 1.0);
	let center = (min_edge + max_edge) * 0.5;
	let half_width = ((max_edge - min_edge).abs() * 0.5).clamp(0.0, 1.0);
	(-center, (1.0 - half_width).clamp(0.0, 1.0))
}

fn vrm0_indirect_light_to_mtoon1_gi_equalization(indirect_light_intensity: f32) -> f32 {
	(1.0 - indirect_light_intensity).clamp(0.0, 1.0)
}

fn parse_mtoon_v0(raw: &Value, root: &Value) -> UnaMtoonMaterial {
	let floats = raw.get("floatProperties").and_then(|x| x.as_object()).cloned().unwrap_or_default();
	let vectors = raw.get("vectorProperties").and_then(|x| x.as_object()).cloned().unwrap_or_default();
	let textures = raw
		.get("textureProperties")
		.and_then(|x| x.as_object())
		.cloned()
		.unwrap_or_default();

	let shade_shift = obj_f32(&floats, &["_ShadingShift", "_ShadeShift"], 0.0);
	let shade_toony = obj_f32(&floats, &["_ShadingToony", "_ShadeToony"], 0.9).clamp(0.0, 1.0);
	let (shading_shift_factor, shading_toony_factor) = vrm0_shading_to_mtoon1_shift_toony(shade_shift, shade_toony);
	let outline_width_mode = vrm0_outline_width_mode(raw, obj_f32(&floats, &["_OutlineWidthMode"], 0.0));
	// A screen width counts half the picture's height as 1; VRM 1.0 counts the whole height.
	let outline_width_unit = if outline_width_mode == UnaMtoonOutlineWidthMode::ScreenCoordinates {
		VRM0_MTOON_OUTLINE_WIDTH_TO_METERS * 0.5
	} else {
		VRM0_MTOON_OUTLINE_WIDTH_TO_METERS
	};
	// Missing values take the defaults of the `VRM/MToon` shader.
	let mut m = UnaMtoonMaterial {
		version: Some(UnaMtoonVersion::V0),
		shade_color_factor: obj_vrm0_color(&vectors, "_ShadeColor", [0.97, 0.81, 0.86]),
		shade_multiply_texture_index: obj_mtoon_texture_index(&textures, "_ShadeTexture", root),
		shading_shift_factor,
		shading_shift_texture_index: obj_mtoon_texture_index(&textures, "_ShadingGradeTexture", root),
		shading_shift_texture_scale: obj_f32(&floats, &["_ShadingGradeRate"], 1.0).clamp(0.0, 1.0),
		light_color_attenuation_factor: obj_f32(&floats, &["_LightColorAttenuation"], 0.0).clamp(0.0, 1.0),
		shading_toony_factor,
		gi_equalization_factor: floats
			.get("_GiEqualization")
			.and_then(|v| v.as_f64().map(|x| x as f32))
			.map(|v| v.clamp(0.0, 1.0))
			.unwrap_or_else(|| vrm0_indirect_light_to_mtoon1_gi_equalization(obj_f32(&floats, &["_IndirectLightIntensity"], 0.1))),
		matcap_factor: [1.0, 1.0, 1.0],
		matcap_texture_index: obj_mtoon_texture_index(&textures, "_SphereAdd", root),
		// `[HDR]`: Unity hands the numbers to the shader as they are, unlike the other colors.
		parametric_rim_color_factor: obj_vec3(&vectors, "_RimColor", [0.0, 0.0, 0.0]).map(|v| v.max(0.0)),
		rim_multiply_texture_index: obj_mtoon_texture_index(&textures, "_RimTexture", root),
		rim_lighting_mix_factor: obj_f32(&floats, &["_RimLightingMix"], 0.0).clamp(0.0, 1.0),
		parametric_rim_fresnel_power_factor: obj_f32(&floats, &["_RimFresnelPower"], 1.0).max(0.00001),
		parametric_rim_lift_factor: obj_f32(&floats, &["_RimLift"], 0.0),
		outline_width_mode,
		outline_width_factor: (obj_f32(&floats, &["_OutlineWidth"], 0.5) * outline_width_unit).max(0.0),
		outline_scaled_max_distance: Some(obj_f32(&floats, &["_OutlineScaledMaxDistance"], 1.0).max(0.0)),
		outline_width_multiply_texture_index: obj_mtoon_texture_index(&textures, "_OutlineWidthTexture", root),
		outline_color_factor: obj_vrm0_color(&vectors, "_OutlineColor", [0.0, 0.0, 0.0]),
		// 0 は「決めた色のまま」で、混ぜる量は使われない。
		outline_lighting_mix_factor: if obj_f32(&floats, &["_OutlineColorMode"], 1.0) == 0.0 {
			0.0
		} else {
			obj_f32(&floats, &["_OutlineLightingMix"], 1.0).clamp(0.0, 1.0)
		},
		uv_animation_mask_texture_index: obj_mtoon_texture_index(&textures, "_UvAnimMaskTexture", root),
		uv_animation_scroll_x_speed_factor: obj_f32(&floats, &["_UvAnimScrollX"], 0.0),
		// Unity's V grows upward and glTF's downward, so the vertical scroll and the turn are reversed. The turn counts laps.
		uv_animation_scroll_y_speed_factor: -obj_f32(&floats, &["_UvAnimScrollY"], 0.0),
		uv_animation_rotation_speed_factor: -std::f32::consts::TAU * obj_f32(&floats, &["_UvAnimRotation"], 0.0),
		..Default::default()
	};
	m.transparent_with_z_write =
		vrm0_mtoon_blend_mode_explicit(raw).is_some_and(|bm| (bm - VRM0_MTOON_BLENDMODE_TRANSPARENT_ZW).abs() < 1e-3);
	m
}

fn parse_mtoon_v1(material: &Value, root: &Value) -> Option<UnaMtoonMaterial> {
	let ext = material.get("extensions")?.get("VRMC_materials_mtoon")?;
	let obj = ext.as_object()?;
	Some(UnaMtoonMaterial {
		version: Some(UnaMtoonVersion::V1),
		light_color_attenuation_factor: 0.0,
		outline_scaled_max_distance: None,
		transparent_with_z_write: obj_bool(obj, "transparentWithZWrite", false),
		render_queue_offset_number: obj_i32(obj, "renderQueueOffsetNumber", 0),
		shade_color_factor: obj_vec3(obj, "shadeColorFactor", [0.0, 0.0, 0.0]),
		shade_multiply_texture_index: value_mtoon_texture_index(ext, "shadeMultiplyTexture", root),
		shading_shift_factor: obj_f32(obj, &["shadingShiftFactor"], 0.0),
		shading_shift_texture_index: value_mtoon_texture_index(ext, "shadingShiftTexture", root),
		shading_shift_texture_scale: value_texture_scale(ext, "shadingShiftTexture", 1.0),
		shading_toony_factor: obj_f32(obj, &["shadingToonyFactor"], 0.9).clamp(0.0, 1.0),
		gi_equalization_factor: obj_f32(obj, &["giEqualizationFactor", "giIntensityFactor"], 0.9).clamp(0.0, 1.0),
		matcap_factor: obj_vec3(obj, "matcapFactor", [1.0, 1.0, 1.0]),
		matcap_texture_index: value_mtoon_texture_index(ext, "matcapTexture", root),
		parametric_rim_color_factor: obj_vec3(obj, "parametricRimColorFactor", [0.0, 0.0, 0.0]),
		rim_multiply_texture_index: value_mtoon_texture_index(ext, "rimMultiplyTexture", root),
		reflection_cube_texture_index: None,
		rim_lighting_mix_factor: obj_f32(obj, &["rimLightingMixFactor"], 1.0).clamp(0.0, 1.0),
		parametric_rim_fresnel_power_factor: obj_f32(obj, &["parametricRimFresnelPowerFactor"], 5.0).max(0.00001),
		parametric_rim_lift_factor: obj_f32(obj, &["parametricRimLiftFactor"], 0.0),
		outline_width_mode: obj
			.get("outlineWidthMode")
			.and_then(|v| v.as_str())
			.map(vrm1_outline_width_mode)
			.unwrap_or_default(),
		outline_width_factor: obj_f32(obj, &["outlineWidthFactor"], 0.0).max(0.0),
		outline_width_multiply_texture_index: value_mtoon_texture_index(ext, "outlineWidthMultiplyTexture", root),
		outline_color_factor: obj_vec3(obj, "outlineColorFactor", [0.0, 0.0, 0.0]),
		outline_lighting_mix_factor: obj_f32(obj, &["outlineLightingMixFactor"], 1.0).clamp(0.0, 1.0),
		uv_animation_mask_texture_index: value_mtoon_texture_index(ext, "uvAnimationMaskTexture", root),
		uv_offset_scale: [0.0, 0.0, 1.0, 1.0],
		uv_animation_scroll_x_speed_factor: obj_f32(obj, &["uvAnimationScrollXSpeedFactor"], 0.0),
		uv_animation_scroll_y_speed_factor: obj_f32(obj, &["uvAnimationScrollYSpeedFactor"], 0.0),
		uv_animation_rotation_speed_factor: obj_f32(obj, &["uvAnimationRotationSpeedFactor"], 0.0),
	})
}

fn assign_mtoon_materials(scene: &mut UnaSceneSnapshot, root: &Value, vrm: &UnaVrmExtension) {
	for e in &vrm.mtoon_materials_v0 {
		if let Some(m) = scene.materials.get_mut(e.material_index) {
			let parsed = parse_mtoon_v0(&e.raw, root);
			m.liltoon_like = Some(UnaLilToonLikeMaterial::from_mtoon_compat(
				&parsed,
				m.emissive_factor,
				m.emissive_texture_index,
			));
			m.mtoon = Some(parsed);
		}
	}
	if let Some(mats) = root.get("materials").and_then(|x| x.as_array()) {
		for (i, material_json) in mats.iter().enumerate() {
			if let Some(parsed) = parse_mtoon_v1(material_json, root) {
				if let Some(m) = scene.materials.get_mut(i) {
					m.liltoon_like = Some(UnaLilToonLikeMaterial::from_mtoon_compat(
						&parsed,
						m.emissive_factor,
						m.emissive_texture_index,
					));
					m.mtoon = Some(parsed);
				}
			}
		}
	}
}

/// `_BlendMode` が欠落・Opaque のまま書き出されていても、シェーダ名・keywordMap で透明扱いになるケース（瞳・睫など）。
fn vrm0_mtoon_raw_implies_transparent_blend(raw: &Value, shader_name: &str) -> bool {
	let s = shader_name.to_ascii_lowercase();
	if s.contains("transparent") {
		return true;
	}
	let Some(km) = raw.get("keywordMap").and_then(|v| v.as_object()) else {
		return false;
	};
	for (k, v) in km {
		if !vrm0_keyword_truthy(v) {
			continue;
		}
		let ku = k.to_ascii_uppercase();
		if ku.contains("TRANSPARENT") || (ku.contains("ALPHA") && ku.contains("BLEND")) {
			return true;
		}
	}
	false
}

fn vrm0_mtoon_double_sided(raw: &Value) -> Option<bool> {
	vrm0_mtoon_cull_mode(raw).map(|mode| mode == UnaCullMode::Off)
}

fn vrm0_mtoon_cull_mode(raw: &Value) -> Option<UnaCullMode> {
	let mode = raw
		.get("floatProperties")
		.and_then(|x| x.as_object())
		.and_then(|floats| floats.get("_CullMode"))
		.and_then(|x| x.as_f64())?;
	if (mode - 0.0).abs() < 0.5 {
		Some(UnaCullMode::Off)
	} else if (mode - 1.0).abs() < 0.5 {
		Some(UnaCullMode::Front)
	} else if (mode - 2.0).abs() < 0.5 {
		Some(UnaCullMode::Back)
	} else {
		None
	}
}

fn tag_mtoon_materials(scene: &mut UnaSceneSnapshot, vrm: &UnaVrmExtension) {
	for e in &vrm.mtoon_materials_v0 {
		if let Some(m) = scene.materials.get_mut(e.material_index) {
			m.shading = UnaShadingModel::LilToonLike;
			if let Some(double_sided) = vrm0_mtoon_double_sided(&e.raw) {
				m.double_sided = double_sided;
			}
			if let Some(cull_mode) = vrm0_mtoon_cull_mode(&e.raw) {
				m.cull_mode = cull_mode;
			}
			if vrm0_mtoon_raw_implies_transparent_blend(&e.raw, &e.shader_name) {
				m.alpha_mode = UnaAlphaMode::Blend;
			} else if vrm0_mtoon_raw_implies_cutout(&e.raw) {
				m.alpha_mode = UnaAlphaMode::Mask;
				m.alpha_cutoff = vrm0_mtoon_cutoff_optional(&e.raw);
			} else if let Some(bm) = vrm0_mtoon_blend_mode_explicit(&e.raw) {
				if bm < 0.5 {
					m.alpha_mode = UnaAlphaMode::Opaque;
				} else if (bm - VRM0_MTOON_BLENDMODE_CUTOUT).abs() < 1e-3 {
					m.alpha_mode = UnaAlphaMode::Mask;
					m.alpha_cutoff = vrm0_mtoon_cutoff_optional(&e.raw);
				} else if (bm - VRM0_MTOON_BLENDMODE_TRANSPARENT).abs() < 1e-3 || (bm - VRM0_MTOON_BLENDMODE_TRANSPARENT_ZW).abs() < 1e-3 {
					m.alpha_mode = UnaAlphaMode::Blend;
				}
			} else if vrm0_mtoon_has_float_properties(&e.raw) {
				// `_BlendMode` 欠落かつカットアウト keyword なし → Unity 既定は Opaque（glTF だけ MASK の瞳が全 discard になるのを防ぐ）
				m.alpha_mode = UnaAlphaMode::Opaque;
			}
		}
	}
	for &i in &vrm.mtoon_material_indices_v1 {
		if let Some(m) = scene.materials.get_mut(i) {
			m.shading = UnaShadingModel::LilToonLike;
		}
	}
	relax_mtoon_mask_for_likely_eye_materials(scene);
}

fn vrm0_mtoon_material_name(raw: &Value) -> Option<&str> {
	raw.get("name").and_then(|v| v.as_str())
}

/// glTF 側は **PBR lit → Lambert**、**`KHR_materials_unlit` は Unlit** になる。VRM の MToon は拡張 JSON にしか載らないため、多くの書き出しでは **全マテリアルが Unlit のまま**残る。
/// VRM 由来の toon material はロード時に v2-UNToon 互換プロファイルへ正規化し、実行時の MToon fallback を発生させない。
fn default_vrm_shading_to_untoon_like(scene: &mut UnaSceneSnapshot) {
	for m in &mut scene.materials {
		if m.liltoon_like.is_none() {
			m.liltoon_like = Some(UnaLilToonLikeMaterial::default());
		}
		m.shading = UnaShadingModel::LilToonLike;
	}
}

/// MToon + MASK で material alpha が 0 に近い古い瞳materialだけ、全捨てを避ける。
/// 透明PNGの瞳/ハイライトはMaskのままalphaで抜かないと、透明部分の黒RGBまで表示される。
fn relax_mtoon_mask_for_likely_eye_materials(scene: &mut UnaSceneSnapshot) {
	for m in &mut scene.materials {
		if !m.shading.is_toon_like() || m.alpha_mode != UnaAlphaMode::Mask {
			continue;
		}
		if m.base_color_factor[3] > 0.001 || m.alpha_by_expression {
			continue;
		}
		let Some(name) = m.name.as_deref() else {
			continue;
		};
		let l = name.to_ascii_lowercase();
		let eye_like = l.contains("iris")
			|| l.contains("pupil")
			|| l.contains("eyeball")
			|| l.contains("cornea")
			|| l.contains("sight")
			|| l.contains("瞳")
			|| l.contains("虹彩")
			|| l.contains("虹膜")
			|| l.contains("目玉")
			|| l.contains("眼睛")
			|| l.contains("眼球")
			|| l.contains("眼珠")
			|| l.contains("眼白")
			|| (l.contains("eye") && !l.contains("eyelash") && !l.contains("eyeline") && !l.contains("eyebrow"));
		let highlight = l.contains("highlight") || l.contains("ハイライト") || l.contains("高光");
		if eye_like || highlight {
			m.alpha_mode = UnaAlphaMode::Opaque;
			m.base_color_factor[3] = 1.0;
		}
	}
}

fn image_is_flat_neutral_normal(image: &UnaImageRgba) -> bool {
	if image.width == 0 || image.height == 0 || image.pixels.is_empty() {
		return false;
	}
	let rgba = image.rgba8_compat_pixels();
	rgba.chunks_exact(4)
		.all(|px| (127..=128).contains(&px[0]) && (127..=128).contains(&px[1]) && px[2] >= 254)
}

fn drop_flat_neutral_normal_textures(scene: &mut UnaSceneSnapshot) {
	let images = &scene.images;
	for mat in &mut scene.materials {
		if mat
			.normal_texture_index
			.and_then(|idx| images.get(idx))
			.is_some_and(image_is_flat_neutral_normal)
		{
			mat.normal_texture_index = None;
			mat.normal_texture_scale = 0.0;
		}
	}
}

fn vrm0_blend_shape_binds(group: &Value) -> Option<&Vec<Value>> {
	group
		.get("values")
		.and_then(|x| x.as_array())
		.or_else(|| group.get("binds").and_then(|x| x.as_array()))
}

/// 仕様の `binds` は 0〜100。仕様にない `values` は、0〜1 で書かれた物もある。
fn vrm0_blend_shape_weight_scale(v: &Value, percent: bool) -> f32 {
	let weight = v
		.get("weight")
		.and_then(|x| x.as_f64())
		.unwrap_or(if percent { 100.0 } else { 1.0 }) as f32;
	if percent || weight > 1.0 {
		(weight / 100.0).clamp(0.0, 1.0)
	} else {
		weight.clamp(0.0, 1.0)
	}
}

fn value_numbers<const N: usize>(value: Option<&Value>) -> Option<[f32; N]> {
	let list = value?.as_array()?;
	let mut out = [0.0; N];
	for (slot, v) in out.iter_mut().zip(list) {
		*slot = v.as_f64().map(|v| v as f32).filter(|v| v.is_finite())?;
	}
	(list.len() >= N).then_some(out)
}

/// Unity の UV は下から数える。glTF の上から数える置き方に直す。
fn unity_uv_to_gltf(offset: [f32; 2], scale: [f32; 2]) -> [f32; 4] {
	[offset[0], 1.0 - offset[1] - scale[1], scale[0], scale[1]]
}

fn is_vrm0_mtoon(entry: &UnaVrm0MtoonMaterialEntry) -> bool {
	entry.shader_name.to_ascii_lowercase().contains("mtoon")
}

/// VRM 0.x の MToon は、glTF 側に書ききれない模様の置き方と発光を、自分の欄に持っている。
fn apply_vrm0_mtoon_base(scene: &mut UnaSceneSnapshot, root: &Value, vrm: &UnaVrmExtension) {
	for entry in vrm.mtoon_materials_v0.iter().filter(|e| is_vrm0_mtoon(e)) {
		let Some(material) = scene.materials.get_mut(entry.material_index) else {
			continue;
		};
		let vector = |name: &str| entry.raw.get("vectorProperties").and_then(|v| v.get(name));
		if let Some([ox, oy, sx, sy]) = value_numbers::<4>(vector("_MainTex")) {
			material.uv_offset_scale = unity_uv_to_gltf([ox, oy], [sx, sy]);
		}
		// `[HDR]` の色なので、そのまま明るさとして使う。
		if let Some(color) = value_numbers::<3>(vector("_EmissionColor")) {
			material.emissive_factor = color.map(|v| v.max(0.0));
			if color.iter().any(|v| *v > 0.0) && material.emissive_texture_index.is_none() {
				material.emissive_texture_index = vrm0_emission_map(entry, root);
			}
		}
	}
}

fn vrm0_emission_map(entry: &UnaVrm0MtoonMaterialEntry, root: &Value) -> Option<usize> {
	let textures = entry.raw.get("textureProperties")?.as_object()?;
	obj_mtoon_texture_index(textures, "_EmissionMap", root)
}

fn expression_material_binds_v0(
	group: &Value,
	entries: &[UnaVrm0MtoonMaterialEntry],
	materials: &[UnaMaterialPbr],
) -> Vec<UnaExpressionMaterialBind> {
	let mut binds = Vec::new();
	for value in group.get("materialValues").and_then(Value::as_array).into_iter().flatten() {
		let Some(name) = value.get("materialName").and_then(Value::as_str) else {
			continue;
		};
		let property = value.get("propertyName").and_then(Value::as_str).unwrap_or_default();
		let Some(v) = value_numbers::<4>(value.get("targetValue")) else {
			continue;
		};
		let color = [
			srgb_channel_to_linear(v[0]),
			srgb_channel_to_linear(v[1]),
			srgb_channel_to_linear(v[2]),
			v[3],
		];
		for entry in entries.iter().filter(|e| vrm0_mtoon_material_name(&e.raw) == Some(name)) {
			let Some(material) = materials.get(entry.material_index) else {
				continue;
			};
			let base = material.uv_offset_scale;
			let moved = unity_uv_to_gltf([v[2], v[3]], [v[0], v[1]]);
			let (target, value) = match property {
				"_Color" => (UnaExpressionMaterialTarget::Color, color),
				"_ShadeColor" => (UnaExpressionMaterialTarget::ShadeColor, color),
				"_RimColor" => (UnaExpressionMaterialTarget::RimColor, v),
				"_OutlineColor" => (UnaExpressionMaterialTarget::OutlineColor, color),
				"_EmissionColor" => (UnaExpressionMaterialTarget::EmissionColor, v),
				"_MainTex_ST" => (UnaExpressionMaterialTarget::TextureTransform, moved),
				// 横だけ、縦だけを動かす書き方。
				"_MainTex_ST_S" => (
					UnaExpressionMaterialTarget::TextureTransform,
					[moved[0], base[1], moved[2], base[3]],
				),
				"_MainTex_ST_T" => (
					UnaExpressionMaterialTarget::TextureTransform,
					[base[0], moved[1], base[2], moved[3]],
				),
				_ => continue,
			};
			binds.push(UnaExpressionMaterialBind {
				material_index: entry.material_index,
				target,
				value,
			});
		}
	}
	binds
}

fn expression_material_binds_v1(expression: &Value, material_count: usize) -> Vec<UnaExpressionMaterialBind> {
	let list = |name: &str| expression.get(name).and_then(Value::as_array).into_iter().flatten();
	let material = |bind: &Value| {
		let index = bind.get("material")?.as_u64()? as usize;
		(index < material_count).then_some(index)
	};
	let colors = list("materialColorBinds").filter_map(|bind| {
		let target = match bind.get("type")?.as_str()? {
			"color" => UnaExpressionMaterialTarget::Color,
			"emissionColor" => UnaExpressionMaterialTarget::EmissionColor,
			"shadeColor" => UnaExpressionMaterialTarget::ShadeColor,
			"matcapColor" => UnaExpressionMaterialTarget::MatcapColor,
			"rimColor" => UnaExpressionMaterialTarget::RimColor,
			"outlineColor" => UnaExpressionMaterialTarget::OutlineColor,
			_ => return None,
		};
		Some(UnaExpressionMaterialBind {
			material_index: material(bind)?,
			target,
			value: value_numbers(bind.get("targetValue"))?,
		})
	});
	let moves = list("textureTransformBinds").filter_map(|bind| {
		let [ox, oy] = value_numbers(bind.get("offset")).unwrap_or([0.0, 0.0]);
		let [sx, sy] = value_numbers(bind.get("scale")).unwrap_or([1.0, 1.0]);
		Some(UnaExpressionMaterialBind {
			material_index: material(bind)?,
			target: UnaExpressionMaterialTarget::TextureTransform,
			value: [ox, oy, sx, sy],
		})
	});
	colors.chain(moves).collect()
}

fn catalog_material_binds(catalog: &UnaExpressionCatalog) -> impl Iterator<Item = &UnaExpressionMaterialBind> {
	catalog.presets.iter().flat_map(|preset| &preset.materials)
}

/// 初めは透明な層を、表情が見せることがある。描く用意から外さない。
fn mark_alpha_by_expression(scene: &mut UnaSceneSnapshot, catalog: &UnaExpressionCatalog) {
	for bind in catalog_material_binds(catalog).filter(|b| b.target == UnaExpressionMaterialTarget::Color) {
		if let Some(material) = scene.materials.get_mut(bind.material_index) {
			material.alpha_by_expression = true;
		}
	}
}

/// 初めは黒い発光や縁の光も、表情が色を付ける。その描き方を始めから有効にしておく。
fn ready_materials_for_expressions(scene: &mut UnaSceneSnapshot, root: &Value, vrm: &UnaVrmExtension, catalog: &UnaExpressionCatalog) {
	for bind in catalog_material_binds(catalog) {
		let Some(material) = scene.materials.get_mut(bind.material_index) else {
			continue;
		};
		if bind.target == UnaExpressionMaterialTarget::EmissionColor && material.emissive_texture_index.is_none() {
			let entry = vrm.mtoon_materials_v0.iter().find(|e| e.material_index == bind.material_index);
			material.emissive_texture_index = entry.and_then(|entry| vrm0_emission_map(entry, root));
		}
		let Some(toon) = &mut material.liltoon_like else {
			continue;
		};
		match bind.target {
			UnaExpressionMaterialTarget::EmissionColor => {
				toon.emission.enabled_factor = 1.0;
				toon.emission.texture_index = material.emissive_texture_index;
			}
			UnaExpressionMaterialTarget::RimColor if material.mtoon.is_some() => toon.rim.enabled_factor = 1.0,
			_ => {}
		}
	}
}

/// 本人の目からだけ見える部品。見る側の絵には出さない。
fn drop_first_person_only_meshes(scene: &mut UnaSceneSnapshot, vrm: &Value) {
	let only = |a: &Value, key: &str| {
		a.get(key)
			.and_then(Value::as_str)
			.is_some_and(|v| v.eq_ignore_ascii_case("firstPersonOnly"))
	};
	let annotations = vrm.pointer("/firstPerson/meshAnnotations").and_then(Value::as_array);
	for a in annotations.into_iter().flatten() {
		let index = |key: &str| a.get(key).and_then(Value::as_u64).map(|i| i as usize);
		if only(a, "firstPersonFlag") {
			let mesh = index("mesh");
			scene
				.nodes
				.iter_mut()
				.filter(|n| mesh.is_some() && n.mesh == mesh)
				.for_each(|n| n.mesh = None);
		} else if only(a, "type")
			&& let Some(node) = index("node").and_then(|i| scene.nodes.get_mut(i))
		{
			node.mesh = None;
		}
	}
}

fn expression_catalog_v0(vrm: &Value, entries: &[UnaVrm0MtoonMaterialEntry], materials: &[UnaMaterialPbr]) -> UnaExpressionCatalog {
	let groups = vrm
		.get("blendShapeMaster")
		.and_then(|m| m.get("blendShapeGroups"))
		.and_then(|x| x.as_array())
		.or_else(|| vrm.get("blendShapeGroups").and_then(|x| x.as_array()));
	let Some(groups) = groups else {
		return UnaExpressionCatalog::default();
	};
	let mut presets = Vec::with_capacity(groups.len());
	for g in groups {
		// VRM0 BlendShapeGroup の名前選択:
		// - PerfectSync 対応モデルでは ARKit 52 個分の BlendShape が `presetName = "unknown"`、
		//   `name = "MouthSmileLeft"` のような形で登録されている（VRM 0.x の標準慣行）。
		// - 単純に presetName を優先すると 52 件が全部 "unknown" として重複登録されてしまう。
		// - そこで presetName が `unknown` / 空 / 欠落 のときは `name` を採用する。
		// - presetName が `neutral`, `a`, `blink_l`, `lookup` 等の VRM 標準値のときは presetName を使う。
		let preset_name = g.get("presetName").and_then(|x| x.as_str()).map(|s| s.trim()).unwrap_or("");
		let raw_name = g.get("name").and_then(|x| x.as_str()).map(|s| s.trim()).unwrap_or("");
		let name = match preset_name.to_ascii_lowercase().as_str() {
			"" | "unknown" => raw_name.to_string(),
			_ => preset_name.to_string(),
		};
		if name.is_empty() {
			continue;
		}
		let vals = vrm0_blend_shape_binds(g).map(Vec::as_slice).unwrap_or_default();
		let percent = g.get("values").and_then(Value::as_array).is_none();
		let mut binds = Vec::with_capacity(vals.len());
		for v in vals {
			let mesh = v.get("mesh").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
			let idx = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
			let wt = vrm0_blend_shape_weight_scale(v, percent);
			binds.push(UnaMorphTargetBind {
				mesh_index: mesh,
				primitive_index: 0,
				morph_target_index: idx,
				weight_scale: wt,
			});
		}
		let materials = expression_material_binds_v0(g, entries, materials);
		if !binds.is_empty() || !materials.is_empty() {
			presets.push(UnaExpressionPreset {
				name,
				binds,
				materials,
				rule: UnaExpressionRule {
					is_binary: g.get("isBinary").and_then(Value::as_bool).unwrap_or(false),
					..Default::default()
				},
			});
		}
	}
	UnaExpressionCatalog { presets }
}

fn expression_override(value: Option<&Value>) -> UnaExpressionOverride {
	match value.and_then(Value::as_str) {
		Some("block") => UnaExpressionOverride::Block,
		Some("blend") => UnaExpressionOverride::Blend,
		_ => UnaExpressionOverride::None,
	}
}

fn expression_catalog_v1(vrm: &Value, node_mesh: &[Option<usize>], material_count: usize) -> UnaExpressionCatalog {
	let Some(expr_root) = vrm.get("expressions") else {
		return UnaExpressionCatalog::default();
	};
	let preset_count = ["preset", "custom"]
		.iter()
		.filter_map(|cat_key| expr_root.get(cat_key).and_then(|x| x.as_object()))
		.map(|cat| cat.len())
		.sum();
	let mut presets = Vec::with_capacity(preset_count);
	for cat_key in ["preset", "custom"] {
		let Some(cat) = expr_root.get(cat_key).and_then(|x| x.as_object()) else {
			continue;
		};
		for (preset_name, expr_val) in cat {
			let binds_arr = expr_val
				.get("morphTargetBinds")
				.and_then(Value::as_array)
				.map(Vec::as_slice)
				.unwrap_or_default();
			let mut binds = Vec::with_capacity(binds_arr.len());
			for b in binds_arr {
				let node_idx = b
					.get("node")
					.and_then(|x| x.as_u64())
					.map(|x| x as usize)
					.or_else(|| b.get("nodeIndex").and_then(|x| x.as_u64()).map(|x| x as usize));
				let Some(ni) = node_idx else { continue };
				let Some(mesh_i) = node_mesh.get(ni).copied().flatten() else {
					continue;
				};
				let morph_i = b.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
				let wt = b.get("weight").and_then(|x| x.as_f64()).unwrap_or(1.0) as f32;
				binds.push(UnaMorphTargetBind {
					mesh_index: mesh_i,
					primitive_index: 0,
					morph_target_index: morph_i,
					weight_scale: wt,
				});
			}
			let materials = expression_material_binds_v1(expr_val, material_count);
			if !binds.is_empty() || !materials.is_empty() {
				presets.push(UnaExpressionPreset {
					name: preset_name.clone(),
					binds,
					materials,
					rule: UnaExpressionRule {
						is_binary: expr_val.get("isBinary").and_then(Value::as_bool).unwrap_or(false),
						blink: expression_override(expr_val.get("overrideBlink")),
						look_at: expression_override(expr_val.get("overrideLookAt")),
						mouth: expression_override(expr_val.get("overrideMouth")),
					},
				});
			}
		}
	}
	UnaExpressionCatalog { presets }
}

fn build_expression_catalog(vrm: &UnaVrmExtension, flavor: VrmFlavor, scene: &UnaSceneSnapshot) -> UnaExpressionCatalog {
	match flavor {
		VrmFlavor::Vrm0 => expression_catalog_v0(&vrm.source, &vrm.mtoon_materials_v0, &scene.materials),
		VrmFlavor::Vrm1 => {
			let node_mesh: Vec<Option<usize>> = scene.nodes.iter().map(|n| n.mesh).collect();
			expression_catalog_v1(&vrm.source, &node_mesh, scene.materials.len())
		}
	}
}

/// VRM の式バインドを、**モーフターゲット数が参照プリミティブと一致する**他プリミティブにだけ複製する。
/// 同じ mesh 内でもプリミティブごとにモーフ集合が異なることがあり、インデックスだけ一致で複製すると
/// 目用モーフが口プリミティブに掛かるなどして形状が破綻するのを防ぐ。
fn expand_expression_binds_per_primitive(scene: &UnaSceneSnapshot, cat: &mut UnaExpressionCatalog) {
	for preset in &mut cat.presets {
		let old = std::mem::take(&mut preset.binds);
		let mut new_binds = Vec::with_capacity(old.len());
		for b in old {
			let Some(mesh_prims) = scene.meshes.get(b.mesh_index) else {
				continue;
			};
			let Some(ref_prim) = mesh_prims.get(b.primitive_index) else {
				continue;
			};
			let ref_n_morphs = ref_prim.morph_targets.len();
			if b.morph_target_index >= ref_n_morphs {
				continue;
			}
			for (prim_i, prim_buf) in mesh_prims.iter().enumerate() {
				if prim_buf.morph_targets.len() == ref_n_morphs && b.morph_target_index < prim_buf.morph_targets.len() {
					new_binds.push(UnaMorphTargetBind {
						mesh_index: b.mesh_index,
						primitive_index: prim_i,
						morph_target_index: b.morph_target_index,
						weight_scale: b.weight_scale,
					});
				}
			}
		}
		preset.binds = new_binds;
	}
}

/// glTF `nodes` の親子関係。揺れの根元を動かすには、その親を鎖の固定点にする必要がある。
struct NodeTree {
	children: Vec<Vec<usize>>,
	parents: Vec<Option<usize>>,
}

impl NodeTree {
	fn new(root: &Value) -> Self {
		let nodes = root.get("nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
		let mut parents = vec![None; nodes.len()];
		let children = nodes
			.iter()
			.enumerate()
			.map(|(index, node)| {
				let children = json_indices(node.get("children"))
					.into_iter()
					.filter(|&child| child < nodes.len())
					.collect::<Vec<_>>();
				for &child in &children {
					parents[child] = Some(index);
				}
				children
			})
			.collect();
		Self { children, parents }
	}

	fn len(&self) -> usize {
		self.children.len()
	}

	fn children(&self, node: usize) -> &[usize] {
		self.children.get(node).map(Vec::as_slice).unwrap_or_default()
	}

	fn parent(&self, node: usize) -> Option<usize> {
		self.parents.get(node).copied().flatten()
	}
}

fn json_indices(value: Option<&Value>) -> Vec<usize> {
	value
		.and_then(Value::as_array)
		.map(|items| items.iter().filter_map(json_index).collect())
		.unwrap_or_default()
}

fn json_index(value: &Value) -> Option<usize> {
	value.as_u64().map(|index| index as usize)
}

fn json_f32(value: &Value, key: &str, default: f32) -> f32 {
	value.get(key).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(default)
}

/// VRM 0.x の `{x, y, z}`。欠けた成分は 0。
fn json_xyz(value: Option<&Value>, default: [f32; 3]) -> [f32; 3] {
	value
		.filter(|v| v.is_object())
		.map(|v| [json_f32(v, "x", 0.0), json_f32(v, "y", 0.0), json_f32(v, "z", 0.0)])
		.unwrap_or(default)
}

/// VRM 1.0 の `[x, y, z]`。
fn json_vec3(value: Option<&Value>, default: [f32; 3]) -> [f32; 3] {
	match value.and_then(Value::as_array).map(Vec::as_slice) {
		Some([x, y, z]) => [x, y, z].map(|v| v.as_f64().unwrap_or(0.0) as f32),
		_ => default,
	}
}

/// VRM 0.x の揺れは、指定した根元と、その子孫すべてに掛かる。骨は最初の子へ向く。
/// 枝分かれは、分かれ目の骨を固定点にした別の鎖にする。先頭は必ず固定点。
fn vrm0_spring_chains(tree: &NodeTree, root: usize) -> Vec<Vec<usize>> {
	let Some(anchor) = tree.parent(root) else {
		return Vec::new();
	};
	let mut chains = Vec::new();
	let mut seen = std::collections::BTreeSet::new();
	let mut pending = vec![(anchor, root)];
	while let Some((anchor, start)) = pending.pop() {
		let mut chain = vec![anchor];
		let mut branches = Vec::new();
		let mut node = Some(start);
		while let Some(current) = node.filter(|&n| seen.insert(n)) {
			chain.push(current);
			let children = tree.children(current);
			branches.extend(children.iter().skip(1).map(|&child| (current, child)));
			node = children.first().copied();
		}
		pending.extend(branches.into_iter().rev());
		if chain.len() > 1 {
			chains.push(chain);
		}
	}
	chains
}

fn vrm_spring_colliders(colliders: &[UnaDynamicsCollider], source_id: &str) -> impl Iterator<Item = UnaDynamicsCollider> {
	colliders.iter().map(move |collider| UnaDynamicsCollider {
		source_id: source_id.to_string(),
		..collider.clone()
	})
}

fn spring_settings(groups: Vec<UnaSpringBoneGroup>, colliders: Vec<UnaDynamicsCollider>) -> Option<UnaSpringBoneSettings> {
	(!groups.is_empty()).then(|| UnaSpringBoneSettings {
		groups,
		colliders,
		..Default::default()
	})
}

fn spring_bones_from_vrm0(root: &Value, vrm: &Value) -> Option<UnaSpringBoneSettings> {
	let animation = vrm.get("secondaryAnimation")?;
	let bone_groups = animation.get("boneGroups")?.as_array()?;
	let tree = NodeTree::new(root);
	let collider_groups = animation
		.get("colliderGroups")
		.and_then(Value::as_array)
		.map(|groups| groups.iter().map(|group| vrm0_colliders(group, &tree)).collect::<Vec<_>>())
		.unwrap_or_default();
	let mut groups = Vec::new();
	let mut colliders = Vec::new();
	for (index, bone_group) in bone_groups.iter().enumerate() {
		let source_id = format!("vrm-spring:{index}");
		// 向きは Unity の世界座標。読み込み時の半回転と合わせると、x だけが逆になる。
		let [x, y, z] = json_xyz(bone_group.get("gravityDir"), [0.0, -1.0, 0.0]);
		let stiffness = bone_group
			.get("stiffiness")
			.or_else(|| bone_group.get("stiffness"))
			.and_then(Value::as_f64)
			.unwrap_or(1.0) as f32;
		let before = groups.len();
		for chain in json_indices(bone_group.get("bones"))
			.into_iter()
			.flat_map(|root| vrm0_spring_chains(&tree, root))
		{
			groups.push(UnaSpringBoneGroup {
				source_kind: UnaDynamicsSourceKind::VrmSpringBone,
				enabled: true,
				source_id: source_id.clone(),
				comment: bone_group.get("comment").and_then(Value::as_str).unwrap_or("").to_string(),
				integration_type: UnaDynamicsIntegrationType::Vrm0Spring,
				pull: stiffness,
				gravity_power: json_f32(bone_group, "gravityPower", 0.0),
				gravity_dir: [-x, y, z],
				drag_force: json_f32(bone_group, "dragForce", 0.4),
				center_node: bone_group.get("center").and_then(json_index).filter(|&node| node < tree.len()),
				hit_radius: json_f32(bone_group, "hitRadius", 0.02),
				interaction_chain_start_index: 1,
				bone_node_indices: chain,
				..Default::default()
			});
		}
		if groups.len() > before {
			for group in json_indices(bone_group.get("colliderGroups")) {
				if let Some(group) = collider_groups.get(group) {
					colliders.extend(vrm_spring_colliders(group, &source_id));
				}
			}
		}
	}
	spring_settings(groups, colliders)
}

fn vrm0_colliders(group: &Value, tree: &NodeTree) -> Vec<UnaDynamicsCollider> {
	let Some(node) = group.get("node").and_then(json_index).filter(|&node| node < tree.len()) else {
		return Vec::new();
	};
	let spheres = group
		.get("colliders")
		.and_then(Value::as_array)
		.map(Vec::as_slice)
		.unwrap_or_default();
	spheres
		.iter()
		.map(|sphere| {
			// 0.x は Unity の左手系のまま書かれ、glTF とは z が逆。
			let [x, y, z] = json_xyz(sphere.get("offset"), [0.0; 3]);
			UnaDynamicsCollider {
				source_kind: UnaDynamicsSourceKind::VrmSpringBone,
				node,
				shape: UnaDynamicsColliderShape::Sphere,
				radius: json_f32(sphere, "radius", 0.0),
				position: [x, y, -z],
				..Default::default()
			}
		})
		.collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Vrm1Joint {
	node: usize,
	hit_radius: f32,
	stiffness: f32,
	gravity_power: f32,
	gravity_dir: [f32; 3],
	drag_force: f32,
}

fn vrm1_joint(joint: &Value) -> Option<Vrm1Joint> {
	Some(Vrm1Joint {
		node: joint.get("node").and_then(json_index)?,
		hit_radius: json_f32(joint, "hitRadius", 0.0),
		stiffness: json_f32(joint, "stiffness", 1.0),
		gravity_power: json_f32(joint, "gravityPower", 0.0),
		gravity_dir: json_vec3(joint.get("gravityDir"), [0.0, -1.0, 0.0]),
		drag_force: json_f32(joint, "dragForce", 0.5),
	})
}

fn spring_bones_from_vrm1_root(root: &Value) -> Option<UnaSpringBoneSettings> {
	let extension = root.get("extensions")?.get("VRMC_springBone")?;
	let springs = extension.get("springs")?.as_array()?;
	let tree = NodeTree::new(root);
	let list = |key: &str| extension.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
	let shapes = list("colliders").iter().map(|c| vrm1_collider(c, &tree)).collect::<Vec<_>>();
	let collider_groups = list("colliderGroups");
	let mut groups = Vec::new();
	let mut colliders = Vec::new();
	for (index, spring) in springs.iter().enumerate() {
		let source_id = format!("vrm-spring:{index}");
		let comment = spring.get("name").and_then(Value::as_str).unwrap_or("");
		let joints = spring
			.get("joints")
			.and_then(Value::as_array)
			.map(|joints| {
				joints
					.iter()
					.filter_map(vrm1_joint)
					.filter(|j| j.node < tree.len())
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		let before = groups.len();
		// 減衰と重力の向きは鎖ごとの値なので、変わる所で鎖を分ける。終わりの節は、向きを決める先端。
		let mut start = 0;
		while start + 1 < joints.len() {
			let first = joints[start];
			let end = (start + 1..joints.len() - 1)
				.find(|&i| {
					joints[i].drag_force != first.drag_force
						|| joints[i].gravity_dir != first.gravity_dir
						|| tree.parent(joints[i].node) != Some(joints[i - 1].node)
				})
				.unwrap_or(joints.len() - 1);
			let moving = &joints[start..end];
			start = end;
			let Some(anchor) = tree.parent(first.node) else { continue };
			let nodes = std::iter::once(anchor)
				.chain(moving.iter().map(|j| j.node))
				.chain([joints[end].node])
				.collect();
			groups.push(UnaSpringBoneGroup {
				source_kind: UnaDynamicsSourceKind::VrmSpringBone,
				enabled: true,
				source_id: source_id.clone(),
				comment: comment.to_string(),
				integration_type: UnaDynamicsIntegrationType::Vrm1Spring,
				pull: first.stiffness,
				pull_samples: moving.iter().map(|j| j.stiffness).collect(),
				gravity_power: first.gravity_power,
				gravity_power_samples: moving.iter().map(|j| j.gravity_power).collect(),
				gravity_dir: first.gravity_dir,
				drag_force: first.drag_force,
				center_node: spring.get("center").and_then(json_index).filter(|&node| node < tree.len()),
				hit_radius: first.hit_radius,
				first_anchor_radius: None,
				hit_radius_samples: moving.iter().map(|j| j.hit_radius).collect(),
				interaction_chain_start_index: 1,
				bone_node_indices: nodes,
				..Default::default()
			});
		}
		if groups.len() > before {
			let mut used = json_indices(spring.get("colliderGroups"))
				.into_iter()
				.filter_map(|group| collider_groups.get(group))
				.flat_map(|group| json_indices(group.get("colliders")))
				.collect::<Vec<_>>();
			used.sort_unstable();
			used.dedup();
			let used = used
				.into_iter()
				.filter_map(|i| shapes.get(i).cloned().flatten())
				.collect::<Vec<_>>();
			colliders.extend(vrm_spring_colliders(&used, &source_id));
		}
	}
	spring_settings(groups, colliders)
}

/// 標準の球とカプセルに加え、`VRMC_springBone_extended_collider` の内向きと平面も読む。
fn vrm1_collider(collider: &Value, tree: &NodeTree) -> Option<UnaDynamicsCollider> {
	let node = collider.get("node").and_then(json_index).filter(|&node| node < tree.len())?;
	let extended = collider
		.get("extensions")
		.and_then(|e| e.get("VRMC_springBone_extended_collider"))
		.and_then(|e| e.get("shape"));
	let shape = extended.or_else(|| collider.get("shape"))?;
	let base = UnaDynamicsCollider {
		source_kind: UnaDynamicsSourceKind::VrmSpringBone,
		node,
		..Default::default()
	};
	let inside = |shape: &Value| shape.get("inside").and_then(Value::as_bool).unwrap_or(false);
	if let Some(sphere) = shape.get("sphere") {
		return Some(UnaDynamicsCollider {
			shape: UnaDynamicsColliderShape::Sphere,
			radius: json_f32(sphere, "radius", 0.0),
			position: json_vec3(sphere.get("offset"), [0.0; 3]),
			inside_bounds: inside(sphere),
			..base
		});
	}
	if let Some(capsule) = shape.get("capsule") {
		let radius = json_f32(capsule, "radius", 0.0);
		let head = Vec3::from_array(json_vec3(capsule.get("offset"), [0.0; 3]));
		let tail = Vec3::from_array(json_vec3(capsule.get("tail"), [0.0; 3]));
		return Some(UnaDynamicsCollider {
			shape: UnaDynamicsColliderShape::Capsule,
			radius,
			height: head.distance(tail) + radius * 2.0,
			position: ((head + tail) * 0.5).to_array(),
			rotation: rotation_from_up(tail - head),
			inside_bounds: inside(capsule),
			..base
		});
	}
	let plane = shape.get("plane")?;
	Some(UnaDynamicsCollider {
		shape: UnaDynamicsColliderShape::Plane,
		position: json_vec3(plane.get("offset"), [0.0; 3]),
		rotation: rotation_from_up(Vec3::from_array(json_vec3(plane.get("normal"), [0.0, 0.0, 1.0]))),
		..base
	})
}

fn rotation_from_up(axis: Vec3) -> [f32; 4] {
	Quat::from_rotation_arc(Vec3::Y, axis.try_normalize().unwrap_or(Vec3::Y)).to_array()
}

fn extract_spring_bones(root: &Value, vrm: &Value, flavor: VrmFlavor) -> Option<UnaSpringBoneSettings> {
	match flavor {
		VrmFlavor::Vrm0 => spring_bones_from_vrm0(root, vrm),
		VrmFlavor::Vrm1 => spring_bones_from_vrm1_root(root).or_else(|| spring_bones_from_vrm0(root, vrm)),
	}
}

/// Built-in VRM Importer（`io.un-avatar.vrm`）。`.vrm`（GLB 想定）および拡張付き `.glb`。
#[derive(Clone, Copy, Debug, Default)]
pub struct VrmImporter;

fn log_vrm_import_profile_step(path_hint: Option<&Path>, step: &str, started: Instant) {
	let path = path_hint
		.map(|path| path.display().to_string())
		.unwrap_or_else(|| "<memory>".to_string());
	eprintln!(
		"un-avatar-renderer: vrm import profile path={path} step={step} elapsed={:.1}ms",
		started.elapsed().as_secs_f64() * 1000.0
	);
}

fn import_vrm_from_parts(path_hint: Option<&Path>, bytes: &[u8], root: Option<Value>, profile: bool) -> Result<ImportResult, ImportError> {
	let step_started = Instant::now();
	let root = match root {
		Some(root) => root,
		None => gltf_root_json_from_bytes(bytes)?,
	};
	if profile {
		log_vrm_import_profile_step(path_hint, "root_json", step_started);
	}
	let step_started = Instant::now();
	let (flavor, vrm_raw) = take_vrm_extension(&root)?;
	if profile {
		log_vrm_import_profile_step(path_hint, "take_vrm_extension", step_started);
	}
	let step_started = Instant::now();
	let vrm_ext = build_vrm_extension(&root, flavor, vrm_raw)?;
	if profile {
		log_vrm_import_profile_step(path_hint, "build_vrm_extension", step_started);
	}

	let step_started = Instant::now();
	let (document, buffers, image_data) = gltf::import_slice(bytes).map_err(|e| ImportError::Message(e.to_string()))?;
	if profile {
		log_vrm_import_profile_step(path_hint, "gltf_import_slice", step_started);
	}

	let mut report = ImportReport {
		source_format: Some(VrmImporter.descriptor().id.clone()),
		..Default::default()
	};

	let step_started = Instant::now();
	let mut scene = if profile {
		scene_snapshot_from_gltf_profiled(&document, &buffers, image_data, &mut report)?
	} else {
		scene_snapshot_from_gltf(&document, &buffers, image_data, &mut report)?
	};
	if profile {
		log_vrm_import_profile_step(path_hint, "scene_snapshot_from_gltf", step_started);
	}
	let step_started = Instant::now();
	normalize_scene_basis_for_vrm(&mut scene, flavor);
	scene.node_constraints = node_constraints_from_root(&root);
	apply_vrm0_mtoon_base(&mut scene, &root, &vrm_ext);
	let mut expr_cat = build_expression_catalog(&vrm_ext, flavor, &scene);
	mark_alpha_by_expression(&mut scene, &expr_cat);
	drop_first_person_only_meshes(&mut scene, &vrm_ext.source);
	tag_mtoon_materials(&mut scene, &vrm_ext);
	assign_mtoon_materials(&mut scene, &root, &vrm_ext);
	default_vrm_shading_to_untoon_like(&mut scene);
	// Unlit のままだと relax 対象外だった MASK 瞳を、MToon 化後にもう一度緩和する。
	relax_mtoon_mask_for_likely_eye_materials(&mut scene);
	drop_flat_neutral_normal_textures(&mut scene);
	ready_materials_for_expressions(&mut scene, &root, &vrm_ext, &expr_cat);
	if profile {
		log_vrm_import_profile_step(path_hint, "apply_vrm_scene_metadata", step_started);
	}
	let step_started = Instant::now();
	if !expr_cat.presets.is_empty() {
		expand_expression_binds_per_primitive(&scene, &mut expr_cat);
	}
	let (expression_catalog, expression_weights) = if expr_cat.presets.is_empty() {
		(None, None)
	} else {
		(Some(expr_cat), Some(UnaExpressionWeights::default()))
	};
	if profile {
		log_vrm_import_profile_step(path_hint, "build_expression_catalog", step_started);
	}

	let step_started = Instant::now();
	let humanoid_profile = if vrm_ext.humanoid_bones.is_empty() {
		None
	} else {
		Some(HumanoidProfile {
			bone_node_indices: vrm_ext.humanoid_bones.clone(),
		})
	};

	let spring_bones = extract_spring_bones(&root, &vrm_ext.source, flavor);
	if profile {
		log_vrm_import_profile_step(path_hint, "humanoid_and_spring_bones", step_started);
	}

	report.status = if report.lost_features.is_empty() && report.approximations.is_empty() {
		ReportStatus::Success
	} else {
		ReportStatus::PartialSuccess
	};
	let n_expr = expression_catalog.as_ref().map(|c| c.presets.len()).unwrap_or(0);
	let n_spring = spring_bones.as_ref().map(|s| s.groups.len()).unwrap_or(0);
	report.push_info(format!(
		"VRM spec={} humanoid bones={} mtoon_hints v0={} v1_indices={} expression_presets={} spring_groups={}",
		vrm_ext.spec_version,
		vrm_ext.humanoid_bones.len(),
		vrm_ext.mtoon_materials_v0.len(),
		vrm_ext.mtoon_material_indices_v1.len(),
		n_expr,
		n_spring
	));
	if let Some(path) = path_hint {
		report.push_info(format!("source: {}", path.display()));
	} else {
		report.push_info("source: in-memory VRM/GLB".to_string());
	}

	Ok(ImportResult {
		document: UnaDocument {
			scene: Some(scene),
			unavatar: None,
			vrm: Some(vrm_ext),
			humanoid_profile,
			expression_catalog,
			expression_weights,
			runtime_actions: None,
			runtime_state: Default::default(),
			spring_bones,
		},
		report,
	})
}

pub fn import_vrm_bytes(path_hint: Option<&Path>, bytes: &[u8], root: Option<Value>) -> Result<ImportResult, ImportError> {
	import_vrm_from_parts(path_hint, bytes, root, false)
}

pub fn import_vrm_bytes_profiled(path_hint: Option<&Path>, bytes: &[u8], root: Option<Value>) -> Result<ImportResult, ImportError> {
	import_vrm_from_parts(path_hint, bytes, root, true)
}

impl AvatarImporter for VrmImporter {
	fn descriptor(&self) -> FormatDescriptor {
		FormatDescriptor {
			id: FormatId::new("io.un-avatar.vrm"),
			display_name: "VRM 0.x / 1.0".to_owned(),
			extensions: vec!["vrm".to_owned(), "glb".to_owned()],
			media_types: vec!["model/vrm".to_owned(), "model/gltf-binary".to_owned()],
			direction: FormatDirection::Import,
			capabilities: FormatCapabilities {
				mesh: Capability::ImportOnly,
				skeleton: Capability::ImportOnly,
				skinning: Capability::ImportOnly,
				material: Capability::ImportOnly,
				animation: Capability::Unsupported,
				expression: Capability::ImportOnly,
				physics: Capability::ImportOnly,
				cameras: Capability::Unsupported,
				lights: Capability::Unsupported,
				custom_extensions: Capability::ImportOnly,
			},
			stability: PluginStability::Experimental,
			provider_plugin_id: None,
		}
	}

	fn probe(&self, input: &ImportProbe) -> ImportProbeResult {
		let Some(p) = input.path_hint.as_ref() else {
			return ImportProbeResult { confidence: 0 };
		};
		let s = p.as_os_str().to_string_lossy().to_lowercase();
		if s.ends_with(".vrm") {
			return ImportProbeResult { confidence: 255 };
		}
		if s.ends_with(".glb") {
			if let Some(bytes) = input.bytes.as_deref() {
				if bytes.len() > 128 * 1024 * 1024 {
					return ImportProbeResult { confidence: 0 };
				}
				if likely_vrm_binary(bytes) {
					return ImportProbeResult { confidence: 255 };
				}
				return ImportProbeResult { confidence: 0 };
			}
			let Ok(bytes) = std::fs::read(p) else {
				return ImportProbeResult { confidence: 0 };
			};
			if bytes.len() > 128 * 1024 * 1024 {
				return ImportProbeResult { confidence: 0 };
			}
			if likely_vrm_binary(&bytes) {
				return ImportProbeResult { confidence: 255 };
			}
		}
		ImportProbeResult { confidence: 0 }
	}

	fn import(&self, _ctx: &mut ImportContext, input: ImportInput, _options: ImportOptions) -> Result<ImportResult, ImportError> {
		match input {
			ImportInput::Path(path) => {
				let bytes = std::fs::read(&path).map_err(|e| ImportError::Message(format!("読み込み: {e}")))?;
				import_vrm_from_parts(Some(&path), &bytes, None, false)
			}
			ImportInput::Bytes { bytes, path_hint } => import_vrm_from_parts(path_hint.as_deref(), bytes.as_ref(), None, false),
		}
	}
}

pub fn register_vrm_importer(registry: &mut IoRegistry) {
	registry.register_importer(Box::new(VrmImporter));
}

/// バイト列から VRM 拡張の有無を軽く判定（`true` なら [`VrmImporter`] が受け持てる可能性が高い）。
pub fn likely_vrm_binary(bytes: &[u8]) -> bool {
	gltf_root_json_from_bytes(bytes)
		.ok()
		.and_then(|root| take_vrm_extension(&root).ok())
		.is_some()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn mtoon_materials_v0_uses_array_index_without_material_field() {
		let vrm = serde_json::json!({
			"materialProperties": [
				{
					"shader": "VRM/MToon",
					"floatProperties": { "_BlendMode": 0.0 }
				},
				{
					"shader": "VRM/MToon",
					"floatProperties": { "_BlendMode": 1.0, "_Cutoff": 0.3 }
				}
			]
		});
		let list = super::mtoon_materials_v0(&vrm);
		assert_eq!(list.len(), 2);
		assert_eq!(list[0].material_index, 0);
		assert_eq!(list[1].material_index, 1);
	}

	#[test]
	fn default_vrm_shading_maps_lit_unlit_and_normalizes_to_untoon() {
		use un_avatar_core::UnaMaterialPbr;
		let mut scene = UnaSceneSnapshot {
			materials: vec![
				UnaMaterialPbr {
					shading: UnaShadingModel::LitLambert,
					..Default::default()
				},
				UnaMaterialPbr {
					shading: UnaShadingModel::Unlit,
					..Default::default()
				},
				UnaMaterialPbr {
					shading: UnaShadingModel::MToonLike,
					..Default::default()
				},
				UnaMaterialPbr {
					shading: UnaShadingModel::MToonLike,
					liltoon_like: Some(UnaLilToonLikeMaterial::default()),
					..Default::default()
				},
			],
			..Default::default()
		};
		super::default_vrm_shading_to_untoon_like(&mut scene);
		for material in &scene.materials {
			assert_eq!(material.shading, UnaShadingModel::LilToonLike);
			assert!(material.liltoon_like.is_some());
		}
	}

	#[test]
	fn assign_mtoon_materials_builds_untoon_compat_profiles_for_vrm0_and_vrm1() {
		use std::collections::BTreeMap;

		use un_avatar_core::UnaMaterialPbr;
		let root = serde_json::json!({
			"materials": [
				{ "name": "vrm0" },
				{
					"name": "vrm1",
					"extensions": {
						"VRMC_materials_mtoon": {
							"shadeColorFactor": [0.25, 0.5, 0.75],
							"matcapTexture": { "index": 0 }
						}
					}
				}
			],
			"textures": [
				{ "source": 7 }
			]
		});
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr::default(), UnaMaterialPbr::default()],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "1.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"vectorProperties": {
						"_ShadeColor": [0.1, 0.2, 0.3, 1.0]
					},
					"floatProperties": {
						"_ShadeShift": 0.1,
						"_ShadeToony": 0.8
					}
				}),
			}],
			mtoon_material_indices_v1: vec![1],
			source: Value::Null,
		};

		assign_mtoon_materials(&mut scene, &root, &vrm);
		tag_mtoon_materials(&mut scene, &vrm);

		for material in &scene.materials {
			assert_eq!(material.shading, UnaShadingModel::LilToonLike);
			assert!(material.mtoon.is_some());
			assert!(material.liltoon_like.is_some());
		}
		assert_eq!(
			scene.materials[0].liltoon_like.as_ref().unwrap().shadow.color_factor,
			[0.1, 0.2, 0.3].map(srgb_channel_to_linear)
		);
		assert_eq!(scene.materials[1].liltoon_like.as_ref().unwrap().matcap.texture_index, Some(7));
	}

	#[test]
	fn vrm0_shading_shift_toony_is_converted_to_vrm1_transition_interval() {
		let (shift, toony) = vrm0_shading_to_mtoon1_shift_toony(-0.8, 0.9);
		assert!((shift - 0.71).abs() < 1e-5);
		assert!((toony - 0.91).abs() < 1e-5);

		let (shift, toony) = vrm0_shading_to_mtoon1_shift_toony(0.1, 0.777778);
		assert!((shift + 0.2000001).abs() < 1e-4);
		assert!((toony - 0.9000001).abs() < 1e-4);
	}

	#[test]
	fn vrm0_indirect_light_is_converted_to_vrm1_gi_equalization() {
		assert!((vrm0_indirect_light_to_mtoon1_gi_equalization(0.1) - 0.9).abs() < 1e-6);
		assert_eq!(vrm0_indirect_light_to_mtoon1_gi_equalization(-1.0), 1.0);
		assert_eq!(vrm0_indirect_light_to_mtoon1_gi_equalization(2.0), 0.0);
	}

	#[test]
	fn vrm0_basis_normalization_rotates_roots_to_una_positive_z_front() {
		let mut scene = UnaSceneSnapshot {
			nodes: vec![un_avatar_core::UnaSceneNode {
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
			}],
			roots: vec![0],
			..Default::default()
		};

		normalize_scene_basis_for_vrm(&mut scene, VrmFlavor::Vrm0);

		let applied = Mat4::from_cols_array(&scene.nodes[0].transform);
		let expected = Mat4::from_rotation_y(std::f32::consts::PI);
		assert!(applied.abs_diff_eq(expected, 1e-5));
	}

	#[test]
	fn tag_mtoon_vrm0_cutout_sets_alpha_mask() {
		use std::collections::BTreeMap;

		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr};
		let mut scene_materials = vec![UnaMaterialPbr::default()];
		scene_materials[0].alpha_mode = UnaAlphaMode::Opaque;
		let mut scene = UnaSceneSnapshot {
			materials: scene_materials,
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"floatProperties": { "_BlendMode": 1, "_Cutoff": 0.42 }
				}),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Mask);
		assert!((scene.materials[0].alpha_cutoff - 0.42).abs() < 1e-5);
		assert_eq!(scene.materials[0].shading, UnaShadingModel::LilToonLike);
	}

	#[test]
	fn tag_mtoon_vrm0_eye_area_cutout_keeps_authored_cutoff() {
		// 履歴: 以前は「眼睑（まぶた）」等の eye-area マテリアルで alpha_cutoff を
		// `EYE_AREA_CUTOUT_ALPHA_CUTOFF_MAX = 0.05` まで強制的に下げる処理が入っていたが、
		// Metasequoia での実測（cutoff=0.5 で正しい描画、cutoff=0.1 で UN Avatar の不具合再現）
		// から、これは VRM/MToon spec から逸脱して逆に肌色寄りの太いリングを生む原因と判明。
		// 撤廃して `_Cutoff` の値（指定なしは 0.5）をそのまま使う。
		use std::collections::BTreeMap;

		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				name: Some("眼睑".into()),
				alpha_mode: UnaAlphaMode::Opaque,
				..Default::default()
			}],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"name": "眼睑",
					"floatProperties": { "_BlendMode": 1, "_Cutoff": 0.5 }
				}),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Mask);
		assert!(
			(scene.materials[0].alpha_cutoff - 0.5).abs() < 1e-5,
			"alpha_cutoff should keep the authored _Cutoff = 0.5 (got {})",
			scene.materials[0].alpha_cutoff
		);
		assert_eq!(scene.materials[0].shading, UnaShadingModel::LilToonLike);
	}

	#[test]
	fn tag_mtoon_vrm0_eye_area_cutout_keeps_authored_cutoff_even_when_material_name_is_garbled() {
		// 文字化け対策: glTF material.name が壊れていても raw の "name" から eye-area を
		// 認識する経路を維持（shade_multiply_texture_index 補完など別目的で利用）。
		// 撤廃した cutoff 引き下げは適用しないので、_Cutoff の値（0.5）がそのまま入る。
		use std::collections::BTreeMap;

		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				name: Some("逵ｼ逹".into()),
				alpha_mode: UnaAlphaMode::Opaque,
				..Default::default()
			}],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"name": "眼睑",
					"floatProperties": { "_BlendMode": 1, "_Cutoff": 0.5 }
				}),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Mask);
		assert!(
			(scene.materials[0].alpha_cutoff - 0.5).abs() < 1e-5,
			"alpha_cutoff should keep the authored _Cutoff = 0.5 (got {})",
			scene.materials[0].alpha_cutoff
		);
	}

	#[test]
	fn parse_mtoon_vrm0_reads_what_only_the_old_shader_has() {
		let mtoon = parse_mtoon_v0(
			&serde_json::json!({
				"textureProperties": { "_MainTex": 28, "_ShadingGradeTexture": 7 },
				"vectorProperties": {},
				"floatProperties": {
					"_ShadingGradeRate": 0.5,
					"_LightColorAttenuation": 0.2,
					"_OutlineWidthMode": 2.0,
					"_OutlineWidth": 0.4,
					"_OutlineScaledMaxDistance": 4.0,
					"_UvAnimScrollY": 0.25,
					"_UvAnimRotation": 0.5
				}
			}),
			&Value::Null,
		);

		assert_eq!(mtoon.version, Some(UnaMtoonVersion::V0));
		assert_eq!(mtoon.shade_multiply_texture_index, None, "the shader's own default is white");
		assert_eq!(
			(mtoon.shading_shift_texture_index, mtoon.shading_shift_texture_scale),
			(Some(7), 0.5)
		);
		assert_eq!(mtoon.light_color_attenuation_factor, 0.2);
		assert!((mtoon.outline_width_factor - 0.002).abs() < 1e-6);
		assert_eq!(mtoon.outline_scaled_max_distance, Some(4.0));
		assert_eq!(mtoon.uv_animation_scroll_y_speed_factor, -0.25);
		assert!((mtoon.uv_animation_rotation_speed_factor + std::f32::consts::PI).abs() < 1e-6);
		assert_eq!(
			(mtoon.rim_lighting_mix_factor, mtoon.parametric_rim_fresnel_power_factor),
			(0.0, 1.0)
		);
	}

	#[test]
	fn parse_mtoon_vrm0_texture_properties_map_texture_indices_to_image_sources() {
		let root = serde_json::json!({
			"textures": [
				{ "source": 10 },
				{ "source": 11 },
				{ "source": 12 }
			]
		});
		let mtoon = parse_mtoon_v0(
			&serde_json::json!({
				"textureProperties": {
					"_ShadeTexture": 0,
					"_SphereAdd": 1,
					"_RimTexture": 2
				}
			}),
			&root,
		);

		assert_eq!(mtoon.shade_multiply_texture_index, Some(10));
		assert_eq!(mtoon.matcap_texture_index, Some(11));
		assert_eq!(mtoon.rim_multiply_texture_index, Some(12));
	}

	#[test]
	fn parse_mtoon_vrm0_decodes_every_color_but_the_hdr_rim() {
		let mtoon = parse_mtoon_v0(
			&serde_json::json!({
				"vectorProperties": {
					"_ShadeColor": [0.372549, 0.5, 1.0, 1.0],
					"_RimColor": [0.25, 0.25, 0.25, 1.0],
					"_OutlineColor": [0.5, 0.5, 0.5, 1.0]
				}
			}),
			&Value::Null,
		);

		assert!((mtoon.shade_color_factor[0] - 0.114435).abs() < 0.00001);
		assert!((mtoon.shade_color_factor[1] - 0.214041).abs() < 0.00001);
		assert!((mtoon.shade_color_factor[2] - 1.0).abs() < 0.00001);
		assert!((mtoon.parametric_rim_color_factor[0] - 0.25).abs() < 0.00001);
		assert!((mtoon.outline_color_factor[0] - 0.214041).abs() < 0.00001);
	}

	#[test]
	fn tag_mtoon_vrm0_blendmode_zero_overrides_gltf_mask() {
		use std::collections::BTreeMap;

		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				alpha_mode: UnaAlphaMode::Mask,
				alpha_cutoff: 0.5,
				..Default::default()
			}],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"floatProperties": { "_BlendMode": 0.0 }
				}),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Opaque);
	}

	#[test]
	fn tag_mtoon_vrm0_cull_mode_overrides_gltf_double_sided() {
		use std::collections::BTreeMap;

		use un_avatar_core::UnaMaterialPbr;
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				double_sided: true,
				..Default::default()
			}],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"floatProperties": { "_CullMode": 2.0 }
				}),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert!(!scene.materials[0].double_sided);
		assert_eq!(scene.materials[0].cull_mode, UnaCullMode::Back);
	}

	#[test]
	fn tag_mtoon_vrm0_missing_blendmode_key_defaults_opaque() {
		use std::collections::BTreeMap;

		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				alpha_mode: UnaAlphaMode::Mask,
				..Default::default()
			}],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({ "floatProperties": {} }),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Opaque);
	}

	#[test]
	fn tag_mtoon_vrm0_transparent_sets_blend() {
		use std::collections::BTreeMap;

		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr::default()],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"floatProperties": { "_BlendMode": 2 }
				}),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Blend);
	}

	#[test]
	fn relax_eye_mtoon_mask_to_opaque_by_name() {
		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr, UnaShadingModel};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				name: Some("Eye_Iris".into()),
				shading: UnaShadingModel::LilToonLike,
				alpha_mode: UnaAlphaMode::Mask,
				alpha_cutoff: 0.5,
				base_color_factor: [1.0, 1.0, 1.0, 0.0],
				..Default::default()
			}],
			..Default::default()
		};
		super::relax_mtoon_mask_for_likely_eye_materials(&mut scene);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Opaque);
		assert!((scene.materials[0].base_color_factor[3] - 1.0).abs() < 1e-5);
	}

	#[test]
	fn relax_chinese_eye_highlight_mtoon_mask_to_opaque_by_name() {
		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr, UnaShadingModel};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				name: Some("眼睛高光".into()),
				shading: UnaShadingModel::LilToonLike,
				alpha_mode: UnaAlphaMode::Mask,
				alpha_cutoff: 0.5,
				base_color_factor: [1.0, 1.0, 1.0, 0.0],
				..Default::default()
			}],
			..Default::default()
		};
		super::relax_mtoon_mask_for_likely_eye_materials(&mut scene);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Opaque);
		assert!((scene.materials[0].base_color_factor[3] - 1.0).abs() < 1e-5);
	}

	#[test]
	fn keeps_chinese_eye_highlight_mask_when_material_alpha_is_visible() {
		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr, UnaShadingModel};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				name: Some("眼睛高光".into()),
				shading: UnaShadingModel::LilToonLike,
				alpha_mode: UnaAlphaMode::Mask,
				alpha_cutoff: 0.5,
				base_color_factor: [1.0, 1.0, 1.0, 1.0],
				..Default::default()
			}],
			..Default::default()
		};
		super::relax_mtoon_mask_for_likely_eye_materials(&mut scene);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Mask);
	}

	#[test]
	fn keeps_chinese_eyelid_mask_as_mask() {
		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr, UnaShadingModel};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr {
				name: Some("眼睑".into()),
				shading: UnaShadingModel::LilToonLike,
				alpha_mode: UnaAlphaMode::Mask,
				..Default::default()
			}],
			..Default::default()
		};
		super::relax_mtoon_mask_for_likely_eye_materials(&mut scene);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Mask);
	}

	#[test]
	fn tag_mtoon_vrm0_keyword_transparent_sets_blend() {
		use std::collections::BTreeMap;

		use un_avatar_core::{UnaAlphaMode, UnaMaterialPbr};
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr::default()],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "0.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![UnaVrm0MtoonMaterialEntry {
				material_index: 0,
				shader_name: "VRM/MToon".into(),
				raw: serde_json::json!({
					"floatProperties": { "_BlendMode": 0 },
					"keywordMap": { "MTOON_RENDERING_TRANSPARENT": true }
				}),
			}],
			mtoon_material_indices_v1: vec![],
			source: Value::Null,
		};
		tag_mtoon_materials(&mut scene, &vrm);
		assert_eq!(scene.materials[0].alpha_mode, UnaAlphaMode::Blend);
	}

	#[test]
	fn parses_vrm0_outline_width_in_renderer_meters() {
		let raw = serde_json::json!({
			"floatProperties": {
				"_OutlineWidthMode": 1,
				"_OutlineWidth": 0.08
			}
		});
		let mtoon = parse_mtoon_v0(&raw, &Value::Null);
		assert_eq!(mtoon.outline_width_mode, UnaMtoonOutlineWidthMode::WorldCoordinates);
		assert!((mtoon.outline_width_factor - 0.0008).abs() < 1e-7);
	}

	#[test]
	fn vrm0_outlines_follow_the_keyword_when_the_number_disagrees() {
		let mode = |keywords: Value, number: f32| {
			let raw = serde_json::json!({ "floatProperties": { "_OutlineWidthMode": number }, "keywordMap": keywords });
			parse_mtoon_v0(&raw, &Value::Null).outline_width_mode
		};
		let world = serde_json::json!({ "MTOON_OUTLINE_WIDTH_WORLD": true });
		let screen = serde_json::json!({ "MTOON_OUTLINE_WIDTH_SCREEN": true });
		let off = serde_json::json!({ "MTOON_OUTLINE_WIDTH_WORLD": false });
		assert_eq!(mode(world, 0.0), UnaMtoonOutlineWidthMode::WorldCoordinates);
		assert_eq!(mode(screen, 0.0), UnaMtoonOutlineWidthMode::ScreenCoordinates);
		assert_eq!(mode(off, 1.0), UnaMtoonOutlineWidthMode::None);
	}

	#[test]
	fn parses_vrm0_humanoid_object() {
		let vrm = serde_json::json!({
			"specVersion": "0.0",
			"meta": {"title": "t"},
			"humanoid": {
				"humanBones": {
					"hips": { "node": 1 },
					"leftUpperLeg": { "node": 2 }
				}
			}
		});
		let root = serde_json::json!({ "extensions": { "VRM": vrm } });
		let (_f, raw) = take_vrm_extension(&root).unwrap();
		let ext = build_vrm_extension(&root, VrmFlavor::Vrm0, raw).unwrap();
		assert_eq!(ext.humanoid_bones.get("hips"), Some(&1usize));
		assert_eq!(ext.humanoid_bones.get("leftupperleg"), Some(&2usize));
	}

	#[test]
	fn parses_vrm0_humanoid_array_like_vrm1() {
		let vrm = serde_json::json!({
			"specVersion": "0.0",
			"meta": {"title": "t"},
			"humanoid": {
				"humanBones": [
					{ "bone": "hips", "node": 1 },
					{ "name": "leftUpperLeg", "node": 2 }
				]
			}
		});
		let root = serde_json::json!({ "extensions": { "VRM": vrm } });
		let (_f, raw) = take_vrm_extension(&root).unwrap();
		let ext = build_vrm_extension(&root, VrmFlavor::Vrm0, raw).unwrap();
		assert_eq!(ext.humanoid_bones.get("hips"), Some(&1usize));
		assert_eq!(ext.humanoid_bones.get("leftupperleg"), Some(&2usize));
	}

	#[test]
	fn parses_vrm0_humanoid_finger_bones() {
		let vrm = serde_json::json!({
			"specVersion": "0.0",
			"meta": {"title": "t"},
			"humanoid": {
				"humanBones": {
					"rightIndexProximal": { "node": 10 },
					"rightIndexIntermediate": { "node": 11 },
					"rightIndexDistal": { "node": 12 },
					"leftThumbIntermediate": { "node": 21 }
				}
			}
		});
		let root = serde_json::json!({ "extensions": { "VRM": vrm } });
		let (_f, raw) = take_vrm_extension(&root).unwrap();
		let ext = build_vrm_extension(&root, VrmFlavor::Vrm0, raw).unwrap();
		assert_eq!(ext.humanoid_bones.get("rightindexproximal"), Some(&10usize));
		assert_eq!(ext.humanoid_bones.get("rightindexintermediate"), Some(&11usize));
		assert_eq!(ext.humanoid_bones.get("rightindexdistal"), Some(&12usize));
		assert_eq!(ext.humanoid_bones.get("leftthumbintermediate"), Some(&21usize));
	}

	#[test]
	fn parses_vrm0_expression_presets() {
		let vrm = serde_json::json!({
			"blendShapeMaster": {
				"blendShapeGroups": [{
					"name": "blink",
					"presetName": "Blink",
					"values": [{ "mesh": 0, "index": 2, "weight": 1.0 }]
				}]
			}
		});
		let cat = expression_catalog_v0(&vrm, &[], &[]);
		assert_eq!(cat.presets.len(), 1);
		assert_eq!(cat.presets[0].name, "Blink");
		assert_eq!(cat.presets[0].binds[0].mesh_index, 0);
		assert_eq!(cat.presets[0].binds[0].morph_target_index, 2);
	}

	#[test]
	fn vrm0_perfect_sync_uses_name_when_presetname_is_unknown() {
		// VRM0 の PerfectSync 対応モデルでは ARKit 52 個ぶんを `presetName = "unknown"`,
		// `name = "MouthSmileLeft"` のような構造で登録するのが慣例。
		// presetName を素朴に優先すると 52 件が全部同名 "unknown" になり VMC マッチも失敗するため、
		// presetName が unknown/空の場合は name にフォールバックする必要がある。
		let vrm = serde_json::json!({
			"blendShapeMaster": {
				"blendShapeGroups": [
					{ "name": "Joy", "presetName": "joy", "binds": [{ "mesh": 0, "index": 1, "weight": 100 }] },
					{ "name": "MouthSmileLeft", "presetName": "unknown", "binds": [{ "mesh": 0, "index": 2, "weight": 100 }] },
					{ "name": "BrowInnerUp", "presetName": "Unknown", "binds": [{ "mesh": 0, "index": 3, "weight": 100 }] },
					{ "name": "EyeBlinkLeft", "binds": [{ "mesh": 0, "index": 4, "weight": 100 }] }
				]
			}
		});
		let cat = expression_catalog_v0(&vrm, &[], &[]);
		let names: Vec<_> = cat.presets.iter().map(|p| p.name.as_str()).collect();
		assert!(names.contains(&"joy"));
		assert!(names.contains(&"MouthSmileLeft"));
		assert!(names.contains(&"BrowInnerUp"));
		assert!(names.contains(&"EyeBlinkLeft"));
		// "unknown" が preset 名として残らないことを保証
		assert!(!names.contains(&"unknown"));
	}

	#[test]
	fn parses_vrm0_expression_binds_and_normalizes_percent_weight() {
		let vrm = serde_json::json!({
			"blendShapeMaster": {
				"blendShapeGroups": [{
					"name": "blink",
					"presetName": "blink",
					"binds": [{ "mesh": 8, "index": 88, "weight": 100 }]
				}]
			}
		});
		let cat = expression_catalog_v0(&vrm, &[], &[]);
		assert_eq!(cat.presets.len(), 1);
		assert_eq!(cat.presets[0].name, "blink");
		assert_eq!(cat.presets[0].binds[0].mesh_index, 8);
		assert_eq!(cat.presets[0].binds[0].morph_target_index, 88);
		assert!((cat.presets[0].binds[0].weight_scale - 1.0).abs() < 1e-5);
	}

	#[test]
	fn parses_vrm1_humanoid_array() {
		let vrm = serde_json::json!({
			"specVersion": "1.0",
			"meta": { "name": "a" },
			"humanoid": {
				"humanBones": [
					{ "bone": "hips", "node": 5 },
					{ "bone": "head", "node": 7 }
				]
			}
		});
		let root = serde_json::json!({
			"extensions": { "VRMC_vrm": vrm },
			"materials": [
				{},
				{ "extensions": { "VRMC_materials_mtoon": { "shadeMultiplyTexture": null } } }
			]
		});
		let (_f, raw) = take_vrm_extension(&root).unwrap();
		let ext = build_vrm_extension(&root, VrmFlavor::Vrm1, raw).unwrap();
		assert_eq!(ext.humanoid_bones.get("hips"), Some(&5usize));
		assert_eq!(ext.mtoon_material_indices_v1, vec![1]);
	}

	#[test]
	fn parses_vrm1_humanoid_object() {
		let vrm = serde_json::json!({
			"specVersion": "1.0",
			"meta": { "name": "a" },
			"humanoid": {
				"humanBones": {
					"hips": { "node": 5 },
					"leftEye": { "node": 26 }
				}
			}
		});
		let root = serde_json::json!({ "extensions": { "VRMC_vrm": vrm } });
		let (_f, raw) = take_vrm_extension(&root).unwrap();
		let ext = build_vrm_extension(&root, VrmFlavor::Vrm1, raw).unwrap();
		assert_eq!(ext.humanoid_bones.get("hips"), Some(&5usize));
		assert_eq!(ext.humanoid_bones.get("lefteye"), Some(&26usize));
	}

	#[test]
	fn parses_vrm1_humanoid_finger_bones() {
		let vrm = serde_json::json!({
			"specVersion": "1.0",
			"meta": { "name": "a" },
			"humanoid": {
				"humanBones": {
					"rightIndexProximal": { "node": 10 },
					"rightIndexIntermediate": { "node": 11 },
					"rightIndexDistal": { "node": 12 },
					"leftThumbIntermediate": { "node": 21 }
				}
			}
		});
		let root = serde_json::json!({ "extensions": { "VRMC_vrm": vrm } });
		let (_f, raw) = take_vrm_extension(&root).unwrap();
		let ext = build_vrm_extension(&root, VrmFlavor::Vrm1, raw).unwrap();
		assert_eq!(ext.humanoid_bones.get("rightindexproximal"), Some(&10usize));
		assert_eq!(ext.humanoid_bones.get("rightindexintermediate"), Some(&11usize));
		assert_eq!(ext.humanoid_bones.get("rightindexdistal"), Some(&12usize));
		assert_eq!(ext.humanoid_bones.get("leftthumbintermediate"), Some(&21usize));
	}

	#[test]
	fn parses_vrm1_node_constraints() {
		let root = serde_json::json!({
			"nodes": [
				{},
				{},
				{
					"extensions": {
						"VRMC_node_constraint": {
							"specVersion": "1.0",
							"constraint": {
								"roll": { "source": 1, "rollAxis": "X", "weight": 0.5 }
							}
						}
					}
				},
				{
					"extensions": {
						"VRMC_node_constraint": {
							"specVersion": "1.0",
							"constraint": {
								"aim": { "source": 1, "aimAxis": "NegativeY" }
							}
						}
					}
				}
			]
		});
		let constraints = node_constraints_from_root(&root);
		assert_eq!(constraints.len(), 2);
		assert_eq!(constraints[0].target_node, 2);
		assert_eq!(constraints[0].source_node, 1);
		assert!((constraints[0].weight - 0.5).abs() < 1e-5);
		assert!(matches!(
			constraints[0].kind,
			UnaNodeConstraintKind::Roll {
				axis: UnaNodeConstraintAxis::X
			}
		));
		assert!(matches!(
			constraints[1].kind,
			UnaNodeConstraintKind::Aim {
				axis: UnaNodeConstraintAimAxis::NegativeY
			}
		));
	}

	#[test]
	fn tag_mtoon_vrm1_material_index_sets_untoon_like() {
		use std::collections::BTreeMap;

		use un_avatar_core::UnaMaterialPbr;
		let mut scene = UnaSceneSnapshot {
			materials: vec![UnaMaterialPbr::default(), UnaMaterialPbr::default()],
			..Default::default()
		};
		let vrm = UnaVrmExtension {
			spec_version: "1.0".into(),
			meta: Value::Null,
			humanoid_bones: BTreeMap::new(),
			mtoon_materials_v0: vec![],
			mtoon_material_indices_v1: vec![1],
			source: Value::Null,
		};

		tag_mtoon_materials(&mut scene, &vrm);

		assert_eq!(scene.materials[0].shading, UnaShadingModel::LitLambert);
		assert_eq!(scene.materials[1].shading, UnaShadingModel::LilToonLike);
	}

	#[test]
	fn parses_vrm1_expression_morph_binds() {
		let vrm = serde_json::json!({
			"specVersion": "1.0",
			"expressions": {
				"preset": {
					"happy": {
						"morphTargetBinds": [
							{ "node": 1, "index": 0, "weight": 1.0 }
						]
					}
				}
			}
		});
		let mut node_mesh: Vec<Option<usize>> = vec![None; 4];
		node_mesh[1] = Some(3);
		let cat = expression_catalog_v1(&vrm, &node_mesh, 0);
		assert_eq!(cat.presets.len(), 1);
		assert_eq!(cat.presets[0].name, "happy");
		assert_eq!(cat.presets[0].binds[0].mesh_index, 3);
		assert_eq!(cat.presets[0].binds[0].morph_target_index, 0);
	}

	#[test]
	fn parses_vrm0_secondary_animation_expands_each_root_via_children() {
		// 実モデル相当: `bones: [10, 20]` は 2 つの独立したチェーンの root を指す。
		// チェーンは gltf nodes[*].children を辿って構築される。
		let vrm = serde_json::json!({
			"secondaryAnimation": {
				"boneGroups": [{
					"comment": "hair",
					"stiffiness": 1.2,
					"gravityPower": 0.5,
					"gravityDir": { "x": 0.0, "y": -1.0, "z": 0.0 },
					"dragForce": 0.3,
					"center": -1,
					"hitRadius": 0.03,
					"bones": [10, 20]
				}]
			}
		});
		let root = serde_json::json!({
			"nodes": [
				{ "children": [10, 20] }, {}, {}, {}, {}, {}, {}, {}, {}, {},
				{ "children": [11] },    // 10 -> 11
				{ "children": [12] },    // 11 -> 12
				{},                       // 12 leaf
				{}, {}, {}, {}, {}, {}, {},
				{ "children": [21] },    // 20 -> 21
				{ "children": [22] },    // 21 -> 22
				{}                        // 22 leaf
			]
		});
		let sb = extract_spring_bones(&root, &vrm, VrmFlavor::Vrm0).expect("spring");
		assert_eq!(sb.groups.len(), 2, "each root expands to its own chain");
		// 先頭は動かない固定点(根元の親)。
		assert_eq!(sb.groups[0].bone_node_indices, vec![0, 10, 11, 12]);
		assert_eq!(sb.groups[1].bone_node_indices, vec![0, 20, 21, 22]);
		assert_eq!(sb.groups[0].stiffness, 0.0);
		assert_eq!(sb.groups[1].stiffness, 0.0);
		assert!((sb.groups[0].pull - 1.2).abs() < 1e-5);
		assert!((sb.groups[1].pull - 1.2).abs() < 1e-5);
	}

	#[test]
	fn parses_vrm0_single_root_still_expands_chain() {
		// `bones: [10]` の単一 root も子をたどって長さ >= 2 のチェーンになる。
		// 旧実装ではここで `len() < 2` でスキップされ「全く揺れない」原因になっていた。
		let vrm = serde_json::json!({
			"secondaryAnimation": {
				"boneGroups": [{
					"comment": "tail",
					"stiffiness": 0.5,
					"gravityPower": 0.01,
					"gravityDir": { "x": 0.0, "y": -1.0, "z": 0.0 },
					"dragForce": 0.69,
					"center": -1,
					"hitRadius": 0.02,
					"bones": [10]
				}]
			}
		});
		let root = serde_json::json!({
			"nodes": [
				{ "children": [10] }, {}, {}, {}, {}, {}, {}, {}, {}, {},
				{ "children": [11] },
				{ "children": [12] },
				{}
			]
		});
		let sb = extract_spring_bones(&root, &vrm, VrmFlavor::Vrm0).expect("spring");
		assert_eq!(sb.groups.len(), 1);
		assert_eq!(sb.groups[0].bone_node_indices, vec![0, 10, 11, 12]);
	}

	#[test]
	fn vrm0_springs_follow_every_branch_and_keep_their_colliders() {
		let root = serde_json::json!({ "nodes": [
			{ "children": [1] }, { "children": [2, 4] }, { "children": [3] }, {}, { "children": [5] }, {}, {}
		] });
		let vrm = serde_json::json!({ "secondaryAnimation": {
			"boneGroups": [
				{ "bones": [1], "stiffiness": 2.5, "gravityDir": { "x": 1.0, "y": -1.0, "z": 0.5 }, "center": 0, "colliderGroups": [1, 9] },
				{ "bones": [4] }
			],
			"colliderGroups": [
				{ "node": 0, "colliders": [{ "offset": { "x": 0.0, "y": 0.0, "z": 0.0 }, "radius": 1.0 }] },
				{ "node": 6, "colliders": [{ "offset": { "x": 0.1, "y": 0.2, "z": 0.3 }, "radius": 0.4 }] }
			]
		} });
		let springs = extract_spring_bones(&root, &vrm, VrmFlavor::Vrm0).unwrap();
		let chains = springs.groups.iter().map(|g| g.bone_node_indices.clone()).collect::<Vec<_>>();
		assert_eq!(chains, [vec![0, 1, 2, 3], vec![1, 4, 5], vec![1, 4, 5]]);
		let group = &springs.groups[0];
		assert_eq!(
			(group.pull, group.gravity_dir, group.center_node),
			(2.5, [-1.0, -1.0, 0.5], Some(0))
		);
		assert_eq!(group.integration_type, UnaDynamicsIntegrationType::Vrm0Spring);
		assert_eq!(springs.colliders.len(), 1);
		let collider = &springs.colliders[0];
		assert_eq!((collider.node, collider.radius, collider.position), (6, 0.4, [0.1, 0.2, -0.3]));
		assert_eq!(collider.source_id, springs.groups[1].source_id);
		assert_ne!(collider.source_id, springs.groups[2].source_id);
	}

	#[test]
	fn vrm1_springs_keep_joint_values_center_and_colliders() {
		let joint = |node: usize, stiffness: f32, drag: f32| {
			serde_json::json!({
				"node": node, "stiffness": stiffness, "dragForce": drag, "hitRadius": 0.01, "gravityPower": 0.5, "gravityDir": [0.0, 0.0, 1.0]
			})
		};
		let root = serde_json::json!({
			"nodes": [{ "children": [1] }, { "children": [2] }, { "children": [3] }, { "children": [4] }, {}],
			"extensions": { "VRMC_springBone": {
				"colliders": [
					{ "node": 0, "shape": { "sphere": { "offset": [1.0, 2.0, 3.0], "radius": 0.5 } } },
					{ "node": 0, "shape": { "capsule": { "offset": [0.0, 0.0, 0.0], "radius": 0.5, "tail": [2.0, 0.0, 0.0] } } },
					{ "node": 0, "shape": { "sphere": {} }, "extensions": { "VRMC_springBone_extended_collider": {
						"shape": { "plane": { "offset": [0.0, 1.0, 0.0], "normal": [0.0, 0.0, 1.0] } } } } },
					{ "node": 0, "shape": { "sphere": { "radius": 9.0 } } }
				],
				"colliderGroups": [{ "colliders": [0, 1] }, { "colliders": [1, 2] }],
				"springs": [
					{ "center": 0, "colliderGroups": [0, 1], "joints": [joint(1, 1.0, 0.4), joint(2, 2.0, 0.4), joint(3, 3.0, 0.8), joint(4, 0.0, 0.0)] },
					{ "joints": [{ "node": 1 }, { "node": 2 }] },
					{ "joints": [{ "node": 1 }] }
				]
			} }
		});
		let springs = extract_spring_bones(&root, &Value::Null, VrmFlavor::Vrm1).unwrap();
		let [first, second, plain] = springs.groups.as_slice() else {
			panic!("{}", springs.groups.len())
		};
		// 減衰の違う節から先は別の鎖。どちらの鎖も、最後の節は向きだけを決める。
		assert_eq!((&first.bone_node_indices, first.drag_force), (&vec![0, 1, 2, 3], 0.4));
		assert_eq!((&second.bone_node_indices, second.drag_force), (&vec![2, 3, 4], 0.8));
		assert_eq!((&first.pull_samples, &second.pull_samples), (&vec![1.0, 2.0], &vec![3.0]));
		assert_eq!(
			(first.gravity_dir, first.gravity_power, first.center_node),
			([0.0, 0.0, 1.0], 0.5, Some(0))
		);
		// 書かれていない値は、仕様の初期値。
		assert_eq!(
			(plain.pull, plain.drag_force, plain.hit_radius, plain.gravity_dir),
			(1.0, 0.5, 0.0, [0.0, -1.0, 0.0])
		);
		assert_eq!(springs.colliders.len(), 3);
		let [sphere, capsule, plane] = springs.colliders.as_slice() else {
			unreachable!()
		};
		assert!(
			springs
				.colliders
				.iter()
				.all(|c| c.source_id == first.source_id && c.source_id == second.source_id)
		);
		assert_eq!(
			(sphere.shape.clone(), sphere.position),
			(UnaDynamicsColliderShape::Sphere, [1.0, 2.0, 3.0])
		);
		assert_eq!(
			(capsule.shape.clone(), capsule.height, capsule.position),
			(UnaDynamicsColliderShape::Capsule, 3.0, [1.0, 0.0, 0.0])
		);
		assert!((Quat::from_array(capsule.rotation) * Vec3::Y).distance(Vec3::X) < 1e-5);
		assert_eq!(plane.shape, UnaDynamicsColliderShape::Plane);
		assert!((Quat::from_array(plane.rotation) * Vec3::Y).distance(Vec3::Z) < 1e-5);
	}

	#[test]
	fn vrm_expression_rules_hold_back_blink_and_mouth() {
		let bind = serde_json::json!([{ "node": 0, "index": 0, "weight": 1.0 }]);
		let vrm = serde_json::json!({ "expressions": { "preset": {
			"aa": { "morphTargetBinds": bind },
			"blink": { "morphTargetBinds": bind, "overrideBlink": "block" },
			"happy": { "morphTargetBinds": bind, "overrideBlink": "block", "overrideMouth": "blend" },
			"sad": { "morphTargetBinds": bind, "isBinary": true }
		} } });
		let catalog = expression_catalog_v1(&vrm, &[Some(0)], 0);
		let rules = un_avatar_core::UnaExpressionRules::new(&catalog).unwrap();
		let apply = |values: [(&str, f32); 4]| {
			let mut weights = catalog
				.presets
				.iter()
				.map(|p| values.iter().find(|v| v.0 == p.name).unwrap().1)
				.collect::<Vec<_>>();
			rules.apply(&mut weights);
			values.map(|v| weights[catalog.presets.iter().position(|p| p.name == v.0).unwrap()])
		};
		assert_eq!(
			apply([("aa", 0.8), ("blink", 0.7), ("happy", 0.0), ("sad", 0.4)]),
			[0.8, 0.7, 0.0, 0.0]
		);
		assert_eq!(
			apply([("aa", 0.8), ("blink", 0.7), ("happy", 0.25), ("sad", 0.6)]),
			[0.6, 0.0, 0.25, 1.0]
		);
	}

	#[test]
	fn an_on_or_off_expression_is_never_held_back_halfway() {
		let bind = serde_json::json!([{ "node": 0, "index": 0, "weight": 1.0 }]);
		let vrm = serde_json::json!({ "expressions": { "preset": {
			"blink": { "morphTargetBinds": bind, "isBinary": true },
			"happy": { "morphTargetBinds": bind, "overrideBlink": "blend" }
		} } });
		let catalog = expression_catalog_v1(&vrm, &[Some(0)], 0);
		let rules = un_avatar_core::UnaExpressionRules::new(&catalog).unwrap();
		for (happy, blink) in [(0.0, 1.0), (0.1, 0.0), (1.0, 0.0)] {
			let mut weights = catalog
				.presets
				.iter()
				.map(|p| if p.name == "blink" { 0.9 } else { happy })
				.collect::<Vec<_>>();
			rules.apply(&mut weights);
			assert_eq!(
				weights[catalog.presets.iter().position(|p| p.name == "blink").unwrap()],
				blink,
				"{happy}"
			);
		}
	}

	#[test]
	fn flat_neutral_normal_textures_are_dropped() {
		use un_avatar_core::UnaMaterialPbr;
		let mut scene = UnaSceneSnapshot {
			meshes: vec![],
			materials: vec![UnaMaterialPbr {
				normal_texture_index: Some(0),
				normal_texture_scale: 1.0,
				..Default::default()
			}],
			images: vec![UnaImageRgba {
				width: 2,
				height: 1,
				pixel_format: un_avatar_core::UnaImagePixelFormat::R8G8B8A8,
				pixels: vec![127, 127, 255, 255, 128, 128, 255, 255],
			}],
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
			lighting: None,
		};
		drop_flat_neutral_normal_textures(&mut scene);
		assert_eq!(scene.materials[0].normal_texture_index, None);
		assert_eq!(scene.materials[0].normal_texture_scale, 0.0);
	}

	#[test]
	fn expands_expression_binds_across_mesh_primitives() {
		use un_avatar_core::{UnaMeshBuffers, UnaMorphTargetDeltas};
		let prim_with_4 = || UnaMeshBuffers {
			name: None,
			vertex_payload_id: None,
			positions: vec![],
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
			morph_targets: vec![
				UnaMorphTargetDeltas {
					position_deltas: vec![],
					normal_deltas: None,
					tangent_deltas: None,
				};
				4
			],
			morph_target_names: vec![],
			default_morph_weights: vec![],
		};
		let scene = UnaSceneSnapshot {
			meshes: vec![vec![prim_with_4(), prim_with_4()]],
			materials: vec![],
			images: vec![],
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
			lighting: None,
		};
		let mut cat = UnaExpressionCatalog {
			presets: vec![UnaExpressionPreset {
				name: "a".into(),
				binds: vec![UnaMorphTargetBind {
					mesh_index: 0,
					primitive_index: 0,
					morph_target_index: 2,
					weight_scale: 1.0,
				}],
				..Default::default()
			}],
		};
		expand_expression_binds_per_primitive(&scene, &mut cat);
		assert_eq!(cat.presets[0].binds.len(), 2);
		assert!(
			cat.presets[0]
				.binds
				.iter()
				.any(|b| b.primitive_index == 0 && b.morph_target_index == 2)
		);
		assert!(
			cat.presets[0]
				.binds
				.iter()
				.any(|b| b.primitive_index == 1 && b.morph_target_index == 2)
		);
	}

	#[test]
	fn expands_expression_binds_only_when_morph_target_counts_match() {
		use un_avatar_core::{UnaMeshBuffers, UnaMorphTargetDeltas};
		let prim_n = |n: usize| UnaMeshBuffers {
			name: None,
			vertex_payload_id: None,
			positions: vec![],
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
			morph_targets: vec![
				UnaMorphTargetDeltas {
					position_deltas: vec![],
					normal_deltas: None,
					tangent_deltas: None,
				};
				n
			],
			morph_target_names: vec![],
			default_morph_weights: vec![],
		};
		let scene = UnaSceneSnapshot {
			meshes: vec![vec![prim_n(4), prim_n(2)]],
			materials: vec![],
			images: vec![],
			image_sources: vec![],
			skins: vec![],
			nodes: vec![],
			roots: vec![],
			node_constraints: vec![],
			asset_group_ownership: vec![],
			lighting: None,
		};
		let mut cat = UnaExpressionCatalog {
			presets: vec![UnaExpressionPreset {
				name: "a".into(),
				binds: vec![UnaMorphTargetBind {
					mesh_index: 0,
					primitive_index: 0,
					morph_target_index: 2,
					weight_scale: 1.0,
				}],
				..Default::default()
			}],
		};
		expand_expression_binds_per_primitive(&scene, &mut cat);
		assert_eq!(cat.presets[0].binds.len(), 1);
		assert_eq!(cat.presets[0].binds[0].primitive_index, 0);
	}

	/// 三角形1枚の部品を、材質の数だけ並べた VRM。
	fn small_vrm(materials: Value, extensions: Value) -> UnaDocument {
		let count = materials.as_array().unwrap().len();
		let root = serde_json::json!({
			"asset": { "version": "2.0" }, "scene": 0,
			"scenes": [{ "nodes": (0..count).collect::<Vec<_>>() }],
			"nodes": (0..count).map(|i| serde_json::json!({ "mesh": i })).collect::<Vec<_>>(),
			"meshes": (0..count).map(|i| serde_json::json!({ "primitives": [{ "attributes": { "POSITION": 0 }, "material": i }] })).collect::<Vec<_>>(),
			"materials": materials,
			"accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] }],
			"bufferViews": [{ "buffer": 0, "byteLength": 36 }],
			"buffers": [{ "byteLength": 36, "uri": "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA" }],
			"extensionsUsed": ["KHR_materials_emissive_strength"],
			"extensions": extensions,
		});
		import_vrm_bytes(None, root.to_string().as_bytes(), None).unwrap().document
	}

	#[test]
	fn vrm0_expressions_change_colours_and_texture_placement() {
		let doc = small_vrm(
			serde_json::json!([{ "name": "cheek" }, { "name": "hair" }]),
			serde_json::json!({ "VRM": {
				"materialProperties": [
					{ "name": "cheek", "shader": "VRM/MToon", "floatProperties": { "_BlendMode": 2 },
						"vectorProperties": { "_Color": [1, 1, 1, 0], "_MainTex": [0.25, 0, 0.5, 0.5] } },
					{ "name": "hair", "shader": "VRM/MToon", "vectorProperties": { "_EmissionColor": [1.5, 0.5, 0, 1] } },
				],
				"blendShapeMaster": { "blendShapeGroups": [
					{ "name": "Joy", "presetName": "joy", "binds": [], "materialValues": [
						{ "materialName": "cheek", "propertyName": "_Color", "targetValue": [1, 0, 0, 1] },
						{ "materialName": "cheek", "propertyName": "_MainTex_ST", "targetValue": [0.5, 0.5, 0, 0.5] },
						{ "materialName": "cheek", "propertyName": "_MainTex_ST_S", "targetValue": [1, 1, 0.5, 0.5] },
						{ "materialName": "gone", "propertyName": "_Color", "targetValue": [1, 0, 0, 1] },
					] },
					{ "name": "Rim", "presetName": "unknown", "materialValues": [
						{ "materialName": "hair", "propertyName": "_RimColor", "targetValue": [0.25, 1, 1, 1] },
					] },
					{ "name": "LookUp", "presetName": "lookup", "binds": [] },
				] },
			} }),
		);
		let scene = doc.scene.unwrap();
		let presets = doc.expression_catalog.unwrap().presets;
		assert_eq!(presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["joy", "Rim"]);
		let joy: Vec<_> = presets[0].materials.iter().map(|b| (b.material_index, b.target, b.value)).collect();
		assert_eq!(
			joy,
			[
				(0, UnaExpressionMaterialTarget::Color, [1.0, 0.0, 0.0, 1.0]),
				(0, UnaExpressionMaterialTarget::TextureTransform, [0.0, 0.0, 0.5, 0.5]),
				(0, UnaExpressionMaterialTarget::TextureTransform, [0.5, 0.5, 1.0, 0.5]),
			]
		);
		assert_eq!(presets[1].materials[0].value, [0.25, 1.0, 1.0, 1.0]);
		assert_eq!(scene.materials[0].uv_offset_scale, [0.25, 0.5, 0.5, 0.5]);
		assert!(scene.materials[0].alpha_by_expression && !scene.materials[1].alpha_by_expression);
		let hair = scene.materials[1].liltoon_like.as_ref().unwrap();
		assert_eq!(hair.emission.color_factor, [1.5, 0.5, 0.0, 1.0]);
		assert_eq!(hair.rim.enabled_factor, 1.0);
	}

	#[test]
	fn vrm1_expressions_change_materials_and_first_person_parts_stay_out() {
		let mtoon = serde_json::json!({ "VRMC_materials_mtoon": { "specVersion": "1.0" } });
		let doc = small_vrm(
			serde_json::json!([
				{ "extensions": mtoon },
				{ "extensions": { "KHR_materials_emissive_strength": { "emissiveStrength": 3.0 } }, "emissiveFactor": [1, 0.5, 0] },
			]),
			serde_json::json!({ "VRMC_vrm": {
				"specVersion": "1.0",
				"firstPerson": { "meshAnnotations": [{ "node": 0, "type": "thirdPersonOnly" }, { "node": 1, "type": "firstPersonOnly" }] },
				"expressions": { "preset": { "happy": {
					"materialColorBinds": [
						{ "material": 0, "type": "emissionColor", "targetValue": [0, 2, 0, 1] },
						{ "material": 9, "type": "color", "targetValue": [0, 0, 0, 1] },
					],
					"textureTransformBinds": [{ "material": 0, "offset": [0.5, 0] }],
				} } },
			} }),
		);
		let scene = doc.scene.unwrap();
		let happy = &doc.expression_catalog.unwrap().presets[0];
		assert_eq!(happy.materials.len(), 2);
		assert_eq!(happy.materials[0].value, [0.0, 2.0, 0.0, 1.0]);
		assert_eq!(happy.materials[1].value, [0.5, 0.0, 1.0, 1.0]);
		assert_eq!(scene.materials[0].liltoon_like.as_ref().unwrap().emission.enabled_factor, 1.0);
		assert_eq!(scene.materials[1].emissive_factor, [3.0, 1.5, 0.0]);
		assert_eq!(scene.nodes.iter().map(|n| n.mesh).collect::<Vec<_>>(), [Some(0), None]);
	}

	#[test]
	fn vrm0_first_person_parts_stay_out() {
		let doc = small_vrm(
			serde_json::json!([{}, {}]),
			serde_json::json!({ "VRM": { "firstPerson": { "meshAnnotations": [
				{ "mesh": 0, "firstPersonFlag": "FirstPersonOnly" }, { "mesh": 1, "firstPersonFlag": "ThirdPersonOnly" },
			] } } }),
		);
		assert_eq!(doc.scene.unwrap().nodes.iter().map(|n| n.mesh).collect::<Vec<_>>(), [None, Some(1)]);
	}
}
