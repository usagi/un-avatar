//! The object tree of one or more prefabs.

use std::collections::{HashMap, HashSet};

use glam::{EulerRot, Quat, Vec3};

use crate::prefab::Flat;
use crate::yaml::Yaml;

pub struct Component {
	pub class: u32,
	pub kind: String,
	/// `(guid, file id)` of the script, for class 114.
	pub script: Option<(String, i64)>,
	pub body: Yaml,
	pub node: usize,
	pub prefab: usize,
}

impl Component {
	pub fn enabled(&self) -> bool {
		!self.body.has("m_Enabled") || self.body.get("m_Enabled").flag()
	}
	pub fn is(&self, guid: &str, id: i64) -> bool {
		self.script.as_ref().is_some_and(|(g, i)| g == guid && *i == id)
	}
}

pub struct Node {
	pub name: String,
	pub active: bool,
	pub translation: Vec3,
	pub rotation: Quat,
	pub scale: Vec3,
	pub parent: Option<usize>,
	pub children: Vec<usize>,
	pub components: Vec<usize>,
}

/// Node 0 is the root.
#[derive(Default)]
pub struct Scene {
	pub nodes: Vec<Node>,
	pub components: Vec<Component>,
	/// What a file ID inside a prefab stands for. A game object and its transform are the same node.
	objects: HashMap<(usize, i64), Object>,
	prefabs: usize,
}

/// File IDs, by node and by component. Zero for a component that is in no file.
pub struct Ids {
	pub games: Vec<i64>,
	pub transforms: Vec<i64>,
	pub components: Vec<i64>,
}

#[derive(Clone, Copy)]
enum Object {
	Node(usize),
	Transform(usize),
	Component(usize),
}

fn vec3(v: &Yaml, or: Vec3) -> Vec3 {
	v.floats(["x", "y", "z"]).map_or(or, Vec3::from)
}

pub fn quat(v: &Yaml) -> Quat {
	v.floats(["x", "y", "z", "w"]).map_or(Quat::IDENTITY, Quat::from_array)
}

/// Unity turns around Z, then X, then Y.
pub fn euler(degrees: [f32; 3]) -> Quat {
	let [x, y, z] = degrees.map(f32::to_radians);
	Quat::from_euler(EulerRot::YXZ, y, x, z)
}

impl Scene {
	/// Adds a prefab under `parent` and returns its root.
	pub fn add(&mut self, prefab: &Flat, parent: Option<usize>) -> Result<usize, String> {
		let docs = &prefab.docs;
		let at = self.prefabs;
		self.prefabs += 1;
		let mut transforms = docs
			.iter()
			.filter(|d| d.is_transform())
			.map(|d| (d.id, d))
			.collect::<HashMap<_, _>>();
		let games = docs.iter().filter(|d| d.class == 1).map(|d| (d.id, d)).collect::<HashMap<_, _>>();
		let root = docs.iter().find(|d| d.is_root()).ok_or("this prefab has no root")?;
		let mut stack = vec![(root.id, parent)];
		let mut first = None;
		while let Some((id, parent)) = stack.pop() {
			// Removing an object from a nested prefab leaves its name in the list of its parent.
			// A broken file might name one object twice.
			let Some(t) = transforms.remove(&id).map(|d| &d.body) else {
				continue;
			};
			let game = t.get("m_GameObject").get("fileID").i64().unwrap_or(0);
			let Some(g) = games.get(&game).map(|d| &d.body) else { continue };
			let index = self.nodes.len();
			first.get_or_insert(index);
			self.nodes.push(Node {
				name: g.get("m_Name").text().to_string(),
				active: g.get("m_IsActive").flag(),
				translation: vec3(t.get("m_LocalPosition"), Vec3::ZERO),
				rotation: quat(t.get("m_LocalRotation")),
				scale: vec3(t.get("m_LocalScale"), Vec3::ONE),
				parent,
				children: Vec::new(),
				components: g
					.get("m_Component")
					.items()
					.iter()
					.filter_map(|c| c.get("component").get("fileID").i64())
					.map(|c| c as usize)
					.collect(),
			});
			if let Some(p) = parent {
				self.nodes[p].children.push(index);
			}
			self.objects.insert((at, game), Object::Node(index));
			self.objects.insert((at, id), Object::Transform(index));
			// Reversed, so that children are numbered in Unity's order.
			for c in t.get("m_Children").items().iter().rev() {
				stack.push((c.get("fileID").i64().unwrap_or(0), Some(index)));
			}
		}
		let first = first.ok_or("this prefab has no root")?;
		let mut bodies = docs
			.iter()
			.filter(|d| !matches!(d.class, 1 | 4 | 224))
			.map(|d| (d.id, d))
			.collect::<HashMap<_, _>>();
		for node in first..self.nodes.len() {
			let ids = std::mem::take(&mut self.nodes[node].components);
			for id in ids {
				let id = id as i64;
				let Some(d) = bodies.remove(&id) else { continue };
				let s = d.body.get("m_Script");
				let script = s.get("guid").text().to_string();
				let index = self.components.len();
				self.objects.insert((at, id), Object::Component(index));
				self.nodes[node].components.push(index);
				self.components.push(Component {
					class: d.class,
					kind: d.kind.clone(),
					script: (!script.is_empty()).then(|| (script, s.get("fileID").i64().unwrap_or(0))),
					body: d.body.clone(),
					node,
					prefab: at,
				});
			}
		}
		Ok(first)
	}

	/// Adds a component that is not in the file.
	pub fn attach(&mut self, node: usize, script: (String, i64), body: Yaml) {
		self.nodes[node].components.push(self.components.len());
		self.components.push(Component {
			class: 114,
			kind: "MonoBehaviour".into(),
			script: Some(script),
			body,
			node,
			prefab: usize::MAX,
		});
	}

	/// The name of a prefab's root object.
	pub fn root_name(prefab: &Flat) -> Option<String> {
		let mut scene = Self::default();
		scene.add(prefab, None).ok()?;
		Some(scene.nodes.swap_remove(0).name)
	}

	/// The node that a `{fileID: ...}` inside `of` points at. A component stands for its node.
	pub fn node(&self, of: &Component, reference: &Yaml) -> Option<usize> {
		match self.objects.get(&(of.prefab, reference.get("fileID").i64()?))? {
			Object::Node(n) | Object::Transform(n) => Some(*n),
			Object::Component(c) => Some(self.components[*c].node),
		}
	}
	pub fn component(&self, of: &Component, reference: &Yaml) -> Option<&Component> {
		match self.objects.get(&(of.prefab, reference.get("fileID").i64()?))? {
			Object::Component(c) => Some(&self.components[*c]),
			Object::Node(_) | Object::Transform(_) => None,
		}
	}
	/// What everything is called in the file of the prefab it came from.
	pub fn ids(&self) -> Ids {
		let mut out = Ids {
			games: vec![0; self.nodes.len()],
			transforms: vec![0; self.nodes.len()],
			components: vec![0; self.components.len()],
		};
		for ((_, id), object) in &self.objects {
			match object {
				Object::Node(n) => out.games[*n] = *id,
				Object::Transform(n) => out.transforms[*n] = *id,
				Object::Component(c) => out.components[*c] = *id,
			}
		}
		out
	}
	pub fn path(&self, node: usize) -> String {
		let mut parts = Vec::new();
		let mut at = node;
		while let Some(p) = self.nodes[at].parent {
			parts.push(self.nodes[at].name.as_str());
			at = p;
		}
		parts.reverse();
		parts.join("/")
	}
	pub fn find(&self, from: usize, path: &str) -> Option<usize> {
		path.split('/')
			.filter(|p| !p.is_empty())
			.try_fold(from, |at, name| self.child(at, name))
	}
	pub fn child(&self, of: usize, name: &str) -> Option<usize> {
		self.nodes[of].children.iter().copied().find(|c| self.nodes[*c].name == name)
	}
	/// The node and everything below it, in Unity's order.
	pub fn below(&self, node: usize) -> Vec<usize> {
		let mut out = Vec::new();
		let mut stack = vec![node];
		while let Some(n) = stack.pop() {
			out.push(n);
			stack.extend(self.nodes[n].children.iter().rev());
		}
		out
	}
}

/// GUIDs that a file refers to.
pub fn guids(text: &str, out: &mut HashSet<String>) {
	for part in text.split("guid: ").skip(1) {
		if let Some(g) = part.get(..32).filter(|g| g.bytes().all(|b| b.is_ascii_hexdigit())) {
			out.insert(g.to_string());
		}
	}
}
