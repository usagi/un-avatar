//! Particle systems, in the words that Unity saves them with.
//!
//! The settings are carried over whole, so that a file need not be written again when more of them come to be drawn.
//! A value that Unity keeps as a curve or a gradient becomes one number or color, `{"curve": [...]}` with samples
//! over its whole length, or `{"between": [a, b]}` when each particle picks its own.

use serde_json::{Map, Value, json};

use crate::animator::Curve;
use crate::package::Library;
use crate::payload::node_id;
use crate::scene::{Component, Scene};
use crate::yaml::{self, Yaml};

/// How many steps a curve is divided into.
const STEPS: usize = 64;

const RENDERER: &[&str] = &[
	"m_RenderMode",
	"m_SortMode",
	"m_SortingOrder",
	"m_SortingFudge",
	"m_MinParticleSize",
	"m_MaxParticleSize",
	"m_CameraVelocityScale",
	"m_VelocityScale",
	"m_LengthScale",
	"m_NormalDirection",
	"m_RenderAlignment",
	"m_Pivot",
	"m_Flip",
	"m_ApplyActiveColorSpace",
	"m_AllowRoll",
];

/// Shaders and meshes that come with Unity itself.
const SHADERS: &[(i64, &str)] = &[
	(200, "Legacy Shaders/Particles/Additive"),
	(201, "Legacy Shaders/Particles/~Additive-Multiply"),
	(202, "Legacy Shaders/Particles/Additive (Soft)"),
	(203, "Legacy Shaders/Particles/Alpha Blended"),
	(205, "Legacy Shaders/Particles/Multiply"),
	(206, "Legacy Shaders/Particles/Multiply (Double)"),
	(207, "Legacy Shaders/Particles/Alpha Blended Premultiply"),
	(208, "Legacy Shaders/Particles/VertexLit Blended"),
	(209, "Legacy Shaders/Particles/Anim Alpha Blended"),
	(210, "Particles/Standard Surface"),
	(211, "Particles/Standard Unlit"),
	(10720, "Mobile/Particles/Additive"),
	(10721, "Mobile/Particles/Alpha Blended"),
	(10722, "Mobile/Particles/VertexLit Blended"),
	(10723, "Mobile/Particles/Multiply"),
	(10750, "Unlit/Transparent"),
	(10751, "Unlit/Transparent Cutout"),
	(10752, "Unlit/Texture"),
	(10753, "Sprites/Default"),
	(10755, "Unlit/Color"),
	(10760, "UI/Unlit/Transparent"),
];
const MESHES: &[(i64, &str)] = &[
	(10202, "Cube"),
	(10206, "Cylinder"),
	(10207, "Sphere"),
	(10208, "Capsule"),
	(10209, "Plane"),
	(10210, "Quad"),
];

fn name(list: &[(i64, &'static str)], reference: &Yaml) -> &'static str {
	let id = reference.get("fileID").i64();
	list.iter().find(|n| Some(n.0) == id).map_or("", |n| n.1)
}

fn sampled<T>(at: impl Fn(f32) -> T) -> Vec<T> {
	(0..=STEPS).map(|i| at(i as f32 / STEPS as f32)).collect()
}

fn curve(v: &Yaml) -> Value {
	let number = |key: &str| v.get(key).f32().unwrap_or(0.0);
	let moving = |key: &str| {
		let c = Curve::read(v.get(key));
		json!({ "curve": sampled(|t| c.at(t) * number("scalar")) })
	};
	match v.get("minMaxState").i64() {
		Some(1) => moving("maxCurve"),
		Some(2) => json!({ "between": [moving("minCurve"), moving("maxCurve")] }),
		Some(3) => json!({ "between": [number("minScalar"), number("scalar")] }),
		_ => json!(number("scalar")),
	}
}

fn color(v: &Yaml) -> [f32; 4] {
	v.floats(["r", "g", "b", "a"]).unwrap_or([1.0; 4])
}

/// The colors and the opacities of a gradient have their own places.
fn along(v: &Yaml, at: f32) -> [f32; 4] {
	let step = v.get("m_Mode").i64() == Some(1);
	let part = |count: &str, time: char| {
		let count = v.get(count).i64().unwrap_or(0).clamp(0, 8);
		let key = |i: i64| {
			(
				v.get(&format!("{time}time{i}")).f32().unwrap_or(0.0) / 65535.0,
				color(v.get(&format!("key{i}"))),
			)
		};
		let keys = (0..count).map(key).collect::<Vec<_>>();
		let next = keys.partition_point(|k| k.0 < at);
		match (next.checked_sub(1).map(|i| keys[i]), keys.get(next)) {
			(Some(_), Some(b)) if step => b.1,
			(Some(a), Some(b)) => {
				let t = (at - a.0) / (b.0 - a.0).max(1e-6);
				std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * t)
			}
			(Some(k), None) => k.1,
			(None, Some(k)) => k.1,
			(None, None) => [1.0; 4],
		}
	};
	let [r, g, b, _] = part("m_NumColorKeys", 'c');
	[r, g, b, part("m_NumAlphaKeys", 'a')[3]]
}

fn gradient(v: &Yaml) -> Value {
	let moving = |key: &str| json!({ "curve": sampled(|t| along(v.get(key), t)) });
	match v.get("minMaxState").i64() {
		Some(1) => moving("maxGradient"),
		Some(2) => json!({ "between": [color(v.get("minColor")), color(v.get("maxColor"))] }),
		Some(3) => json!({ "between": [moving("minGradient"), moving("maxGradient")] }),
		Some(4) => json!({ "any": moving("maxGradient") }),
		_ => json!(color(v.get("maxColor"))),
	}
}

fn settings(scene: &Scene, of: &Component, v: &Yaml) -> Value {
	match v {
		Yaml::Null => Value::Null,
		Yaml::Text(t) => t.parse::<f64>().map_or_else(|_| json!(t), |n| json!(n)),
		Yaml::List(l) => l.iter().map(|v| settings(scene, of, v)).collect(),
		Yaml::Map(_) if v.has("minMaxState") => {
			if v.has("maxGradient") {
				gradient(v)
			} else {
				curve(v)
			}
		}
		Yaml::Map(_) if v.has("fileID") => scene.node(of, v).map_or(Value::Null, |n| json!(node_id(scene, n))),
		Yaml::Map(m) => {
			// What is not in use would only make the file longer.
			let used = |v: &Yaml| !v.has("enabled") || v.get("enabled").flag();
			let kept = m.iter().filter(|(k, v)| used(v) && k != "serializedVersion");
			Value::Object(kept.map(|(k, v)| (k.clone(), settings(scene, of, v))).collect())
		}
	}
}

/// What the shader makes of the picture. `None` when the material is not there.
fn look(library: &Library, guid: &str, index: &mut dyn FnMut(&str) -> usize) -> Option<Value> {
	let mut chain = Vec::new();
	let mut at = guid.to_string();
	while chain.len() < 8 {
		let text = library.text(&at)?;
		let doc = yaml::documents(&text).into_iter().find(|d| d.class == 21)?;
		let parent = doc.body.get("m_Parent").get("guid").text().to_string();
		chain.push(doc.body);
		if parent.is_empty() {
			break;
		}
		at = parent;
	}
	let shader = chain.last()?.get("m_Shader");
	let mut out = Map::new();
	out.insert("material".into(), json!(index(guid)));
	let known = library.assets.get(shader.get("guid").text()).map(|a| a.path.as_str());
	out.insert("shader".into(), json!(known.unwrap_or(name(SHADERS, shader))));
	// A variant only holds what differs from its parent.
	for m in chain.iter().rev() {
		if let Some(q) = m.get("m_CustomRenderQueue").i64().filter(|q| *q >= 0) {
			out.insert("queue".into(), json!(q));
		}
		let saved = m.get("m_SavedProperties");
		let each = |key: &str| saved.get(key).items().iter().flat_map(Yaml::entries).collect::<Vec<_>>();
		for (k, v) in each("m_Floats").into_iter().chain(each("m_Ints")) {
			if let (true, Some(v)) = (is_look(k), v.f32()) {
				out.insert(k.clone(), json!(v));
			}
		}
		for (k, v) in each("m_Colors").into_iter().filter(|(k, _)| is_look(k)) {
			out.insert(k.clone(), json!(color(v)));
		}
		for (_, v) in each("m_TexEnvs").into_iter().filter(|(k, _)| k == "_MainTex") {
			let part = |key: &str, or| v.get(key).floats(["x", "y"]).unwrap_or(or);
			let ([w, h], [x, y]) = (part("m_Scale", [1.0; 2]), part("m_Offset", [0.0; 2]));
			out.insert("tiling".into(), json!([w, h, x, y]));
		}
	}
	Some(Value::Object(out))
}

fn is_look(property: &str) -> bool {
	matches!(
		property,
		"_Color"
			| "_TintColor"
			| "_EmissionColor"
			| "_EmissionEnabled"
			| "_UseEmission"
			| "_Mode"
			| "_ColorMode"
			| "_SrcBlend"
			| "_DstBlend"
			| "_BlendOp"
			| "_Cutoff"
			| "_Cull"
			| "_ZWrite"
			| "_FlipbookMode"
			| "_DistortionEnabled"
			| "_SoftParticlesEnabled"
	)
}

pub fn is_particles(c: &Component) -> bool {
	c.kind == "ParticleSystem"
}

fn renderer_of<'a>(scene: &'a Scene, c: &Component) -> Option<&'a Component> {
	let mut near = scene.nodes[c.node].components.iter().map(|c| &scene.components[*c]);
	near.find(|c| c.kind == "ParticleSystemRenderer")
}

/// The materials that particles are drawn with, and the nodes they belong to.
pub fn materials(scene: &Scene) -> Vec<(usize, String)> {
	let mut out = Vec::new();
	for c in scene.components.iter().filter(|c| is_particles(c)) {
		let used = renderer_of(scene, c).into_iter().flat_map(crate::dress::materials_of).flatten();
		out.extend(used.map(|g| (c.node, g.to_string())));
	}
	out
}

pub fn read(library: &Library, scene: &Scene, index: &mut dyn FnMut(&str) -> usize) -> Vec<Value> {
	let mut out = Vec::new();
	for c in scene.components.iter().filter(|c| is_particles(c)) {
		let Some(r) = renderer_of(scene, c) else { continue };
		let mut system = settings(scene, c, &c.body);
		if let Value::Object(m) = &mut system {
			m.retain(|k, _| !k.starts_with("m_"));
		}
		let mut drawn = Map::new();
		for key in RENDERER.iter().filter(|k| r.body.has(k)) {
			drawn.insert((*key).into(), settings(scene, r, r.body.get(key)));
		}
		let looks = crate::dress::materials_of(r).map(|m| m.and_then(|m| look(library, m, index)));
		out.push(json!({
			"nodeId": node_id(scene, c.node),
			"path": scene.path(c.node),
			"enabled": r.enabled(),
			"system": system,
			"renderer": drawn,
			"materials": looks.collect::<Vec<_>>(),
			"mesh": name(MESHES, r.body.get("m_Mesh")),
		}));
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn values_keep_the_way_they_are_chosen() {
		let read = |s: &str| yaml::parse(s);
		let one = "minMaxState: 0\nscalar: 3\nminScalar: 1\n";
		assert_eq!(curve(&read(one)), json!(3.0));
		assert_eq!(curve(&read(&one.replace("State: 0", "State: 3"))), json!({ "between": [1.0, 3.0] }));
		let keys = "maxCurve:\n  m_Curve:\n  - time: 0\n    value: 0\n    inSlope: 1\n    outSlope: 1\n  - time: 1\n    value: 1\n    inSlope: 1\n    outSlope: 1\n";
		let moving = curve(&read(&format!("{}{keys}", one.replace("State: 0", "State: 1"))));
		let samples = moving["curve"].as_array().unwrap();
		assert_eq!(samples.len(), STEPS + 1);
		assert!((samples[STEPS / 2].as_f64().unwrap() - 1.5).abs() < 1e-5);
	}

	#[test]
	fn opacity_has_its_own_places_in_a_gradient() {
		let g = yaml::parse(
			"key0: {r: 1, g: 0, b: 0, a: 0}\nkey1: {r: 0, g: 0, b: 1, a: 1}\nkey2: {r: 0, g: 0, b: 0, a: 0}\nctime0: 0\nctime1: 65535\natime0: 0\natime1: 16384\natime2: 65535\nm_Mode: 0\nm_NumColorKeys: 2\nm_NumAlphaKeys: 3\n",
		);
		let [r, _, b, a] = along(&g, 0.25);
		assert!((r - 0.75).abs() < 1e-3 && (b - 0.25).abs() < 1e-3 && (a - 1.0).abs() < 1e-3);
		assert_eq!(along(&g, 1.0)[3], 0.0);
	}
}
