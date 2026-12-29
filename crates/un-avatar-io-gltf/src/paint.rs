//! 材質の値を1つずつ替える。`material._EmissionColor.r` のような Unity の動きを、読み込んだ材質に当てる。
//!
//! 書き出しの控え（`unavatar_material`）を書き直し、読み込みと同じ手順で作り直した時に変わる所だけを移す。
//! 読み込みの後で手直しされた所（テクスチャーの番号など）は、そのまま残る。

use crate::*;

/// 控えの置き場と、その中での成分の番号。成分のない数は `None`。
fn place(extras: &Value, name: &str) -> Option<(&'static str, String, Option<usize>)> {
	let (property, part) = match name.rsplit_once('.') {
		Some((property, part)) => (property, Some(part)),
		None => (name, None),
	};
	let index = match part {
		None => None,
		Some("r" | "x") => Some(0),
		Some("g" | "y") => Some(1),
		Some("b" | "z") => Some(2),
		Some("a" | "w") => Some(3),
		Some(_) => return None,
	};
	let fields: &[&'static str] = if index.is_some() {
		&["colorParams", "vectorParams"]
	} else {
		&["floatParams"]
	};
	let field = fields.iter().find(|field| !extras[**field][property].is_null())?;
	Some((*field, property.to_string(), index))
}

pub(super) fn read(material: &UnaMaterialPbr, name: &str) -> Option<f32> {
	let extras = material.unavatar_material.as_ref()?;
	let (field, property, index) = place(extras, name)?;
	let value = &extras[field][&property];
	index.map_or(value, |i| &value[i]).as_f64().map(|v| v as f32)
}

/// 同じ値を、書き出しが先に計算して別の名前でも持っている物。控えだけを直しても、こちらが優先されてしまう。
const COPIES: &[(&str, &[&str])] = &[
	("_AsUnlit", &["asUnlitFactor"]),
	("_LightMaxLimit", &["lightMaxLimitFactor"]),
	("_LightMinLimit", &["lightMinLimitFactor"]),
	("_MatCapBlend", &["matcapMainStrengthFactor"]),
	("_MatCapColor", &["matcapFactor", "matcapColorAlphaFactor"]),
	("_MatCapMainStrength", &["matcapMainStrengthFactor"]),
	("_MonochromeLighting", &["monochromeLightingFactor"]),
	("_OutlineWidth", &["outlineWidthFactor"]),
	("_RimBlendMode", &["rimBlendMode"]),
	("_RimColor", &["parametricRimColorFactor"]),
	("_RimEnableLighting", &["rimLightingMixFactor"]),
	("_RimMainStrength", &["rimMainStrengthFactor"]),
	("_ShadeColor", &["shadeColorFactor"]),
	("_ShadowColor", &["shadeColorFactor"]),
	("_UseMatCap", &["matcapEnabledFactor", "matcapMainStrengthFactor"]),
	("_UseRim", &["rimEnabledFactor", "rimMainStrengthFactor", "rimLightingMixFactor"]),
];

/// 値を替えた材質。見え方が変わらなければ `None`。
pub(super) fn write(material: &UnaMaterialPbr, values: &[(&str, f32)]) -> Option<UnaMaterialPbr> {
	let before = material.unavatar_material.as_ref()?;
	let mut after = before.clone();
	for (name, value) in values {
		let Some((field, property, index)) = place(before, name) else {
			continue;
		};
		let slot = &mut after[field][&property];
		let slot = match index {
			Some(index) => match slot.get_mut(index) {
				Some(slot) => slot,
				None => continue,
			},
			None => slot,
		};
		if slot.as_f64().is_some_and(|old| (old as f32 - value).abs() < 1e-6) {
			continue;
		}
		*slot = Value::from(*value);
		if property == "_MainTexHSVG" {
			after["untoon"]["mainTexHsvgFactor"] = after["vectorParams"]["_MainTexHSVG"].clone();
		}
		if let Some(copies) = COPIES.iter().find(|(n, _)| *n == property).map(|(_, copies)| *copies)
			&& let Some(untoon) = after["untoon"].as_object_mut()
		{
			for copy in copies {
				untoon.remove(*copy);
			}
		}
	}
	if after == *before {
		return None;
	}
	let mut out = material.clone();
	let changed =
		|name: &str| before["colorParams"][name] != after["colorParams"][name] || before["floatParams"][name] != after["floatParams"][name];
	// lilToon は `_Color` で描く。`_BaseColor` はほかのシェーダーのための写しで、動かしても見た目は変わらない。
	let toon = unavatar_material_source_is_liltoon(
		before["family"].as_str().unwrap_or(""),
		before["sourceShader"].as_str().unwrap_or(""),
	);
	let main = if !toon && !before["colorParams"]["_BaseColor"].is_null() {
		"_BaseColor"
	} else {
		"_Color"
	};
	if changed(main)
		&& let Some(color) = unavatar_material_color_param_rgba(&after, main)
	{
		out.base_color_factor = color;
	}
	if let Some(color) = unavatar_material_emissive_factor_from_source_params(&after)
		&& unavatar_material_emissive_factor_from_source_params(before) != Some(color)
	{
		out.emissive_factor = color;
	}
	if changed("_Cutoff")
		&& let Some(cutoff) = unavatar_material_alpha_cutoff_from_source_params(&after)
	{
		out.alpha_cutoff = cutoff;
	}
	if changed("_Cull")
		&& let Some(cull) = unavatar_material_cull_mode_from_source_params(&after)
	{
		out.cull_mode = cull;
	}
	if let Some(toon) = &material.liltoon_like {
		let made = [before, &after].map(|extras| unavatar_liltoon_like_from_extras(extras).and_then(|m| serde_json::to_value(m).ok()));
		if let [Some(old), Some(new)] = made
			&& old != new
		{
			let mut now = serde_json::to_value(toon).ok()?;
			carry(&old, &new, &mut now);
			out.liltoon_like = serde_json::from_value(now).ok();
		}
	}
	let same = out == *material;
	out.unavatar_material = Some(after);
	(!same).then_some(out)
}

/// `old` と `new` で違う所だけを、`now` に移す。
fn carry(old: &Value, new: &Value, now: &mut Value) {
	if old == new {
		return;
	}
	if let (Value::Object(a), Value::Object(b), Value::Object(now)) = (old, new, &mut *now) {
		for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
			match (a.get(key), b.get(key)) {
				(a, b) if a == b => {}
				(_, None) => {
					now.remove(key);
				}
				(a, Some(b)) => carry(a.unwrap_or(&Value::Null), b, now.entry(key.clone()).or_insert(Value::Null)),
			}
		}
		return;
	}
	*now = new.clone();
}
