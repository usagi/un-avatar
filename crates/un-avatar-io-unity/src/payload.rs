//! What `.unavatar` says about an avatar besides its shape: sway, constraints, contacts, and outfits.

use std::collections::{BTreeMap, HashMap};

use glam::{Quat, Vec3};
use serde_json::{Value, json};

use crate::package::Library;
use crate::prefab::Prefabs;
use crate::scene::{Component, Scene, euler, quat};
use crate::yaml::Yaml;

const DYNAMICS: &str = "2a2c05204084d904aa4945ccff20d8e5";
const CONTACTS: &str = "80f1b8067b0760e4bb45023bc2e9de66";
pub const DESCRIPTOR: &str = "67cc4cb7839cd3741b63733d5adf0442";
const PHYS_BONE: i64 = 1661641543;
const PHYS_BONE_COLLIDER: i64 = -1631200402;
const VRC_CONSTRAINTS: &str = "58e2f01a24261a14cb82e6d3399e8b16";
const VRC_CONSTRAINT_KINDS: [(i64, &str); 6] = [
	(1116338486, "position"),
	(1788371120, "rotation"),
	(41250163, "scale"),
	(575728033, "parent"),
	(-926596935, "aim"),
	(-372946275, "look_at"),
];
const CONTACT_SENDER: i64 = -802764141;
const CONTACT_RECEIVER: i64 = -1450912254;

/// Modular Avatar scripts: GUID, name, and how much of it the app can do.
const MODULAR_AVATAR: &[(&str, &str, &str)] = &[
	("2df373bf91cf30b4bbd495e11cb1a2ec", "ModularAvatarMergeArmature", "approximate"),
	("6fd7cab7d93b403280f2f9da978d8a4f", "ModularAvatarBlendshapeSync", "approximate"),
	("560fdafd46c74b2db6422fdf0e7f2363", "ModularAvatarMeshSettings", "approximate"),
	("42581d8044b64899834d3d515ab3a144", "ModularAvatarBoneProxy", "resolver"),
];
/// Those that `reactive` and `animator` turn into layers and menus.
const BAKED: &[(&str, &str)] = &[
	("2db441f589c3407bb6fb5f02ff8ab541", "ModularAvatarShapeChanger"),
	("a162bb8ec7e24a5abcf457887f1df3fa", "ModularAvatarObjectToggle"),
	("0adf335711644e34b6c635e94ae61fa7", "ModularAvatarMaterialSetter"),
	("3b29d45007c5493d926d2cd45a489529", "ModularAvatarMenuItem"),
	("97e46a47dd8a425eb4ce9411defe313d", "ModularAvatarMenuGroup"),
	("7ef83cb0c23d4d7c9d41021e544a1978", "ModularAvatarMenuInstaller"),
	("71a96d4ea0c344f39e277d82035bf9bd", "ModularAvatarParameters"),
	("1bb122659f724ebf85fe095ac02dc339", "ModularAvatarMergeAnimator"),
];
/// Those that would change how an outfit looks, and that nothing here handles yet.
const NOT_YET: &[(&str, &str)] = &[
	("b259b73280ead4e4fbbdafc5e29175d1", "ModularAvatarMaterialSwap"),
	("762726b8618cac7419e39bdc2b572b3d", "ModularAvatarMeshCutter"),
	("7e949680c0864ee7b441d9b2c93b890b", "ModularAvatarReplaceObject"),
	("09a660aa9d4e47d992adcac5a05dd808", "ModularAvatarScaleAdjuster"),
	("229dd561ca024a6588e388160921a70f", "ModularAvatarMergeBlendTree"),
	("ba18e6eae93342fd8774b3f3f132928a", "ModularAvatarFloorAdjuster"),
	("dc5f8bfae24244aeaedcd6c2bb7264f9", "ModularAvatarRemoveVertexColor"),
];

pub fn is_modular(c: &Component, name: &str) -> bool {
	let known = MODULAR_AVATAR.iter().map(|m| (m.0, m.1)).chain(BAKED.iter().copied());
	let guid = known.into_iter().find(|m| m.1 == name).map(|m| m.0);
	guid.is_some() && c.script.as_ref().map(|s| s.0.as_str()) == guid
}

/// The script of a Modular Avatar component.
pub fn script(name: &str) -> (String, i64) {
	let guid = MODULAR_AVATAR.iter().find(|m| m.1 == name).map_or("", |m| m.0);
	(guid.to_string(), 11500000)
}

/// Whether a prefab says how to put itself on an avatar.
pub fn attaches(text: &str) -> bool {
	["ModularAvatarMergeArmature", "ModularAvatarBoneProxy"]
		.iter()
		.any(|n| text.contains(&script(n).0))
}

/// Unity parts that change what is seen or heard, and that nothing here handles.
const NOT_CARRIED: &[&str] = &["AudioSource", "Camera", "Cloth", "Light", "LineRenderer", "TrailRenderer"];

/// The parts in use that are left out, and how many there are.
pub fn left_out(scene: &Scene) -> BTreeMap<&'static str, usize> {
	let mut found = BTreeMap::new();
	for c in &scene.components {
		let script = c.script.as_ref();
		let modular = script.and_then(|s| NOT_YET.iter().find(|n| n.0 == s.0)).map(|n| n.1);
		let plain = || NOT_CARRIED.iter().copied().find(|n| *n == c.kind);
		if let Some(name) = modular.or_else(plain) {
			*found.entry(name).or_default() += 1;
		}
	}
	found
}

pub fn descriptor(scene: &Scene) -> Option<&Component> {
	scene.components.iter().find(|c| c.node == 0 && c.is(DESCRIPTOR, 542108242))
}

/// The node that a Modular Avatar reference stands for. Its path starts at the avatar.
pub fn resolve(scene: &Scene, r: &Yaml) -> Option<usize> {
	match r.get("referencePath").text() {
		"" => None,
		"$$$AVATAR_ROOT$$$" => Some(0),
		p => scene.find(0, p),
	}
}

/// The same, but the object itself comes first, since a path may be older.
pub fn object(scene: &Scene, c: &Component, r: &Yaml) -> Option<usize> {
	scene.node(c, r.get("targetObject")).or_else(|| resolve(scene, r))
}

/// 64-bit FNV-1a of the names from the root down, each with its place among siblings of the same name.
pub fn node_id(scene: &Scene, node: usize) -> String {
	let mut parts = Vec::new();
	let mut at = node;
	while let Some(p) = scene.nodes[at].parent {
		let name = &scene.nodes[at].name;
		let place = scene.nodes[p]
			.children
			.iter()
			.take_while(|c| **c != at)
			.filter(|c| scene.nodes[**c].name == *name)
			.count();
		parts.push(format!("{name}[{place}]"));
		at = p;
	}
	parts.push("$root[0]".into());
	parts.reverse();
	hash(&parts.join("/"))
}

fn hash(path: &str) -> String {
	let hash = path
		.bytes()
		.fold(14695981039346656037u64, |h, b| (h ^ u64::from(b)).wrapping_mul(1099511628211));
	format!("node_{hash:016x}")
}

pub fn target(scene: &Scene, node: usize) -> Value {
	json!({ "nodeId": node_id(scene, node), "path": scene.path(node), "name": scene.nodes[node].name })
}

struct Ids(HashMap<String, usize>);

impl Ids {
	fn next(&mut self, id: String) -> String {
		let n = self.0.entry(id.clone()).or_insert(0);
		*n += 1;
		if *n == 1 { id } else { format!("{id}:{n}") }
	}
}

fn vec3(v: &Yaml) -> [f32; 3] {
	v.floats(["x", "y", "z"]).unwrap_or_default()
}
fn pick(v: &Yaml, names: &[&str]) -> String {
	let i = v.i64().unwrap_or(0);
	usize::try_from(i)
		.ok()
		.and_then(|i| names.get(i))
		.map_or_else(|| i.to_string(), ToString::to_string)
}
fn number(b: &Yaml, key: &str) -> f32 {
	b.get(key).f32().filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn curve(v: &Yaml) -> Value {
	if *v == Yaml::Null {
		return Value::Null;
	}
	let keys = v
		.get("m_Curve")
		.items()
		.iter()
		.map(|k| json!({ "time": number(k, "time"), "value": number(k, "value"), "inTangent": number(k, "inSlope"), "outTangent": number(k, "outSlope") }))
		.collect::<Vec<_>>();
	json!({ "keyCount": keys.len(), "keys": keys })
}

/// `hidden` nodes are never shown, whatever is worn or chosen.
pub fn dynamics(scene: &Scene, hidden: &dyn Fn(usize) -> bool) -> Vec<Value> {
	let mut ids = Ids(HashMap::new());
	let mut out = Vec::new();
	for c in scene.components.iter().filter(|c| c.is(DYNAMICS, PHYS_BONE)) {
		let b = &c.body;
		let root = scene.node(c, b.get("rootTransform")).unwrap_or(c.node);
		let mut p = serde_json::Map::new();
		for k in [
			"pull",
			"spring",
			"stiffness",
			"gravity",
			"gravityFalloff",
			"immobile",
			"radius",
			"maxStretch",
			"maxAngleX",
			"maxAngleZ",
			"maxSquish",
			"stretchMotion",
		] {
			p.insert(k.into(), json!(number(b, k)));
		}
		for k in [
			"pull",
			"spring",
			"stiffness",
			"gravity",
			"gravityFalloff",
			"immobile",
			"radius",
			"limitRotationX",
			"limitRotationY",
			"limitRotationZ",
			"maxAngleX",
			"maxAngleZ",
			"maxStretch",
			"maxSquish",
			"stretchMotion",
		] {
			let k = format!("{k}Curve");
			let v = curve(b.get(&k));
			p.insert(k, v);
		}
		for k in ["ignoreOtherPhysBones", "isAnimated"] {
			p.insert(k.into(), json!(b.get(k).flag()));
		}
		// Newer SDKs store these as "everyone, custom, no one".
		for k in ["allowCollision", "allowGrabbing", "allowPosing"] {
			p.insert(k.into(), json!(b.get(k).i64() == Some(1)));
		}
		p.insert("version".into(), json!(pick(b.get("version"), &["Version_1_0", "Version_1_1"])));
		p.insert(
			"integrationType".into(),
			json!(pick(b.get("integrationType"), &["Simplified", "Advanced"])),
		);
		p.insert("immobileType".into(), json!(pick(b.get("immobileType"), &["AllMotion", "World"])));
		let children = pick(b.get("multiChildType"), &["Ignore", "First", "Average"]);
		p.insert("multiChildType".into(), json!(children));
		p.insert(
			"limitType".into(),
			json!(pick(b.get("limitType"), &["None", "Angle", "Hinge", "Polar"])),
		);
		p.insert("limitRotation".into(), json!(vec3(b.get("limitRotation"))));
		p.insert("endpointPosition".into(), json!(vec3(b.get("endpointPosition"))));
		p.insert("parameter".into(), json!(b.get("parameter").text()));
		let colliders = b
			.get("colliders")
			.items()
			.iter()
			.filter_map(|r| scene.component(c, r))
			.filter(|c| c.is(DYNAMICS, PHYS_BONE_COLLIDER));
		p.insert("colliders".into(), colliders.map(|c| collider(scene, c)).collect());
		let stretches = ["maxStretch", "maxSquish", "stretchMotion"]
			.iter()
			.any(|k| number(b, k).abs() > 1e-6 || !b.get(&format!("{k}Curve")).get("m_Curve").items().is_empty());
		let mut group = json!({
			"id": ids.next(format!("physbone:{}", scene.path(c.node))),
			"name": scene.nodes[c.node].name,
			"source": "vrc_physbone",
			"enabled": c.enabled() && !hidden(c.node),
			"component": target(scene, c.node),
			"roots": [target(scene, root)],
			"ignoreTransforms": b.get("ignoreTransforms").items().iter().filter_map(|r| scene.node(c, r)).map(|n| target(scene, n)).collect::<Vec<_>>(),
			"multiChildType": children,
			"pull": number(b, "pull"),
			"spring": number(b, "spring"),
			"stiffness": number(b, "stiffness"),
			"drag": 0.4,
			"gravity": [0.0, -number(b, "gravity"), 0.0],
			"radius": number(b, "radius"),
			"sourceParams": p,
		});
		if stretches {
			group["writebackMode"] = json!("rotation_translation");
		}
		out.push(group);
	}
	out
}

fn collider(scene: &Scene, c: &Component) -> Value {
	let b = &c.body;
	json!({
		"component": target(scene, c.node),
		"root": target(scene, scene.node(c, b.get("rootTransform")).unwrap_or(c.node)),
		"shapeType": pick(b.get("shapeType"), &["Sphere", "Capsule", "Plane"]),
		"radius": number(b, "radius"),
		"height": number(b, "height"),
		"position": vec3(b.get("position")),
		"rotation": quat(b.get("rotation")).to_array(),
		"insideBounds": b.get("insideBounds").flag(),
		"bonesAsSphere": b.get("bonesAsSpheres").flag(),
	})
}

pub fn contacts(scene: &Scene) -> Vec<Value> {
	let mut ids = Ids(HashMap::new());
	let of = |c: &Component| {
		if c.is(CONTACTS, CONTACT_SENDER) {
			Some("sender")
		} else {
			c.is(CONTACTS, CONTACT_RECEIVER).then_some("receiver")
		}
	};
	let found = scene.components.iter().filter_map(|c| Some((c, of(c)?)));
	found
		.map(|(c, kind)| {
			let b = &c.body;
			json!({
				"id": ids.next(format!("contact:{}:{kind}", scene.path(c.node))),
				"source": format!("vrc_contact_{kind}"),
				"component": target(scene, c.node),
				"node": target(scene, scene.node(c, b.get("rootTransform")).unwrap_or(c.node)),
				"kind": kind,
				"parameter": b.get("parameter").text(),
				"collisionTags": b.get("collisionTags").items().iter().map(Yaml::text).filter(|t| !t.is_empty()).collect::<Vec<_>>(),
				"shape": pick(b.get("shapeType"), &["Sphere", "Capsule"]),
				"radius": number(b, "radius"),
				"height": number(b, "height"),
				"position": vec3(b.get("position")),
				"rotation": quat(b.get("rotation")).to_array(),
			})
		})
		.collect()
}

fn mirror(v: [f32; 3]) -> [f32; 3] {
	[-v[0], v[1], v[2]]
}

fn turn(v: [f32; 3]) -> [f32; 4] {
	let q = euler(v);
	[q.x, -q.y, -q.z, q.w]
}

/// What a constraint follows. A prefab that is never put in the scene stands still, which is how avatars fix things
/// to the world.
fn followed(scene: &Scene, library: &Library, c: &Component, from: &Yaml) -> Option<Value> {
	let outside = || {
		let name = Scene::root_name(&*Prefabs::new(library).open(from.get("guid").text()).ok()?)?;
		Some(json!({ "nodeId": hash(&format!("{name}[0]")), "path": name, "name": name }))
	};
	scene.node(c, from).map(|n| target(scene, n)).or_else(outside)
}

const WORLD_UP: [&str; 5] = ["scene_up", "object_up", "object_rotation_up", "vector", "none"];

/// One of VRChat's own constraints. All values are already in the coordinates of the app but for the offsets of the
/// sources, which are as Unity has them.
fn vrchat_constraint(scene: &Scene, library: &Library, c: &Component, kind: &str) -> Option<Value> {
	let b = &c.body;
	let frozen = b.get("FreezeToWorld").flag();
	if !c.enabled() || !b.get("IsActive").flag() {
		return None;
	}
	let list = b.get("Sources");
	let count = list.get("totalLength").i64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
	let first = (0..count.min(16)).map(|i| list.get(&format!("source{i}")));
	let sources = first
		.chain(list.get("overflowList").items())
		.filter_map(|s| {
			let node = followed(scene, library, c, s.get("SourceTransform"))?;
			let mut source = json!({ "node": node, "weight": number(s, "Weight") });
			if kind == "parent" {
				source["translationOffset"] = json!(vec3(s.get("ParentPositionOffset")));
				source["rotationOffset"] = json!(vec3(s.get("ParentRotationOffset")));
			}
			Some(source)
		})
		.collect::<Vec<_>>();
	if sources.is_empty() && !frozen {
		return None;
	}
	let axes = |part: &str| ["X", "Y", "Z"].map(|a| b.get(&format!("Affects{part}{a}")).flag());
	let moved = scene.node(c, b.get("TargetTransform")).unwrap_or(c.node);
	let mut v = json!({
		"kind": "vrchat",
		"source": format!("vrc_{kind}_constraint"),
		"target": target(scene, moved),
		"weight": number(b, "GlobalWeight"),
		"solveInLocalSpace": b.get("SolveInLocalSpace").flag(),
		"freezeToWorld": frozen,
		"sources": sources,
	});
	if matches!(kind, "position" | "parent") {
		v["positionAxes"] = json!(axes("Position"));
		v["positionAtRest"] = json!(mirror(vec3(b.get("PositionAtRest"))));
		v["positionOffset"] = json!(mirror(vec3(b.get("PositionOffset"))));
	}
	if kind == "scale" {
		v["scaleAxes"] = json!(axes("Scale"));
		v["scaleAtRest"] = json!(vec3(b.get("ScaleAtRest")));
		v["scaleOffset"] = json!(vec3(b.get("ScaleOffset")));
	}
	if !matches!(kind, "position" | "scale") {
		v["rotationAxes"] = json!(if kind == "look_at" { [true; 3] } else { axes("Rotation") });
		v["rotationAtRest"] = json!(turn(vec3(b.get("RotationAtRest"))));
		v["rotationOffset"] = json!(turn(vec3(b.get("RotationOffset"))));
	}
	let up_object = match kind {
		"aim" => {
			v["aim"] = json!({
				"aimVector": mirror(vec3(b.get("AimAxis"))),
				"upVector": mirror(vec3(b.get("UpAxis"))),
				"worldUpVector": mirror(vec3(b.get("WorldUpVector"))),
				"worldUpType": pick(b.get("WorldUp"), &WORLD_UP),
			});
			true
		}
		"look_at" => {
			let used = b.get("UseUpTransform").flag();
			v["aim"] = json!({
				"aimVector": [0.0, 0.0, 1.0],
				"upVector": [0.0, 1.0, 0.0],
				"worldUpVector": [0.0, 1.0, 0.0],
				"worldUpType": if used { "object_up" } else { "scene_up" },
			});
			// Rolls the other way round from Unity's own.
			let roll = Quat::from_rotation_z(number(b, "Roll").to_radians());
			v["rotationOffset"] = json!((roll * Quat::from_array(turn(vec3(b.get("RotationOffset"))))).to_array());
			used
		}
		_ => false,
	};
	if up_object && let Some(n) = scene.node(c, b.get("WorldUpTransform")) {
		v["worldUpObject"] = target(scene, n);
	}
	Some(v)
}

pub fn constraints(scene: &Scene, library: &Library) -> Vec<Value> {
	let mut ids = Ids(HashMap::new());
	let mut out = Vec::new();
	for c in &scene.components {
		if let Some((_, kind)) = VRC_CONSTRAINT_KINDS.iter().find(|(id, _)| c.is(VRC_CONSTRAINTS, *id)) {
			if let Some(mut v) = vrchat_constraint(scene, library, c, kind) {
				v["id"] = json!(ids.next(format!("vrc_constraint:{kind}:{}", scene.path(c.node))));
				out.push(v);
			}
			continue;
		}
		let kind = match c.kind.as_str() {
			"ParentConstraint" => "parent",
			"AimConstraint" => "aim",
			"RotationConstraint" => "rotation",
			"PositionConstraint" => "position",
			"ScaleConstraint" => "scale",
			"LookAtConstraint" => "look_at",
			_ => continue,
		};
		let b = &c.body;
		// The first name is how Unity itself spells it.
		let active = b.get("m_IsContraintActive").flag() || b.get("m_IsConstraintActive").flag() || b.get("m_Active").flag();
		if !c.enabled() || !active || number(b, "m_Weight") <= 0.0 {
			continue;
		}
		let mut sources = Vec::new();
		for (i, s) in b.get("m_Sources").items().iter().enumerate() {
			if number(s, "weight") <= 0.0 {
				continue;
			}
			let Some(node) = followed(scene, library, c, s.get("sourceTransform")) else {
				continue;
			};
			let mut source = json!({ "node": node, "weight": number(s, "weight") });
			if kind == "parent" {
				let nth = |key: &str| b.get(key).items().get(i).map_or([0.0; 3], vec3);
				source["translationOffset"] = json!(nth("m_TranslationOffsets"));
				source["rotationOffset"] = json!(nth("m_RotationOffsets"));
			}
			sources.push(source);
		}
		if sources.is_empty() {
			continue;
		}
		let mut v = json!({
			"id": ids.next(format!("unity_constraint:{kind}:{}", scene.path(c.node))),
			"kind": if kind == "parent" { kind.to_string() } else { format!("unity_{kind}") },
			"source": format!("unity_{kind}_constraint"),
			"target": target(scene, c.node),
			"weight": number(b, "m_Weight"),
			"sources": sources,
		});
		let mut axes = |name: &str, key: &str| {
			for a in ["X", "Y", "Z"] {
				v[format!("{name}{a}")] = json!(b.get(&format!("{key}{a}")).flag());
			}
		};
		match kind {
			"parent" => {
				axes("translate", "m_AffectTranslation");
				axes("rotate", "m_AffectRotation");
				v["translationAtRest"] = json!(vec3(b.get("m_TranslationAtRest")));
				v["rotationAtRest"] = json!(vec3(b.get("m_RotationAtRest")));
			}
			"position" => {
				axes("translate", "m_AffectTranslation");
				v["translationAtRest"] = json!(mirror(vec3(b.get("m_TranslationAtRest"))));
				v["translationOffset"] = json!(mirror(vec3(b.get("m_TranslationOffset"))));
			}
			"scale" => {
				axes("scale", "m_AffectScaling");
				v["scaleAtRest"] = json!(vec3(b.get("m_ScaleAtRest")));
				v["scaleOffset"] = json!(vec3(b.get("m_ScaleOffset")));
			}
			_ => {
				v["rotationAtRestQuaternion"] = json!(turn(vec3(b.get("m_RotationAtRest"))));
				v["rotationOffsetQuaternion"] = json!(turn(vec3(b.get("m_RotationOffset"))));
				if kind == "look_at" {
					v["roll"] = json!(number(b, "m_Roll"));
					v["useUpObject"] = json!(b.get("m_UseUpObject").flag());
				} else {
					let mut axes = |name: &str, key: &str| {
						for a in ["X", "Y", "Z"] {
							v[format!("{name}{a}")] = json!(b.get(&format!("{key}{a}")).flag());
						}
					};
					axes("rotate", "m_AffectRotation");
				}
				if kind == "aim" {
					for (name, key) in [
						("aimVector", "m_AimVector"),
						("upVector", "m_UpVector"),
						("worldUpVector", "m_WorldUpVector"),
					] {
						v[name] = json!(mirror(vec3(b.get(key))));
					}
					v["worldUpType"] = json!(pick(b.get("m_UpType"), &WORLD_UP));
				}
				if let Some(n) = scene.node(c, b.get("m_WorldUpObject")) {
					v["worldUpObject"] = target(scene, n);
				}
			}
		}
		out.push(v);
	}
	out
}

/// The mouth shapes and the blink that the avatar's VRChat settings name.
pub fn face(scene: &Scene, shapes: &dyn Fn(usize) -> Vec<String>) -> Value {
	let mut out = serde_json::Map::new();
	let Some(c) = descriptor(scene) else {
		return Value::Object(out);
	};
	let b = &c.body;
	let mut bind = |key: String, node: usize, shape: &str| {
		if shapes(node).iter().any(|s| s == shape) {
			out.insert(key, json!({ "path": scene.path(node), "shape": shape }));
		}
	};
	if let Some(mouth) = scene.node(c, b.get("VisemeSkinnedMesh")) {
		match b.get("lipSync").i64() {
			Some(2) => bind("mouthOpen".into(), mouth, b.get("MouthOpenBlendShapeName").text()),
			Some(3) => {
				// The first one is silence.
				for (i, v) in b.get("VisemeBlendShapes").items().iter().enumerate().skip(1) {
					bind(format!("viseme{i}"), mouth, v.text());
				}
			}
			_ => {}
		}
	}
	let eyes = b.get("customEyeLookSettings");
	if b.get("enableEyeLook").flag()
		&& eyes.get("eyelidType").i64() == Some(2)
		&& let Some(node) = scene.node(c, eyes.get("eyelidsSkinnedMesh"))
	{
		let blink = index_list(eyes.get("eyelidsBlendshapes"))
			.first()
			.and_then(|i| shapes(node).get(usize::try_from(*i).ok()?).cloned());
		if let Some(name) = blink {
			bind("blink".into(), node, &name);
		}
	}
	Value::Object(out)
}

/// Unity writes lists of whole numbers either one by one or as one little-endian hex string.
fn index_list(v: &Yaml) -> Vec<i32> {
	if let Yaml::List(l) = v {
		return l.iter().filter_map(|i| i.i64().map(|i| i as i32)).collect();
	}
	let bytes = |s: &str| {
		(0..4)
			.filter_map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok())
			.collect::<Vec<_>>()
	};
	let text = v.text().as_bytes().chunks(8).filter_map(|c| std::str::from_utf8(c).ok());
	text.filter_map(|s| Some(i32::from_le_bytes(bytes(s).try_into().ok()?))).collect()
}

/// Unity's `HumanBodyBones`, in its order.
pub const HUMAN_BONES: [&str; 55] = [
	"Hips",
	"LeftUpperLeg",
	"RightUpperLeg",
	"LeftLowerLeg",
	"RightLowerLeg",
	"LeftFoot",
	"RightFoot",
	"Spine",
	"Chest",
	"Neck",
	"Head",
	"LeftShoulder",
	"RightShoulder",
	"LeftUpperArm",
	"RightUpperArm",
	"LeftLowerArm",
	"RightLowerArm",
	"LeftHand",
	"RightHand",
	"LeftToes",
	"RightToes",
	"LeftEye",
	"RightEye",
	"Jaw",
	"LeftThumbProximal",
	"LeftThumbIntermediate",
	"LeftThumbDistal",
	"LeftIndexProximal",
	"LeftIndexIntermediate",
	"LeftIndexDistal",
	"LeftMiddleProximal",
	"LeftMiddleIntermediate",
	"LeftMiddleDistal",
	"LeftRingProximal",
	"LeftRingIntermediate",
	"LeftRingDistal",
	"LeftLittleProximal",
	"LeftLittleIntermediate",
	"LeftLittleDistal",
	"RightThumbProximal",
	"RightThumbIntermediate",
	"RightThumbDistal",
	"RightIndexProximal",
	"RightIndexIntermediate",
	"RightIndexDistal",
	"RightMiddleProximal",
	"RightMiddleIntermediate",
	"RightMiddleDistal",
	"RightRingProximal",
	"RightRingIntermediate",
	"RightRingDistal",
	"RightLittleProximal",
	"RightLittleIntermediate",
	"RightLittleDistal",
	"UpperChest",
];
/// `HumanBodyBones.LastBone`.
const NO_BONE: i64 = 55;

/// `bones` are the avatar's own, by Unity's numbers for them.
pub fn modular_avatar(scene: &Scene, bones: &dyn Fn(i64) -> Option<usize>, menus: Vec<Value>) -> Value {
	let mut out = Vec::new();
	let reference = |r: &Yaml| {
		json!({
			"referencePath": r.get("referencePath").text(),
			"targetObject": null,
			"resolvedTarget": resolve(scene, r).map(|n| target(scene, n)),
		})
	};
	for c in &scene.components {
		let Some((guid, _)) = &c.script else { continue };
		let Some((_, name, support)) = MODULAR_AVATAR.iter().find(|m| m.0 == guid) else {
			continue;
		};
		let b = &c.body;
		let (mut pairs_of, mut proxy) = (None, None);
		let fields = match *name {
			"ModularAvatarMergeArmature" => {
				let (prefix, suffix) = (b.get("prefix").text(), b.get("suffix").text());
				let mut pairs = Vec::new();
				if let Some(base) = resolve(scene, b.get("mergeTarget")) {
					match_bones(scene, c.node, base, prefix, suffix, &mut pairs);
				}
				pairs_of = Some(
					pairs
						.iter()
						.map(|(t, s)| json!({ "targetBone": target(scene, *t), "sourceBone": target(scene, *s) }))
						.collect::<Vec<_>>(),
				);
				json!({
					"mergeTarget": reference(b.get("mergeTarget")),
					"prefix": prefix,
					"suffix": suffix,
					"legacyLocked": b.get("legacyLocked").flag(),
					"LockMode": pick(b.get("LockMode"), &["Legacy", "NotLocked", "BaseToMerge", "BidirectionalExact"]),
					"mangleNames": b.get("mangleNames").flag(),
				})
			}
			"ModularAvatarBlendshapeSync" => {
				let pair = |v: &Yaml| {
					json!({
						"referenceMesh": reference(v.get("ReferenceMesh")),
						"blendshape": v.get("Blendshape").text(),
						"localBlendshape": v.get("LocalBlendshape").text(),
						"remapCurve": null,
					})
				};
				json!({ "Bindings": b.get("Bindings").items().iter().map(pair).collect::<Vec<_>>() })
			}
			"ModularAvatarBoneProxy" => {
				let modes = [
					"Unset",
					"AsChildAtRoot",
					"AsChildKeepWorldPose",
					"AsChildKeepRotation",
					"AsChildKeepPosition",
				];
				let path = b.get("subPath").text();
				let bone = b.get("boneReference").i64().unwrap_or(NO_BONE);
				proxy = Some(proxy_target(scene, b, bones));
				json!({
					"boneReference": bone,
					"subPath": path,
					"attachmentMode": pick(b.get("attachmentMode"), &modes),
					"matchScale": b.get("matchScale").flag(),
				})
			}
			_ => {
				let mode = ["Inherit", "Set", "DontSet", "SetOrInherit"];
				let (center, half) = (vec3(b.get("Bounds").get("m_Center")), vec3(b.get("Bounds").get("m_Extent")));
				json!({
					"InheritProbeAnchor": pick(b.get("InheritProbeAnchor"), &mode),
					"ProbeAnchor": reference(b.get("ProbeAnchor")),
					"InheritBounds": pick(b.get("InheritBounds"), &mode),
					"RootBone": reference(b.get("RootBone")),
					"Bounds": { "center": center, "extents": half, "size": half.map(|v| v * 2.0) },
				})
			}
		};
		let mut v = json!({
			"type": format!("nadena.dev.modular_avatar.core.{name}"),
			"shortType": name,
			"supportKind": support,
			"target": target(scene, c.node),
			"enabled": c.enabled(),
			"fields": fields,
		});
		if let Some(b) = pairs_of {
			v["boneMappings"] = json!(b);
		}
		if let Some(p) = proxy {
			v["resolvedTarget"] = json!(p.map(|n| target(scene, n)));
		}
		out.push(v);
	}
	out.extend(menus);
	json!({ "schemaVersion": "0.1-preview", "available": true, "componentCount": out.len(), "components": out })
}

/// The bone that a bone proxy puts its object on.
fn proxy_target(scene: &Scene, b: &Yaml, bones: &dyn Fn(i64) -> Option<usize>) -> Option<usize> {
	match (b.get("boneReference").i64().unwrap_or(NO_BONE), b.get("subPath").text()) {
		(NO_BONE, "$$AVATAR") => Some(0),
		(NO_BONE, "") => None,
		(NO_BONE, path) => scene.find(0, path),
		(bone, path) => bones(bone).and_then(|n| scene.find(n, path)),
	}
}

/// Everything that is put on a bone of the avatar, `(avatar, outfit)`.
pub fn attachments(scene: &Scene, bones: &dyn Fn(i64) -> Option<usize>) -> Vec<(usize, usize)> {
	let mut out = Vec::new();
	for c in &scene.components {
		let b = &c.body;
		if is_modular(c, "ModularAvatarMergeArmature")
			&& let Some(base) = resolve(scene, b.get("mergeTarget"))
		{
			match_bones(scene, c.node, base, b.get("prefix").text(), b.get("suffix").text(), &mut out);
		} else if is_modular(c, "ModularAvatarBoneProxy") {
			out.extend(proxy_target(scene, b, bones).map(|on| (on, c.node)));
		}
	}
	out
}

/// Pairs the outfit's bones with the avatar's bones of the same name, `(avatar, outfit)`.
fn match_bones(scene: &Scene, outfit: usize, base: usize, prefix: &str, suffix: &str, out: &mut Vec<(usize, usize)>) {
	for c in &scene.nodes[outfit].children {
		let name = scene.nodes[*c].name.strip_prefix(prefix).and_then(|n| n.strip_suffix(suffix));
		if let Some(b) = name.and_then(|n| scene.child(base, n)) {
			out.push((b, *c));
			match_bones(scene, *c, b, prefix, suffix, out);
		}
	}
}

pub fn gltf_vec(v: Vec3) -> [f32; 3] {
	[-v.x, v.y, v.z]
}
pub fn gltf_quat(q: Quat) -> [f32; 4] {
	[q.x, -q.y, -q.z, q.w]
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Each kind once, as VRCSDK 3.10.4 saves it.
	#[test]
	fn the_constraints_of_vrchat_are_read() {
		let mut library = Library::default();
		let prefab = include_bytes!("../tests/data/vrchat-constraints.prefab");
		library.bundle("six", "six.prefab".into(), String::new(), prefab);
		let mut scene = Scene::default();
		scene.add(&Prefabs::new(&library).open("six").unwrap(), None).unwrap();
		let all = constraints(&scene, &library);
		let of = |kind: &str| all.iter().find(|v| v["source"] == format!("vrc_{kind}_constraint")).unwrap();
		assert_eq!(all.len(), 6);
		for (kind, position, rotation, scale) in [
			("position", true, false, false),
			("rotation", false, true, false),
			("scale", false, false, true),
			("parent", true, true, false),
			("aim", false, true, false),
			("look_at", false, true, false),
		] {
			let v = of(kind);
			assert_eq!(v["kind"], "vrchat");
			assert!((v["weight"].as_f64().unwrap() - 0.4).abs() < 1e-6);
			let sources = v["sources"].as_array().unwrap();
			let names = sources
				.iter()
				.map(|s| (s["node"]["name"].as_str().unwrap(), s["weight"].as_f64().unwrap()));
			assert_eq!(names.collect::<Vec<_>>(), [("S1", 1.0), ("S2", 3.0)]);
			let axes = |key: &str, on: bool| assert_eq!(v[key], if on { json!([true, true, true]) } else { Value::Null }, "{kind}");
			axes("positionAxes", position);
			axes("rotationAxes", rotation);
			axes("scaleAxes", scale);
			assert_eq!(v["aim"].is_object(), matches!(kind, "aim" | "look_at"));
		}
		assert_eq!(of("position")["positionOffset"], json!([-0.01f32, 0.02f32, 0.03f32]));
		assert_eq!(of("scale")["scaleOffset"], json!([2.0, 3.0, 4.0]));
		assert_eq!(of("parent")["sources"][1]["rotationOffset"], json!([15.0, 25.0, 35.0]));
		assert_eq!(of("aim")["aim"]["worldUpType"], "scene_up");
		assert_eq!(of("rotation")["rotationAtRest"], json!(turn([10.0, 20.0, 30.0])));
	}
}
