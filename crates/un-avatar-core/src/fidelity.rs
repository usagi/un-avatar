//! 読み込みの通知簿。ファイルの中身のうち、何が元どおりに出て、何が近い絵になり、何が出ないか。
//!
//! 描く側と食い違うと役に立たないので、粒の判定は描く側のテストでも照らし合わせる。

use crate::modular_avatar_component_support_kind;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
	Materials,
	Sway,
	Constraints,
	Expressions,
	Particles,
	Menu,
	Contacts,
	ModularAvatar,
	Other,
}

/// 元どおりにならない訳。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
	/// 知らないシェーダー。形と基本の色で描く。
	OtherShader,
	/// 金属や光沢を、トゥーンの塗りで描く。
	Realistic,
	/// 粒の専用シェーダー。画像と色だけで描く。
	ParticleShader,
	ParticleCollides,
	ParticleSoft,
	ParticleLights,
	ParticleFromMesh,
	ParticleSolid,
	ParticleDistorts,
	ParticleMultiplies,
	/// 種類そのものに対応していない。
	Kind,
	/// 出し入れや切り替えに連れて変わる分は動かない。
	Still,
	/// 触ると動く仕掛け。
	Touch,
	TwoAxes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
	Near,
	Lost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
	pub grade: Grade,
	pub why: Why,
	pub count: usize,
	/// 種類の名前。同じ訳のものをまとめる。
	pub names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
	pub part: Part,
	pub good: usize,
	pub notes: Vec<Note>,
}

impl Row {
	pub fn count(&self, grade: Grade) -> usize {
		self.notes.iter().filter(|n| n.grade == grade).map(|n| n.count).sum()
	}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fidelity {
	/// ファイルを書き出したアプリ。
	pub made_by: String,
	/// 粒の欄がない、前の Exporter の書き出しか。
	pub old_export: bool,
	pub rows: Vec<Row>,
}

type Found = BTreeMap<(Grade, Why), (usize, BTreeSet<String>)>;

#[derive(Default)]
struct Tally {
	good: BTreeMap<Part, usize>,
	found: BTreeMap<Part, Found>,
}

impl Tally {
	fn good(&mut self, part: Part, count: usize) {
		if count > 0 {
			*self.good.entry(part).or_default() += count;
		}
	}

	fn note(&mut self, part: Part, grade: Grade, why: Why, name: &str, count: usize) {
		let entry = self.found.entry(part).or_default().entry((grade, why)).or_default();
		entry.0 += count;
		if !name.is_empty() {
			entry.1.insert(name.to_string());
		}
	}

	fn rows(mut self) -> Vec<Row> {
		let parts: BTreeSet<Part> = self.good.keys().chain(self.found.keys()).copied().collect();
		let row = |part| Row {
			part,
			good: self.good.get(&part).copied().unwrap_or_default(),
			notes: self
				.found
				.remove(&part)
				.unwrap_or_default()
				.into_iter()
				.map(|((grade, why), (count, names))| Note {
					grade,
					why,
					count,
					names: names.into_iter().collect(),
				})
				.collect(),
		};
		parts.into_iter().map(row).collect()
	}
}

fn list<'a>(v: &'a Value, at: &str) -> &'a [Value] {
	v.pointer(at).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
	v.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// シェーダーの名前の最後の部分。前の部分は、買った物の置き場のことがある。
fn short(shader: &str) -> &str {
	let name = shader.rsplit('/').next().unwrap_or_default();
	name.strip_suffix(".shader").unwrap_or(name)
}

/// glTF の JSON から調べる。アバターのファイルでなければ `None`。
pub fn read(json: &Value) -> Option<Fidelity> {
	let extensions = json.get("extensions")?;
	let mut tally = Tally::default();
	let made_by;
	let mut old_export = false;
	if let Some(avatar) = extensions.get("UN_avatar") {
		made_by = text(avatar, "generator");
		old_export = avatar.get("particles").is_none();
		unavatar(json, avatar, &mut tally);
	} else {
		made_by = json.pointer("/asset/generator").and_then(Value::as_str).unwrap_or_default();
		if let Some(vrm) = extensions.get("VRMC_vrm") {
			vrm1(json, vrm, &mut tally);
		} else {
			vrm0(extensions.get("VRM")?, &mut tally);
		}
	}
	Some(Fidelity {
		made_by: made_by.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect(),
		old_export,
		rows: tally.rows(),
	})
}

fn drawn_materials(json: &Value) -> BTreeSet<usize> {
	let primitives = list(json, "/meshes").iter().flat_map(|m| list(m, "/primitives"));
	primitives.filter_map(|p| p["material"].as_u64()).map(|m| m as usize).collect()
}

fn unavatar(json: &Value, avatar: &Value, tally: &mut Tally) {
	let drawn = drawn_materials(json);
	for (i, m) in list(json, "/materials").iter().enumerate() {
		let toon = m.pointer("/extras/UN_avatar_material");
		if toon.is_none() && !drawn.contains(&i) {
			continue;
		}
		// 種類の名前がないのは、.unitypackage から直接着せた時の、lilToon ではない材質。
		let shader = toon.map_or("", |t| text(t, "sourceShader"));
		if toon.is_some_and(|t| matches!(text(t, "family"), "liltoon" | "mtoon")) || shader.to_ascii_lowercase().contains("liltoon") {
			tally.good(Part::Materials, 1);
		} else {
			tally.note(Part::Materials, Grade::Near, Why::OtherShader, short(shader), 1);
		}
	}
	tally.good(Part::Sway, list(avatar, "/dynamics").len());
	for constraint in list(avatar, "/nodeConstraints") {
		match text(constraint, "kind") {
			"parent" | "unity_aim" | "unity_look_at" | "unity_position" | "unity_rotation" | "unity_scale" | "vrchat" => {
				tally.good(Part::Constraints, 1)
			}
			kind => tally.note(
				Part::Constraints,
				Grade::Lost,
				Why::Kind,
				&words(kind.trim_start_matches("unity_")),
				1,
			),
		}
	}
	for particles in list(avatar, "/particles") {
		match particle(particles) {
			Some((grade, why, name)) => tally.note(Part::Particles, grade, why, name, 1),
			None => tally.good(Part::Particles, usize::from(particles["enabled"] != false)),
		}
	}
	let touched = list(avatar, "/contacts").iter().filter(|c| text(c, "kind") == "receiver").count();
	if touched > 0 {
		tally.note(Part::Contacts, Grade::Lost, Why::Touch, "", touched);
	}
	for component in list(avatar, "/modularAvatar/components") {
		if component["enabled"] != false {
			modular_avatar(component, tally);
		}
	}
	for (name, count) in avatar.get("leftOut").and_then(Value::as_object).into_iter().flatten() {
		let count = count.as_u64().unwrap_or(1) as usize;
		match name.strip_prefix("ModularAvatar") {
			Some(name) => tally.note(Part::ModularAvatar, Grade::Lost, Why::Kind, &words(name), count),
			None => tally.note(Part::Other, Grade::Lost, Why::Kind, &words(name), count),
		}
	}
}

/// `MergeBlendTree` や `look_at` を、`Merge Blend Tree` や `Look At` にする。
fn words(name: &str) -> String {
	let mut out = String::new();
	for c in name.chars() {
		if c == '_' {
			out.push(' ');
		} else if out.is_empty() || out.ends_with(' ') {
			out.extend(c.to_uppercase());
		} else {
			if c.is_uppercase() {
				out.push(' ');
			}
			out.push(c);
		}
	}
	out
}

fn modular_avatar(component: &Value, tally: &mut Tally) {
	let kind = text(component, "shortType");
	let menu = component.pointer("/fields/Control/type");
	let two_axes = |v: &Value| {
		v.as_u64().map_or_else(
			|| matches!(v.as_str(), Some("TwoAxisPuppet" | "FourAxisPuppet")),
			|n| n == 201 || n == 202,
		)
	};
	if menu.is_some_and(two_axes) {
		tally.note(Part::Menu, Grade::Lost, Why::TwoAxes, "", 1);
	}
	let name = words(kind.strip_prefix("ModularAvatar").unwrap_or(kind));
	match (kind, modular_avatar_component_support_kind(kind)) {
		("ModularAvatarMeshCutter" | "ModularAvatarShapeChanger", _) => tally.note(Part::ModularAvatar, Grade::Near, Why::Still, &name, 1),
		(_, "resolver" | "approximate" | "runtime_action") => tally.good(Part::ModularAvatar, 1),
		// 姿が変わる物だけを知らせる。VRChat だけの設定は、なくても見た目は同じ。
		(
			"ModularAvatarFloorAdjuster"
			| "ModularAvatarMergeBlendTree"
			| "ModularAvatarWorldFixedObject"
			| "ModularAvatarWorldScaleObject",
			_,
		) => tally.note(Part::ModularAvatar, Grade::Lost, Why::Kind, &name, 1),
		_ => {}
	}
}

/// 粒の仕掛け1つのうち、Unity と違って見える所。いちばん大きい違いだけを返す。
pub fn particle(v: &Value) -> Option<(Grade, Why, &str)> {
	// 描かない設定の仕掛けは、ほかの粒の親になっているだけ。
	if v["enabled"] == false {
		return None;
	}
	let system = &v["system"];
	let look = &v["materials"][0];
	let shader = text(look, "shader");
	let on = |v: &Value| v.as_f64().is_some_and(|n| n > 0.5) || v == true;
	let used = |name: &str| system.get(name).is_some_and(|m| m.is_object() && m.get("enabled").is_none_or(on));
	if used("ShapeModule") && matches!(system["ShapeModule"]["type"].as_f64().unwrap_or(0.) as i64, 6 | 13 | 14 | 19..) {
		return Some((Grade::Lost, Why::ParticleFromMesh, ""));
	}
	if v["renderer"]["m_RenderMode"].as_f64() == Some(4.) && !matches!(text(v, "mesh"), "Quad" | "Plane" | "Sphere") {
		return Some((Grade::Lost, Why::ParticleSolid, ""));
	}
	if on(&look["_DistortionEnabled"]) {
		return Some((Grade::Lost, Why::ParticleDistorts, ""));
	}
	if shader.contains("Particles/") && !shader.starts_with("Particles/") && short(shader).starts_with("Multiply") {
		return Some((Grade::Lost, Why::ParticleMultiplies, ""));
	}
	let known = [
		"Particles/",
		"Legacy Shaders/Particles/",
		"Mobile/Particles/",
		"UI/",
		"Sprites/",
		"Unlit/",
	];
	if !shader.is_empty() && !known.iter().any(|k| shader.starts_with(k)) {
		return Some((Grade::Near, Why::ParticleShader, short(shader)));
	}
	if used("CollisionModule") {
		return Some((Grade::Near, Why::ParticleCollides, ""));
	}
	if on(&look["_SoftParticlesEnabled"]) {
		return Some((Grade::Near, Why::ParticleSoft, ""));
	}
	used("LightsModule").then_some((Grade::Near, Why::ParticleLights, ""))
}

fn vrm1(json: &Value, vrm: &Value, tally: &mut Tally) {
	for m in list(json, "/materials") {
		let has = |name: &str| m.get("extensions").is_some_and(|e| e.get(name).is_some());
		if has("VRMC_materials_mtoon") || has("KHR_materials_unlit") {
			tally.good(Part::Materials, 1);
		} else {
			tally.note(Part::Materials, Grade::Near, Why::Realistic, "", 1);
		}
	}
	tally.good(Part::Sway, list(json, "/extensions/VRMC_springBone/springs").len());
	let limited = |node: &&Value| node.pointer("/extensions/VRMC_node_constraint/constraint").is_some();
	tally.good(Part::Constraints, list(json, "/nodes").iter().filter(limited).count());
	let size = |at: &str| vrm.pointer(at).and_then(Value::as_object).map_or(0, serde_json::Map::len);
	tally.good(Part::Expressions, size("/expressions/preset") + size("/expressions/custom"));
}

fn vrm0(vrm: &Value, tally: &mut Tally) {
	for m in list(vrm, "/materialProperties") {
		let shader = text(m, "shader");
		if shader.contains("MToon") || shader.contains("Unlit") {
			tally.good(Part::Materials, 1);
		} else if shader == "VRM_USE_GLTFSHADER" || shader.starts_with("Standard") {
			tally.note(Part::Materials, Grade::Near, Why::Realistic, "", 1);
		} else {
			tally.note(Part::Materials, Grade::Near, Why::OtherShader, short(shader), 1);
		}
	}
	tally.good(Part::Sway, list(vrm, "/secondaryAnimation/boneGroups").len());
	tally.good(Part::Expressions, list(vrm, "/blendShapeMaster/blendShapeGroups").len());
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn row(f: &Fidelity, part: Part) -> &Row {
		f.rows
			.iter()
			.find(|r| r.part == part)
			.unwrap_or_else(|| panic!("{part:?} in {f:?}"))
	}

	fn note(grade: Grade, why: Why, count: usize, names: &[&str]) -> Note {
		Note {
			grade,
			why,
			count,
			names: names.iter().map(ToString::to_string).collect(),
		}
	}

	#[test]
	fn an_unavatar_tells_what_is_kept_and_what_is_not() {
		let toon = |shader: &str, family: &str| json!({"extras": {"UN_avatar_material": {"sourceShader": shader, "family": family}}});
		let ma = |kind: &str| json!({"shortType": kind, "enabled": true});
		let puppet = |kind: Value| json!({"shortType": "VRCExpressionsMenuControl", "fields": {"Control": {"type": kind}}});
		let f = read(&json!({
			"materials": [toon("Hidden/lilToonOutline", "liltoon"), toon("Shop/Neon", "toon"), {"name": "plain"}, {"name": "for particles"}],
			"meshes": [{"primitives": [{"material": 0}, {"material": 1}, {"material": 2}]}],
			"extensions": {"UN_avatar": {
				"generator": "U.N. Avatar",
				"dynamics": [{}, {}],
				"nodeConstraints": [{"kind": "parent"}, {"kind": "unity_look_at"}, {"kind": "unity_scale"}, {"kind": "unity_spring"}],
				"contacts": [{"kind": "receiver"}, {"kind": "sender"}],
				"particles": [],
				"modularAvatar": {"components": [
					ma("ModularAvatarMergeArmature"), ma("ModularAvatarMeshCutter"), ma("ModularAvatarWorldFixedObject"),
					ma("ModularAvatarVRChatSettings"), {"shortType": "ModularAvatarFloorAdjuster", "enabled": false},
					puppet(json!("Toggle")), puppet(json!("FourAxisPuppet")), puppet(json!(201)),
				]},
				"leftOut": {"AudioSource": 3, "ModularAvatarMergeBlendTree": 1},
			}},
		}))
		.unwrap();
		assert!(!f.old_export);
		let materials = row(&f, Part::Materials);
		assert_eq!(
			(materials.good, &materials.notes[..]),
			(1, &[note(Grade::Near, Why::OtherShader, 2, &["Neon"])][..])
		);
		assert_eq!(row(&f, Part::Sway).good, 2);
		let constraints = row(&f, Part::Constraints);
		assert_eq!(
			(constraints.good, &constraints.notes[..]),
			(3, &[note(Grade::Lost, Why::Kind, 1, &["Spring"])][..])
		);
		assert_eq!(row(&f, Part::Contacts).count(Grade::Lost), 1);
		assert_eq!(row(&f, Part::Menu).notes, [note(Grade::Lost, Why::TwoAxes, 2, &[])]);
		let modular = row(&f, Part::ModularAvatar);
		let want = [
			note(Grade::Near, Why::Still, 1, &["Mesh Cutter"]),
			note(Grade::Lost, Why::Kind, 2, &["Merge Blend Tree", "World Fixed Object"]),
		];
		assert_eq!((modular.good, &modular.notes[..]), (1, &want[..]));
		assert_eq!(row(&f, Part::Other).notes, [note(Grade::Lost, Why::Kind, 3, &["Audio Source"])]);
		assert!(f.rows.iter().all(|r| r.part != Part::Particles), "nothing to say about particles");
	}

	#[test]
	fn an_export_without_particles_is_an_old_one() {
		assert!(read(&json!({"extensions": {"UN_avatar": {}}})).unwrap().old_export);
	}

	#[test]
	fn particles_name_their_largest_difference() {
		let with = |system: Value, look: Value, mode: i64, mesh: &str| {
			let v = json!({"enabled": true, "system": system, "renderer": {"m_RenderMode": mode}, "mesh": mesh, "materials": [look]});
			particle(&v).map(|(grade, why, name)| (grade, why, name.to_string()))
		};
		let plain = json!({"shader": "Particles/Standard Unlit"});
		assert_eq!(with(json!({"ShapeModule": {"type": 0}}), plain.clone(), 0, ""), None);
		assert_eq!(
			with(json!({"CollisionModule": {"enabled": 1}}), plain.clone(), 4, "Quad")
				.unwrap()
				.1,
			Why::ParticleCollides
		);
		assert_eq!(with(json!({"CollisionModule": {"enabled": 0}}), plain.clone(), 4, "Quad"), None);
		assert_eq!(
			with(json!({"CollisionModule": {}, "ShapeModule": {"type": 14.0}}), plain, 0, "")
				.unwrap()
				.1,
			Why::ParticleFromMesh
		);
		let own = with(json!({}), json!({"shader": "Assets/Someone/Shader/Cyber.shader"}), 0, "").unwrap();
		assert_eq!(own, (Grade::Near, Why::ParticleShader, "Cyber".to_string()));
	}

	#[test]
	fn vrm_files_of_both_versions_are_read() {
		let f = read(&json!({
			"asset": {"generator": "VRoid Studio"},
			"materials": [{"extensions": {"VRMC_materials_mtoon": {}}}, {}],
			"nodes": [{"extensions": {"VRMC_node_constraint": {"constraint": {"roll": {}}}}}, {}],
			"extensions": {"VRMC_vrm": {"expressions": {"preset": {"happy": {}}, "custom": {"wink": {}}}}, "VRMC_springBone": {"springs": [{}]}},
		}))
		.unwrap();
		assert_eq!(f.made_by, "VRoid Studio");
		assert_eq!(row(&f, Part::Materials).notes, [note(Grade::Near, Why::Realistic, 1, &[])]);
		assert_eq!(
			(
				row(&f, Part::Sway).good,
				row(&f, Part::Constraints).good,
				row(&f, Part::Expressions).good
			),
			(1, 1, 2)
		);

		let f = read(&json!({"extensions": {"VRM": {
			"materialProperties": [{"shader": "VRM/MToon"}, {"shader": "VRM_USE_GLTFSHADER"}, {"shader": "Shop/Glass"}],
			"secondaryAnimation": {"boneGroups": [{}, {}]}, "blendShapeMaster": {"blendShapeGroups": [{}]},
		}}}))
		.unwrap();
		assert_eq!(
			(
				row(&f, Part::Materials).good,
				row(&f, Part::Materials).count(Grade::Near),
				row(&f, Part::Sway).good
			),
			(1, 2, 2)
		);
		assert_eq!(read(&json!({"asset": {}})), None);
	}
}
