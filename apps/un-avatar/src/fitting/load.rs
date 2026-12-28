use super::*;
use glam::{Mat4, Vec2, Vec3};
use gltf::buffer::Source;
use image::imageops::FilterType;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

// UNA's single embedded GLB only. No external URI resolution in the editor.
pub(super) fn load(path: &Path, id: String, root: PathBuf) -> Result<Editor, String> {
	let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
	let dir = store::folder(&root, &bytes);
	let saved = store::read(&dir, &id).map_err(|e| e.to_string())?;
	let raw = gltf::Glb::from_slice(&bytes).map_err(|e| e.to_string())?;
	let bin = raw.bin.as_deref().ok_or("Missing GLB data")?;
	let j: Value = serde_json::from_slice(&raw.json).map_err(|e| e.to_string())?;
	let sets = j
		.pointer("/extensions/UN_avatar/wardrobe/sets")
		.and_then(Value::as_array)
		.ok_or("Missing wardrobe")?;
	let base = sets
		.iter()
		.find(|s| s["default"] == true)
		.or(sets.first())
		.ok_or("Empty wardrobe")?;
	let dress = sets.iter().find(|s| s["id"] == id).ok_or("Unknown outfit")?;
	let mut visibility = HashMap::new();
	let mut weights = HashMap::new();
	let mut worn = HashSet::new();
	for set in [base, dress] {
		for op in set["operations"].as_array().into_iter().flatten() {
			let Some(target) = op["target"]["nodeId"].as_str() else { continue };
			if let Some(on) = op["visible"].as_bool() {
				visibility.insert(target, on);
				if on && set["id"] != base["id"] {
					worn.insert(target);
				}
			}
			if op["type"] == "blendShapeWeight"
				&& let (Some(name), Some(v)) = (op["name"].as_str(), op["value"].as_f64())
			{
				weights.insert((target, name), v as f32);
			}
		}
	}
	// Borrow BIN above rather than copying every embedded texture into a second GLB.
	let doc = gltf::Gltf::from_slice(&raw.json).map_err(|e| e.to_string())?;
	if doc.buffers().any(|b| !matches!(b.source(), Source::Bin) || b.length() > bin.len()) {
		return Err("Invalid embedded buffer".into());
	}
	let len = doc.nodes().len();
	let mut parent = vec![None; len];
	let mut users = vec![0; doc.meshes().len()];
	let mut local = vec![Mat4::IDENTITY; len];
	for n in doc.nodes() {
		local[n.index()] = Mat4::from_cols_array_2d(&n.transform().matrix());
		for c in n.children() {
			parent[c.index()] = Some(n.index());
		}
		if let Some(m) = n.mesh() {
			users[m.index()] += 1
		}
	}
	let mut world = local.clone();
	let mut visible = vec![true; len];
	let mut outfit = vec![false; len];
	for i in 0..len {
		let mut at = Some(i);
		let mut depth = 0;
		while let Some(a) = at {
			if depth > 512 {
				return Err("Invalid node hierarchy".into());
			}
			if a != i {
				world[i] = local[a] * world[i]
			}
			if let Some(k) = j["nodes"][a]["extras"]["UN_avatar_node"]["nodeId"].as_str() {
				visible[i] &= visibility.get(k).copied().unwrap_or(true);
				outfit[i] |= worn.contains(k);
			}
			at = parent[a];
			depth += 1;
		}
	}
	let mut scene = Scene::default();
	let mut images = HashMap::new();
	let mut bodies = Vec::new();
	for n in doc.nodes() {
		let i = n.index();
		if !visible[i] {
			continue;
		}
		let Some(mesh) = n.mesh() else { continue };
		let name = n.name().unwrap_or("").to_owned();
		let target = j["nodes"][i]["extras"]["UN_avatar_node"]["nodeId"].as_str().unwrap_or("");
		let names = j["meshes"][mesh.index()]["extras"]["targetNames"].as_array();
		let editable = users[mesh.index()] == 1 && names.is_some_and(|v| v.len() <= 128);
		let mut channels = Vec::new();
		let start = scene.keys.len();
		let mut known = HashSet::new();
		if editable {
			for (k, label) in names.into_iter().flatten().enumerate() {
				let Some(label) = label.as_str().filter(|s| !s.is_empty()) else {
					continue;
				};
				if !known.insert(label) {
					return Err(format!("Duplicate morph: {label}"));
				}
				let initial = weights
					.get(&(target, label))
					.copied()
					.unwrap_or_else(|| n.weights().or_else(|| mesh.weights()).and_then(|v| v.get(k)).copied().unwrap_or(0.) * 100.);
				channels.push((k, scene.keys.len()));
				scene.keys.push(Shape {
					node: i,
					name: name.clone(),
					label: label.into(),
					kind: if outfit[i] { Kind::Cloth } else { Kind::Other },
					auto: initial.round().clamp(0., 100.) as u8,
					delta: vec![],
					direction: 0,
				});
			}
		}
		let skin = if let Some(sk) = n.skin() {
			let inv = sk
				.reader(|_| Some(bin))
				.read_inverse_bind_matrices()
				.map(|it| it.map(|m| Mat4::from_cols_array_2d(&m)).collect::<Vec<_>>())
				.unwrap_or_default();
			sk.joints()
				.enumerate()
				.map(|(ix, b)| world[b.index()] * inv.get(ix).copied().unwrap_or(Mat4::IDENTITY))
				.collect::<Vec<_>>()
		} else {
			vec![]
		};
		let first = scene.xyz.len();
		let first_tri = scene.tris.len();
		for prim in mesh.primitives() {
			if prim.mode() != gltf::mesh::Mode::Triangles {
				continue;
			}
			let rd = prim.reader(|_| Some(bin));
			let pos = rd.read_positions().ok_or("No positions")?;
			let count = pos.len();
			let offset = scene.xyz.len();
			let mut joints = rd.read_joints(0).map(|it| it.into_u16());
			let mut ws = rd.read_weights(0).map(|it| it.into_f32());
			let mut uv = rd.read_tex_coords(0).map(|it| it.into_f32());
			let mut transforms = Vec::with_capacity(count);
			for v in pos {
				let mat = if let (Some(b), Some(w)) = (joints.as_mut().and_then(Iterator::next), ws.as_mut().and_then(Iterator::next))
					&& !skin.is_empty()
				{
					let mut x = Mat4::ZERO;
					for a in 0..4 {
						if w[a] > 0. {
							x += *skin.get(b[a] as usize).ok_or("Invalid joint")? * w[a]
						}
					}
					x
				} else {
					world[i]
				};
				transforms.push(mat);
				scene.xyz.push(mat.transform_point3(Vec3::from(v)));
				scene.uv.push(Vec2::from(uv.as_mut().and_then(Iterator::next).unwrap_or_default()));
			}
			let m = prim.material();
			let pbr = m.pbr_metallic_roughness();
			let mut tex = None;
			if let Some(t) = pbr.base_color_texture() {
				let img = t.texture().source();
				if let gltf::image::Source::View { view, .. } = img.source() {
					if let Some(&idx) = images.get(&img.index()) {
						tex = Some(idx)
					} else {
						let b = bin.get(view.offset()..view.offset() + view.length()).ok_or("Invalid image")?;
						let pic = image::load_from_memory(b).map_err(|e| e.to_string())?;
						let pic = if pic.width().max(pic.height()) > 1024 {
							pic.resize(1024, 1024, FilterType::Nearest)
						} else {
							pic
						};
						tex = Some(scene.images.len());
						images.insert(img.index(), scene.images.len());
						scene.images.push(pic.into_rgba8());
					}
				}
			}
			let material = scene.materials.len();
			scene.materials.push(Mat {
				tex,
				color: pbr.base_color_factor(),
				cutoff: match m.alpha_mode() {
					gltf::material::AlphaMode::Opaque => 0.,
					gltf::material::AlphaMode::Mask => m.alpha_cutoff().unwrap_or(0.5),
					_ => 0.22,
				},
			});
			let indices = rd
				.read_indices()
				.map(|v| v.into_u32().collect::<Vec<_>>())
				.unwrap_or_else(|| (0..count as u32).collect());
			for f in indices.chunks_exact(3) {
				if f.iter().any(|&x| x as usize >= count) {
					return Err("Invalid face".into());
				}
				scene
					.tris
					.push(([offset + f[0] as usize, offset + f[1] as usize, offset + f[2] as usize], material));
			}
			for (index, (d, _, _)) in rd.read_morph_targets().enumerate() {
				let Some(d) = d else { continue };
				let key = channels.iter().find(|(ix, _)| *ix == index).map(|(_, key)| *key);
				let weight = n
					.weights()
					.or_else(|| mesh.weights())
					.and_then(|v| v.get(index))
					.copied()
					.unwrap_or(0.);
				if key.is_none() && weight == 0. {
					continue;
				}
				for (v, (delta, matrix)) in d.zip(&transforms).enumerate() {
					let delta = matrix.transform_vector3(Vec3::from(delta));
					if delta.length_squared() < 1e-10 {
						continue;
					}
					if let Some(k) = key {
						scene.keys[k].delta.push((offset + v, delta))
					} else {
						scene.xyz[offset + v] += weight * delta
					}
				}
			}
		}
		if scene.xyz.len() == first {
			continue;
		}
		let (lo, hi) = bounds(&scene.xyz[first..]);
		let span = hi - lo;
		let mut changes = vec![Vec3::ZERO; scene.xyz.len() - first];
		for key in &mut scene.keys[start..] {
			for &(v, d) in &key.delta {
				changes[v - first] = d
			}
			let (mut a, mut b) = (0., 0.);
			for &([x, y, z], _) in &scene.tris[first_tri..] {
				let [dx, dy, dz] = [x, y, z].map(|v| changes[v - first]);
				if dx.length_squared().min(dy.length_squared()).min(dz.length_squared()) < 3.6e-7 {
					continue;
				}
				let [u, v, w] = [x, y, z].map(|p| scene.xyz[p]);
				a += (v - u).cross(w - u).length();
				b += (v + dy - u - dx).cross(w + dz - u - dx).length();
			}
			if a > 1e-8 {
				key.direction = if b < a * 0.25 {
					-1
				} else if b > 4. * a {
					1
				} else {
					0
				};
			}
			for &(v, _) in &key.delta {
				changes[v - first] = Vec3::ZERO
			}
		}
		if editable {
			bodies.push((
				i,
				span,
				lo,
				hi,
				scene.keys[start..].iter().filter(|k| k.direction != 0).count(),
				skin.len(),
				outfit[i],
			));
		}
	}
	scene.keys.retain(|k| !k.delta.is_empty());
	let (lo, hi) = bounds(&scene.xyz);
	let height = hi.y - lo.y;
	if !height.is_finite() || height <= 0. || scene.keys.is_empty() {
		return Err("No adjustable shapes".into());
	}
	// A body spans several anatomical regions and is rigged across the torso and limbs.
	let body = bodies
		.iter()
		.filter(|(_, s, _, _, count, joints, worn)| !*worn && *count >= 2 && *joints >= 8 && s.y > height * 0.52 && s.x > height * 0.32)
		.max_by(|a, b| a.1.y.total_cmp(&b.1.y));
	if let Some(&(main, span, base, top, _, _, _)) = body {
		for &(i, size, min, max, count, joints, _) in &bodies {
			let sleeves =
				joints >= 4 && count > 0 && size.x > span.x * 0.36 && min.y > base.y + span.y * 0.34 && max.y <= top.y + height * 0.05;
			for k in scene.keys.iter_mut().filter(|k| k.node == i) {
				if i == main {
					k.kind = Kind::Body
				} else if sleeves {
					k.kind = Kind::Cloth
				}
			}
		}
	}
	scene.height = height;
	scene.center = (hi.y + lo.y) * 0.5;
	Ok(Editor::new(scene, dir, id, saved))
}
fn bounds(points: &[Vec3]) -> (Vec3, Vec3) {
	points
		.iter()
		.fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| {
			(lo.min(p), hi.max(p))
		})
}
