//! Unconditional merged FX loops on accessory skeletons.
use super::*;
use un_avatar_core::{UnaAccessoryLoop, UnaAccessorySamples};

fn samples(track: &Value, seconds: f32) -> Option<UnaAccessorySamples> {
	let values = track["samples"].as_array()?;
	if !(seconds > 0.0 && seconds <= 60.0) || values.len() != (seconds * 60.0).ceil() as usize + 1 {
		return None;
	}
	match track["channel"].as_str()? {
		"translation" => {
			let data: Vec<[f32; 3]> = serde_json::from_value(track["samples"].clone()).ok()?;
			data.iter()
				.flatten()
				.all(|v| v.is_finite())
				.then_some(UnaAccessorySamples::Translation(data))
		}
		"rotation" => {
			let mut data: Vec<[f32; 4]> = serde_json::from_value(track["samples"].clone()).ok()?;
			for value in &mut data {
				let q = glam::Quat::from_array(*value);
				if !q.is_finite() || (q.length_squared() - 1.0).abs() > 0.001 {
					return None;
				}
				*value = q.normalize().to_array();
			}
			Some(UnaAccessorySamples::Rotation(data))
		}
		_ => None,
	}
}

pub(super) fn initialize(doc: &mut UnaDocument) {
	let (Some(ext), Some(scene)) = (&doc.unavatar, &doc.scene) else {
		return;
	};
	let Some(controllers) = ext.source["animator"]["controllers"].as_array() else {
		return;
	};
	if !controllers.iter().any(|c| {
		c["layers"]
			.as_array()
			.is_some_and(|layers| layers.iter().any(|l| l["transformLoop"].is_object()))
	}) {
		return;
	}
	// A proxy may move and rename an entire subtree. Resolve by original IDs,
	// and require the direct parent to survive in the authored local space.
	let registry = unavatar_node_registry_paths(Some(ext));
	let mut paths = BTreeMap::<&str, Vec<usize>>::new();
	for (i, node) in scene.nodes.iter().enumerate() {
		if let Some(path) = node.source_node_id.as_ref().and_then(|id| registry.get(id)) {
			paths.entry(path).or_default().push(i);
		}
	}
	let parents = scene_parent_indices(scene);
	let mut eligible = BTreeSet::new();
	for &joint in scene.skins.iter().flat_map(|s| &s.joint_nodes) {
		let mut n = Some(joint);
		while let Some(i) = n {
			if !eligible.insert(i) {
				break;
			}
			n = parents.get(i).copied().flatten();
		}
	}
	for i in doc
		.humanoid_profile
		.iter()
		.flat_map(|h| h.bone_node_indices.values())
		.chain(
			doc.dynamics()
				.into_iter()
				.flat_map(|d| &d.groups)
				.flat_map(|g| &g.bone_node_indices),
		)
		.chain(scene.node_constraints.iter().map(|c| &c.target_node))
	{
		eligible.remove(i);
	}
	let mut tracks = BTreeMap::new();
	for c in controllers {
		if c["source"] != "modularAvatarMergeAnimator" || c["vrcLayerType"] != "FX" || c["enabled"] == false {
			continue;
		}
		let Some(base) = c["motionBasePath"].as_str().filter(|s| !s.is_empty()) else {
			continue;
		};
		for layer in c["layers"].as_array().into_iter().flatten() {
			let clip = &layer["transformLoop"];
			let Some(seconds) = clip["seconds"].as_f64() else { continue };
			for track in clip["tracks"].as_array().into_iter().flatten() {
				let Some(path) = track["path"].as_str().filter(|s| !s.is_empty()) else {
					continue;
				};
				let target = unavatar_animator_resolve_binding_path(base, path);
				let Some(&[node_index]) = paths.get(target.as_str()).map(Vec::as_slice) else {
					continue;
				};
				let Some((parent, _)) = target.rsplit_once('/') else { continue };
				let Some(&[parent_index]) = paths.get(parent).map(Vec::as_slice) else {
					continue;
				};
				if parents[node_index] != Some(parent_index) || !eligible.contains(&node_index) {
					continue;
				}
				let seconds = seconds as f32;
				let Some(samples) = samples(track, seconds) else { continue };
				let key = (node_index, matches!(samples, UnaAccessorySamples::Rotation(_)));
				tracks.entry(key).and_modify(|v| *v = None).or_insert(Some(UnaAccessoryLoop {
					ancestors: std::iter::successors(parents[node_index], |&i| parents[i])
						.take(parents.len())
						.collect(),
					node_index,
					seconds,
					samples,
				}));
			}
		}
	}
	doc.runtime_state.accessory_loops = tracks.into_values().flatten().collect();
}
