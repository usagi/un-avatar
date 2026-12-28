//! What the packages hold, and how an outfit is put on an avatar.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::dress::{humanoid, is_drawn, materials_of, mesh_of};
use crate::fbx::natural;
use crate::material::add_bundled;
use crate::package::Library;
use crate::payload;
use crate::prefab::Prefabs;
use crate::scene::{Component, Scene};
use crate::yaml::Yaml;

/// A prefab that can be used as an avatar or worn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
	pub guid: String,
	pub name: String,
	/// The folders it is in, such as `Shop/Dress/Mizuki`.
	pub folder: String,
	/// The package it came in.
	pub file: PathBuf,
}

impl Item {
	/// `Shop/Dress/Mizuki` is about `Dress`.
	fn product(&self) -> &str {
		let mut parts = self.folder.split('/');
		let shop = parts.next().unwrap_or("");
		parts.next().unwrap_or(shop)
	}

	/// The name for people. Many prefabs are only called after their colour.
	pub fn title(&self) -> String {
		let plain = |s: &str| s.to_lowercase().replace(['_', ' '], "");
		let named = plain(&self.name).contains(&plain(self.product()));
		let title = if named {
			self.name.clone()
		} else {
			format!("{} {}", self.product(), self.name)
		};
		title.replace('_', " ").trim().to_string()
	}

	/// What to put above prefabs of the same folder.
	pub fn group(&self) -> String {
		let last = self.folder.rsplit('/').next().unwrap_or("");
		if last == self.product() {
			last.to_string()
		} else {
			format!("{} / {last}", self.product())
		}
	}
}

#[derive(Clone, Debug, Default)]
pub struct Contents {
	pub avatars: Vec<Item>,
	pub outfits: Vec<Item>,
}

#[derive(Clone, Copy, Default)]
struct Traits {
	avatar: bool,
	/// Has something that moves with bones, or is told how to attach itself.
	wearable: bool,
}

fn traits<'a>(library: &'a Library, guid: &'a str, done: &mut HashMap<&'a str, Traits>) -> Traits {
	if let Some(t) = done.get(guid) {
		return *t;
	}
	// Also stops a prefab that contains itself.
	done.insert(guid, Traits::default());
	let mut out = Traits::default();
	if let Some((key, data)) = library.assets.get_key_value(guid).and_then(|(k, a)| Some((k, a.data.as_ref()?))) {
		if data.starts_with(b"%YAML") {
			let text = String::from_utf8_lossy(data);
			out.avatar = text.contains(payload::DESCRIPTOR);
			out.wearable = text.contains("\nSkinnedMeshRenderer:") || payload::attaches(&text);
			let mut sources = HashSet::new();
			for part in text.split("m_SourcePrefab: ").skip(1) {
				crate::scene::guids(part.lines().next().unwrap_or(""), &mut sources);
			}
			for source in &sources {
				if let Some((source, _)) = library.assets.get_key_value(source) {
					let t = traits(library, source, done);
					out.avatar |= t.avatar;
					out.wearable |= t.wearable;
				}
			}
		} else {
			let skin = b"Cluster";
			out.wearable = data.windows(skin.len()).any(|w| w == skin);
		}
		done.insert(key, out);
	}
	out
}

impl Contents {
	/// What is found so far, when the work is stopped.
	pub fn read(library: &Library) -> Self {
		let mut out = Self::default();
		let mut done = HashMap::new();
		let mut prefabs = library
			.assets
			.iter()
			.filter(|(_, a)| a.path.ends_with(".prefab"))
			.collect::<Vec<_>>();
		prefabs.sort_by(|a, b| natural(&a.1.path, &b.1.path));
		library.pace.stage(1.0, prefabs.len() as u64);
		for (guid, asset) in prefabs {
			if library.pace.stopped() {
				break;
			}
			library.pace.step(1);
			let t = traits(library, guid, &mut done);
			let path = asset.path.trim_start_matches("Assets/").trim_end_matches(".prefab");
			let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
			let item = Item {
				guid: guid.clone(),
				name: name.into(),
				folder: folder.into(),
				file: library.file_of(asset).map(PathBuf::from).unwrap_or_default(),
			};
			if t.avatar {
				out.avatars.push(item);
			} else if t.wearable {
				out.outfits.push(item);
			}
		}
		// The plain one first: lilToon, without face tracking, and the shortest name.
		out.avatars.sort_by_key(|a| {
			let all = format!("{}/{}", a.folder, a.name).to_lowercase();
			let odd = ["poiyomi", "facetracking", "quest"].iter().filter(|w| all.contains(**w)).count();
			(odd, a.name.len(), all)
		});
		out
	}

	/// Whether the name or a folder of an outfit mentions the avatar. `Dress_Mizuki&Rurune/Rurune` is for the other
	/// one when there is also a `Dress_Mizuki&Rurune/Mizuki`.
	pub fn fits(&self, outfit: &Item, avatar: &Item) -> bool {
		let name = avatar.name.split(['_', ' ', '-', '(']).next().unwrap_or("").to_lowercase();
		let said = |part: &str| part.to_lowercase().contains(&name);
		if name.is_empty() || said(&outfit.name) {
			return !name.is_empty();
		}
		let Some((at, _)) = outfit.folder.split('/').enumerate().filter(|(_, part)| said(part)).last() else {
			return false;
		};
		let shared = outfit.folder.split('/').take(at + 1).map(|p| p.len() + 1).sum::<usize>() - 1;
		let shared = &outfit.folder[..shared];
		let beside = |o: &Item| {
			o.folder
				.strip_prefix(shared)
				.is_some_and(|rest| rest.starts_with('/') && said(rest))
		};
		!self.outfits.iter().any(beside)
	}
}

/// An avatar with outfits under it, all in one tree.
pub struct Dressed {
	pub scene: Scene,
	/// The number of nodes that are the avatar's own.
	pub base: usize,
	/// The root of each outfit. Outfits come one after another.
	pub roots: Vec<usize>,
}

impl Dressed {
	pub fn new(library: &mut Library, avatar: &str, outfits: &[&str]) -> Result<Self, String> {
		add_bundled(library);
		library.pace.stage(0.03, 1 + outfits.len() as u64);
		let mut scene = Scene::default();
		let mut prefabs = Prefabs::new(library);
		let flat = prefabs.open(avatar)?;
		scene.add(&flat, None)?;
		let base = scene.nodes.len();
		let mut roots = Vec::new();
		for outfit in outfits {
			library.pace.check()?;
			library.pace.step(1);
			let flat = prefabs.open(outfit)?;
			roots.push(scene.add(&flat, Some(0))?);
		}
		let bones = humanoid(library, &scene, base);
		if let Some(hips) = bones["Hips"].as_str().and_then(|p| scene.find(0, p)) {
			for root in &roots {
				follow(&mut scene, *root, hips);
			}
		}
		Ok(Self { scene, base, roots })
	}

	/// The outfit that a node belongs to. The last root before a node is the one.
	pub fn outfit_of(&self, node: usize) -> Option<usize> {
		self.roots.partition_point(|r| *r <= node).checked_sub(1)
	}

	/// Outfits with a mesh that moves with bones, none of which are the avatar's.
	pub fn strangers(&self, library: &Library) -> Vec<usize> {
		let bones = humanoid(library, &self.scene, self.base);
		let bone = |i: i64| {
			self.scene
				.find(0, bones[payload::HUMAN_BONES.get(usize::try_from(i).ok()?)?].as_str()?)
		};
		let tied = payload::attachments(&self.scene, &bone);
		let tied = tied.iter().filter_map(|(_, n)| self.outfit_of(*n)).collect::<HashSet<_>>();
		let skinned = self.scene.components.iter().filter(|c| c.kind == "SkinnedMeshRenderer");
		let skinned = skinned.filter_map(|c| self.outfit_of(c.node)).collect::<HashSet<_>>();
		(0..self.roots.len()).filter(|o| skinned.contains(o) && !tied.contains(o)).collect()
	}

	/// How many materials and meshes in use are in none of the packages.
	pub fn missing(&self, library: &Library) -> usize {
		let mut wanted = HashSet::new();
		for c in self.scene.components.iter().filter(|c| is_drawn(c)) {
			wanted.extend(materials_of(c).flatten().map(str::to_string));
			wanted.extend(mesh_of(&self.scene, c).map(|k| k.0));
		}
		// Those that start with zeros come with Unity.
		wanted
			.iter()
			.filter(|g| !g.starts_with("0000000000000000") && !library.assets.contains_key(*g))
			.count()
	}
}

/// Ties an outfit without Modular Avatar to the avatar the way "Setup Outfit" does: by the names of the bones.
fn follow(scene: &mut Scene, root: usize, hips: usize) {
	let below = scene.below(root);
	let inside = |c: &&Component| below.contains(&c.node);
	let own = |name| scene.components.iter().filter(inside).any(|c| payload::is_modular(c, name));
	if own("ModularAvatarMergeArmature") || own("ModularAvatarBoneProxy") {
		return;
	}
	let name = scene.nodes[hips].name.clone();
	let Some(armature) = scene.nodes[hips].parent else { return };
	let grandchildren = scene.nodes[root]
		.children
		.iter()
		.flat_map(|a| scene.nodes[*a].children.iter().map(move |b| (*a, *b)));
	let found = grandchildren.filter_map(|(a, b)| Some((a, scene.nodes[b].name.split_once(&name)?)));
	// The one with the least around the name, so that `Hips` wins over `Hips_ribbon`.
	let Some((on, (prefix, suffix))) = found.min_by_key(|(_, (p, s))| p.len() + s.len()) else {
		return;
	};
	let text = |t: &str| Yaml::Text(t.to_string());
	let body = Yaml::Map(vec![
		("m_Enabled".into(), text("1")),
		(
			"mergeTarget".into(),
			Yaml::Map(vec![("referencePath".into(), text(&scene.path(armature)))]),
		),
		("prefix".into(), text(prefix)),
		("suffix".into(), text(suffix)),
		("LockMode".into(), text("2")),
	]);
	scene.attach(on, payload::script("ModularAvatarMergeArmature"), body);
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::prefab::Flat;
	use crate::yaml::documents;

	fn tree(names: &[(&str, i64)]) -> Flat {
		let mut text = String::from("%YAML 1.1");
		for (i, (name, parent)) in names.iter().enumerate() {
			let children = names.iter().enumerate().filter(|(_, n)| n.1 == i as i64);
			let children = children.map(|(c, _)| format!("\n  - {{fileID: {}}}", 200 + c)).collect::<String>();
			let father = if *parent < 0 { 0 } else { 200 + parent };
			text += &format!(
				"\n--- !u!1 &{}\nGameObject:\n  m_Name: {name}\n  m_IsActive: 1\n--- !u!4 &{}\nTransform:\n  m_GameObject: {{fileID: {}}}\n  m_Father: {{fileID: {father}}}\n  m_Children:{children}",
				100 + i,
				200 + i,
				100 + i
			);
		}
		Flat { docs: documents(&text) }
	}

	#[test]
	fn an_outfit_in_a_folder_beside_the_right_one_is_for_someone_else() {
		let item = |name: &str, folder: &str| Item {
			guid: name.into(),
			name: name.into(),
			folder: folder.into(),
			file: PathBuf::new(),
		};
		let folders = [
			"S/D/Mizuki_Rurune/Mizuki",
			"S/D/Mizuki_Rurune/Rurune",
			"S/E_Mizuki&Rurune/Prefab",
			"S/F/Rurune",
		];
		let outfits = folders
			.iter()
			.map(|f| item("Color 1", f))
			.chain([item("Mizuki Hat", "S/G")])
			.collect();
		let all = Contents {
			avatars: Vec::new(),
			outfits,
		};
		let fits = all
			.outfits
			.iter()
			.map(|o| all.fits(o, &item("mizuki_L", "I/mizuki")))
			.collect::<Vec<_>>();
		assert_eq!(fits, [true, false, true, false, true]);
	}

	#[test]
	fn an_outfit_without_modular_avatar_follows_bones_of_the_same_name() {
		let mut scene = Scene::default();
		scene
			.add(&tree(&[("Avatar", -1), ("Armature", 0), ("Hips", 1), ("Spine", 2)]), None)
			.unwrap();
		let root = scene
			.add(
				&tree(&[("Dress", -1), ("Rig", 0), ("Hips_ribbon.1", 1), ("Hips.1", 1), ("Spine.1", 3)]),
				Some(0),
			)
			.unwrap();
		follow(&mut scene, root, 2);
		let pairs = payload::attachments(&scene, &|_| None);
		let mut pairs = pairs.iter().map(|(a, b)| (scene.path(*a), scene.path(*b))).collect::<Vec<_>>();
		pairs.sort();
		let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
		assert_eq!(
			pairs,
			[
				pair("Armature/Hips", "Dress/Rig/Hips.1"),
				pair("Armature/Hips/Spine", "Dress/Rig/Hips.1/Spine.1")
			]
		);
	}
}
