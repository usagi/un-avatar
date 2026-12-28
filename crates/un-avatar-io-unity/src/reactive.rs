//! Modular Avatar parts that react to a menu or to what is worn: switches, shape changes, and menus.
//!
//! Modular Avatar turns these into animator layers when an avatar is uploaded. This does the same, so the app
//! needs to know nothing but layers.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::animator;
use crate::package::Library;
use crate::payload::{self, node_id, target};
use crate::scene::{Component, Scene};
use crate::yaml::Yaml;

/// What a rule changes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
	Shown(usize),
	Shape(usize, String),
	/// A material slot. Its value is an index into `Reactions::materials`.
	Slot(usize, usize),
}

struct Rule {
	/// Where the rule itself is.
	node: usize,
	/// The menu entry that turns it on: parameter and value.
	menu: Option<(String, f32)>,
	/// Only counts while all of these are shown.
	within: Vec<usize>,
	inverted: bool,
	key: Key,
	value: f32,
	/// It deletes what the shape moves by more than this, in metres.
	deletes: Option<f32>,
}

struct Item {
	node: usize,
	kind: &'static str,
	param: String,
	value: f32,
	automatic: bool,
	default: bool,
}

/// What a set of clothes starts from.
#[derive(Clone)]
pub struct Wear {
	/// For each node, whether it is on before any rule.
	pub shown: Vec<bool>,
	/// For each node, whether what it belongs to is worn at all.
	pub present: Vec<bool>,
	/// Nodes that stay off whatever the rules say.
	pub off: Vec<usize>,
	/// Shapes that no rule may set.
	pub still: HashSet<(usize, String)>,
}

/// How everything looks for one choice of outfit and menu values.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
	pub shown: Vec<bool>,
	/// Only what a rule sets.
	pub shapes: BTreeMap<(usize, String), f32>,
	pub slots: BTreeMap<(usize, usize), usize>,
}

pub struct Reactions {
	rules: Vec<Rule>,
	items: HashMap<usize, Item>,
	defaults: BTreeMap<String, f32>,
	pub materials: Vec<String>,
	/// `(shape that leads, shapes that follow)`
	pub follow: HashMap<(usize, String), Vec<(usize, String)>>,
}

/// More combinations than this would make the file large, and no menu comes close.
const MOST_COMBINATIONS: usize = 256;

fn number(v: &Yaml, key: &str) -> f32 {
	v.get(key).f32().unwrap_or(0.0)
}

fn above(scene: &Scene, node: usize) -> impl Iterator<Item = usize> {
	std::iter::successors(Some(node), |n| scene.nodes[*n].parent).filter(|n| *n != 0)
}

fn items(scene: &Scene, components: &[&Component], set: &Map<String, Value>) -> (HashMap<usize, Item>, BTreeMap<String, f32>) {
	let mut out = Vec::new();
	let reacts = |menu: usize| {
		let mut all = components.iter().filter(|c| is_reactive(c));
		all.any(|c| above(scene, c.node).find(|n| is_item(scene, *n)) == Some(menu))
	};
	for c in components.iter().filter(|c| payload::is_modular(c, "ModularAvatarMenuItem")) {
		let control = c.body.get("Control");
		let kind = animator::control_kind(control.get("type"));
		let mut param = control.get("parameter").get("name").text().to_string();
		if param.trim().is_empty() {
			if !matches!(kind, "Toggle" | "Button") || !reacts(c.node) {
				continue;
			}
			// Two outfits may well use the same name.
			param = format!("__MA/AutoParam/{}/{}", scene.nodes[c.node].name, node_id(scene, c.node));
		}
		out.push(Item {
			node: c.node,
			kind,
			param,
			value: number(control, "value"),
			automatic: c.body.get("automaticValue").flag(),
			default: c.body.get("isDefault").flag(),
		});
	}
	let mut defaults = BTreeMap::new();
	let names = out.iter().map(|i| i.param.clone()).collect::<BTreeSet<_>>();
	for name in names {
		let mut group = out.iter_mut().filter(|i| i.param == name).collect::<Vec<_>>();
		let declared = set.get(&name).and_then(Value::as_f64).map(|v| v as f32);
		let fixed = group.iter().find(|i| i.default && !i.automatic).map(|i| i.value.trunc());
		let mut start = declared.filter(|v| *v != 0.0).map(f32::trunc).or(fixed);
		if start.is_none() && matches!(&group[..], [only] if only.default && only.automatic) {
			start = Some(1.0);
		}
		let mut used = group
			.iter()
			.filter(|i| !i.automatic)
			.map(|i| i.value as i32)
			.chain(start.map(|v| v as i32))
			.collect::<HashSet<_>>();
		let start = start.unwrap_or_else(|| (0..256).find(|i| !used.contains(i)).unwrap_or(0) as f32);
		used.insert(start as i32);
		for i in group.iter_mut().filter(|i| i.automatic) {
			i.value = if i.default {
				start
			} else {
				let free = (1..).find(|v| !used.contains(v)).unwrap_or(1);
				used.insert(free);
				free as f32
			};
		}
		defaults.insert(name, declared.unwrap_or(start));
	}
	(out.into_iter().map(|i| (i.node, i)).collect(), defaults)
}

fn is_item(scene: &Scene, node: usize) -> bool {
	let mut parts = scene.nodes[node].components.iter().map(|c| &scene.components[*c]);
	parts.any(|c| payload::is_modular(c, "ModularAvatarMenuItem"))
}

fn is_reactive(c: &Component) -> bool {
	[
		"ModularAvatarObjectToggle",
		"ModularAvatarShapeChanger",
		"ModularAvatarMaterialSetter",
	]
	.iter()
	.any(|n| payload::is_modular(c, n))
}

/// Shapes that are set to follow another shape, however long the chain is.
fn follow(scene: &Scene) -> HashMap<(usize, String), Vec<(usize, String)>> {
	let mut direct: HashMap<(usize, String), Vec<(usize, String)>> = HashMap::new();
	for c in &scene.components {
		if !payload::is_modular(c, "ModularAvatarBlendshapeSync") || !c.enabled() {
			continue;
		}
		for b in c.body.get("Bindings").items() {
			let Some(from) = payload::object(scene, c, b.get("ReferenceMesh")) else {
				continue;
			};
			let name = b.get("Blendshape").text();
			let own = Some(b.get("LocalBlendshape").text())
				.filter(|n| !n.trim().is_empty())
				.unwrap_or(name);
			direct.entry((from, name.to_string())).or_default().push((c.node, own.to_string()));
		}
	}
	let all = |start: &(usize, String)| {
		let (mut seen, mut stack) = (Vec::new(), vec![start]);
		while let Some(k) = stack.pop() {
			for next in direct.get(k).into_iter().flatten() {
				if next != start && !seen.contains(next) {
					seen.push(next.clone());
					stack.push(next);
				}
			}
		}
		seen
	};
	direct.keys().map(|k| (k.clone(), all(k))).collect()
}

impl Reactions {
	pub fn read(library: &Library, scene: &Scene) -> Self {
		let order = scene.below(0);
		let components = order
			.iter()
			.flat_map(|n| &scene.nodes[*n].components)
			.map(|c| &scene.components[*c])
			.collect::<Vec<_>>();
		let (items, defaults) = items(scene, &components, &animator::menu_defaults(library, scene));
		let mut out = Self {
			rules: Vec::new(),
			items,
			defaults,
			materials: Vec::new(),
			follow: follow(scene),
		};
		for c in components.into_iter().filter(|c| is_reactive(c) && c.enabled()) {
			let menu = above(scene, c.node).find(|n| is_item(scene, *n)).and_then(|n| out.items.get(&n));
			let menu = menu.map(|i| (i.param.clone(), i.value));
			let mut add = |key: Key, value: f32, affected: Option<usize>, deletes: Option<f32>| {
				let holds = |n: &usize| !affected.is_some_and(|a| above(scene, a).any(|p| p == *n));
				out.rules.push(Rule {
					node: c.node,
					menu: menu.clone(),
					within: above(scene, c.node).filter(holds).collect(),
					inverted: c.body.get("m_inverted").flag(),
					key,
					value,
					deletes,
				});
			};
			let list = |key: &str| {
				let list = c.body.get(key).items().iter();
				list.filter_map(|o| Some((payload::object(scene, c, o.get("Object"))?, o)))
			};
			for (node, o) in list("m_objects") {
				if payload::is_modular(c, "ModularAvatarObjectToggle") {
					add(Key::Shown(node), f32::from(o.get("Active").flag()), Some(node), None);
				} else {
					let guid = o.get("Material").get("guid").text().to_string();
					let slot = o.get("MaterialIndex").i64().and_then(|i| usize::try_from(i).ok()).unwrap_or(0);
					let index = out.materials.iter().position(|m| *m == guid).unwrap_or(out.materials.len());
					if index == out.materials.len() {
						out.materials.push(guid);
					}
					add(Key::Slot(node, slot), index as f32, None, None);
				}
			}
			for (node, o) in list("m_shapes") {
				let name = o.get("ShapeName").text().to_string();
				// Deleting is for good, so it is only for what never comes back (`take_cuts`). Elsewhere the shape hides the part.
				let deletes = o.get("ChangeType").i64() == Some(0);
				let value = if deletes { 100.0 } else { number(o, "Value") };
				let key = (node, name);
				for (node, name) in out.follow.get(&key).filter(|_| !deletes).into_iter().flatten() {
					add(Key::Shape(*node, name.clone()), value, None, None);
				}
				let deletes = deletes.then(|| c.body.get("m_threshold").f32().unwrap_or(0.01));
				add(Key::Shape(key.0, key.1), value, None, deletes);
			}
		}
		out
	}

	/// How it looks with these menu values.
	fn look(&self, wear: &Wear, values: &BTreeMap<String, f32>) -> Look {
		let mut look = Look {
			shown: wear.shown.clone(),
			shapes: BTreeMap::new(),
			slots: BTreeMap::new(),
		};
		// Hiding one thing may turn off a rule inside it.
		for _ in 0..8 {
			let mut next = Look {
				shown: wear.shown.clone(),
				shapes: BTreeMap::new(),
				slots: BTreeMap::new(),
			};
			for r in self.rules.iter().filter(|r| wear.present[r.node]) {
				if !Self::is_on(r, &look.shown, values) {
					continue;
				}
				match &r.key {
					Key::Shown(n) => next.shown[*n] = r.value > 0.5,
					Key::Shape(n, s) if wear.still.contains(&(*n, s.clone())) => {}
					Key::Shape(n, s) => drop(next.shapes.insert((*n, s.clone()), r.value)),
					Key::Slot(n, s) => drop(next.slots.insert((*n, *s), r.value as usize)),
				}
			}
			wear.off.iter().for_each(|n| next.shown[*n] = false);
			if next == look {
				break;
			}
			look = next;
		}
		look
	}

	fn is_on(r: &Rule, shown: &[bool], values: &BTreeMap<String, f32>) -> bool {
		let chosen = r.menu.as_ref().is_none_or(|(p, v)| {
			let now = values.get(p).copied().unwrap_or(0.0);
			(now - v).abs() < 0.005
		});
		(chosen && r.within.iter().all(|n| shown[*n])) != r.inverted
	}

	/// Takes out the rules that delete a part of a mesh whatever is worn, as Modular Avatar components for the file.
	/// `animated` are the nodes that an animator turns on or off.
	pub fn take_cuts(&mut self, scene: &Scene, wears: &[Wear], animated: &HashSet<usize>) -> Vec<Value> {
		let looks = wears.iter().map(|w| self.start(w)).collect::<Vec<_>>();
		let steady = |r: &Rule| {
			let Key::Shape(node, name) = &r.key else { return false };
			let same = |n: &usize| !animated.contains(n) && wears.iter().all(|w| self.inputs(w, &Key::Shown(*n)).is_empty());
			let worn = |(w, look): (&Wear, &Look)| {
				w.present[r.node] && !w.still.contains(&(*node, name.clone())) && Self::is_on(r, &look.shown, &self.defaults)
			};
			// The reader of the file asks whether the component can be seen, which is the opposite for an inverted one.
			r.deletes.is_some() && r.menu.is_none() && !r.inverted && r.within.iter().all(same) && wears.iter().zip(&looks).all(worn)
		};
		let cuts = self.rules.iter().map(steady).collect::<Vec<_>>();
		let mut cut = cuts.iter();
		let (taken, rest) = std::mem::take(&mut self.rules)
			.into_iter()
			.partition::<Vec<_>, _>(|_| cut.next() == Some(&true));
		self.rules = rest;
		let component = |r: Rule| {
			let Key::Shape(node, name) = r.key else { return None };
			Some(json!({
				"type": "nadena.dev.modular_avatar.core.ModularAvatarShapeChanger",
				"shortType": "ModularAvatarShapeChanger",
				"supportKind": "approximate",
				"target": payload::target(scene, r.node),
				"enabled": true,
				"fields": {
					"Threshold": r.deletes,
					"Shapes": [{ "Object": { "resolvedTarget": payload::target(scene, node) }, "ShapeName": name, "ChangeType": "Delete" }],
				},
			}))
		};
		taken.into_iter().filter_map(component).collect()
	}

	/// How it looks before anyone touches the menu.
	pub fn start(&self, wear: &Wear) -> Look {
		self.look(wear, &self.defaults)
	}

	/// Whether some rule turns this node on or off.
	pub fn switches(&self, node: usize) -> bool {
		self.rules.iter().any(|r| r.key == Key::Shown(node))
	}

	pub fn defaults(&self) -> Map<String, Value> {
		self.defaults.iter().map(|(k, v)| (k.clone(), json!(v))).collect()
	}

	/// Menu parameters that can change a key, directly or by hiding what a rule is in.
	fn inputs(&self, wear: &Wear, key: &Key) -> BTreeSet<String> {
		let (mut out, mut seen, mut stack) = (BTreeSet::new(), BTreeSet::new(), vec![key.clone()]);
		while let Some(key) = stack.pop() {
			if !seen.insert(key.clone()) {
				continue;
			}
			for r in self.rules.iter().filter(|r| r.key == key && wear.present[r.node]) {
				out.extend(r.menu.iter().map(|m| m.0.clone()));
				stack.extend(r.within.iter().map(|n| Key::Shown(*n)));
			}
		}
		out
	}

	/// An `FX` controller with one layer for each thing that the menu changes.
	/// It holds only what rules in `from` take part in. `shape` and `slot` tell what is there without any rule.
	#[allow(clippy::too_many_arguments)]
	pub fn controller(
		&self,
		scene: &Scene,
		wear: &Wear,
		from: &dyn Fn(usize) -> bool,
		shape: &dyn Fn(usize, &str) -> Option<f32>,
		slot: &dyn Fn(usize, usize) -> Option<Value>,
		material: &dyn Fn(usize) -> Option<Value>,
		notes: &mut Vec<String>,
	) -> Option<Value> {
		let keys = self.rules.iter().filter(|r| from(r.node)).map(|r| &r.key).collect::<BTreeSet<_>>();
		let mut layers = Vec::new();
		let mut parameters = BTreeSet::new();
		for key in keys {
			let inputs = self.inputs(wear, key).into_iter().collect::<Vec<_>>();
			if inputs.is_empty() {
				continue;
			}
			let choices = inputs
				.iter()
				.map(|p| {
					let mut all = vec![self.defaults.get(p).copied().unwrap_or(0.0)];
					let used = self.items.values().filter(|i| i.param == *p).map(|i| i.value);
					for v in std::iter::once(0.0).chain(used) {
						if !all.contains(&v) {
							all.push(v);
						}
					}
					all
				})
				.collect::<Vec<_>>();
			let count = choices.iter().try_fold(1usize, |n, c| n.checked_mul(c.len()));
			let Some(count) = count.filter(|n| *n <= MOST_COMBINATIONS) else {
				let node = match key {
					Key::Shown(n) | Key::Shape(n, _) | Key::Slot(n, _) => *n,
				};
				notes.push(format!(
					"{}: too many switches change it, so the menu leaves it alone",
					scene.path(node)
				));
				continue;
			};
			let (mut states, mut edges): (Vec<(Value, Value)>, Vec<Value>) = (Vec::new(), Vec::new());
			for n in 0..count {
				let mut rest = n;
				let mut values = self.defaults.clone();
				let mut when = Vec::new();
				for (p, all) in inputs.iter().zip(&choices) {
					let v = all[rest % all.len()];
					rest /= all.len();
					values.insert(p.clone(), v);
					when.push(json!({ "parameter": p, "mode": "Equals", "threshold": v }));
				}
				let look = self.look(wear, &values);
				let Some((value, binding)) = (match key {
					Key::Shown(n) => {
						let v = json!(f32::from(look.shown[*n]));
						Some((v.clone(), curve(&scene.path(*n), "m_IsActive", "UnityEngine.GameObject", v)))
					}
					Key::Shape(n, name) => {
						let v = look.shapes.get(&(*n, name.clone())).copied().or_else(|| shape(*n, name));
						let kind = "UnityEngine.SkinnedMeshRenderer";
						v.map(|v| (json!(v), curve(&scene.path(*n), &format!("blendShape.{name}"), kind, json!(v))))
					}
					Key::Slot(n, s) => {
						let v = look.slots.get(&(*n, *s)).map_or_else(|| slot(*n, *s), |m| material(*m));
						v.map(|v| {
							let mut b = json!({
								"path": scene.path(*n),
								"propertyName": format!("m_Materials.Array.data[{s}]"),
								"type": "UnityEngine.SkinnedMeshRenderer",
								"isPPtrCurve": true,
								"keyCount": 1,
								"firstValue": v,
								"lastValue": v,
							});
							if let Some(i) = v.get("materialIndex") {
								b["lastMaterial"] = i.clone();
							}
							(v, b)
						})
					}
				}) else {
					continue;
				};
				let at = states.iter().position(|s| s.0 == value).unwrap_or_else(|| {
					states.push((value, binding));
					states.len() - 1
				});
				edges.push(json!({
					"name": "",
					"destinationState": format!("{at}"),
					"destinationStateMachine": "",
					"isExit": false,
					"conditionCount": when.len(),
					"conditions": when,
					"duration": 0.0,
					"hasFixedDuration": true,
					"hasExitTime": false,
					"interruptionSource": "None",
					"canTransitionToSelf": false,
					"mute": false,
					"solo": false,
				}));
			}
			if states.len() < 2 {
				continue;
			}
			let list = states.iter().enumerate().map(|(i, (_, binding))| {
				let objects = binding["isPPtrCurve"] == true;
				let list = |on: bool| if on { vec![binding.clone()] } else { Vec::new() };
				json!({
					"name": format!("{i}"),
					"path": format!("{i}"),
					"motion": {
						"name": format!("{i}"),
						"type": "UnityEngine.AnimationClip",
						"motionType": "AnimationClip",
						"length": 0.0,
						"curveBindingCount": usize::from(!objects),
						"curveBindings": list(!objects),
						"objectReferenceBindingCount": usize::from(objects),
						"objectReferenceBindings": list(objects),
					},
					"transitionCount": 0,
					"transitions": [],
				})
			});
			let list = list.collect::<Vec<_>>();
			parameters.extend(inputs);
			layers.push(json!({
				"name": format!("MA {key:?}"),
				"defaultWeight": 1.0,
				"transformLoop": null,
				"visemeResetState": null,
				"blinkCycle": null,
				"defaultState": "0",
				"stateCount": list.len(),
				"states": list,
				"anyStateTransitionCount": edges.len(),
				"anyStateTransitions": edges,
			}));
		}
		let parameters = parameters
			.iter()
			.map(|p| {
				let v = self.defaults.get(p).copied().unwrap_or(0.0);
				json!({ "name": p, "type": "Float", "defaultBool": false, "defaultFloat": v, "defaultInt": 0 })
			})
			.collect::<Vec<_>>();
		(!layers.is_empty()).then(|| {
			json!({
				"name": "Modular Avatar",
				"type": "UnityEditor.Animations.AnimatorController",
				"source": "modularAvatarReactive",
				"vrcLayerType": "FX",
				"sourceTargetPath": "",
				"motionBasePath": "",
				"parameterCount": parameters.len(),
				"parameters": parameters,
				"layerCount": layers.len(),
				"layers": layers,
			})
		})
	}

	/// Menus that outfits add to the avatar's own.
	pub fn menus(&self, library: &Library, scene: &Scene) -> Vec<Value> {
		let mut out = Vec::new();
		for c in &scene.components {
			if !payload::is_modular(c, "ModularAvatarMenuInstaller") || !c.enabled() {
				continue;
			}
			let own = self.entries(library, scene, c.node, 0);
			let menu = if own.is_empty() {
				animator::menu(library, c.body.get("menuToAppend").get("guid").text(), 0, &mut Vec::new())
			} else {
				json!({ "controlCount": own.len(), "controls": own })
			};
			if menu.is_object() {
				out.push(json!({
					"type": "nadena.dev.modular_avatar.core.ModularAvatarMenuInstaller",
					"shortType": "ModularAvatarMenuInstaller",
					"supportKind": "metadata",
					"target": target(scene, c.node),
					"enabled": true,
					"fields": { "menuToAppend": menu },
				}));
			}
		}
		out
	}

	/// What a node adds to the menu it is in: itself, or what its group holds.
	fn entries(&self, library: &Library, scene: &Scene, node: usize, depth: usize) -> Vec<Value> {
		if depth > 8 {
			return Vec::new();
		}
		let below = |n: usize| {
			let all = scene.nodes[n].children.iter();
			all.flat_map(|c| self.entries(library, scene, *c, depth + 1)).collect::<Vec<_>>()
		};
		for c in scene.nodes[node].components.iter().map(|c| &scene.components[*c]) {
			if payload::is_modular(c, "ModularAvatarMenuGroup") {
				return below(scene.node(c, c.body.get("targetObject")).unwrap_or(node));
			}
			if !payload::is_modular(c, "ModularAvatarMenuItem") {
				continue;
			}
			let mut v = animator::control(library, "", c.body.get("Control"), 0, &mut Vec::new());
			let label = c.body.get("label").text();
			v["name"] = json!(if label.is_empty() { &scene.nodes[node].name } else { label });
			if let Some(i) = self.items.get(&node) {
				v["parameter"] = json!(i.param);
				v["value"] = json!(i.value);
			}
			let is_menu = self.items.get(&node).map_or(v["type"] == "SubMenu", |i| i.kind == "SubMenu");
			if is_menu && c.body.get("MenuSource").i64() == Some(1) {
				let list = below(scene.node(c, c.body.get("menuSource_otherObjectChildren")).unwrap_or(node));
				v["subMenu"] = json!({ "name": v["name"], "controlCount": list.len(), "controls": list });
			}
			return vec![v];
		}
		Vec::new()
	}
}

fn curve(path: &str, property: &str, kind: &str, value: Value) -> Value {
	json!({
		"path": path,
		"propertyName": property,
		"type": kind,
		"isPPtrCurve": false,
		"keyCount": 1,
		"firstValue": value,
		"lastValue": value,
		"constantValue": value,
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::prefab::Prefabs;

	/// A coat that changes the body while it is on, and maybe a menu entry that takes it off.
	fn coat(shapes: &str, menu: bool) -> (Library, Scene) {
		let object = |id: i64, name: &str, up: i64, parts: &str| {
			format!(
				"--- !u!1 &{id}\nGameObject:\n  m_Component:\n  - component: {{fileID: {t}}}\n{parts}  m_Name: {name}\n  m_IsActive: 1\n--- !u!4 &{t}\nTransform:\n  m_GameObject: {{fileID: {id}}}\n  m_Father: {{fileID: {up}}}\n",
				t = id + 1
			)
		};
		let list = |up: &str| format!("  - component: {{fileID: {up}}}\n");
		let part = |id: i64, node: i64, guid: &str, rest: &str| {
			format!(
				"--- !u!114 &{id}\nMonoBehaviour:\n  m_GameObject: {{fileID: {node}}}\n  m_Enabled: 1\n  m_Script: {{fileID: 11500000, guid: {guid}, type: 3}}\n{rest}"
			)
		};
		let mut text = String::from("%YAML 1.1\n");
		text += &object(10, "Root", 0, "").replace(
			"  m_Father",
			"  m_Children:\n  - {fileID: 21}\n  - {fileID: 31}\n  - {fileID: 41}\n  m_Father",
		);
		if !menu {
			text = text.replace("  - {fileID: 41}\n", "");
		}
		text += &object(20, "Body", 11, "");
		text += &object(30, "Coat", 11, &list("32"));
		text += &part(32, 30, "2db441f589c3407bb6fb5f02ff8ab541", shapes);
		if menu {
			text += &object(40, "Coat off", 11, &(list("42") + &list("43") + &list("44")));
			let entry = "  Control:\n    type: 102\n    value: 1\n  automaticValue: 1\n  isDefault: 0\n";
			text += &part(42, 40, "3b29d45007c5493d926d2cd45a489529", entry);
			let objects = "  m_objects:\n  - Object:\n      referencePath: Coat\n    Active: 0\n";
			text += &part(43, 40, "a162bb8ec7e24a5abcf457887f1df3fa", objects);
			text += &part(44, 40, "7ef83cb0c23d4d7c9d41021e544a1978", "");
		}
		let mut library = Library::default();
		library.bundle("a", "a.prefab".into(), String::new(), text.as_bytes());
		let mut scene = Scene::default();
		scene.add(&Prefabs::new(&library).open("a").unwrap(), None).unwrap();
		(library, scene)
	}

	fn all_on(scene: &Scene) -> Wear {
		let shown = scene.nodes.iter().map(|n| n.active).collect::<Vec<_>>();
		Wear {
			present: vec![true; shown.len()],
			shown,
			off: Vec::new(),
			still: HashSet::new(),
		}
	}

	/// Gets the body, the coat, what is worn, and what an animator switches.
	type Change = dyn Fn(usize, usize, &mut Vec<Wear>, &mut HashSet<usize>);

	#[test]
	fn a_part_is_deleted_only_when_nothing_can_bring_it_back() {
		let shapes = "  m_shapes:\n  - Object:\n      referencePath: Body\n    ShapeName: hide\n    ChangeType: 0\n    Value: 0\n";
		let cut = |menu: bool, change: &Change| {
			let (library, scene) = coat(shapes, menu);
			let mut r = Reactions::read(&library, &scene);
			let (body, coat) = (scene.child(0, "Body").unwrap(), scene.child(0, "Coat").unwrap());
			let (mut wears, mut animated) = (vec![all_on(&scene)], HashSet::new());
			change(body, coat, &mut wears, &mut animated);
			let cuts = r.take_cuts(&scene, &wears, &animated);
			let shape = r.start(&wears[0]).shapes.get(&(body, "hide".to_string())).copied();
			(cuts, shape)
		};
		let (cuts, shape) = cut(false, &|_, _, _, _| {});
		assert_eq!((cuts.len(), shape), (1, None));
		assert_eq!(cuts[0]["fields"]["Shapes"][0]["ChangeType"], "Delete");
		assert_eq!(cuts[0]["fields"]["Shapes"][0]["ShapeName"], "hide");
		assert!(cuts[0]["target"]["path"].as_str().unwrap().ends_with("Coat"));

		// A menu, an animator or another set of clothes takes the coat off, or the shape is to be left alone.
		assert_eq!(cut(true, &|_, _, _, _| {}), (Vec::new(), Some(100.0)));
		assert_eq!(
			cut(false, &|_, coat, _, animated| animated.extend([coat])),
			(Vec::new(), Some(100.0))
		);
		let bare = |_: usize, coat: usize, wears: &mut Vec<Wear>, _: &mut HashSet<usize>| {
			let mut other = wears[0].clone();
			other.shown[coat] = false;
			wears.push(other);
		};
		assert_eq!(cut(false, &bare), (Vec::new(), Some(100.0)));
		let still = |body: usize, _: usize, wears: &mut Vec<Wear>, _: &mut HashSet<usize>| {
			wears[0].still.insert((body, "hide".to_string()));
		};
		assert_eq!(cut(false, &still), (Vec::new(), None));
	}

	#[test]
	fn a_switch_takes_the_coat_off_and_lets_go_of_the_body() {
		let shapes = "  m_shapes:\n  - Object:\n      referencePath: Body\n    ShapeName: slim\n    ChangeType: 1\n    Value: 60\n";
		let (library, scene) = coat(shapes, true);
		let r = Reactions::read(&library, &scene);
		let wear = all_on(&scene);
		let (body, coat) = (scene.child(0, "Body").unwrap(), scene.child(0, "Coat").unwrap());
		let slim = (body, "slim".to_string());
		let start = r.start(&wear);
		assert!(start.shown[coat] && start.shapes[&slim] == 60.0);
		let param = r.defaults.keys().next().unwrap().clone();
		let off = r.look(&wear, &BTreeMap::from([(param.clone(), 1.0)]));
		assert!(!off.shown[coat] && !off.shapes.contains_key(&slim));

		// Nobody can turn on what is left out, and a shape can be kept as it is.
		let without = Wear {
			off: vec![coat],
			..wear.clone()
		};
		assert!(!r.start(&without).shown[coat] && !r.start(&without).shapes.contains_key(&slim));
		let still = Wear {
			still: HashSet::from([slim.clone()]),
			..wear.clone()
		};
		assert!(r.start(&still).shown[coat] && !r.start(&still).shapes.contains_key(&slim));

		let menu = &r.menus(&library, &scene)[0]["fields"]["menuToAppend"]["controls"][0];
		assert_eq!(
			(menu["name"].as_str(), menu["parameter"].as_str()),
			(Some("Coat off"), Some(param.as_str()))
		);
		let mut notes = Vec::new();
		let fx = r
			.controller(&scene, &wear, &|_| true, &|_, _| Some(5.0), &|_, _| None, &|_| None, &mut notes)
			.unwrap();
		assert_eq!((fx["layers"].as_array().unwrap().len(), notes.len()), (2, 0));
		let ends = |layer: usize, value: f64| {
			let l = &fx["layers"][layer];
			let edges = l["anyStateTransitions"].as_array().unwrap();
			let edge = edges.iter().find(|e| e["conditions"][0]["threshold"] == value).unwrap();
			let state: usize = edge["destinationState"].as_str().unwrap().parse().unwrap();
			l["states"][state]["motion"]["curveBindings"][0]["lastValue"].as_f64().unwrap()
		};
		assert_eq!((ends(0, 0.0), ends(0, 1.0)), (1.0, 0.0));
		assert_eq!((ends(1, 0.0), ends(1, 1.0)), (60.0, 5.0));
	}
}
