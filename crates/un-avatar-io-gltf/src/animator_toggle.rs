//! Reciprocal Bool switches in merged FX controllers exposed by a menu toggle.
use super::*;

const PREFIX: &str = "fx-toggle:";

pub(super) fn owns(action_id: &str) -> bool {
	action_id.starts_with(PREFIX)
}

fn menu_toggles<'a>(menu: &'a Value, names: &mut BTreeSet<&'a str>) {
	for control in menu["controls"].as_array().into_iter().flatten() {
		if control["type"] == "Toggle" && control["value"].as_f64() == Some(1.0) {
			if let Some(name) = control["parameter"].as_str().filter(|s| !s.is_empty()) {
				names.insert(name);
			}
		}
		menu_toggles(&control["subMenu"], names);
	}
}

fn unique<T>(mut iter: impl Iterator<Item = T>) -> Option<T> {
	let item = iter.next()?;
	iter.next().is_none().then_some(item)
}

fn destination<'a>(states: &'a [Value], edge: &Value) -> Option<&'a Value> {
	let name = edge["destinationState"].as_str().filter(|s| !s.is_empty())?;
	unique(states.iter().filter(|s| s["name"] == name))
}

// An optional intermediate clip with a single unconditional exit has a
// deterministic endpoint even in older files that omit the key times.
fn edge_target<'a>(states: &'a [Value], from: &Value, name: &str, mode: &str) -> Option<&'a Value> {
	let edge =
		unique(from["transitions"].as_array()?.iter().filter(
			|t| matches!(t["conditions"].as_array().map(Vec::as_slice), Some([c]) if c["parameter"] == name && c["mode"] == mode),
		))?;
	destination(states, edge)
}

fn endpoint<'a>(states: &'a [Value], from: &Value, name: &str, mode: &str) -> Option<&'a Value> {
	let next = edge_target(states, from, name, mode)?;
	match next["transitions"].as_array()?.as_slice() {
		[exit] if exit["conditions"].as_array()?.is_empty() => destination(states, exit),
		_ => Some(next),
	}
}

fn pair<'a>(layer: &'a Value, name: &str, default: bool) -> Option<[&'a Value; 2]> {
	if !layer["anyStateTransitions"].as_array()?.is_empty() {
		return None;
	}
	let states = layer["states"].as_array()?;
	let (off, on) = unique(states.iter().filter_map(|off| {
		let on = endpoint(states, off, name, "If")?;
		let back = endpoint(states, on, name, "IfNot")?;
		(std::ptr::eq(off, back) && !std::ptr::eq(on, off)).then_some((off, on))
	}))?;
	let pair = [off, on];
	if let Some(entry) = layer.get("defaultState") {
		if entry.as_str()? != pair[usize::from(default)]["name"].as_str()? {
			return None;
		}
	}
	Some(pair)
}

fn visibility(state: &Value, base: &str) -> Option<BTreeMap<String, bool>> {
	let motion = &state["motion"];
	if motion["motionType"] != "AnimationClip" {
		return None;
	}
	let mut values = BTreeMap::new();
	for b in motion["curveBindings"].as_array()? {
		if b["propertyName"] != "m_IsActive" || b["type"] != "UnityEngine.GameObject" {
			continue;
		}
		let path = b["path"].as_str()?.trim_matches('/');
		if path.is_empty() {
			return None;
		}
		let key = unavatar_animator_resolve_binding_path(base, path);
		if values.insert(key, b["constantValue"].as_f64()? > 0.5).is_some() {
			return None;
		}
	}
	Some(values)
}

fn emitter(profile: &Value, frames: &Value, paths: &BTreeMap<String, Vec<usize>>) -> Option<un_avatar_core::UnaDistanceEmitter> {
	let resolve = |path: &Value| match paths.get(path.as_str()?)?.as_slice() {
		[index] => Some(*index),
		_ => None,
	};
	if profile["mask"].as_array()?.len() != 65 * 65 {
		return None;
	}
	let parent = profile["path"].as_str()?.rsplit_once('/')?.0;
	let sources = profile["sources"].as_array()?;
	if !(1..=8).contains(&sources.len()) || !(2..=601).contains(&frames.as_array()?.len()) || profile["sizes"].as_array()?.len() != 61 {
		return None;
	}
	let frames: Vec<Vec<f32>> = serde_json::from_value(frames.clone()).ok()?;
	let sizes: Vec<f32> = serde_json::from_value(profile["sizes"].clone()).ok()?;
	let color: [f32; 4] = serde_json::from_value(profile["color"].clone()).ok()?;
	let emission: [f32; 3] = serde_json::from_value(profile["emission"].clone()).ok()?;
	let lifetime = profile["lifetime"].as_f64()? as f32;
	let speed = profile["speed"].as_f64()? as f32;
	let radius = profile["radius"].as_f64()? as f32;
	if !(0.001..=10.).contains(&lifetime)
		|| !(0.0..=100.).contains(&speed)
		|| !(0.0..=100.).contains(&radius)
		|| frames.iter().any(|f| {
			f.len() != 3 + sources.len()
				|| f.iter().any(|v| !v.is_finite())
				|| !(0.0..=1e6).contains(&f[1])
				|| !(0.0..=100.).contains(&f[2])
				|| f[3..].iter().any(|v| !(0.0..=1.).contains(v))
		})
		|| sizes.iter().chain(&color).chain(&emission).any(|v| !v.is_finite())
	{
		return None;
	}
	Some(un_avatar_core::UnaDistanceEmitter {
		mask: serde_json::from_value(profile["mask"].clone()).ok()?,
		parent: resolve(&Value::String(parent.to_owned()))?,
		sources: sources.iter().map(resolve).collect::<Option<_>>()?,
		limit: profile["limit"].as_u64()?.min(4096) as usize,
		lifetime,
		speed,
		radius,
		sizes,
		color,
		emission,
		frames,
	})
}

#[derive(Default)]
struct Toggle {
	emitters: [BTreeMap<String, Value>; 2],
	default: bool,
	nodes: BTreeMap<String, [bool; 2]>,
	tracks: [BTreeMap<String, Vec<(f32, bool)>>; 2],
	dissolves: [BTreeMap<String, Vec<f32>>; 2],
	conflict: bool,
}

fn dissolve_samples(binding: &Value) -> Option<Vec<f32>> {
	if binding["propertyName"] != "material._DissolveParams.z"
		|| !matches!(
			binding["type"].as_str()?,
			"UnityEngine.SkinnedMeshRenderer" | "UnityEngine.MeshRenderer"
		) {
		return None;
	}
	let samples = binding["dissolveSamples60Hz"].as_array()?;
	if !(2..=3601).contains(&samples.len()) {
		return None;
	}
	samples
		.iter()
		.map(|v| {
			let z = v.as_f64()? as f32;
			z.is_finite().then_some(z)
		})
		.collect()
}

fn visibility_keys(binding: &Value, end: bool) -> Option<Vec<(f32, bool)>> {
	let keys = binding.get("visibilityKeys")?.as_array()?;
	if keys.is_empty() || binding["keyCount"].as_u64()? != keys.len() as u64 {
		return None;
	}
	let mut out = Vec::new();
	let mut previous = 0.0;
	for key in keys {
		let time = key["time"].as_f64()? as f32;
		if !time.is_finite() || time < previous {
			return None;
		}
		// Unity holds the first value before the first key.
		out.push((if out.is_empty() { 0.0 } else { time }, key["visible"].as_bool()?));
		previous = time;
	}
	(out.last()?.1 == end).then_some(out)
}

pub(super) fn initialize(document: &mut UnaDocument) {
	let (Some(unavatar), Some(scene)) = (&document.unavatar, &document.scene) else {
		return;
	};
	let mut names = BTreeSet::new();
	for c in unavatar_modular_avatar_components(unavatar) {
		if c["enabled"] != false && c["shortType"] == "ModularAvatarMenuInstaller" {
			menu_toggles(&c["fields"]["menuToAppend"], &mut names);
		}
	}
	if names.is_empty() {
		return;
	}
	let mut toggles = BTreeMap::new();
	for c in unavatar.source["animator"]["controllers"].as_array().into_iter().flatten() {
		if c["source"] != "modularAvatarMergeAnimator" || c["vrcLayerType"] != "FX" {
			continue;
		}
		let Some(base) = c["motionBasePath"].as_str().filter(|s| !s.is_empty()) else {
			continue;
		};
		for p in c["parameters"].as_array().into_iter().flatten() {
			let (Some(name), Some(default)) = (p["name"].as_str(), p["defaultBool"].as_bool()) else {
				continue;
			};
			if p["type"] != "Bool" || !names.contains(name) {
				continue;
			}
			for (index, layer) in c["layers"].as_array().into_iter().flatten().enumerate() {
				if index != 0 && layer["defaultWeight"].as_f64() != Some(1.0) {
					continue;
				}
				let Some(states) = layer["states"].as_array() else { continue };
				let Some([closed, opened]) = pair(layer, name, default) else {
					continue;
				};
				let (Some(off), Some(on)) = (visibility(closed, base), visibility(opened, base)) else {
					continue;
				};
				if off == on || !off.keys().eq(on.keys()) {
					continue;
				}
				let toggle = toggles.entry(name).or_insert_with(|| Toggle {
					default,
					..Default::default()
				});
				toggle.conflict |= toggle.default != default;
				for (side, from, mode, to, values) in [(0, opened, "IfNot", closed, &off), (1, closed, "If", opened, &on)] {
					let Some(clip) = edge_target(states, from, name, mode) else {
						continue;
					};
					if std::ptr::eq(clip, to) {
						continue;
					}
					for track in clip["motion"]["distanceEmitters"].as_array().into_iter().flatten() {
						if let Some(path) = track["path"].as_str() {
							toggle.emitters[side].insert(unavatar_animator_resolve_binding_path(base, path), track["frames"].clone());
						}
					}
					for binding in clip["motion"]["curveBindings"].as_array().into_iter().flatten() {
						let Some(path) = binding["path"].as_str() else { continue };
						let path = unavatar_animator_resolve_binding_path(base, path);
						if let Some(samples) = dissolve_samples(binding) {
							toggle.conflict |= toggle.dissolves[side].insert(path, samples).is_some();
							continue;
						}
						if binding["propertyName"] != "m_IsActive" || binding["type"] != "UnityEngine.GameObject" {
							continue;
						}
						if let Some(&end) = values.get(&path)
							&& let Some(keys) = visibility_keys(binding, end)
						{
							toggle.tracks[side].insert(path, keys);
						}
					}
				}
				for (path, v) in off {
					let values = [v, on[&path]];
					toggle.conflict |= toggle.nodes.insert(path, values).is_some_and(|old| old != values);
				}
			}
		}
	}
	if toggles.is_empty() {
		return;
	}
	let defaults = document.runtime_model().runtime_parameter_initial_values();
	// Merge Armature can move a bound node under Hips. Resolve the original
	// Unity hierarchy by stable source ID before considering the runtime tree.
	let mut paths = scene_node_paths_all(scene);
	let ids = scene_node_ids(scene);
	let mut original = BTreeMap::<String, Vec<usize>>::new();
	for (id, path) in unavatar_node_registry_paths(Some(unavatar)) {
		if let Some(&i) = ids.get(&id) {
			original.entry(path).or_default().push(i);
		}
	}
	paths.extend(original);
	let actions = &mut document
		.runtime_actions
		.get_or_insert_with(|| UnaRuntimeActionSet { actions: Vec::new() })
		.actions;
	'toggles: for (name, toggle) in toggles {
		if toggle.conflict
			|| actions.iter().any(|a| {
				a.parameter_assignments().contains_key(name) || a.id == format!("{PREFIX}0:{name}") || a.id == format!("{PREFIX}1:{name}")
			}) {
			continue;
		}
		let mut effects = [Vec::new(), Vec::new()];
		let mut sequences = [Vec::new(), Vec::new()];
		let mut dissolves = [Vec::new(), Vec::new()];
		for (path, values) in toggle.nodes {
			let Some(&[index]) = paths.get(&path).map(Vec::as_slice) else {
				continue 'toggles;
			};
			let node = &scene.nodes[index];
			for (side, out) in dissolves.iter_mut().enumerate() {
				// Only animate the renderer gated by this same clip. Legacy
				// files lacking activation times keep the instant switch.
				if toggle.tracks[side].contains_key(&path)
					&& let Some(samples) = toggle.dissolves[side].get(&path)
				{
					out.push(un_avatar_core::UnaDissolveTrack {
						node_index: index,
						samples_60hz: samples.clone(),
					});
				}
			}
			for (seq, tracks) in sequences.iter_mut().zip(&toggle.tracks) {
				if let Some(keys) = tracks.get(&path) {
					seq.extend(keys.iter().map(|&(seconds, visible)| un_avatar_core::UnaVisibilityKey {
						seconds,
						node_index: index,
						visible,
					}));
				}
			}
			let target = UnaRuntimeNodeTarget {
				node_index: Some(index),
				source_node_id: node.source_node_id.clone(),
				resolved_node_id: node.resolved_node_id.clone(),
				path: Some(path),
			};
			for (slot, visible) in effects.iter_mut().zip(values) {
				slot.push(UnaRuntimeActionEffect::NodeVisibility {
					target: target.clone(),
					visible,
				});
			}
		}
		if effects[0] == effects[1] {
			continue;
		}
		document
			.runtime_state
			.parameter_values
			.entry(name.to_owned())
			.or_insert_with(|| defaults.get(name).copied().unwrap_or(if toggle.default { 1.0 } else { 0.0 }));
		for (index, (effects, mut keys)) in effects.into_iter().zip(sequences).enumerate() {
			let value = index as f32;
			let id = format!("{PREFIX}{index}:{name}");
			if !keys.is_empty() {
				let emitters: Vec<_> = unavatar.source["particleProfiles"]
					.as_array()
					.into_iter()
					.flatten()
					.filter_map(|profile| {
						let frames = toggle.emitters[index].get(profile["path"].as_str()?)?;
						emitter(profile, frames, &paths)
					})
					.collect();
				if !emitters.is_empty() {
					document.runtime_state.distance_emitters.insert(id.clone(), emitters);
				}
				if !dissolves[index].is_empty() {
					document
						.runtime_state
						.dissolve_sequences
						.insert(id.clone(), std::mem::take(&mut dissolves[index]));
				}
				keys.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
				document.runtime_state.visibility_sequences.insert(id.clone(), keys);
			}
			actions.push(UnaRuntimeAction {
				id,
				label: format!("{name} = {index}"),
				triggers: vec![UnaRuntimeActionTrigger::ParameterValue {
					name: name.to_owned(),
					value,
				}],
				// Both edges explicitly write their endpoint. An inactive condition
				// would restore the opposite baseline after these writes.
				conditions: Vec::new(),
				effects,
			});
		}
	}
}

pub(super) fn apply(document: &mut UnaDocument) {
	let (Some(actions), Some(scene)) = (&document.runtime_actions, &mut document.scene) else {
		return;
	};
	for a in &actions.actions {
		if !a.id.starts_with(PREFIX) {
			continue;
		}
		let [UnaRuntimeActionTrigger::ParameterValue { name, value }] = a.triggers.as_slice() else {
			continue;
		};
		let Some(current) = document.runtime_state.parameter_values.get(name) else {
			continue;
		};
		if (*current > 0.5) != (*value > 0.5) {
			continue;
		}
		for effect in &a.effects {
			if let UnaRuntimeActionEffect::NodeVisibility { target, visible } = effect
				&& let Some(node) = target.node_index.and_then(|i| scene.nodes.get_mut(i))
			{
				node.visible = *visible;
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::dissolve_samples;
	use serde_json::json;

	#[test]
	fn accepts_only_valid_renderer_curves() {
		let mut binding = json!({"type":"UnityEngine.SkinnedMeshRenderer", "propertyName":"material._DissolveParams.z"});
		assert!(dissolve_samples(&binding).is_none());
		binding["dissolveSamples60Hz"] = json!([-0.5, 0.1]);
		assert_eq!(dissolve_samples(&binding), Some(vec![-0.5, 0.1]));
		binding["dissolveSamples60Hz"] = json!([0, 1e100]);
		assert!(dissolve_samples(&binding).is_none());
		binding["dissolveSamples60Hz"] = json!([0, 1]);
		binding["type"] = json!("UnityEngine.GameObject");
		assert!(dissolve_samples(&binding).is_none());
	}
}
