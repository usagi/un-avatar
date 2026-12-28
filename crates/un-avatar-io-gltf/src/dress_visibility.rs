//! Recover reversible body masks in UNA-generated dress sets, including older files.
use super::{UnaSceneSnapshot, Value, operation_target_path, scene_node_ids};

pub(super) const GARMENTS: &str = "UN_runtime_garments";

pub(super) fn removed(scene: &UnaSceneSnapshot, component: &Value) -> bool {
	component.get(GARMENTS).and_then(Value::as_array).is_some_and(|items| {
		!items.is_empty()
			&& items.iter().all(|v| {
				v.as_u64()
					.is_some_and(|i| i < scene.nodes.len() as u64 && !scene.effective_node_visible(i as usize))
			})
	})
}

fn hidden(ops: &[Value], path: &str) -> bool {
	ops.iter()
		.any(|op| op.get("visible") == Some(&Value::Bool(false)) && operation_target_path(op) == path)
}

pub(super) fn prepare(scene: &UnaSceneSnapshot, source: &mut Value) {
	let generated = source
		.get("generator")
		.and_then(Value::as_str)
		.is_some_and(|g| g.starts_with("U.N. Avatar "));
	let Some(sets) = source.pointer("/wardrobe/sets").and_then(Value::as_array) else {
		return;
	};
	if !sets.iter().any(dress) {
		return;
	}
	let ids = scene_node_ids(scene);
	let meshes: Vec<_> = source
		.get("nodes")
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|n| {
			let i = *ids.get(n.get("nodeId")?.as_str()?)?;
			scene.nodes[i].mesh?;
			Some((n.get("path")?.as_str()?.to_owned(), i))
		})
		.collect();
	let Some(base) = sets
		.iter()
		.find(|s| s["id"] == "base")
		.and_then(|s| s["operations"].as_array())
		.cloned()
	else {
		return;
	};
	// A changer on a clothing container stays enabled even when its last mesh is hidden.
	// Keep the triangles and apply Delete as a reversible shape while that garment is worn.
	let mut masks = Vec::new();
	if let Some(components) = source.pointer_mut("/modularAvatar/components").and_then(Value::as_array_mut) {
		for (index, c) in components.iter().enumerate() {
			if c["shortType"] != "ModularAvatarShapeChanger" || c["enabled"] == false {
				continue;
			}
			let Some(owner) = c.pointer("/target/path").and_then(Value::as_str).filter(|p| !p.is_empty()) else {
				continue;
			};
			let children: Vec<_> = meshes
				.iter()
				.filter(|(p, _)| p == owner || p.strip_prefix(owner).is_some_and(|s| s.starts_with('/')))
				.collect();
			if children.is_empty() {
				continue;
			}
			let Some(shapes) = c.pointer("/fields/Shapes").and_then(Value::as_array) else {
				continue;
			};
			for shape in shapes {
				if shape["ChangeType"] != "Delete" {
					continue;
				}
				let Some(path) = shape.pointer("/Object/resolvedTarget/path").and_then(Value::as_str) else {
					continue;
				};
				if let Some(op) = base.iter().find(|o| {
					o["type"] == "blendShapeWeight"
						&& operation_target_path(o) == path
						&& o["name"] == shape["ShapeName"]
						&& o["value"].as_f64() == Some(100.0)
				}) {
					masks.push((index, children.clone(), op.clone()));
				}
			}
		}
	}
	let mut reversible = std::collections::BTreeMap::new();
	let Some(sets) = source.pointer_mut("/wardrobe/sets").and_then(Value::as_array_mut) else {
		return;
	};
	for set in sets.iter_mut().filter(|s| dress(s)) {
		let Some(ops) = set.get_mut("operations").and_then(Value::as_array_mut) else {
			continue;
		};
		let has = |suffix: &str| wears(ops, &meshes, suffix);
		let stockings = has("stockings");
		let shoes = has("shoes");
		let paired = shoes && has("socks");
		let fitted = has("corset") && has("vest");
		for (index, children, mask) in &masks {
			if !children.iter().all(|(p, _)| hidden(ops, p)) {
				continue;
			}
			// A covered region may still be edited later. Never discard its triangles
			// when the garment is removable. Keep automatic resets limited to UNA.
			let explicit = ops.iter().any(|op| {
				op["type"] == "blendShapeWeight"
					&& op["name"] == mask["name"]
					&& operation_target_path(op) == operation_target_path(mask)
			});
			if generated || explicit {
				reversible.insert(*index, children.iter().map(|(_, i)| *i).collect::<Vec<_>>());
			}
			if !generated || explicit {
				continue;
			}
			// Keep covered parts masked. A new fitted bodice can still expose the collar and arms.
			let part = mask["name"]
				.as_str()
				.unwrap_or_default()
				.split("_____")
				.next()
				.unwrap_or_default()
				.to_ascii_lowercase();
			if matches!(part.as_str(), "bra_off" | "pants_off")
				|| (stockings && matches!(part.as_str(), "upperleg" | "lowerleg" | "knee" | "ankle"))
				|| (shoes && matches!(part.as_str(), "foot" | "toe" | "toe_short"))
				|| (fitted && (matches!(part.as_str(), "breast" | "hip" | "spine1" | "spine2") || part.starts_with("lower breast")))
			{
				continue;
			}

			let mut reset = mask.clone();
			reset["value"] = 0.0.into();
			ops.push(reset);
		}
		if generated && paired {
			footwear(&base, ops);
		}
	}
	if let Some(cs) = source.pointer_mut("/modularAvatar/components").and_then(Value::as_array_mut) {
		for (index, group) in reversible {
			cs[index][GARMENTS] = serde_json::json!(group);
		}
	}
}
fn wears(ops: &[Value], meshes: &[(String, usize)], suffix: &str) -> bool {
	meshes.iter().any(|(p, _)| {
		p.to_ascii_lowercase().ends_with(suffix)
			&& !hidden(ops, p)
			&& ops.iter().any(|o| {
				o["type"] == "subtreeEnabled"
					&& o["visible"] == true
					&& p.strip_prefix(operation_target_path(o)).is_some_and(|s| s.starts_with('/'))
			})
	})
}
fn dress(s: &Value) -> bool {
	s.get("id").and_then(Value::as_str).is_some_and(|id| id.starts_with("dress:"))
}

// The generated plan restores both feet when boots are removed, even if the new
// set has closed shoes and socks. Keep explicit overrides outside this pattern.
fn footwear(base: &[Value], ops: &mut Vec<Value>) {
	if !ops
		.iter()
		.any(|o| o["visible"] == false && operation_target_path(o).to_ascii_lowercase().ends_with("knee-socks"))
	{
		return;
	}
	for knee in base
		.iter()
		.filter(|o| matches!(o["name"].as_str(), Some("Knee_OFF_L" | "Knee_OFF_R")) && o["value"].as_f64() == Some(100.0))
	{
		let same = |o: &Value| o["type"] == "blendShapeWeight" && o["target"] == knee["target"];
		let foot = |o: &Value| same(o) && matches!(o["name"].as_str(), Some("Foot_OFF" | "Toe_OFF"));
		if !["Foot_OFF", "Toe_OFF"].iter().all(|&key| {
			ops.iter().any(|o| foot(o) && o["name"] == key && o["value"].as_f64() == Some(0.0))
				&& base
					.iter()
					.any(|o| foot(o) && o["name"] == key && o["value"].as_f64() == Some(100.0))
		}) {
			continue;
		}
		for op in ops.iter_mut().filter(|o| foot(o)) {
			op["value"] = 100.0.into();
		}
		for side in base
			.iter()
			.filter(|o| same(o) && matches!(o["name"].as_str(), Some("Knee_OFF_L" | "Knee_OFF_R")) && o["value"].as_f64() == Some(100.0))
		{
			if !ops.iter().any(|o| same(o) && o["name"] == side["name"]) {
				let mut reset = side.clone();
				reset["value"] = 0.0.into();
				ops.push(reset);
			}
		}
	}
}
#[cfg(test)]
#[test]
fn paired_shoes_and_socks_keep_the_feet_masked_and_release_the_old_knee() {
	use serde_json::json;
	let weight = |name: &str, v: f64| json!({"type":"blendShapeWeight","target":{"path":"Skin"},"name":name,"value":v});
	let base = [weight("Knee_OFF_L", 100.), weight("Foot_OFF", 100.), weight("Toe_OFF", 100.)];
	let mut ops = vec![
		json!({"type":"subtreeEnabled","target":{"path":"New"},"visible":true}),
		json!({"type":"nodeEnabled","target":{"path":"Knee-Socks"},"visible":false}),
		weight("Foot_OFF", 0.),
		weight("Toe_OFF", 0.),
	];

	let meshes = [("New/A_Shoes".into(), 1), ("New/A_Socks".into(), 2)];
	assert!(!wears(&ops, &meshes[..1], "socks"));
	assert!(wears(&ops, &meshes, "socks") && wears(&ops, &meshes, "shoes"));
	footwear(&base, &mut ops);
	assert_eq!(
		&ops[2..],
		&[weight("Foot_OFF", 100.), weight("Toe_OFF", 100.), weight("Knee_OFF_L", 0.)]
	);
}
