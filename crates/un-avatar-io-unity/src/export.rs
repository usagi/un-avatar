//! Writes ways to dress an avatar as Unity prefabs.
//!
//! Each one is a variant of the avatar's prefab with the prefabs of the outfits in it. The files only point at the
//! avatar and the outfits, so whoever opens them needs to have those in the project.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::hash::Hasher;
use std::io::{self, Write};
use std::path::Path;

use crate::contents::Dressed;
use crate::dress::{Set, is_drawn, load_meshes, mesh_of};
use crate::package::Library;
use crate::payload;
use crate::prefab::inside;
use crate::scene::{Component, Ids, Scene};
use crate::yaml::Yaml;

/// The same words always give the same number, so that a prefab that is made again replaces the older one.
fn number(words: &[&str], seed: u64) -> u64 {
	let mut h = twox_hash::XxHash64::with_seed(seed);
	for w in words {
		h.write(w.as_bytes());
		h.write_u8(0);
	}
	h.finish()
}

fn guid(avatar: &str, set: &str) -> String {
	let words = ["un-avatar", avatar, set];
	format!("{:016x}{:016x}", number(&words, 0), number(&words, 1))
}

fn file_id(words: &[&str]) -> i64 {
	(number(words, 2) as i64 & i64::MAX).max(1)
}

/// Text in quotes, with everything but ASCII spelled out the way Unity does.
fn quoted(text: &str) -> String {
	let mut out = String::from("\"");
	for c in text.chars() {
		match c {
			'"' | '\\' => out.extend(['\\', c]),
			' '..='~' => out.push(c),
			_ if u32::from(c) > 0xffff => write!(out, "\\U{:08X}", u32::from(c)).expect("a string"),
			_ => write!(out, "\\u{:04X}", u32::from(c)).expect("a string"),
		}
	}
	out.push('"');
	out
}

/// A name that every system takes as a file name.
fn file_name(name: &str) -> String {
	let plain = |c: char| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c };
	let name = name.chars().map(plain).collect::<String>();
	match name.trim().trim_end_matches('.') {
		"" => "_".into(),
		n => n.into(),
	}
}

/// One nested prefab and what is changed in it.
struct Instance<'a> {
	id: i64,
	source: &'a str,
	parent: i64,
	/// `(file ID of the object, property)` and its value.
	changes: BTreeMap<(i64, String), String>,
	/// `(object, component)`: the file ID in the other prefab, and the one here.
	components: Vec<(i64, i64)>,
	/// The same for prefabs that are put under one of its transforms.
	children: Vec<(i64, i64)>,
}

impl<'a> Instance<'a> {
	fn new(id: i64, source: &'a str, parent: i64) -> Self {
		Self {
			id,
			source,
			parent,
			changes: BTreeMap::new(),
			components: Vec::new(),
			children: Vec::new(),
		}
	}

	fn set(&mut self, object: i64, property: impl Into<String>, value: impl ToString) {
		self.changes.insert((object, property.into()), value.to_string());
	}

	/// Off for good: Unity leaves out what has this tag when the avatar is uploaded.
	fn hide(&mut self, game: i64, leave_out: bool) {
		self.set(game, "m_IsActive", 0);
		if leave_out {
			self.set(game, "m_TagString", "EditorOnly");
		}
	}

	fn write(&self, out: &mut String) {
		let source = self.source;
		let list = |entries: &[(i64, i64)]| {
			let entry = |(on, id): &(i64, i64)| {
				format!(
					"\n    - targetCorrespondingSourceObject: {{fileID: {on}, guid: {source}, type: 3}}\n      insertIndex: -1\n      addedObject: {{fileID: {id}}}"
				)
			};
			match entries {
				[] => " []".to_string(),
				_ => entries.iter().map(entry).collect(),
			}
		};
		let changes = self.changes.iter().map(|((object, property), value)| {
			format!(
				"\n    - target: {{fileID: {object}, guid: {source}, type: 3}}\n      propertyPath: {property}\n      value: {value}\n      objectReference: {{fileID: 0}}"
			)
		});
		let (id, parent) = (self.id, self.parent);
		*out += &format!("--- !u!1001 &{id}\nPrefabInstance:\n  m_ObjectHideFlags: 0\n  serializedVersion: 2\n  m_Modification:\n");
		*out += &format!("    serializedVersion: 3\n    m_TransformParent: {{fileID: {parent}}}\n");
		*out += &format!("    m_Modifications:{}\n", changes.collect::<String>());
		*out += "    m_RemovedComponents: []\n    m_RemovedGameObjects: []\n";
		*out += &format!(
			"    m_AddedGameObjects:{}\n    m_AddedComponents:{}\n  m_SourcePrefab: {{fileID: 100100000, guid: {source}, type: 3}}\n",
			list(&self.children),
			list(&self.components)
		);
	}

	/// Something in the other prefab that this file has to name.
	fn stand_in(&self, class: &str, object: i64, out: &mut String) -> i64 {
		let id = inside(self.id, object);
		let (instance, source) = (self.id, self.source);
		let number = if class == "Transform" { 4 } else { 1 };
		*out += &format!(
			"--- !u!{number} &{id} stripped\n{class}:\n  m_CorrespondingSourceObject: {{fileID: {object}, guid: {source}, type: 3}}\n  m_PrefabInstance: {{fileID: {instance}}}\n  m_PrefabAsset: {{fileID: 0}}\n"
		);
		id
	}
}

/// Whether something that stays moves with a bone in here.
fn needed(scene: &Scene, node: usize, attached: &HashSet<usize>) -> bool {
	let below = scene.below(node).into_iter().collect::<HashSet<_>>();
	let skins = scene
		.components
		.iter()
		.filter(|c| c.kind == "SkinnedMeshRenderer" && !below.contains(&c.node));
	let mut bones = skins.flat_map(|c| c.body.get("m_Bones").items().iter().filter_map(|b| scene.node(c, b)));
	bones.any(|b| below.contains(&b)) || below.iter().any(|n| attached.contains(n))
}

/// Everything the prefabs are made from.
struct Source<'a> {
	avatar: &'a str,
	outfits: &'a [&'a str],
	dressed: &'a Dressed,
	ids: Ids,
	/// Nodes of the avatar that something of an outfit is tied to.
	attached: HashSet<usize>,
	/// Names of the shapes of each skinned mesh, by component.
	shapes: BTreeMap<usize, Vec<String>>,
}

impl Source<'_> {
	/// The number of a shape on a mesh, with the component that draws it.
	fn shape(&self, node: usize, name: &str) -> Option<(usize, usize)> {
		let parts = self.dressed.scene.nodes[node].components.iter();
		let mut found = parts.filter_map(|c| Some((*c, self.shapes.get(c)?.iter().position(|s| s == name)?)));
		found.next()
	}

	fn prefab(&self, set: &Set, title: &str) -> String {
		let (scene, ids) = (&self.dressed.scene, &self.ids);
		let mut body = Instance::new(file_id(&["avatar", self.avatar]), self.avatar, 0);
		let mut objects = String::new();
		body.set(ids.games[0], "m_Name", quoted(title));
		for node in set.hide.iter().filter_map(|p| scene.find(0, p)) {
			body.hide(ids.games[node], !needed(scene, node, &self.attached));
		}
		for (path, name, value) in &set.shapes {
			if let Some((c, i)) = scene.find(0, path).and_then(|n| self.shape(n, name)) {
				body.set(ids.components[c], format!("m_BlendShapeWeights.Array.data[{i}]"), value);
			}
		}
		let on = body.stand_in("Transform", ids.transforms[0], &mut objects);
		let mut outfits = Vec::new();
		for o in &set.outfits {
			let (Some(source), Some(root)) = (self.outfits.get(*o), self.dressed.roots.get(*o).copied()) else {
				continue;
			};
			let mut outfit = Instance::new(file_id(&["outfit", source, &o.to_string()]), source, on);
			let n = &scene.nodes[root];
			let place = [
				("m_LocalPosition.x", n.translation.x),
				("m_LocalPosition.y", n.translation.y),
				("m_LocalPosition.z", n.translation.z),
				("m_LocalRotation.x", n.rotation.x),
				("m_LocalRotation.y", n.rotation.y),
				("m_LocalRotation.z", n.rotation.z),
				("m_LocalRotation.w", n.rotation.w),
			];
			for (property, value) in place {
				outfit.set(ids.transforms[root], property, value);
			}
			outfit.set(ids.games[root], "m_Name", quoted(&n.name));
			outfit.set(ids.games[root], "m_IsActive", 1);
			for (_, path) in set.off.iter().filter(|p| p.0 == *o) {
				if let Some(node) = scene.find(root, path) {
					outfit.hide(ids.games[node], !needed(scene, node, &self.attached));
				}
			}
			for (at, c) in scene.components.iter().enumerate() {
				if self.dressed.outfit_of(c.node) != Some(*o) {
					continue;
				}
				if ids.components[at] == 0 {
					let game = outfit.stand_in("GameObject", ids.games[c.node], &mut objects);
					let id = file_id(&["component", source, &o.to_string(), &scene.path(c.node)]);
					objects += &added(id, game, c);
					outfit.components.push((ids.games[c.node], id));
				} else if payload::is_modular(c, "ModularAvatarShapeChanger") {
					self.quiet(&mut outfit, set, ids.components[at], c);
				}
			}
			let transform = outfit.stand_in("Transform", ids.transforms[root], &mut objects);
			body.children.push((ids.transforms[0], transform));
			outfits.push(outfit);
		}
		let mut out = String::from("%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n");
		body.write(&mut out);
		outfits.iter().for_each(|o| o.write(&mut out));
		out + &objects
	}

	/// Lets a shape changer set the shapes that are to be left alone to what they are anyway.
	fn quiet(&self, outfit: &mut Instance, set: &Set, id: i64, changer: &Component) {
		let scene = &self.dressed.scene;
		for (i, entry) in changer.body.get("m_shapes").items().iter().enumerate() {
			let name = entry.get("ShapeName").text();
			let Some(node) = payload::object(scene, changer, entry.get("Object")) else {
				continue;
			};
			if !set.still.iter().any(|(p, s)| s == name && scene.find(0, p) == Some(node)) {
				continue;
			}
			let chosen = set.shapes.iter().find(|(p, s, _)| s == name && scene.find(0, p) == Some(node));
			let value = chosen.map(|s| s.2).or_else(|| {
				let (c, i) = self.shape(node, name)?;
				scene.components[c].body.get("m_BlendShapeWeights").items().get(i)?.f32()
			});
			outfit.set(id, format!("m_shapes.Array.data[{i}].ChangeType"), 1);
			outfit.set(id, format!("m_shapes.Array.data[{i}].Value"), value.unwrap_or(0.0));
		}
	}
}

/// A component that ties an outfit to the avatar. See `contents::follow`.
fn added(id: i64, game: i64, c: &Component) -> String {
	let (script, script_id) = c.script.clone().unwrap_or_default();
	let mut out = format!(
		"--- !u!114 &{id}\nMonoBehaviour:\n  m_ObjectHideFlags: 0\n  m_CorrespondingSourceObject: {{fileID: 0}}\n  m_PrefabInstance: {{fileID: 0}}\n  m_PrefabAsset: {{fileID: 0}}\n  m_GameObject: {{fileID: {game}}}\n  m_EditorHideFlags: 0\n  m_Script: {{fileID: {script_id}, guid: {script}, type: 3}}\n  m_Name: \n  m_EditorClassIdentifier: \n"
	);
	for (key, value) in c.body.entries() {
		match value {
			Yaml::Map(m) => {
				out += &format!("  {key}:\n");
				for (k, v) in m {
					out += &format!("    {k}: {}\n", quoted(v.text()));
				}
			}
			_ if value.i64().is_some() && !matches!(key.as_str(), "prefix" | "suffix") => out += &format!("  {key}: {}\n", value.text()),
			_ => out += &format!("  {key}: {}\n", quoted(value.text())),
		}
	}
	out
}

/// Writes a `.unitypackage` with one prefab for each of `sets`. Returns what could not be read.
pub fn package(library: &mut Library, avatar: &str, outfits: &[&str], sets: &[Set], out: &Path) -> Result<Vec<String>, String> {
	let dressed = Dressed::new(library, avatar, outfits)?;
	let scene = &dressed.scene;
	let mut notes = Vec::new();
	let meshes = load_meshes(library, scene, &mut notes);
	library.pace.check()?;
	let shapes = scene
		.components
		.iter()
		.enumerate()
		.filter(|(_, c)| is_drawn(c))
		.filter_map(|(i, c)| {
			let mesh = meshes.get(&mesh_of(scene, c)?)?;
			Some((i, mesh.shapes.iter().map(|s| s.name.clone()).collect()))
		});
	let bones = crate::dress::humanoid(library, scene, dressed.base);
	let bone = |i: i64| scene.find(0, bones[payload::HUMAN_BONES.get(usize::try_from(i).ok()?)?].as_str()?);
	let source = Source {
		avatar,
		outfits,
		ids: scene.ids(),
		attached: payload::attachments(scene, &bone).into_iter().map(|a| a.0).collect(),
		shapes: shapes.collect(),
		dressed: &dressed,
	};
	let folder = format!("Assets/UN Avatar/{}", file_name(&scene.nodes[0].name));
	let mut taken = HashSet::new();
	let mut files = Vec::new();
	for set in sets {
		let plain = file_name(&set.name);
		let mut names = std::iter::once(plain.clone()).chain((2..).map(|i| format!("{plain} {i}")));
		// Windows takes names that differ only in case for the same.
		let title = names.find(|n| taken.insert(n.to_lowercase())).expect("endless");
		files.push((guid(avatar, &title), format!("{folder}/{title}.prefab"), source.prefab(set, &title)));
	}
	pack(&files, out).map_err(|e| format!("{}: {e}", out.display()))?;
	Ok(notes)
}

/// `(guid, path, text)` as Unity packs them.
fn pack(files: &[(String, String, String)], out: &Path) -> io::Result<()> {
	let gz = flate2::write::GzEncoder::new(std::fs::File::create(out)?, flate2::Compression::default());
	let mut tar = io::BufWriter::new(gz);
	let mut entry = |name: &str, kind: u8, data: &[u8]| -> io::Result<()> {
		let mut head = [0u8; 512];
		let mut put = |at: usize, text: &str| head[at..at + text.len()].copy_from_slice(text.as_bytes());
		put(0, name);
		put(100, if kind == b'5' { "0000755" } else { "0000644" });
		put(108, "0000000");
		put(116, "0000000");
		put(124, &format!("{:011o}", data.len()));
		put(136, "00000000000");
		put(148, "        ");
		put(257, "ustar\u{0}00");
		head[156] = kind;
		let sum = head.iter().map(|b| u32::from(*b)).sum::<u32>();
		head[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
		tar.write_all(&head)?;
		tar.write_all(data)?;
		tar.write_all(&vec![0; data.len().next_multiple_of(512) - data.len()])
	};
	for (guid, path, text) in files {
		let meta = format!(
			"fileFormatVersion: 2\nguid: {guid}\nPrefabImporter:\n  externalObjects: {{}}\n  userData: \n  assetBundleName: \n  assetBundleVariant: \n"
		);
		entry(&format!("{guid}/"), b'5', b"")?;
		entry(&format!("{guid}/asset"), b'0', text.as_bytes())?;
		entry(&format!("{guid}/asset.meta"), b'0', meta.as_bytes())?;
		entry(&format!("{guid}/pathname"), b'0', path.as_bytes())?;
	}
	tar.write_all(&[0; 1024])?;
	tar.into_inner()?.finish()?.flush()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::prefab::Prefabs;

	/// A root with two objects below it, `Armature` with `Hips` in it and `Shirt`.
	fn prefab(name: &str) -> String {
		let names = [
			(name, 0, vec![2, 4]),
			("Armature", 1, vec![3]),
			("Hips", 2, vec![]),
			("Shirt", 1, vec![]),
		];
		let mut out = String::from("%YAML 1.1");
		for (i, (name, father, children)) in names.iter().enumerate() {
			let (game, own) = (100 + i, i + 1);
			let children = children.iter().map(|c| format!("\n  - {{fileID: {c}}}")).collect::<String>();
			out += &format!(
				"\n--- !u!1 &{game}\nGameObject:\n  m_Component:\n  - component: {{fileID: {own}}}\n  m_Name: {name}\n  m_IsActive: 1\n--- !u!4 &{own}\nTransform:\n  m_GameObject: {{fileID: {game}}}\n  m_LocalPosition: {{x: 0, y: 0, z: 0}}\n  m_Children:{children}\n  m_Father: {{fileID: {father}}}"
			);
		}
		out
	}

	fn library(more: &[(&str, &str)]) -> Library {
		let mut library = Library::default();
		for (guid, text) in more {
			library.bundle(guid, format!("Assets/{guid}.prefab"), String::new(), text.as_bytes());
		}
		library
	}

	#[test]
	fn a_prefab_reads_back_as_it_was_dressed() {
		let (avatar, dress) = (prefab("Rin"), prefab("Dress"));
		let mut library = library(&[("avatar", &avatar), ("dress", &dress)]);
		let sets = [
			Set {
				name: "夜/1".into(),
				outfits: vec![0],
				hide: vec!["Shirt".into()],
				..Default::default()
			},
			Set {
				name: "夜_1".into(),
				outfits: vec![0],
				off: vec![(0, "Shirt".into())],
				..Default::default()
			},
		];
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("looks.unitypackage");
		package(&mut library, "avatar", &["dress"], &sets, &file).unwrap();
		let first = std::fs::read(&file).unwrap();
		package(&mut library, "avatar", &["dress"], &sets, &file).unwrap();
		assert!(first == std::fs::read(&file).unwrap(), "the same again");

		let made = Library::open(&[file]).unwrap();
		let mut paths = made.assets.values().map(|a| a.path.clone()).collect::<Vec<_>>();
		paths.sort();
		assert_eq!(paths, ["Assets/UN Avatar/Rin/夜_1 2.prefab", "Assets/UN Avatar/Rin/夜_1.prefab"]);
		for (name, off) in [("夜_1", "Shirt"), ("夜_1 2", "Dress/Shirt")] {
			let id = guid("avatar", name);
			library.bundle(
				&id,
				made.assets[&id].path.clone(),
				String::new(),
				made.text(&id).unwrap().as_bytes(),
			);
			let mut scene = Scene::default();
			scene.add(&Prefabs::new(&library).open(&id).unwrap(), None).unwrap();
			let hidden = (0..scene.nodes.len()).filter(|n| !scene.nodes[*n].active).map(|n| scene.path(n));
			assert_eq!(hidden.collect::<Vec<_>>(), [off]);
			assert!(scene.find(0, "Dress/Armature/Hips").is_some());
		}
	}

	#[test]
	fn text_is_written_the_way_unity_reads_it() {
		assert_eq!(quoted("a\"b\\ 夜😀"), r#""a\"b\\ \u591C\U0001F600""#);
		assert_eq!(file_name(" a/b:c. "), "a_b_c");
		assert_eq!(file_name("..."), "_");
	}
}
