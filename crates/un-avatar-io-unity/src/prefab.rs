//! Opens prefabs that are built on other prefabs or on models.
//!
//! Unity stores such a prefab as "that file, with these changes". Here the other file is copied in and
//! changed, so what comes out is one plain list of objects.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::package::Library;
use crate::yaml::{self, Document, Yaml};
use crate::{fbx, scene::guids};

/// Every object of a prefab under the file ID it has there.
#[derive(Clone, Default)]
pub struct Flat {
	pub docs: Vec<Document>,
}

/// A prefab inside a prefab cannot be deeper than this unless it contains itself.
const DEEPEST: usize = 16;

pub struct Prefabs<'a> {
	library: &'a Library,
	done: HashMap<String, Arc<Flat>>,
	depth: usize,
	/// Changes that name an object which is no longer in the file they change. Unity ignores them too.
	pub stale: usize,
	pub changed: usize,
}

/// The file ID that an object of a nested prefab has in the prefab around it.
pub fn inside(instance: i64, id: i64) -> i64 {
	(instance ^ id) & i64::MAX
}

fn reference(v: &Yaml) -> Option<i64> {
	v.get("fileID").i64().filter(|id| *id != 0)
}

fn link(id: i64) -> Yaml {
	Yaml::Map(vec![("fileID".into(), Yaml::Text(id.to_string()))])
}

impl<'a> Prefabs<'a> {
	pub fn new(library: &'a Library) -> Self {
		Self {
			library,
			done: HashMap::new(),
			depth: 0,
			stale: 0,
			changed: 0,
		}
	}

	pub fn open(&mut self, guid: &str) -> Result<Arc<Flat>, String> {
		if let Some(f) = self.done.get(guid) {
			return Ok(f.clone());
		}
		let asset = self
			.library
			.assets
			.get(guid)
			.ok_or_else(|| format!("prefab {guid} is not in the packages"))?;
		if self.depth >= DEEPEST {
			return Err(format!("{}: this prefab contains itself", asset.path));
		}
		self.depth += 1;
		let flat = match self.library.text(guid) {
			Some(text) => self.expand(yaml::documents(&text)),
			None => fbx::objects(self.library, guid, asset),
		};
		self.depth -= 1;
		let flat = Arc::new(flat.map_err(|e| format!("{}: {e}", asset.path))?);
		self.done.insert(guid.to_string(), flat.clone());
		Ok(flat)
	}

	fn expand(&mut self, docs: Vec<Document>) -> Result<Flat, String> {
		let (instances, own): (Vec<_>, Vec<_>) = docs.into_iter().partition(|d| d.class == 1001);
		if instances.is_empty() {
			return Ok(Flat { docs: own });
		}
		let (stand_ins, mut out): (Vec<_>, Vec<_>) = own.into_iter().partition(|d| d.stripped);
		let mut gone = HashSet::new();
		let mut places = Vec::new();
		for instance in &instances {
			let change = instance.body.get("m_Modification");
			let source = instance.body.get("m_SourcePrefab").get("guid").text();
			let flat = self.open(source)?;
			let mut ids = flat
				.docs
				.iter()
				.map(|d| (d.id, inside(instance.id, d.id)))
				.collect::<HashMap<_, _>>();
			// The file spells out the ones it refers to, and that is what counts.
			for s in &stand_ins {
				if reference(s.body.get("m_PrefabInstance")) == Some(instance.id)
					&& let Some(from) = reference(s.body.get("m_CorrespondingSourceObject"))
					&& let Some(to) = ids.get_mut(&from)
				{
					*to = s.id;
				}
			}
			let start = out.len();
			let mut at = HashMap::new();
			for d in &flat.docs {
				at.insert(d.id, out.len());
				let mut d = d.clone();
				d.id = ids[&d.id];
				renumber(&mut d.body, &ids);
				out.push(d);
			}
			for m in change.get("m_Modifications").items() {
				let Some(doc) = reference(m.get("target")).and_then(|id| at.get(&id)) else {
					self.stale += 1;
					continue;
				};
				self.changed += 1;
				let object = m.get("objectReference");
				let value = if reference(object).is_some() { object } else { m.get("value") };
				out[*doc].body.put(m.get("propertyPath").text(), value);
			}
			for key in ["m_RemovedComponents", "m_RemovedGameObjects"] {
				let removed = change.get(key).items().iter().filter_map(reference);
				gone.extend(removed.filter_map(|id| ids.get(&id).copied()));
			}
			if let Some(parent) = reference(change.get("m_TransformParent"))
				&& let Some(root) = out[start..].iter_mut().find(|d| d.is_root())
			{
				root.body.put("m_Father", &link(parent));
			}
			for a in change.get("m_AddedGameObjects").items() {
				if let Some(id) = reference(a.get("addedObject")) {
					// A place below zero means the end.
					places.push((id, a.get("insertIndex").i64().and_then(|i| usize::try_from(i).ok())));
				}
			}
		}
		out.retain(|d| !gone.contains(&d.id) && !reference(d.body.get("m_GameObject")).is_some_and(|g| gone.contains(&g)));
		join(&mut out, &places);
		Ok(Flat { docs: out })
	}
}

/// Objects that were added to a nested prefab name what they belong to, but not the other way around.
fn join(docs: &mut [Document], places: &[(i64, Option<usize>)]) {
	let at = docs.iter().enumerate().map(|(i, d)| (d.id, i)).collect::<HashMap<_, _>>();
	let mut known: HashMap<(i64, &str), HashSet<i64>> = HashMap::new();
	for d in docs.iter() {
		for (key, field) in [("m_Children", ""), ("m_Component", "component")] {
			let list = d.body.get(key).items().iter();
			let ids = list.filter_map(|v| reference(if field.is_empty() { v } else { v.get(field) }));
			known.entry((d.id, key)).or_default().extend(ids);
		}
	}
	let mut add = Vec::new();
	for d in docs.iter() {
		let (key, owner) = if d.is_transform() {
			("m_Children", "m_Father")
		} else {
			("m_Component", "m_GameObject")
		};
		if let Some(owner) = reference(d.body.get(owner))
			&& at.contains_key(&owner)
			&& !known.get(&(owner, key)).is_some_and(|k| k.contains(&d.id))
		{
			add.push((owner, key, d.id));
		}
	}
	// They are listed in the order in which they come.
	let rank = |id: i64| places.iter().position(|p| p.0 == id).unwrap_or(places.len());
	add.sort_by_key(|a| rank(a.2));
	for (owner, key, id) in add {
		let entry = match key {
			"m_Children" => link(id),
			_ => Yaml::Map(vec![("component".into(), link(id))]),
		};
		let place = places.iter().find(|p| p.0 == id).and_then(|p| p.1);
		let Yaml::Map(m) = &mut docs[at[&owner]].body else { continue };
		let list = match m.iter().position(|(k, _)| k == key) {
			Some(i) => &mut m[i].1,
			None => {
				m.push((key.into(), Yaml::Null));
				&mut m.last_mut().expect("just added").1
			}
		};
		if !matches!(list, Yaml::List(_)) {
			*list = Yaml::List(Vec::new());
		}
		if let Yaml::List(l) = list {
			l.insert(place.unwrap_or(l.len()).min(l.len()), entry);
		}
	}
}

/// Rewrites references to objects of the same file.
fn renumber(v: &mut Yaml, ids: &HashMap<i64, i64>) {
	match v {
		Yaml::List(l) => l.iter_mut().for_each(|v| renumber(v, ids)),
		Yaml::Map(m) => {
			if let [(k, id)] = m.as_mut_slice()
				&& k == "fileID"
			{
				if let Some(to) = id.i64().and_then(|id| ids.get(&id)) {
					*id = Yaml::Text(to.to_string());
				}
				return;
			}
			m.iter_mut().for_each(|(_, v)| renumber(v, ids));
		}
		_ => {}
	}
}

/// Files that a prefab needs but that are in none of the packages.
pub fn missing(library: &Library, guid: &str) -> Vec<String> {
	let (mut seen, mut stack) = (HashSet::from([guid.to_string()]), vec![guid.to_string()]);
	let mut out = Vec::new();
	while let Some(g) = stack.pop() {
		if !library.assets.contains_key(&g) {
			out.push(g);
			continue;
		}
		let mut found = HashSet::new();
		guids(&library.text(&g).unwrap_or_default(), &mut found);
		stack.extend(found.into_iter().filter(|g| seen.insert(g.clone())));
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	const BASE: &str = "%YAML 1.1
--- !u!1 &10
GameObject:
  m_Component:
  - component: {fileID: 11}
  m_Name: Hat
  m_IsActive: 1
--- !u!4 &11
Transform:
  m_GameObject: {fileID: 10}
  m_LocalPosition: {x: 0, y: 0, z: 0}
  m_Children:
  - {fileID: 21}
  m_Father: {fileID: 0}
--- !u!1 &20
GameObject:
  m_Component:
  - component: {fileID: 21}
  - component: {fileID: 22}
  m_Name: Ribbon
  m_IsActive: 1
--- !u!4 &21
Transform:
  m_GameObject: {fileID: 20}
  m_Children: []
  m_Father: {fileID: 11}
--- !u!23 &22
MeshRenderer:
  m_GameObject: {fileID: 20}
  m_Materials:
  - {fileID: 2100000, guid: aa, type: 2}
";

	fn library(prefabs: &[(&str, &str)]) -> Library {
		let mut library = Library::default();
		for (guid, text) in prefabs {
			library.bundle(guid, format!("Assets/{guid}.prefab"), String::new(), text.as_bytes());
		}
		library
	}

	#[test]
	fn changes_are_laid_over_a_copy_of_the_other_prefab() {
		let around = format!(
			"%YAML 1.1
--- !u!1001 &1000
PrefabInstance:
  m_Modification:
    m_TransformParent: {{fileID: 0}}
    m_Modifications:
    - target: {{fileID: 10, guid: base, type: 3}}
      propertyPath: m_Name
      value: Red Hat
      objectReference: {{fileID: 0}}
    - target: {{fileID: 11, guid: base, type: 3}}
      propertyPath: m_LocalPosition.y
      value: 1.5
      objectReference: {{fileID: 0}}
    - target: {{fileID: 22, guid: base, type: 3}}
      propertyPath: m_Materials.Array.size
      value: 2
      objectReference: {{fileID: 0}}
    - target: {{fileID: 22, guid: base, type: 3}}
      propertyPath: m_Materials.Array.data[1]
      value: 
      objectReference: {{fileID: 2100000, guid: bb, type: 2}}
    - target: {{fileID: 99, guid: base, type: 3}}
      propertyPath: m_Name
      value: nobody
      objectReference: {{fileID: 0}}
    m_RemovedComponents: []
    m_AddedGameObjects:
    - targetCorrespondingSourceObject: {{fileID: 11, guid: base, type: 3}}
      insertIndex: 0
      addedObject: {{fileID: 31}}
  m_SourcePrefab: {{fileID: 100100000, guid: base, type: 3}}
--- !u!4 &{root} stripped
Transform:
  m_CorrespondingSourceObject: {{fileID: 11, guid: base, type: 3}}
  m_PrefabInstance: {{fileID: 1000}}
--- !u!1 &30
GameObject:
  m_Component:
  - component: {{fileID: 31}}
  m_Name: Pin
  m_IsActive: 1
--- !u!4 &31
Transform:
  m_GameObject: {{fileID: 30}}
  m_Children: []
  m_Father: {{fileID: {root}}}
",
			root = inside(1000, 11)
		);
		// The outer one puts the changed hat into a prefab of its own, two levels up.
		let outer = "%YAML 1.1
--- !u!1 &1
GameObject:
  m_Component:
  - component: {fileID: 2}
  m_Name: Set
  m_IsActive: 1
--- !u!4 &2
Transform:
  m_GameObject: {fileID: 1}
  m_Children: []
  m_Father: {fileID: 0}
--- !u!1001 &5000
PrefabInstance:
  m_Modification:
    m_TransformParent: {fileID: 2}
    m_Modifications: []
  m_SourcePrefab: {fileID: 100100000, guid: around, type: 3}
";
		let library = library(&[("base", BASE), ("around", &around), ("outer", outer)]);
		let mut prefabs = Prefabs::new(&library);
		let mut scene = crate::scene::Scene::default();
		scene.add(&prefabs.open("outer").unwrap(), None).unwrap();
		let paths = (0..scene.nodes.len()).map(|i| scene.path(i)).collect::<Vec<_>>();
		assert_eq!(paths, ["", "Red Hat", "Red Hat/Pin", "Red Hat/Ribbon"]);
		assert_eq!(scene.nodes[1].translation.y, 1.5);
		let materials = scene.components[0].body.get("m_Materials").items();
		assert_eq!(materials[0].get("guid").text(), "aa");
		assert_eq!(materials[1].get("guid").text(), "bb");
		assert_eq!((prefabs.changed, prefabs.stale), (4, 1));
	}

	#[test]
	fn a_prefab_that_contains_itself_is_refused() {
		let text = "%YAML 1.1
--- !u!1001 &7
PrefabInstance:
  m_SourcePrefab: {fileID: 100100000, guid: loop, type: 3}
";
		let library = library(&[("loop", text)]);
		assert!(Prefabs::new(&library).open("loop").is_err());
	}
}
