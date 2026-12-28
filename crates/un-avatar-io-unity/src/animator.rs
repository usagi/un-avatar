//! Animator controllers and expression menus, in the words of the Unity exporter.
//!
//! `un-avatar-io-gltf` turns them into dials, switches and faces.

use std::collections::{BTreeSet, HashMap, HashSet};

use glam::{EulerRot, Quat, Vec4};
use serde_json::{Map, Value, json};

use crate::package::Library;
use crate::payload::{self, target};
use crate::scene::{Component, Scene};
use crate::yaml::{self, Document, Yaml};

const MOST_CONTROLLERS: usize = 64;
const MOST_LAYERS: usize = 512;
const MOST_STATES: usize = 192;
/// How deep blend trees and menus may be nested.
const DEEPEST: usize = 4;

fn number(v: &Yaml, key: &str) -> f32 {
	v.get(key).f32().unwrap_or(0.0)
}

fn id(v: &Yaml) -> i64 {
	v.get("fileID").i64().unwrap_or(0)
}

fn pick(v: &Yaml, names: &[(i64, &'static str)]) -> &'static str {
	names.iter().find(|n| Some(n.0) == v.i64()).map_or("", |n| n.1)
}

/// One key of an animation curve.
#[derive(Clone, Copy, Debug)]
struct Key {
	time: f32,
	value: f32,
	/// The slope and its weight, before and after the key.
	before: (f32, f32),
	after: (f32, f32),
}

#[derive(Clone, Debug, Default)]
pub struct Curve(Vec<Key>);

impl Curve {
	pub fn read(v: &Yaml) -> Self {
		let third = 1.0 / 3.0;
		let key = |k: &Yaml| {
			let mode = k.get("weightedMode").i64().unwrap_or(0);
			let weight = |bit: i64, name: &str| if mode & bit != 0 { number(k, name) } else { third };
			Key {
				time: number(k, "time"),
				value: number(k, "value"),
				before: (number(k, "inSlope"), weight(1, "inWeight")),
				after: (number(k, "outSlope"), weight(2, "outWeight")),
			}
		};
		Self(v.get("m_Curve").items().iter().map(key).collect())
	}

	pub fn at(&self, time: f32) -> f32 {
		let next = self.0.partition_point(|k| k.time <= time);
		let (a, b) = match (next.checked_sub(1).map(|i| self.0[i]), self.0.get(next)) {
			(Some(a), Some(b)) => (a, *b),
			(Some(k), None) => return k.value,
			(None, Some(k)) => return k.value,
			(None, None) => return 0.0,
		};
		let width = b.time - a.time;
		let (out, into) = (a.after.0, b.before.0);
		if !out.is_finite() || !into.is_finite() || width <= 0.0 {
			// A step holds its value until the next key.
			return a.value;
		}
		let x = (time - a.time) / width;
		let (x1, x2) = (a.after.1, 1.0 - b.before.1);
		let bezier = |t: f32, p1: f32, p2: f32| {
			let u = 1.0 - t;
			3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
		};
		// Without weights, time runs evenly and `t` is `x` itself.
		let (mut low, mut high, mut t) = (0.0f32, 1.0f32, x);
		if (x1 - 1.0 / 3.0).abs() > 1e-5 || (x2 - 2.0 / 3.0).abs() > 1e-5 {
			for _ in 0..24 {
				if bezier(t, x1, x2) < x {
					low = t
				} else {
					high = t
				}
				t = (low + high) / 2.0;
			}
		}
		let (y1, y2) = (a.value + out * width * x1, b.value - into * width * b.before.1);
		let u = 1.0 - t;
		u * u * u * a.value + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * b.value
	}

	/// The value, when no key changes it.
	fn constant(&self) -> Option<f32> {
		let first = self.0.first()?.value;
		// Between equal keys, the slopes may still bend it away. An endless slope is a step.
		let flat = |slope: f32| !slope.is_finite() || slope.abs() <= 0.0001;
		let level = self
			.0
			.windows(2)
			.all(|k| flat(k[0].after.0) && flat(k[1].before.0) || !k[0].after.0.is_finite() || !k[1].before.0.is_finite());
		(level && self.0.iter().all(|k| (k.value - first).abs() <= 0.0001)).then_some(first)
	}
}

/// What a curve moves.
struct Track {
	path: String,
	property: String,
	kind: &'static str,
	curve: Curve,
}

/// Path, property, kind, and what each key puts there.
type ObjectCurve = (String, String, &'static str, Vec<(i64, String)>);

struct Clip {
	guid: String,
	name: String,
	tracks: Vec<Track>,
	objects: Vec<ObjectCurve>,
	length: f32,
	loops: bool,
}

fn class_name(v: &Yaml) -> &'static str {
	let known = [
		(1, "UnityEngine.GameObject"),
		(4, "UnityEngine.Transform"),
		(23, "UnityEngine.MeshRenderer"),
		(95, "UnityEngine.Animator"),
		(137, "UnityEngine.SkinnedMeshRenderer"),
		(198, "UnityEngine.ParticleSystem"),
		(199, "UnityEngine.ParticleSystemRenderer"),
	];
	pick(v, &known)
}

fn is_action(property: &str) -> bool {
	matches!(property, "m_IsActive" | "m_Enabled") || ["blendShape.", "material.", "m_Materials."].iter().any(|p| property.starts_with(p))
}

impl Clip {
	fn read(guid: &str, d: &Document) -> Self {
		let b = &d.body;
		let mut tracks = Vec::new();
		for c in b.get("m_FloatCurves").items() {
			tracks.push(Track {
				path: c.get("path").text().to_string(),
				property: c.get("attribute").text().to_string(),
				kind: class_name(c.get("classID")),
				curve: Curve::read(c.get("curve")),
			});
		}
		for (list, property) in [
			("m_PositionCurves", "m_LocalPosition"),
			("m_ScaleCurves", "m_LocalScale"),
			("m_EulerCurves", "localEulerAnglesRaw"),
			("m_RotationCurves", "m_LocalRotation"),
		] {
			for c in b.get(list).items() {
				let axes = if list == "m_RotationCurves" {
					&["x", "y", "z", "w"][..]
				} else {
					&["x", "y", "z"]
				};
				for axis in axes {
					// The keys hold all axes at once.
					let part = |k: &Yaml| {
						let slope = |name: &str| (number(k.get(name), axis), 1.0 / 3.0);
						Key {
							time: number(k, "time"),
							value: number(k.get("value"), axis),
							before: slope("inSlope"),
							after: slope("outSlope"),
						}
					};
					tracks.push(Track {
						path: c.get("path").text().to_string(),
						property: format!("{property}.{axis}"),
						kind: "UnityEngine.Transform",
						curve: Curve(c.get("curve").get("m_Curve").items().iter().map(part).collect()),
					});
				}
			}
		}
		let mut objects = Vec::new();
		let mut length = 0.0f32;
		for c in b.get("m_PPtrCurves").items() {
			let keys = c.get("curve").items();
			length = keys.iter().map(|k| number(k, "time")).fold(length, f32::max);
			let value = |k: &Yaml| (id(k.get("value")), k.get("value").get("guid").text().to_string());
			objects.push((
				c.get("path").text().to_string(),
				c.get("attribute").text().to_string(),
				class_name(c.get("classID")),
				keys.iter().map(value).collect(),
			));
		}
		let ends = tracks.iter().filter_map(|t| t.curve.0.last()).map(|k| k.time);
		let length = ends.fold(length, f32::max);
		let empty = tracks.is_empty() && objects.is_empty();
		Self {
			guid: guid.to_string(),
			name: b.get("m_Name").text().to_string(),
			tracks,
			objects,
			// Unity gives a clip without curves one second.
			length: if empty { 1.0 } else { length },
			loops: b.get("m_AnimationClipSettings").get("m_LoopTime").flag(),
		}
	}

	/// A face that moves while it is shown, such as chewing.
	fn play(&self, speed: f32) -> Option<Value> {
		if !(speed > 0.0 && self.length > 0.0 && self.length <= 10.0) {
			return None;
		}
		let steps = ((self.length * 30.0).ceil() as usize).max(1);
		let moving = |t: &&Track| t.property.starts_with("blendShape.") && !t.curve.0.is_empty() && t.curve.constant().is_none();
		let curves = self.tracks.iter().filter(moving).map(|t| {
			let samples = (0..=steps).map(|i| t.curve.at(self.length * i as f32 / steps as f32));
			let mut c = header(&t.path, &t.property, t.kind, false);
			c["samples"] = json!(samples.collect::<Vec<_>>());
			c
		});
		let curves = curves.collect::<Vec<_>>();
		(!curves.is_empty()).then(|| json!({ "seconds": self.length / speed, "loop": self.loops, "curves": curves }))
	}

	fn is_empty(&self) -> bool {
		self.tracks.is_empty() && self.objects.is_empty()
	}

	/// How many steps of 1/60 s cover it.
	fn frames(&self) -> usize {
		(self.length * 60.0).ceil() as usize
	}
}

fn header(path: &str, property: &str, kind: &str, objects: bool) -> Value {
	json!({ "path": path, "propertyName": property, "type": kind, "isPPtrCurve": objects })
}

/// Everything one controller file holds, by file ID.
struct File<'a>(HashMap<i64, &'a Document>);

impl<'a> File<'a> {
	fn get(&self, v: &Yaml) -> Option<&'a Yaml> {
		self.0.get(&id(v)).map(|d| &d.body)
	}
	fn list(&self, v: &'a Yaml, key: &str) -> Vec<&'a Yaml> {
		v.get(key).items().iter().filter_map(|r| self.get(r)).collect()
	}
	/// The states of a machine itself, not of those inside it.
	fn states(&self, machine: &'a Yaml) -> Vec<&'a Yaml> {
		let list = machine.get("m_ChildStates").items().iter();
		list.filter_map(|s| self.get(s.get("m_State"))).collect()
	}
}

pub struct Animators<'a> {
	library: &'a Library,
	/// Where each material went in the file being written.
	materials: &'a dyn Fn(&str) -> Option<usize>,
	clips: HashMap<String, Option<std::rc::Rc<Clip>>>,
}

fn conditions(edge: &Yaml) -> impl Iterator<Item = (&str, &'static str, f32)> {
	let modes = [(1, "If"), (2, "IfNot"), (3, "Greater"), (4, "Less"), (6, "Equals"), (7, "NotEqual")];
	let list = edge.get("m_Conditions").items().iter();
	list.map(move |c| {
		(
			c.get("m_ConditionEvent").text(),
			pick(c.get("m_ConditionMode"), &modes),
			number(c, "m_EventTreshold"),
		)
	})
}

fn transition(file: &File, edge: &Yaml) -> Value {
	let name = |key: &str| file.get(edge.get(key)).map_or("", |s| s.get("m_Name").text());
	let when = conditions(edge)
		.map(|(parameter, mode, threshold)| json!({ "parameter": parameter, "mode": mode, "threshold": threshold }))
		.collect::<Vec<_>>();
	let interruption = [
		(0, "None"),
		(1, "Source"),
		(2, "Destination"),
		(3, "SourceThenDestination"),
		(4, "DestinationThenSource"),
	];
	json!({
		"name": edge.get("m_Name").text(),
		"destinationState": name("m_DstState"),
		"destinationStateMachine": name("m_DstStateMachine"),
		"isExit": edge.get("m_IsExit").flag(),
		"conditionCount": when.len(),
		"conditions": when,
		"duration": number(edge, "m_TransitionDuration"),
		"hasFixedDuration": edge.get("m_HasFixedDuration").flag(),
		"hasExitTime": edge.get("m_HasExitTime").flag(),
		"interruptionSource": pick(edge.get("m_InterruptionSource"), &interruption),
		"canTransitionToSelf": edge.get("m_CanTransitionToSelf").flag(),
		"mute": edge.get("m_Mute").flag(),
		"solo": edge.get("m_Solo").flag(),
	})
}

/// Who moves the eyelids while VRChat is in this state, where the state says so.
fn eye_tracking(file: &File, state: &Yaml) -> Option<&'static str> {
	let behaviours = file.list(state, "m_StateMachineBehaviours");
	behaviours.into_iter().find_map(|b| match b.get("trackingEyes").i64()? {
		1 => Some("Tracking"),
		2 => Some("Animation"),
		_ => None,
	})
}

/// A layer that always has its full say.
fn is_plain(layer: &Yaml, weight: f32) -> bool {
	weight == 1.0
		&& id(layer.get("m_Mask")) == 0
		&& layer.get("m_SyncedLayerIndex").i64().unwrap_or(-1) == -1
		&& layer.get("m_BlendingMode").i64().unwrap_or(0) == 0
}

/// A state that plays its clip once at its own speed.
fn is_even(state: &Yaml) -> bool {
	number(state, "m_Speed") == 1.0
		&& number(state, "m_CycleOffset") == 0.0
		&& !["m_SpeedParameterActive", "m_TimeParameterActive", "m_CycleOffsetParameterActive"]
			.iter()
			.any(|k| state.get(k).flag())
}

impl<'a> Animators<'a> {
	pub fn new(library: &'a Library, materials: &'a dyn Fn(&str) -> Option<usize>) -> Self {
		Self {
			library,
			materials,
			clips: HashMap::new(),
		}
	}

	fn asset(&self, guid: &str, kind: &str, name: &str) -> Value {
		let mut v = json!({ "name": name, "type": kind });
		if let Some(a) = self.library.assets.get(guid) {
			v["assetPath"] = json!(a.path);
			v["assetGuid"] = json!(guid);
		}
		v
	}

	fn clip(&mut self, guid: &str) -> Option<std::rc::Rc<Clip>> {
		if let Some(c) = self.clips.get(guid) {
			return c.clone();
		}
		let docs = self.library.text(guid).map(|t| yaml::documents(&t));
		let doc = docs.and_then(|d| d.into_iter().find(|d| d.class == 74));
		let clip = doc.map(|d| std::rc::Rc::new(Clip::read(guid, &d)));
		self.clips.insert(guid.to_string(), clip.clone());
		clip
	}

	fn motion_clip(&mut self, motion: &Yaml) -> Option<std::rc::Rc<Clip>> {
		let guid = motion.get("guid").text().to_string();
		self.clip(&guid)
	}

	fn clip_json(&self, clip: &Clip) -> Value {
		let mut curves = Vec::new();
		for t in clip.tracks.iter().filter(|t| is_action(&t.property)) {
			let keys = &t.curve.0;
			let mut v = header(&t.path, &t.property, t.kind, false);
			v["keyCount"] = json!(keys.len());
			if let (Some(first), Some(last)) = (keys.first(), keys.last()) {
				v["firstValue"] = json!(first.value);
				v["lastValue"] = json!(last.value);
				if let Some(value) = t.curve.constant() {
					v["constantValue"] = json!(value);
				} else if t.kind == "UnityEngine.GameObject" && t.property == "m_IsActive" {
					let list = keys.iter().map(|k| json!({ "time": k.time, "visible": k.value > 0.5 }));
					v["visibilityKeys"] = list.collect();
				} else if t.property == "material._DissolveParams.z" && last.time > 0.0 && last.time <= 60.0 {
					let frames = 0..=(last.time * 60.0).ceil() as usize;
					let samples = frames.map(|i| t.curve.at((i as f32 / 60.0).min(last.time)));
					v["dissolveSamples60Hz"] = json!(samples.collect::<Vec<_>>());
				}
			}
			curves.push(v);
		}
		let mut objects = Vec::new();
		for (path, property, kind, keys) in clip.objects.iter().filter(|o| is_action(&o.1)) {
			let mut v = header(path, property, kind, true);
			v["keyCount"] = json!(keys.len());
			let material = |guid: &str| {
				let name = self.library.assets.get(guid)?.path.rsplit('/').next()?;
				let name = name.strip_suffix(".mat")?;
				Some(self.asset(guid, "UnityEngine.Material", name))
			};
			if let (Some(first), Some(last)) = (keys.first(), keys.last()) {
				v["firstValue"] = json!(material(&first.1));
				v["lastValue"] = json!(material(&last.1));
				if let Some(i) = (self.materials)(&last.1) {
					v["lastMaterial"] = json!(i);
				}
			}
			objects.push(v);
		}
		let mut v = self.asset(&clip.guid, "UnityEngine.AnimationClip", &clip.name);
		v["motionType"] = json!("AnimationClip");
		v["length"] = json!(clip.length);
		v["curveBindingCount"] = json!(curves.len());
		v["curveBindings"] = json!(curves);
		v["objectReferenceBindingCount"] = json!(objects.len());
		v["objectReferenceBindings"] = json!(objects);
		v
	}

	/// A clip or a blend tree. `home` is the file that the reference is written in.
	fn motion(&mut self, home: (&str, &File), motion: &Yaml, depth: usize) -> Value {
		if id(motion) == 0 || depth > DEEPEST {
			return Value::Null;
		}
		let guid = motion.get("guid").text().to_string();
		if guid.is_empty() {
			let Some(tree) = home.1.0.get(&id(motion)).filter(|d| d.class == 206) else {
				return Value::Null;
			};
			return self.tree(home, &tree.body, depth);
		}
		if let Some(clip) = self.clip(&guid) {
			return self.clip_json(&clip);
		}
		let Some(text) = self.library.text(&guid) else { return Value::Null };
		let docs = yaml::documents(&text);
		let file = File(docs.iter().map(|d| (d.id, d)).collect());
		match file.0.get(&id(motion)).filter(|d| d.class == 206) {
			Some(tree) => self.tree((&guid, &file), &tree.body, depth),
			None => Value::Null,
		}
	}

	fn tree(&mut self, home: (&str, &File), tree: &Yaml, depth: usize) -> Value {
		let mut children = Vec::new();
		for c in tree.get("m_Childs").items() {
			let mut v = self.motion(home, c.get("m_Motion"), depth + 1);
			if v.is_object() {
				v["threshold"] = json!(number(c, "m_Threshold"));
				v["position"] = json!({ "x": number(c.get("m_Position"), "x"), "y": number(c.get("m_Position"), "y") });
				v["timeScale"] = json!(number(c, "m_TimeScale"));
				v["directBlendParameter"] = json!(c.get("m_DirectBlendParameter").text());
			}
			children.push(v);
		}
		let kinds = [
			(0, "Simple1D"),
			(1, "SimpleDirectional2D"),
			(2, "FreeformDirectional2D"),
			(3, "FreeformCartesian2D"),
			(4, "Direct"),
		];
		let mut v = self.asset(home.0, "UnityEditor.Animations.BlendTree", tree.get("m_Name").text());
		v["motionType"] = json!("BlendTree");
		v["blendType"] = json!(pick(tree.get("m_BlendType"), &kinds));
		v["blendParameter"] = json!(tree.get("m_BlendParameter").text());
		v["blendParameterY"] = json!(tree.get("m_BlendParameterY").text());
		v["childCount"] = json!(children.len());
		v["children"] = json!(children);
		v
	}

	fn state(&mut self, home: (&str, &File), state: &Yaml, path: String) -> Value {
		let edges = home.1.list(state, "m_Transitions").into_iter().map(|e| transition(home.1, e));
		let edges = edges.collect::<Vec<_>>();
		let mut v = json!({
			"name": state.get("m_Name").text(),
			"path": path,
			"motion": self.motion(home, state.get("m_Motion"), 0),
			"transitionCount": edges.len(),
			"transitions": edges,
		});
		if let Some(eyes) = eye_tracking(home.1, state) {
			v["trackingEyes"] = json!(eyes);
		}
		// A dial moves through its clip: the menu value is the time, from 0 to 1.
		let dial = state.get("m_TimeParameter").text();
		if state.get("m_TimeParameterActive").flag() && !dial.is_empty() {
			v["timeParameter"] = json!(dial);
			if let Some(clip) = self.motion_clip(state.get("m_Motion")) {
				let mut curves = Vec::new();
				for t in clip.tracks.iter().filter(|t| is_action(&t.property) && !t.curve.0.is_empty()) {
					let steps = if t.curve.constant().is_some() { 1 } else { 60 };
					let samples = (0..=steps).map(|i| t.curve.at(clip.length * i as f32 / steps as f32));
					let mut c = header(&t.path, &t.property, t.kind, false);
					c["samples"] = json!(samples.collect::<Vec<_>>());
					curves.push(c);
				}
				v["timeCurves"] = json!(curves);
			}
		} else if let Some(play) = self
			.motion_clip(state.get("m_Motion"))
			.and_then(|c| c.play(number(state, "m_Speed")))
		{
			v["playCurves"] = play;
		}
		v
	}

	fn machine(&mut self, home: (&str, &File), machine: &Yaml, path: &str, states: &mut Vec<Value>, any: &mut Vec<Value>, depth: usize) {
		let join = |name: &str| {
			if path.is_empty() {
				name.to_string()
			} else {
				format!("{path}/{name}")
			}
		};
		any.extend(
			home.1
				.list(machine, "m_AnyStateTransitions")
				.into_iter()
				.map(|e| transition(home.1, e)),
		);
		for s in home.1.states(machine) {
			if states.len() >= MOST_STATES {
				return;
			}
			let v = self.state(home, s, join(s.get("m_Name").text()));
			states.push(v);
		}
		for m in machine.get("m_ChildStateMachines").items() {
			// A broken file could hold a machine that contains itself.
			if let Some(m) = home.1.get(m.get("m_StateMachine")).filter(|_| depth < 16) {
				self.machine(home, m, &join(m.get("m_Name").text()), states, any, depth + 1);
			}
		}
	}

	fn layer(&mut self, home: (&str, &File), layer: &Yaml, weight: f32, defaults: &Map<String, Value>) -> Value {
		let machine = home.1.get(layer.get("m_StateMachine"));
		let (mut states, mut any) = (Vec::new(), Vec::new());
		if let Some(m) = machine {
			self.machine(home, m, "", &mut states, &mut any, 0);
		}
		let ends = any.iter().filter_map(|e| e["destinationState"].as_str()).filter(|n| !n.is_empty());
		let ends = ends.collect::<HashSet<_>>();
		if !ends.is_empty() {
			states.retain(|s| s["name"].as_str().is_some_and(|n| ends.contains(n)));
		}
		let first = machine.and_then(|m| home.1.get(m.get("m_DefaultState")));
		let entry = machine.map(|m| home.1.list(m, "m_EntryTransitions")).unwrap_or_default();
		let entry = entry.into_iter().map(|e| transition(home.1, e)).collect::<Vec<_>>();
		json!({
			"name": layer.get("m_Name").text(),
			"defaultWeight": weight,
			"transformLoop": machine.and_then(|m| self.transform_loop(home.1, layer, m, weight)),
			"visemeResetState": machine.and_then(|m| self.viseme_reset(home.1, layer, m, weight)),
			"blinkCycle": machine.and_then(|m| self.blink(home.1, layer, m, weight, defaults)),
			"defaultState": first.map(|s| s.get("m_Name").text()),
			"stateCount": states.len(),
			"states": states,
			"anyStateTransitionCount": any.len(),
			"anyStateTransitions": any,
			"entryTransitions": entry,
		})
	}

	/// An accessory that always moves the same way.
	fn transform_loop(&mut self, file: &File, layer: &Yaml, machine: &Yaml, weight: f32) -> Option<Value> {
		let none = |key: &str| machine.get(key).items().is_empty();
		if !is_plain(layer, weight)
			|| machine.get("m_ChildStates").items().len() != 1
			|| !none("m_ChildStateMachines")
			|| !none("m_AnyStateTransitions")
			|| !none("m_EntryTransitions")
		{
			return None;
		}
		let state = file.get(machine.get("m_DefaultState"))?;
		if !state.get("m_Transitions").items().is_empty()
			|| !is_even(state)
			|| state.get("m_Mirror").flag()
			|| state.get("m_MirrorParameterActive").flag()
		{
			return None;
		}
		let clip = self.motion_clip(state.get("m_Motion"))?;
		if !clip.loops || !(clip.length > 0.0 && clip.length <= 60.0) {
			return None;
		}
		let moves = clip
			.tracks
			.iter()
			.filter(|t| t.kind == "UnityEngine.Transform" && !t.path.is_empty());
		let mut paths = Vec::new();
		for t in moves {
			if !paths.contains(&t.path.as_str()) {
				paths.push(&t.path);
			}
		}
		let frames = clip.frames();
		let mut tracks = Vec::new();
		for path in paths {
			for (channel, name) in [
				("m_LocalPosition", "translation"),
				("localEulerAnglesRaw", "rotation"),
				("m_LocalRotation", "rotation"),
			] {
				let axis = |a: &str| {
					let property = format!("{channel}.{a}");
					clip.tracks
						.iter()
						.find(|t| t.path == path && t.property == property)
						.map(|t| &t.curve)
				};
				let (Some(x), Some(y), Some(z)) = (axis("x"), axis("y"), axis("z")) else {
					continue;
				};
				let w = axis("w");
				// Angles are what the author wrote. Unity leaves them out of clips that came with a model.
				if channel == "m_LocalRotation"
					&& (w.is_none() || tracks.iter().any(|t: &Value| t["path"] == *path && t["channel"] == name))
				{
					continue;
				}
				let samples = (0..=frames).map(|i| {
					let t = clip.length * i as f32 / frames as f32;
					let v = [x.at(t), y.at(t), z.at(t)];
					if let Some(w) = w {
						let q = Vec4::new(v[0], v[1], v[2], w.at(t))
							.try_normalize()
							.map_or(Quat::IDENTITY, Quat::from_vec4);
						return json!([q.x, -q.y, -q.z, q.w]);
					}
					if name == "translation" {
						return json!([-v[0], v[1], v[2]]);
					}
					let [x, y, z] = v.map(f32::to_radians);
					let q = Quat::from_euler(EulerRot::YXZ, y, x, z);
					json!([q.x, -q.y, -q.z, q.w])
				});
				tracks.push(json!({ "path": path, "channel": name, "samples": samples.collect::<Vec<_>>() }));
			}
		}
		(!tracks.is_empty()).then(|| json!({ "seconds": clip.length, "tracks": tracks }))
	}

	/// The state that only puts a talking mouth back to zero.
	fn viseme_reset(&mut self, file: &File, layer: &Yaml, machine: &Yaml, weight: f32) -> Option<String> {
		let none = |key: &str| machine.get(key).items().is_empty();
		if !is_plain(layer, weight) || !none("m_AnyStateTransitions") || !none("m_EntryTransitions") || !none("m_ChildStateMachines") {
			return None;
		}
		let switches = |edge: &Yaml, speaking: bool| {
			let when = conditions(edge).collect::<Vec<_>>();
			let set = |key: &str| edge.get(key).flag();
			let [("Viseme", mode, value)] = when[..] else { return false };
			file.get(edge.get("m_DstState")).is_some()
				&& !set("m_IsExit")
				&& !set("m_HasExitTime")
				&& !set("m_Mute")
				&& !set("m_Solo")
				&& number(edge, "m_TransitionDuration") == 0.0
				&& match speaking {
					true => (mode, value) == ("NotEqual", 0.0) || (mode, value) == ("Greater", 0.5),
					false => (mode, value) == ("Equals", 0.0) || (mode, value) == ("Less", 0.5),
				}
		};
		let start = id(machine.get("m_DefaultState"));
		for child in machine.get("m_ChildStates").items() {
			let here = id(child.get("m_State"));
			let Some(idle) = file.get(child.get("m_State")) else { continue };
			if id(idle.get("m_Motion")) != 0 && !self.motion_clip(idle.get("m_Motion")).is_some_and(|c| c.is_empty()) {
				continue;
			}
			let edges = file.list(idle, "m_Transitions");
			let Some(first) = edges.first().filter(|e| switches(e, true)) else {
				continue;
			};
			let there = id(first.get("m_DstState"));
			let active = file.get(first.get("m_DstState"))?;
			let back = file.list(active, "m_Transitions");
			let [back] = back[..] else { continue };
			if ![here, there].contains(&start) || !switches(back, false) || id(back.get("m_DstState")) != here {
				continue;
			}
			let Some(clip) = self.motion_clip(active.get("m_Motion")) else {
				continue;
			};
			if !clip.objects.is_empty() || clip.tracks.is_empty() {
				continue;
			}
			let resets = clip.tracks.iter().all(|t| {
				t.kind == "UnityEngine.SkinnedMeshRenderer" && t.property.starts_with("blendShape.") && t.curve.constant() == Some(0.0)
			});
			return resets.then(|| active.get("m_Name").text().to_string());
		}
		None
	}

	/// Wait, look whether blinking is allowed, close the eyes, and start over.
	fn blink(&mut self, file: &File, layer: &Yaml, machine: &Yaml, weight: f32, set: &Map<String, Value>) -> Option<Value> {
		let none = |key: &str| machine.get(key).items().is_empty();
		let name = layer.get("m_Name").text().to_ascii_lowercase();
		if !is_plain(layer, weight) || !name.contains("blink") || !none("m_EntryTransitions") || !none("m_ChildStateMachines") {
			return None;
		}
		let plain = |s: &Yaml| is_even(s) && s.get("m_StateMachineBehaviours").items().is_empty();
		let at_once = |e: &Yaml| {
			!e.get("m_Mute").flag()
				&& !e.get("m_Solo").flag()
				&& !e.get("m_IsExit").flag()
				&& file.get(e.get("m_DstState")).is_some()
				&& number(e, "m_TransitionDuration") == 0.0
				&& number(e, "m_TransitionOffset") == 0.0
		};
		let timed = |e: &Yaml| at_once(e) && e.get("m_HasExitTime").flag() && number(e, "m_ExitTime") > 0.0;
		let start = id(machine.get("m_DefaultState"));
		let idle = file.get(machine.get("m_DefaultState")).filter(|s| plain(s))?;
		let pause = self.motion_clip(idle.get("m_Motion")).filter(|c| c.is_empty())?;
		let [wait] = file.list(idle, "m_Transitions")[..] else {
			return None;
		};
		let check = file.get(wait.get("m_DstState")).filter(|s| timed(wait) && plain(s))?;
		let look = self.motion_clip(check.get("m_Motion")).filter(|c| c.is_empty())?;
		let edges = file.list(check, "m_Transitions");
		let [retry, gates @ ..] = &edges[..] else { return None };
		if gates.is_empty() || !timed(retry) || id(retry.get("m_DstState")) != start {
			return None;
		}
		let goal = id(gates[0].get("m_DstState"));
		let active = file.get(gates[0].get("m_DstState")).filter(|s| plain(s))?;
		let [back] = file.list(active, "m_Transitions")[..] else {
			return None;
		};
		let clip = self.motion_clip(active.get("m_Motion"))?;
		if !(clip.length > 0.0 && clip.length <= 10.0)
			|| !clip.objects.is_empty()
			|| !timed(back)
			|| number(back, "m_ExitTime") != 1.0
			|| id(back.get("m_DstState")) != start
		{
			return None;
		}
		let blockers = file.list(machine, "m_AnyStateTransitions");
		let gated = |e: &&Yaml| at_once(e) && !e.get("m_HasExitTime").flag() && !e.get("m_Conditions").items().is_empty();
		if !gates.iter().all(|e| gated(e) && id(e.get("m_DstState")) == goal)
			|| !blockers.iter().all(|e| gated(e) && id(e.get("m_DstState")) != goal)
		{
			return None;
		}
		let all = [wait, back]
			.into_iter()
			.chain(edges.iter().copied())
			.chain(blockers.iter().copied());
		let inputs = all.flat_map(|e| conditions(e).map(|c| c.0)).collect::<BTreeSet<_>>();
		let defaults = inputs.into_iter().filter_map(|n| Some((n.to_string(), set.get(n)?.clone())));
		let defaults = defaults.collect::<Map<_, _>>();
		let (mut curves, mut eyelids) = (Vec::new(), Vec::new());
		for t in &clip.tracks {
			let shape = t.property.strip_prefix("blendShape.")?;
			if t.kind != "UnityEngine.SkinnedMeshRenderer" || t.path.is_empty() || curves.len() >= 64 {
				return None;
			}
			let samples = (0..=clip.frames()).map(|i| t.curve.at(i as f32 / 60.0) * 0.01).collect::<Vec<_>>();
			let word = shape.to_ascii_lowercase();
			let open = |v: Option<&f32>| v.is_some_and(|v| v.abs() < 0.001);
			if (word.contains("blink") || word.contains("close"))
				&& open(samples.first())
				&& open(samples.last())
				&& samples.iter().any(|v| *v >= 0.9)
			{
				eyelids.push(shape);
			}
			curves.push(json!({ "path": t.path, "propertyName": t.property, "samples": samples }));
		}
		if eyelids.is_empty() {
			return None;
		}
		let list = |edges: &[&Yaml]| edges.iter().map(|e| transition(file, e)).collect::<Vec<_>>();
		Some(json!({
			"wait": number(wait, "m_ExitTime") * pause.length,
			"window": number(retry, "m_ExitTime") * look.length,
			"waitEdge": transition(file, wait),
			"retryEdge": transition(file, retry),
			"backEdge": transition(file, back),
			"defaults": defaults,
			"eyelids": eyelids,
			"gates": list(gates),
			"blockers": list(&blockers),
			"curves": curves,
		}))
	}

	fn controller(&mut self, guid: &str, first_is_full: bool, defaults: &Map<String, Value>) -> Option<Value> {
		let text = self.library.text(guid)?;
		let docs = yaml::documents(&text);
		let file = File(docs.iter().map(|d| (d.id, d)).collect());
		let c = &docs.iter().find(|d| d.class == 91)?.body;
		let kinds = [(1, "Float"), (3, "Int"), (4, "Bool"), (9, "Trigger")];
		let parameters = c.get("m_AnimatorParameters").items().iter().map(|p| {
			json!({
				"name": p.get("m_Name").text(),
				"type": pick(p.get("m_Type"), &kinds),
				"defaultBool": p.get("m_DefaultBool").flag(),
				"defaultFloat": number(p, "m_DefaultFloat"),
				"defaultInt": p.get("m_DefaultInt").i64().unwrap_or(0),
			})
		});
		let parameters = parameters.collect::<Vec<_>>();
		let mut layers = Vec::new();
		for (i, l) in c.get("m_AnimatorLayers").items().iter().take(MOST_LAYERS).enumerate() {
			let weight = if first_is_full && i == 0 {
				1.0
			} else {
				number(l, "m_DefaultWeight")
			};
			layers.push(self.layer((guid, &file), l, weight, defaults));
		}
		let mut v = self.asset(guid, "UnityEditor.Animations.AnimatorController", c.get("m_Name").text());
		v["parameterCount"] = json!(parameters.len());
		v["parameters"] = json!(parameters);
		v["layerCount"] = json!(layers.len());
		v["layers"] = json!(layers);
		Some(v)
	}

	/// The whole `animator` part. `made` are controllers that no file holds.
	pub fn build(&mut self, scene: &Scene, made: Vec<Value>, more: Map<String, Value>) -> Value {
		let mut defaults = menu_defaults(self.library, scene);
		let expressions = expression_defaults(self.library, scene);
		let mut out = Vec::new();
		for (guid, layer, owner) in controllers(scene) {
			if out.len() >= MOST_CONTROLLERS {
				break;
			}
			let Some(mut v) = self.controller(&guid, owner.is_some(), &expressions) else {
				continue;
			};
			let (place, base) = owner.map_or_else(Default::default, |c| {
				let base = if c.body.get("pathMode").i64() == Some(1) {
					String::new()
				} else {
					let at = c.body.get("relativePathRoot");
					let given = scene.node(c, at.get("targetObject")).or_else(|| payload::resolve(scene, at));
					scene.path(given.unwrap_or(c.node))
				};
				(scene.path(c.node), base)
			});
			v["source"] = json!(if owner.is_some() {
				"modularAvatarMergeAnimator"
			} else {
				"vrcDescriptor"
			});
			v["vrcLayerType"] = json!(layer);
			v["sourceTargetPath"] = json!(place);
			v["motionBasePath"] = json!(base);
			out.push(v);
		}
		out.extend(made);
		defaults.extend(more);
		json!({
			"schemaVersion": "0.1-preview",
			"controllerCount": out.len(),
			"controllers": out,
			"menuDefaults": defaults,
			"enabledActionIds": [],
		})
	}
}

const LAYERS: [(i64, &str); 9] = [
	(0, "Base"),
	(1, "Deprecated0"),
	(2, "Additive"),
	(3, "Gesture"),
	(4, "Action"),
	(5, "FX"),
	(6, "Sitting"),
	(7, "TPose"),
	(8, "IKPose"),
];

/// Controllers the avatar uses: file, layer, and the component that adds it, unless it is the avatar's own.
fn controllers(scene: &Scene) -> Vec<(String, &'static str, Option<&Component>)> {
	let mut out: Vec<(String, &'static str, Option<&Component>)> = Vec::new();
	if let Some(c) = payload::descriptor(scene) {
		for l in c.body.get("baseAnimationLayers").items() {
			let guid = l.get("animatorController").get("guid").text();
			if !guid.is_empty() && !out.iter().any(|o| o.0 == guid) {
				out.push((guid.to_string(), pick(l.get("type"), &LAYERS), None));
			}
		}
	}
	for c in scene
		.components
		.iter()
		.filter(|c| payload::is_modular(c, "ModularAvatarMergeAnimator") && c.enabled())
	{
		let guid = c.body.get("animator").get("guid").text();
		if !guid.is_empty() {
			out.push((guid.to_string(), pick(c.body.get("layerType"), &LAYERS), Some(c)));
		}
	}
	out
}

/// Materials that only a switch puts on.
pub fn materials(library: &Library, scene: &Scene) -> Vec<String> {
	let none = |_: &str| None;
	let mut animators = Animators::new(library, &none);
	let (mut out, mut seen) = (Vec::new(), HashSet::new());
	for (guid, ..) in controllers(scene) {
		let mut stack = vec![guid];
		while let Some(guid) = stack.pop() {
			let Some(text) = library.text(&guid) else { continue };
			for d in yaml::documents(&text) {
				let direct = std::iter::once(d.body.get("m_Motion"));
				let below = d.body.get("m_Childs").items().iter().map(|c| c.get("m_Motion"));
				for m in direct.chain(below) {
					let guid = m.get("guid").text().to_string();
					if guid.is_empty() || !seen.insert(guid.clone()) {
						continue;
					}
					match animators.clip(&guid) {
						Some(clip) => out.extend(
							clip.objects
								.iter()
								.filter(|o| o.1.starts_with("m_Materials."))
								.flat_map(|o| o.3.iter().map(|k| k.1.clone()))
								.filter(|g| library.assets.get(g).is_some_and(|a| a.path.ends_with(".mat"))),
						),
						None => stack.push(guid),
					}
				}
			}
		}
	}
	let mut once = HashSet::new();
	out.retain(|g| once.insert(g.clone()));
	out
}

/// Nodes that an animation turns on or off.
pub fn switched(library: &Library, scene: &Scene) -> HashSet<usize> {
	let none = |_: &str| None;
	let whole = Animators::new(library, &none).build(scene, Vec::new(), Map::new());
	let mut out = HashSet::new();
	for c in whole["controllers"].as_array().into_iter().flatten() {
		let base = scene.find(0, c["motionBasePath"].as_str().unwrap_or(""));
		let states = c["layers"]
			.as_array()
			.into_iter()
			.flatten()
			.flat_map(|l| l["states"].as_array().into_iter().flatten());
		let mut motions = states.map(|s| &s["motion"]).collect::<Vec<_>>();
		while let Some(m) = motions.pop() {
			motions.extend(m["children"].as_array().into_iter().flatten());
			for b in m["curveBindings"]
				.as_array()
				.into_iter()
				.flatten()
				.filter(|b| b["propertyName"] == "m_IsActive")
			{
				out.extend(base.and_then(|n| scene.find(n, b["path"].as_str()?)));
			}
		}
	}
	out
}

/// The one object of a script asset.
fn asset_body(library: &Library, guid: &str) -> Option<Yaml> {
	let docs = yaml::documents(&library.text(guid)?);
	docs.into_iter().find(|d| d.class == 114).map(|d| d.body)
}

fn expression_defaults(library: &Library, scene: &Scene) -> Map<String, Value> {
	let guid = payload::descriptor(scene).map_or("", |c| c.body.get("expressionParameters").get("guid").text());
	let Some(asset) = asset_body(library, guid) else {
		return Map::new();
	};
	let list = asset.get("parameters").items().iter();
	list.filter(|p| !p.get("name").text().is_empty())
		.map(|p| (p.get("name").text().to_string(), json!(number(p, "defaultValue"))))
		.collect()
}

pub fn menu_defaults(library: &Library, scene: &Scene) -> Map<String, Value> {
	let mut out = Map::new();
	for c in scene
		.components
		.iter()
		.filter(|c| payload::is_modular(c, "ModularAvatarParameters"))
	{
		for p in c.body.get("parameters").items() {
			let (name, value) = (p.get("nameOrPrefix").text(), number(p, "defaultValue"));
			let given = !p.has("hasExplicitDefaultValue") || p.get("hasExplicitDefaultValue").flag() || value != 0.0;
			if !name.is_empty() && !p.get("isPrefix").flag() && given {
				out.insert(name.to_string(), json!(value));
			}
		}
	}
	out.extend(expression_defaults(library, scene));
	out
}

const CONTROLS: [(i64, &str); 6] = [
	(101, "Button"),
	(102, "Toggle"),
	(103, "SubMenu"),
	(201, "TwoAxisPuppet"),
	(202, "FourAxisPuppet"),
	(203, "RadialPuppet"),
];

pub fn control_kind(v: &Yaml) -> &'static str {
	pick(v, &CONTROLS)
}

fn opened<'a>(home: &'a str, c: &'a Yaml) -> &'a str {
	match c.get("subMenu").get("guid").text() {
		"" if id(c.get("subMenu")) != 0 => home,
		guid => guid,
	}
}

/// `home` is the menu file that the control is written in, which may also be the menu that it opens.
pub fn control(library: &Library, home: &str, c: &Yaml, depth: usize, open: &mut Vec<String>) -> Value {
	let subs = c.get("subParameters").items().iter().take(16);
	let sub_menu = opened(home, c);
	json!({
		"name": c.get("name").text(),
		"type": pick(c.get("type"), &CONTROLS),
		"parameter": c.get("parameter").get("name").text(),
		"subParameters": subs.map(|p| json!({ "name": p.get("name").text() })).collect::<Vec<_>>(),
		"value": number(c, "value"),
		"subMenu": menu(library, sub_menu, depth + 1, open),
	})
}

/// A menu file with all menus below it.
pub fn menu(library: &Library, guid: &str, depth: usize, open: &mut Vec<String>) -> Value {
	let Some(asset) = asset_body(library, guid) else {
		return Value::Null;
	};
	let list = asset.get("controls").items();
	let mut v = json!({
		"name": asset.get("m_Name").text(),
		"type": "VRC.SDK3.Avatars.ScriptableObjects.VRCExpressionsMenu",
		"assetPath": library.assets[guid].path,
		"assetGuid": guid,
	});
	if depth <= DEEPEST {
		v["controlCount"] = json!(list.len());
		let mut controls = Vec::new();
		if !open.iter().any(|g| g == guid) {
			open.push(guid.to_string());
			controls.extend(list.iter().take(64).map(|c| control(library, guid, c, depth, open)));
			open.pop();
		}
		v["controls"] = json!(controls);
	}
	v
}

/// The avatar's own menu, one entry for each control at any depth.
pub fn own_menu(library: &Library, scene: &Scene) -> Vec<Value> {
	let mut out = Vec::new();
	if let Some(c) = payload::descriptor(scene) {
		let guid = c.body.get("expressionsMenu").get("guid").text();
		walk(library, scene, c.node, guid, "VRC Menu", 0, &mut Vec::new(), &mut out);
	}
	out
}

#[allow(clippy::too_many_arguments)]
fn walk(library: &Library, scene: &Scene, node: usize, guid: &str, path: &str, depth: usize, open: &mut Vec<String>, out: &mut Vec<Value>) {
	if depth > DEEPEST || open.iter().any(|g| g == guid) {
		return;
	}
	let Some(asset) = asset_body(library, guid) else { return };
	open.push(guid.to_string());
	for (i, c) in asset.get("controls").items().iter().enumerate() {
		if out.len() >= 1024 {
			break;
		}
		let label = match c.get("name").text().trim() {
			"" => format!("control:{i}"),
			_ => c.get("name").text().to_string(),
		};
		let place = format!("{path}/{label}");
		out.push(json!({
			"type": "VRC.SDK3.Avatars.ScriptableObjects.VRCExpressionsMenu.Control",
			"shortType": "VRCExpressionsMenuControl",
			"supportKind": "metadata",
			"target": target(scene, node),
			"enabled": true,
			"fields": {
				"Control": control(library, guid, c, depth, open),
				"hierarchyPath": place,
				"siblingIndex": i,
				"menuSource": "VRCAvatarDescriptor.expressionsMenu",
			},
		}));
		let below = opened(guid, c);
		if c.get("type").i64() == Some(103) && !below.is_empty() {
			walk(library, scene, node, below, &place, depth + 1, open, out);
		}
	}
	open.pop();
}

#[cfg(test)]
mod tests {
	use super::*;

	fn curve(keys: &str) -> Curve {
		let docs = yaml::documents(&format!("%YAML 1.1\n--- !u!74 &1\nAnimationClip:\n  c:\n    m_Curve:\n{keys}"));
		Curve::read(docs[0].body.get("c"))
	}

	#[test]
	fn curves_bend_step_and_hold() {
		let flat = "    - {time: 0, value: 0, inSlope: 0, outSlope: 0}\n    - {time: 2, value: 10, inSlope: 0, outSlope: 0}\n";
		let c = curve(flat);
		assert_eq!((c.at(-1.0), c.at(0.0), c.at(3.0)), (0.0, 0.0, 10.0));
		assert!((c.at(1.0) - 5.0).abs() < 1e-5 && (c.at(0.5) - 1.5625).abs() < 1e-4);
		let step = curve(&flat.replace("outSlope: 0", "outSlope: Infinity"));
		assert_eq!((step.at(1.9), step.at(2.0)), (0.0, 10.0));
		// With no weight on either side, an eased curve becomes a straight line.
		let even = curve(
			&flat
				.replace("slope", "")
				.replace("outSlope: 0}", "outSlope: 0, weightedMode: 3, inWeight: 0, outWeight: 0}"),
		);
		assert!((even.at(0.5) - 2.5).abs() < 1e-3);
		assert_eq!((c.constant(), curve("    - {time: 0, value: 3}\n").constant()), (None, Some(3.0)));
	}

	#[test]
	fn states_keep_who_moves_the_eyes_and_faces_that_move() {
		let text = "%YAML 1.1\n--- !u!1102 &1\nAnimatorState:\n  m_StateMachineBehaviours:\n  - {fileID: 2}\n  - {fileID: 3}\n--- !u!114 &2\nMonoBehaviour:\n  parameters: []\n--- !u!114 &3\nMonoBehaviour:\n  trackingEyes: EYES\n";
		for (written, told) in [("0", None), ("1", Some("Tracking")), ("2", Some("Animation"))] {
			let docs = yaml::documents(&text.replace("EYES", written));
			let file = File(docs.iter().map(|d| (d.id, d)).collect());
			assert_eq!(eye_tracking(&file, &file.0[&1].body), told);
		}

		let key = |time: u8, value: u8| format!("      - {{time: {time}, value: {value}, inSlope: 0, outSlope: 0}}\n");
		let line = |name: &str, end: u8| {
			format!(
				"  - curve:\n      m_Curve:\n{}{}    attribute: blendShape.{name}\n    path: Body\n    classID: 137\n",
				key(0, 0),
				key(2, end)
			)
		};
		let text = format!(
			"%YAML 1.1\n--- !u!74 &1\nAnimationClip:\n  m_Name: chew\n  m_FloatCurves:\n{}{}  m_AnimationClipSettings:\n    m_LoopTime: 1\n",
			line("mouth", 100),
			line("still", 0)
		);
		let clip = Clip::read("g", &yaml::documents(&text)[0]);
		let play = clip.play(2.0).expect("a moving face");
		assert_eq!((play["seconds"].as_f64(), play["loop"].as_bool()), (Some(1.0), Some(true)));
		let curves = play["curves"].as_array().unwrap();
		assert_eq!((curves.len(), curves[0]["propertyName"].as_str()), (1, Some("blendShape.mouth")));
		let samples = curves[0]["samples"].as_array().unwrap();
		assert_eq!(
			(samples.len(), samples[30].as_f64(), samples[60].as_f64()),
			(61, Some(50.0), Some(100.0))
		);
		assert!(clip.play(0.0).is_none());
	}
}
