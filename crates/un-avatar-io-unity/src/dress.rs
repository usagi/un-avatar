//! Puts an avatar and its outfits together and writes them as one `.unavatar`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use rayon::prelude::*;
use serde_json::{Map, Value, json};

use crate::{
	animator::{self, Animators},
	contents::Dressed,
	cube, fbx,
	material::{Material, Placed},
	mesh_asset,
	pace::Pace,
	package::Library,
	particles,
	payload::{self, gltf_quat, gltf_vec, node_id},
	reactive::{Reactions, Wear},
	scene::{Component, Scene},
	yaml::{self, Yaml},
};

pub type MeshKey = (String, i64);

/// One way to dress the avatar.
#[derive(Clone, Debug, Default)]
pub struct Set {
	pub name: String,
	/// Which outfits are worn, by their place in the list.
	pub outfits: Vec<usize>,
	/// Paths of the avatar's own objects that are taken off.
	pub hide: Vec<String>,
	/// Shapes of the avatar's own meshes that are set differently: path, name, and value up to 100.
	pub shapes: Vec<(String, String, f32)>,
	/// Parts of the outfits that are left out: the outfit, and the path below its root.
	pub off: Vec<(usize, String)>,
	/// Shapes of the avatar's own meshes that the outfits would set for a part that is left out.
	pub still: Vec<(String, String)>,
}

impl Set {
	/// What the file calls it, unless it is the first.
	pub fn id(&self) -> String {
		format!("dress:{}", self.name)
	}
}

/// What is on before anything reacts to it.
pub fn wear(scene: &Scene, roots: &[usize], set: &Set, reactions: &Reactions) -> Wear {
	let outfit_of = |node: usize| roots.partition_point(|r| *r <= node).checked_sub(1);
	let present = (0..scene.nodes.len()).map(|n| outfit_of(n).is_none_or(|o| set.outfits.contains(&o)));
	let present = present.collect::<Vec<_>>();
	let mut shown = scene.nodes.iter().map(|n| n.active).collect::<Vec<_>>();
	// A part that is there but not drawn looks the same as one that is off.
	for c in scene.components.iter().filter(|c| is_drawn(c) && !c.enabled()) {
		shown[c.node] &= !scene.nodes[c.node].children.is_empty();
	}
	for (o, r) in roots.iter().enumerate() {
		shown[*r] = set.outfits.contains(&o);
	}
	for n in set.hide.iter().filter_map(|p| scene.find(0, p)) {
		shown[n] = false;
	}
	let off = set
		.off
		.iter()
		.filter_map(|(o, path)| scene.find(*roots.get(*o)?, path))
		.collect::<Vec<_>>();
	off.iter().for_each(|n| shown[*n] = false);
	let mut still = HashSet::new();
	for key in set
		.still
		.iter()
		.filter_map(|(path, name)| Some((scene.find(0, path)?, name.clone())))
	{
		still.extend(reactions.follow.get(&key).into_iter().flatten().cloned());
		still.insert(key);
	}
	Wear {
		shown,
		present,
		off,
		still,
	}
}

/// Builds the file from an avatar prefab and outfit prefabs. The first of `sets` is the plain one that the others
/// start from. Returns what had to be left out.
pub fn build(library: &mut Library, avatar: &str, outfits: &[&str], sets: &[Set], out: &Path) -> Result<Vec<String>, String> {
	build_with_materials(library, avatar, outfits, sets, out, OutfitMaterials::Prefab)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OutfitMaterials {
	Prefab,
	/// Recover stale prefab overrides from the original FBX and the selected colorway.
	MatchSource,
}

pub fn build_with_materials(
	library: &mut Library,
	avatar: &str,
	outfits: &[&str],
	sets: &[Set],
	out: &Path,
	mode: OutfitMaterials,
) -> Result<Vec<String>, String> {
	let first = sets.first().ok_or("there is nothing to wear")?;
	let mut notes = Vec::new();
	let Dressed { mut scene, base, roots } = Dressed::new(library, avatar, outfits)?;
	// Outfits come one after another, so the last root before a node is the one it belongs to.
	let outfit_of = |node: usize| roots.partition_point(|r| *r <= node).checked_sub(1);
	let left_out = payload::left_out(&scene);
	notes.extend(
		left_out
			.iter()
			.map(|(name, count)| format!("{name} is not supported yet ({count})")),
	);
	let mut reactions = Reactions::read(library, &scene);
	let wears = sets.iter().map(|s| wear(&scene, &roots, s, &reactions)).collect::<Vec<_>>();
	let animated = animator::switched(library, &scene);
	let looks = wears.iter().map(|w| reactions.start(w)).collect::<Vec<_>>();
	let source_name = scene.nodes[0].name.clone();
	scene.nodes[0].name = format!("{source_name} (UNAvatar Export)");
	scene.nodes[0].translation = Vec3::ZERO;
	let cuts = reactions.take_cuts(&scene, &wears, &animated);
	let reactions = reactions;

	let meshes = load_meshes(library, &scene, &mut notes);
	library.pace.check()?;
	if mode == OutfitMaterials::MatchSource {
		let mut palette = HashMap::new();
		for (guid, asset) in &library.assets {
			if let Some(path) = asset.path.strip_suffix(".mat") {
				palette.entry(path).and_modify(|v| *v = None).or_insert(Some(guid.as_str()));
			}
		}
		for i in 0..scene.components.len() {
			let c = &scene.components[i];
			if !is_drawn(c) || outfit_of(c.node).is_none() {
				continue;
			}
			let Some(mesh) = mesh_of(&scene, c).and_then(|key| meshes.get(&key)) else {
				continue;
			};
			let slots = c.body.get("m_Materials").items();
			let Some(paths) = materials_of(c)
				.map(|g| Some(library.assets.get(g?)?.path.as_str()))
				.collect::<Option<Vec<_>>>()
			else {
				continue;
			};
			let Some(ids) = match_palette(&paths, &mesh.source_materials, &palette) else {
				continue;
			};
			let mut fixed = slots.to_vec();
			for (slot, guid) in fixed.iter_mut().zip(ids) {
				slot.put("guid", &Yaml::Text(guid.to_owned()));
			}
			if fixed != slots {
				notes.push(format!("FBX slots {}: {:?}", mesh.name, mesh.source_materials));
				scene.components[i].body.put("m_Materials", &Yaml::List(fixed));
			}
		}
	}
	let mut materials = HashMap::new();
	let mut plain = 0;
	let switched = animator::materials(library, &scene);
	let drawn = scene.components.iter().filter(|c| is_drawn(c)).flat_map(materials_of).flatten();
	let sparks = particles::materials(&scene);
	let later = switched.iter().chain(&reactions.materials).chain(sparks.iter().map(|s| &s.1));
	let later = later.map(String::as_str);
	for (guid, now) in drawn.map(|g| (g, true)).chain(later.filter(|g| !g.is_empty()).map(|g| (g, false))) {
		if !materials.contains_key(guid) {
			let m = Material::read(library, guid);
			if let Err(e) = &m {
				notes.push(e.clone());
			}
			plain += usize::from(now && m.as_ref().is_ok_and(|m| !m.known));
			materials.insert(guid.to_string(), m.ok());
		}
	}
	if plain > 0 {
		notes.push(format!(
			"{plain} materials use a shader that is not lilToon, so they are drawn plainly"
		));
	}
	let images = materials
		.values()
		.flatten()
		.flat_map(Material::textures)
		.map(str::to_string)
		.collect::<HashSet<_>>();
	library.load(&images).map_err(|e| e.to_string())?;
	library.pace.stage(PAINTED, images.len() as u64);

	let mut w = Writer {
		library,
		notes,
		bin: Vec::new(),
		views: vec![],
		accessors: vec![],
		images: vec![],
		textures: vec![],
		samplers: vec![],
		materials: vec![],
		assets: vec![],
		placed: HashMap::new(),
		looks: materials,
		material_index: HashMap::new(),
		images_of: Vec::new(),
	};
	let mut nodes = Vec::new();
	for (i, n) in scene.nodes.iter().enumerate() {
		let mut v = json!({
			"name": n.name,
			"translation": gltf_vec(n.translation),
			"rotation": gltf_quat(n.rotation),
			"scale": n.scale.to_array(),
			"extras": { "UN_avatar_node": { "nodeId": node_id(&scene, i), "path": scene.path(i) } },
		});
		if !n.children.is_empty() {
			v["children"] = json!(n.children);
		}
		nodes.push(v);
	}
	let (mut gltf_meshes, mut skins, mut written) = (Vec::new(), Vec::new(), HashMap::new());
	let mut own = HashMap::new();
	let mut groups = vec![Group::default(); 1 + outfits.len()];
	let mut slots_of = HashMap::new();
	let mut visible = Vec::new();
	for c in scene.components.iter().filter(|c| is_drawn(c)) {
		let on = c.enabled() && looks[0].shown[c.node];
		visible.push(json!({ "op": "nodeEnabled", "path": scene.path(c.node), "visible": on }));
		let Some((key, mesh)) = mesh_of(&scene, c).and_then(|k| Some((k.clone(), meshes.get(&k)?))) else {
			continue;
		};
		let skinned = c.kind == "SkinnedMeshRenderer";
		let shared = written.entry((key, skinned)).or_insert_with(|| w.mesh(mesh, skinned)).clone();
		let slots = materials_of(c).map(|m| w.material(m)).collect::<Vec<_>>();
		let primitive = |indices: usize, material: usize| {
			let mut p = json!({ "attributes": shared.attributes, "indices": indices, "material": material, "mode": 4 });
			if !shared.targets.is_empty() {
				p["targets"] = json!(shared.targets);
			}
			p
		};
		let primitives = slots
			.iter()
			.enumerate()
			// Unity draws the last part of the mesh once more for each material there is no part for.
			.filter_map(|(i, m)| Some(primitive(*shared.indices.get(i).or(shared.indices.last())?, *m)))
			.collect::<Vec<_>>();
		w.library.pace.check()?;
		if primitives.is_empty() {
			continue;
		}
		let mut g = json!({ "name": mesh.name, "primitives": primitives });
		if !mesh.shapes.is_empty() && skinned {
			let set = c.body.get("m_BlendShapeWeights").items();
			let value = |i: usize| set.get(i).and_then(Yaml::f32).unwrap_or(0.0);
			for (i, s) in mesh.shapes.iter().enumerate() {
				own.insert((c.node, s.name.clone()), value(i));
			}
			g["weights"] = json!(
				(0..mesh.shapes.len())
					.map(|i| (value(i) / 100.0).clamp(0.0, 1.0))
					.collect::<Vec<_>>()
			);
			g["extras"] = json!({ "targetNames": mesh.shapes.iter().map(|s| &s.name).collect::<Vec<_>>() });
		}
		nodes[c.node]["mesh"] = json!(gltf_meshes.len());
		let group = &mut groups[outfit_of(c.node).map_or(0, |o| o + 1)];
		for (i, m) in slots.iter().enumerate() {
			group
				.primitives
				.push(json!({ "meshIndex": gltf_meshes.len(), "primitiveIndex": i }));
			group.materials.insert(*m);
		}
		slots_of.insert(c.node, slots);
		gltf_meshes.push(g);
		if skinned {
			match w.skin(&scene, c, mesh, &shared.used) {
				Some(skin) => {
					nodes[c.node]["skin"] = json!(skins.len());
					skins.push(skin);
				}
				None => w.notes.push(format!("{}: its bones do not fit its mesh", scene.path(c.node))),
			}
		}
	}
	// A shape that follows another one starts where that one is.
	let followers = reactions.follow.values().flatten().collect::<HashSet<_>>();
	let led = reactions.follow.iter().filter(|(k, _)| !followers.contains(k));
	let led = led.filter_map(|(k, all)| Some((*own.get(k)?, all))).collect::<Vec<_>>();
	for (value, all) in led {
		for key in all {
			own.entry(key.clone()).and_modify(|v| *v = value);
		}
	}
	let own = own.into_iter().collect::<BTreeMap<_, _>>();
	for guid in &switched {
		let index = w.material(Some(guid));
		groups[0].materials.insert(index);
	}
	let extra = reactions
		.materials
		.iter()
		.map(|g| w.material(Some(g).filter(|g| !g.is_empty()).map(String::as_str)));
	let extra = extra.collect::<Vec<_>>();
	groups[0].materials.extend(&extra);

	for (node, guid) in &sparks {
		let index = w.material(Some(guid));
		groups[outfit_of(*node).map_or(0, |o| o + 1)].materials.insert(index);
	}
	let sparks = particles::read(w.library, &scene, &mut |guid| w.material_index[&Some(guid.to_string())]);

	w.library.pace.check()?;
	let mut notes = std::mem::take(&mut w.notes);
	let hidden = |n: usize| !scene.nodes[n].active && !reactions.switches(n) && !animated.contains(&n);
	let mut dynamics = payload::dynamics(&scene, &hidden);
	let node_of = (0..scene.nodes.len()).map(|n| (node_id(&scene, n), n)).collect::<HashMap<_, _>>();
	let mut sway = Vec::new();
	for d in &mut dynamics {
		let node = d["component"]["nodeId"].as_str().and_then(|n| node_of.get(n)).copied();
		if let Some(o) = node.and_then(outfit_of) {
			groups[o + 1].dynamics.push(d["id"].clone());
			if d["enabled"] == true {
				sway.push((o, d["id"].clone()));
			}
		}
	}

	let place = |n: usize| json!({ "nodeId": node_id(&scene, n), "path": scene.path(n) });
	let set_by_hand = sets.iter().map(|s| {
		let list = s
			.shapes
			.iter()
			.filter_map(|(path, name, value)| Some(((scene.find(0, path)?, name.clone()), *value)));
		list.collect::<HashMap<_, _>>()
	});
	let set_by_hand = set_by_hand.collect::<Vec<_>>();
	let plain = |i: usize, key: &(usize, String)| set_by_hand[i].get(key).or_else(|| own.get(key)).copied();
	let weight = |i: usize, key: &(usize, String)| looks[i].shapes.get(key).copied().or_else(|| plain(i, key));
	let mut wardrobe = Vec::new();
	for (i, set) in sets.iter().enumerate() {
		let mut operations = Vec::new();
		// What is not worn goes away as a whole, even the parts of it that end up below a bone of the avatar.
		for (o, root) in roots.iter().enumerate() {
			let on = set.outfits.contains(&o);
			if if i == 0 { !on } else { on != first.outfits.contains(&o) } {
				operations.push(json!({ "type": "subtreeEnabled", "target": place(*root), "visible": on }));
			}
		}
		for n in (0..scene.nodes.len()).filter(|n| wears[i].present[*n] && !roots.contains(n)) {
			let before = i == 0 || !wears[0].present[n] || looks[0].shown[n];
			if looks[i].shown[n] != before {
				operations.push(json!({ "type": "nodeEnabled", "target": place(n), "visible": !before }));
			}
		}
		for key in own.keys() {
			let value = weight(i, key).unwrap_or(0.0);
			if i == 0 || weight(0, key) != Some(value) {
				operations.push(json!({ "type": "blendShapeWeight", "target": place(key.0), "name": key.1, "value": value }));
			}
		}
		let slots = looks[i].slots.keys().chain(looks[0].slots.keys()).collect::<BTreeSet<_>>();
		for (node, slot) in slots {
			let Some(first) = slots_of.get(node).and_then(|s| s.get(*slot)) else {
				continue;
			};
			let material = looks[i].slots.get(&(*node, *slot)).map_or(*first, |m| extra[*m]);
			operations.push(json!({ "type": "materialSlot", "target": place(*node), "slot": slot, "materialIndex": material }));
		}
		for (o, id) in &sway {
			let on = set.outfits.contains(o);
			if i == 0 && !on || on && !first.outfits.contains(o) || !on && first.outfits.contains(o) {
				operations.push(json!({ "type": "dynamicsEnable", "dynamicsId": id, "enabled": on }));
			}
		}
		let mut worn = set.outfits.iter().map(|o| group_id(o + 1)).collect::<Vec<_>>();
		if i == 0 {
			worn.insert(0, String::new());
		}
		wardrobe.push(json!({
			"id": if i == 0 { "base".to_string() } else { set.id() },
			"displayName": set.name,
			"source": "un_avatar_dresser",
			"default": i == 0,
			"assetGroups": worn,
			"operations": operations,
		}));
	}
	let ownership = groups.iter().enumerate().map(|(i, g)| {
		let images = g.materials.iter().flat_map(|m| &w.images_of[*m]).collect::<BTreeSet<_>>();
		json!({ "groupId": group_id(i), "meshPrimitives": g.primitives, "materials": g.materials, "images": images, "dynamicsSourceIds": g.dynamics })
	});
	let ownership = ownership.collect::<Vec<_>>();

	let material_json = |index: usize| json!({ "name": w.materials[index]["name"], "materialIndex": index });
	let slot = |n: usize, s: usize| Some(material_json(*slots_of.get(&n)?.get(s)?));
	let material = |m: usize| Some(material_json(*extra.get(m)?));
	let mut made = Vec::new();
	for o in std::iter::once(None).chain((0..outfits.len()).map(Some)) {
		// The menu of an outfit is only used while it is worn, so that is what its switches start from.
		let Some(i) = o.map_or(Some(0), |o| sets.iter().position(|s| s.outfits.contains(&o))) else {
			continue;
		};
		let from = |n: usize| outfit_of(n) == o;
		let shape = |n: usize, name: &str| plain(i, &(n, name.to_string()));
		made.extend(reactions.controller(&scene, &wears[i], &from, &shape, &slot, &material, &mut notes));
	}
	let index = |guid: &str| w.material_index.get(&Some(guid.to_string())).copied();
	let animator = Animators::new(w.library, &index).build(&scene, made, reactions.defaults());
	let bones = humanoid(w.library, &scene, base);
	let bone = |i: i64| scene.find(0, bones[payload::HUMAN_BONES.get(usize::try_from(i).ok()?)?].as_str()?);
	let mut menus = animator::own_menu(w.library, &scene);
	menus.extend(reactions.menus(w.library, &scene));
	menus.extend(cuts);
	let shapes = |node: usize| {
		let c = scene.nodes[node]
			.components
			.iter()
			.map(|c| &scene.components[*c])
			.find(|c| is_drawn(c));
		let mesh = c.and_then(|c| mesh_of(&scene, c)).and_then(|k| meshes.get(&k));
		mesh.map_or(Vec::new(), |m| m.shapes.iter().map(|s| s.name.clone()).collect())
	};
	let ids = (0..scene.nodes.len()).map(|i| payload::target(&scene, i)).collect::<Vec<_>>();
	let extension = json!({
		"specVersion": "0.1-preview",
		"generator": concat!("U.N. Avatar ", env!("CARGO_PKG_VERSION")),
		"textureCoordinateConvention": "gltf",
		"manifest": { "name": source_name, "sourceType": "vrc_unity_prefab", "exportMode": "CurrentToBaseOnly" },
		"humanoid": bones,
		"faceInputs": payload::face(&scene, &shapes),
		"nodes": ids,
		"nodeConstraints": payload::constraints(&scene, w.library),
		"dynamics": dynamics,
		"contacts": payload::contacts(&scene),
		"textureAssets": w.assets,
		"particles": sparks,
		"leftOut": left_out,
		"variants": [{ "id": "current-state", "name": "Current State", "source": "unity-active-state", "operations": visible }],
		"wardrobe": {
			"baseSet": "base",
			"captureBase": { "rootName": scene.nodes[0].name, "nodeCount": scene.nodes.len(), "rendererCount": visible.len(), "blendShapeCount": own.len() },
			"sets": wardrobe,
			"assetGroupOwnership": ownership,
		},
		"modularAvatar": payload::modular_avatar(&scene, &bone, menus),
		"animator": animator,
		"provenance": { "sourceName": source_name, "redistributionAllowed": false },
	});
	let gltf = json!({
		"asset": { "version": "2.0", "generator": concat!("U.N. Avatar ", env!("CARGO_PKG_VERSION")) },
		"scene": 0,
		"scenes": [{ "name": scene.nodes[0].name, "nodes": [0] }],
		"nodes": nodes,
		"meshes": gltf_meshes,
		"skins": skins,
		"materials": w.materials,
		"textures": w.textures,
		"images": w.images,
		"samplers": w.samplers,
		"accessors": w.accessors,
		"bufferViews": w.views,
		"buffers": [{ "byteLength": w.bin.len() }],
		"extensionsUsed": ["UN_avatar", "KHR_texture_transform"],
		"extensions": { "UN_avatar": extension },
	});
	w.library.pace.check()?;
	write_glb(out, &gltf, &w.bin, &w.library.pace).map_err(|e| format!("{}: {e}", out.display()))?;
	notes.append(&mut w.notes);
	Ok(notes)
}

/// What belongs to the avatar itself or to one outfit, so that the rest need not be loaded.
#[derive(Clone, Default)]
struct Group {
	primitives: Vec<Value>,
	materials: BTreeSet<usize>,
	dynamics: Vec<Value>,
}

fn group_id(i: usize) -> String {
	if i == 0 { String::new() } else { format!("outfit:{i}") }
}

fn write_glb(out: &Path, gltf: &Value, bin: &[u8], pace: &Pace) -> io::Result<()> {
	let mut text = serde_json::to_vec(gltf)?;
	text.resize(text.len().next_multiple_of(4), b' ');
	let total = u32::try_from(28 + text.len() + bin.len()).map_err(|_| io::Error::other("the avatar is over 4 GB"))?;
	let mut f = io::BufWriter::new(std::fs::File::create(out)?);
	f.write_all(b"glTF")?;
	for v in [2, total, text.len() as u32] {
		f.write_all(&v.to_le_bytes())?;
	}
	f.write_all(b"JSON")?;
	f.write_all(&text)?;
	f.write_all(&(bin.len() as u32).to_le_bytes())?;
	f.write_all(b"BIN\0")?;
	pace.stage(1.0, bin.len() as u64);
	for part in bin.chunks(8 << 20) {
		pace.check().map_err(io::Error::other)?;
		f.write_all(part)?;
		pace.step(part.len() as u64);
	}
	f.flush()
}

// Never guess across palettes or replace a layered submesh with fewer draws.
fn match_palette<'a>(paths: &[&str], names: &[String], palette: &HashMap<&str, Option<&'a str>>) -> Option<Vec<&'a str>> {
	let (folder, _) = paths.first()?.rsplit_once('/')?;
	if paths.len() != names.len() || paths.iter().any(|p| p.rsplit_once('/').map(|p| p.0) != Some(folder)) {
		return None;
	}
	names
		.iter()
		.map(|name| {
			if name.is_empty() || name.contains(['/', '\\']) {
				return None;
			}
			*palette.get(format!("{folder}/{name}").as_str())?
		})
		.collect()
}

pub fn is_drawn(c: &Component) -> bool {
	matches!(c.kind.as_str(), "SkinnedMeshRenderer" | "MeshRenderer")
}
pub fn materials_of(c: &Component) -> impl Iterator<Item = Option<&str>> {
	c.body
		.get("m_Materials")
		.items()
		.iter()
		.map(|m| Some(m.get("guid").text()).filter(|g| !g.is_empty()))
}
pub fn mesh_of(scene: &Scene, c: &Component) -> Option<MeshKey> {
	let holder = match c.kind.as_str() {
		"SkinnedMeshRenderer" => c,
		_ => scene.nodes[c.node]
			.components
			.iter()
			.map(|c| &scene.components[*c])
			.find(|c| c.kind == "MeshFilter")?,
	};
	let m = holder.body.get("m_Mesh");
	Some((m.get("guid").text().to_string(), m.get("fileID").i64()?)).filter(|k| !k.0.is_empty())
}

/// The node that each bone of the mesh stands for.
pub fn bone_nodes(scene: &Scene, c: &Component, mesh: &fbx::Mesh) -> Vec<Option<usize>> {
	let bones = c.body.get("m_Bones").items().iter().map(|b| scene.node(c, b)).collect::<Vec<_>>();
	// Unity may order bones differently from the file, so go by name when every name is there.
	let by_name = |name: &String| bones.iter().flatten().copied().find(|b| scene.nodes[*b].name == *name);
	let named = mesh.bone_names.iter().map(by_name).collect::<Vec<_>>();
	if !named.is_empty() && named.iter().all(Option::is_some) {
		named
	} else {
		bones
	}
}

/// How far [`build`] is once the models are read. [`crate::plan::plan`] does little more than that.
pub const MODELED: f32 = 0.35;
/// The same, once the images are ready.
const PAINTED: f32 = 0.85;

pub fn load_meshes(library: &Library, scene: &Scene, notes: &mut Vec<String>) -> HashMap<MeshKey, fbx::Mesh> {
	let mut wanted: HashMap<String, HashSet<i64>> = HashMap::new();
	for (guid, id) in scene.components.iter().filter(|c| is_drawn(c)).filter_map(|c| mesh_of(scene, c)) {
		wanted.entry(guid).or_default().insert(id);
	}
	let size = |guid: &str| {
		let data = library.assets.get(guid).and_then(|a| a.data.as_ref());
		data.map_or(0, |d| d.len() as u64)
	};
	library.pace.stage(MODELED, wanted.keys().map(|g| size(g)).sum());
	let one = |guid: &String, ids: &HashSet<i64>| {
		let asset = library
			.assets
			.get(guid)
			.ok_or_else(|| format!("model {guid} is not in the packages"))?;
		if let Some(text) = library.text(guid) {
			let mut lost = None;
			let mut found = Vec::new();
			for id in ids {
				match mesh_asset::read(&text, *id) {
					Ok(m) => found.push(((guid.clone(), *id), m)),
					Err(e) => lost = Some(format!("{}: {e}", asset.path)),
				}
			}
			return Ok((found, lost));
		}
		let data = asset.data.as_ref().ok_or_else(|| format!("{}: not a model", asset.path))?;
		let found = fbx::meshes(data, &fbx::ImportSettings::new(&asset.meta), &|id| ids.contains(&id))
			.map_err(|e| format!("{}: {e}", asset.path))?;
		let lost = (found.len() < ids.len())
			.then(|| format!("{}: {} of {} meshes were not found", asset.path, ids.len() - found.len(), ids.len()));
		Ok((found.into_iter().map(|(id, m)| ((guid.clone(), id), m)).collect::<Vec<_>>(), lost))
	};
	let read = wanted
		.par_iter()
		.map(|(guid, ids)| {
			library.pace.check()?;
			let found = one(guid, ids);
			library.pace.step(size(guid));
			found
		})
		.collect::<Vec<Result<_, String>>>();
	let mut out = HashMap::new();
	for r in read {
		match r {
			Ok((meshes, lost)) => {
				out.extend(meshes);
				notes.extend(lost);
			}
			Err(e) => notes.push(e),
		}
	}
	out
}

pub fn humanoid(library: &Library, scene: &Scene, base: usize) -> Value {
	let mut out = Map::new();
	let animator = scene.components.iter().find(|c| c.node == 0 && c.kind == "Animator");
	let guid = animator.map_or("", |c| c.body.get("m_Avatar").get("guid").text());
	let Some(asset) = library.assets.get(guid) else {
		return Value::Object(out);
	};
	let meta = yaml::parse(&asset.meta);
	for b in meta.get("ModelImporter").get("humanDescription").get("human").items() {
		if let Some(n) = (0..base).find(|n| scene.nodes[*n].name == b.get("boneName").text()) {
			out.insert(b.get("humanName").text().replace(' ', ""), json!(scene.path(n)));
		}
	}
	Value::Object(out)
}

#[derive(Clone)]
struct SharedMesh {
	attributes: Value,
	targets: Vec<Value>,
	indices: Vec<usize>,
	/// Bones that move at least one vertex.
	used: Arc<Vec<usize>>,
}

struct Writer<'a> {
	library: &'a Library,
	notes: Vec<String>,
	bin: Vec<u8>,
	views: Vec<Value>,
	accessors: Vec<Value>,
	images: Vec<Value>,
	textures: Vec<Value>,
	samplers: Vec<Value>,
	materials: Vec<Value>,
	assets: Vec<Value>,
	placed: HashMap<String, Option<Placed>>,
	looks: HashMap<String, Option<Material>>,
	material_index: HashMap<Option<String>, usize>,
	/// For each material, the images it uses.
	images_of: Vec<BTreeSet<usize>>,
}

impl Writer<'_> {
	fn view(&mut self, bytes: impl FnOnce(&mut Vec<u8>)) -> usize {
		let start = self.bin.len();
		bytes(&mut self.bin);
		self.views
			.push(json!({ "buffer": 0, "byteOffset": start, "byteLength": self.bin.len() - start }));
		self.bin.resize(self.bin.len().next_multiple_of(4), 0);
		self.views.len() - 1
	}
	fn floats<const N: usize>(&mut self, kind: &str, values: impl Iterator<Item = [f32; N]>, bounds: bool) -> usize {
		let (mut count, mut min, mut max) = (0, [f32::MAX; N], [f32::MIN; N]);
		let view = self.view(|b| {
			for v in values {
				count += 1;
				for i in 0..N {
					min[i] = min[i].min(v[i]);
					max[i] = max[i].max(v[i]);
					b.extend(v[i].to_le_bytes());
				}
			}
		});
		let mut a = json!({ "bufferView": view, "byteOffset": 0, "componentType": 5126, "count": count, "type": kind });
		if bounds && count > 0 {
			(a["min"], a["max"]) = (json!(min.as_slice()), json!(max.as_slice()));
		}
		self.accessors.push(a);
		self.accessors.len() - 1
	}

	fn mesh(&mut self, m: &fbx::Mesh, skinned: bool) -> SharedMesh {
		let mut a = Map::new();
		let mut put = |k: &str, i: usize| drop(a.insert(k.into(), json!(i)));
		put("POSITION", self.floats("VEC3", m.positions.iter().map(|v| gltf_vec(*v)), true));
		put("NORMAL", self.floats("VEC3", m.normals.iter().map(|v| gltf_vec(*v)), false));
		if !m.uvs.is_empty() {
			put(
				"TANGENT",
				self.floats("VEC4", m.tangents.iter().map(|t| [-t.x, t.y, t.z, -t.w]), false),
			);
			put("TEXCOORD_0", self.floats("VEC2", m.uvs.iter().map(|v| [v.x, 1.0 - v.y]), false));
		}
		for (i, uvs) in m.more_uvs.iter().enumerate().filter(|(_, uvs)| !uvs.is_empty()) {
			put(
				&format!("TEXCOORD_{}", i + 1),
				self.floats("VEC2", uvs.iter().map(|v| [v.x, 1.0 - v.y]), false),
			);
		}
		if !m.colors.is_empty() {
			put("COLOR_0", self.floats("VEC4", m.colors.iter().map(|c| c.to_array()), false));
		}
		let mut used = Vec::new();
		if skinned && !m.joints.is_empty() && !m.bindposes.is_empty() {
			let mut seen = vec![false; m.bindposes.len()];
			for (j, w) in m.joints.iter().zip(&m.weights) {
				for i in 0..4 {
					seen[j[i] as usize] |= w[i] > 0.0;
				}
			}
			used = (0..seen.len()).filter(|i| seen[*i]).collect();
			let mut new = vec![0u16; seen.len()];
			for (i, u) in used.iter().enumerate() {
				new[*u] = i as u16;
			}
			let view = self.view(|b| {
				for (j, w) in m.joints.iter().zip(&m.weights) {
					for i in 0..4 {
						let v = if w[i] > 0.0 { new[j[i] as usize] } else { 0 };
						b.extend(v.to_le_bytes());
					}
				}
			});
			self.accessors
				.push(json!({ "bufferView": view, "byteOffset": 0, "componentType": 5123, "count": m.joints.len(), "type": "VEC4" }));
			put("JOINTS_0", self.accessors.len() - 1);
			put("WEIGHTS_0", self.floats("VEC4", m.weights.iter().copied(), false));
		}
		let targets = m
			.shapes
			.iter()
			.filter(|_| skinned)
			.map(|s| {
				let mut target = json!({ "POSITION": self.floats("VEC3", s.positions.iter().map(|v| gltf_vec(*v)), true) });
				if !s.normals.is_empty() {
					target["NORMAL"] = json!(self.floats("VEC3", s.normals.iter().map(|v| gltf_vec(*v)), false));
				}
				target
			})
			.collect();
		let mut indices = Vec::new();
		for s in &m.submeshes {
			let view = self.view(|b| {
				for t in s.as_chunks::<3>().0 {
					for i in [t[0], t[2], t[1]] {
						b.extend(i.to_le_bytes());
					}
				}
			});
			self.accessors
				.push(json!({ "bufferView": view, "byteOffset": 0, "componentType": 5125, "count": s.len() / 3 * 3, "type": "SCALAR" }));
			indices.push(self.accessors.len() - 1);
		}
		SharedMesh {
			attributes: Value::Object(a),
			targets,
			indices,
			used: Arc::new(used),
		}
	}

	fn skin(&mut self, scene: &Scene, c: &Component, mesh: &fbx::Mesh, used: &[usize]) -> Option<Value> {
		let bones = bone_nodes(scene, c, mesh);
		let joints = used.iter().map(|i| bones.get(*i).copied().flatten()).collect::<Option<Vec<_>>>()?;
		let flip = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
		let inverse = self.floats(
			"MAT4",
			used.iter().map(|i| (flip * mesh.bindposes[*i] * flip).to_cols_array()),
			false,
		);
		let mut skin = json!({ "joints": joints, "inverseBindMatrices": inverse });
		if let Some(root) = scene.node(c, c.body.get("m_RootBone")) {
			skin["skeleton"] = json!(root);
		}
		(!joints.is_empty()).then_some(skin)
	}

	/// Where a material is in the file. Without one, Unity draws its plain white.
	fn material(&mut self, guid: Option<&str>) -> usize {
		let key = guid.map(str::to_string);
		if let Some(i) = self.material_index.get(&key) {
			return *i;
		}
		let mut images = BTreeSet::new();
		let look = guid.and_then(|g| self.looks.remove(g)).flatten();
		let v = match look {
			Some(m) => m.to_gltf(&mut |t| {
				let p = self.texture(t);
				if let Some(Placed::Image(i)) = p {
					images.extend(self.textures[i]["source"].as_u64().map(|i| i as usize));
				}
				p
			}),
			None => {
				json!({ "name": "Default", "pbrMetallicRoughness": { "baseColorFactor": [1, 1, 1, 1], "metallicFactor": 0, "roughnessFactor": 0.5 }, "doubleSided": true })
			}
		};
		self.materials.push(v);
		self.images_of.push(images);
		self.material_index.insert(key, self.materials.len() - 1);
		self.materials.len() - 1
	}

	fn texture(&mut self, guid: &str) -> Option<Placed> {
		if let Some(p) = self.placed.get(guid) {
			return p.clone();
		}
		// Whoever asked looks at the pace again before going on.
		let p = self.library.pace.check().and_then(|()| self.place(guid));
		self.library.pace.step(1);
		if let Err(e) = &p {
			self.notes.push(e.clone());
		}
		self.placed.insert(guid.to_string(), p.clone().ok());
		p.ok()
	}

	fn place(&mut self, guid: &str) -> Result<Placed, String> {
		let asset = self
			.library
			.assets
			.get(guid)
			.ok_or_else(|| format!("image {guid} is not in the packages"))?;
		let bytes = asset.data.as_ref().ok_or_else(|| format!("{}: empty", asset.path))?;
		let meta = yaml::parse(&asset.meta);
		let t = meta.get("TextureImporter");
		let one = |v: &Yaml, d: i64| v.i64().unwrap_or(d);
		let srgb = one(t.get("mipmaps").get("sRGBTexture"), 1) != 0;
		let normal = one(t.get("textureType"), 0) == 1;
		let settings = t.get("textureSettings");
		let filter = if one(settings.get("filterMode"), 1) == 0 { 9728 } else { 9729 };
		let cube = one(t.get("textureShape"), 1) == 2;
		let wrap = |key: &str| match one(settings.get(key), 0) {
			_ if cube => 33071,
			1 => 33071,
			2 | 3 => 33648,
			_ => 10497,
		};
		let sampler = json!({ "magFilter": filter, "minFilter": filter, "wrapS": wrap("wrapU"), "wrapT": wrap("wrapV") });
		let sampler_index = self.samplers.iter().position(|s| *s == sampler).unwrap_or_else(|| {
			self.samplers.push(sampler);
			self.samplers.len() - 1
		});
		let file = asset.path.rsplit('/').next().unwrap_or("");
		let name = file.rsplit_once('.').map_or(file, |n| n.0);
		let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", asset.path);
		let extension = file.rsplit_once('.').map_or_else(String::new, |n| n.1.to_ascii_lowercase());
		let deep = matches!(extension.as_str(), "exr" | "hdr");
		let picture = || {
			let format = image::guess_format(bytes)
				.ok()
				.or_else(|| image::ImageFormat::from_extension(&extension));
			image::load_from_memory_with_format(bytes, format.ok_or_else(|| fail(&"this kind of image is not supported yet"))?)
				.map_err(|e| fail(&e))
		};
		let mut encoded = io::Cursor::new(Vec::new());
		let mut info = json!({
			"colorSpace": if srgb && !normal { "srgb" } else { "linear" },
			"textureType": if normal { "NormalMap" } else { "Default" },
			"textureShape": if cube { "TextureCube" } else { "Texture2D" },
			"sRGB": srgb && !normal,
		});
		let mime = if cube {
			let source = picture()?.into_rgba32f();
			let setting = one(t.get("generateCubemap"), 6);
			let layout = cube::layout(source.width(), source.height(), setting)
				.ok_or_else(|| fail(&"this layout of reflection cube is not supported yet"))?;
			let strip = image::DynamicImage::from(cube::strip(&source, layout));
			info["sourceLayout"] = json!("horizontal_strip");
			info["unityGenerateCubemap"] = json!("AutoCubemap");
			if deep {
				strip.write_to(&mut encoded, image::ImageFormat::OpenExr).map_err(|e| fail(&e))?;
				(info["width"], info["height"]) = (json!(strip.width()), json!(strip.height()));
			} else {
				strip
					.to_rgba8()
					.write_to(&mut encoded, image::ImageFormat::Png)
					.map_err(|e| fail(&e))?;
			}
			"image/png"
		} else {
			match bytes.as_slice() {
				[0x89, b'P', b'N', b'G', ..] => "image/png",
				[0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
				_ if deep => return Err(fail(&"HDR images are only supported as reflection cubes")),
				_ => {
					picture()?
						.to_rgba8()
						.write_to(&mut encoded, image::ImageFormat::Png)
						.map_err(|e| fail(&e))?;
					"image/png"
				}
			}
		};
		let encoded = encoded.into_inner();
		let view = self.view(|b| b.extend_from_slice(if encoded.is_empty() { bytes } else { &encoded }));
		if deep {
			let id = format!("texture-asset-{}", self.assets.len());
			for (k, v) in [
				("id", json!(id)),
				("name", json!(name)),
				("assetPath", json!(asset.path)),
				("mimeType", json!("image/exr")),
				("sourceExtension", json!(format!(".{extension}"))),
				("sourcePixelFormat", json!("RGBA32F")),
				("channels", json!("rgba")),
				("byteLength", json!(encoded.len())),
				("sampler", self.samplers[sampler_index].clone()),
				("bufferView", json!(view)),
			] {
				info[k] = v;
			}
			self.assets.push(info);
			return Ok(Placed::Asset(id));
		}
		self.images
			.push(json!({ "name": name, "bufferView": view, "mimeType": mime, "extras": { "UN_avatar_image": info } }));
		self.textures
			.push(json!({ "sampler": sampler_index, "source": self.images.len() - 1 }));
		Ok(Placed::Image(self.textures.len() - 1))
	}
}

/// Prefabs that can be used as an avatar or an outfit, as `(guid, path)`.
pub fn prefabs(library: &Library) -> Vec<(String, String)> {
	let mut out = library
		.assets
		.iter()
		.filter(|(_, a)| a.path.ends_with(".prefab"))
		.map(|(g, a)| (g.clone(), a.path.clone()))
		.collect::<Vec<_>>();
	out.sort_by(|a, b| a.1.cmp(&b.1));
	out
}

#[cfg(test)]
mod palette_tests {
	use super::*;

	#[test]
	fn requires_one_unambiguous_palette_and_matching_slot_count() {
		let palette = HashMap::from([("A/One", Some("1")), ("A/Two", Some("2")), ("A/Duplicate", None)]);
		let paths = ["A/Two.mat", "A/One.mat"];
		let names = ["One".to_owned(), "Two".to_owned()];
		assert_eq!(match_palette(&paths, &names, &palette), Some(vec!["1", "2"]));
		assert_eq!(match_palette(&paths[..1], &names, &palette), None);
		assert_eq!(match_palette(&["A/Two.mat", "B/One.mat"], &names, &palette), None);
		for name in ["Missing", "Duplicate", "", "../One"] {
			assert_eq!(match_palette(&paths[..1], &[name.to_owned()], &palette), None);
		}
	}
}
