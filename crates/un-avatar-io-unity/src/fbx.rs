//! Turns the meshes of an FBX file into what Unity's model importer would make of them.
//!
//! Unity mirrors X, scales by the unit of the file, and turns every triangle around.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::Hasher;

use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::package::{Asset, Library};
use crate::prefab::Flat;
use crate::yaml::{self, Document, Yaml};

#[derive(Default)]
pub struct Shape {
	pub name: String,
	pub positions: Vec<Vec3>,
	pub normals: Vec<Vec3>,
}

/// In Unity's space: left-handed, meters, Y up.
#[derive(Default)]
pub struct Mesh {
	pub name: String,
	pub positions: Vec<Vec3>,
	pub normals: Vec<Vec3>,
	pub tangents: Vec<Vec4>,
	pub uvs: Vec<Vec2>,
	/// The second to fourth texture coordinates.
	pub more_uvs: [Vec<Vec2>; 3],
	pub colors: Vec<Vec4>,
	pub joints: Vec<[u16; 4]>,
	pub weights: Vec<[f32; 4]>,
	pub submeshes: Vec<Vec<u32>>,
	/// Source material per emitted submesh, in face order (not FBX slot order).
	pub source_materials: Vec<String>,
	pub bindposes: Vec<Mat4>,
	pub bone_names: Vec<String>,
	pub shapes: Vec<Shape>,
}

/// The file ID that Unity 2019 and later give a part of an imported model.
pub fn file_id(kind: &str, name: &str, index: usize) -> i64 {
	let mut h = twox_hash::XxHash64::with_seed(0);
	h.write(format!("Type:{kind}->{name}{index}").as_bytes());
	h.finish() as i64
}

pub struct ImportSettings {
	scale: f32,
	use_file_scale: bool,
	max_bones: usize,
	min_weight: f32,
}

impl ImportSettings {
	pub fn new(meta: &str) -> Self {
		let meta = yaml::parse(meta);
		let importer = meta.get("ModelImporter");
		let m = importer.get("meshes");
		let or = |v: &Yaml, d: f32| v.f32().unwrap_or(d);
		Self {
			scale: or(m.get("globalScale"), 1.0),
			use_file_scale: or(m.get("useFileScale"), 1.0) != 0.0,
			max_bones: (or(m.get("maxBonesPerVertex"), 4.0) as usize).clamp(1, 4),
			min_weight: or(m.get("minBoneWeight"), 0.001),
		}
	}
}

fn flip(v: ufbx::Vec3) -> Vec3 {
	Vec3::new(-v.x as f32, v.y as f32, v.z as f32)
}

/// Mirrors a transform along X and rescales its translation.
fn matrix(m: &ufbx::Matrix, scale: f64) -> Mat4 {
	let col = |c: ufbx::Vec3, sx: f64, k: f64| Vec4::new((-c.x * sx * k) as f32, (c.y * sx * k) as f32, (c.z * sx * k) as f32, 0.0);
	Mat4::from_cols(
		col(
			ufbx::Vec3 {
				x: m.m00,
				y: m.m10,
				z: m.m20,
			},
			-1.0,
			1.0,
		),
		col(
			ufbx::Vec3 {
				x: m.m01,
				y: m.m11,
				z: m.m21,
			},
			1.0,
			1.0,
		),
		col(
			ufbx::Vec3 {
				x: m.m02,
				y: m.m12,
				z: m.m22,
			},
			1.0,
			1.0,
		),
		col(
			ufbx::Vec3 {
				x: m.m03,
				y: m.m13,
				z: m.m23,
			},
			1.0,
			scale,
		) + Vec4::W,
	)
}

/// Reads the meshes whose file ID is in `wanted`.
pub fn meshes(data: &[u8], settings: &ImportSettings, wanted: &dyn Fn(i64) -> bool) -> Result<HashMap<i64, Mesh>, String> {
	let scene = ufbx::load_memory(
		data,
		ufbx::LoadOpts {
			ignore_animation: true,
			..Default::default()
		},
	)
	.map_err(|e| format!("FBX: {}", e.description))?;
	let unit = if settings.use_file_scale { scene.settings.unit_meters } else { 1.0 };
	let scale = unit * f64::from(settings.scale);
	let mut out = HashMap::new();
	for node in &scene.nodes {
		let Some(mesh) = &node.mesh else { continue };
		let id = file_id("Mesh", &node.element.name, 0);
		if wanted(id) && !out.contains_key(&id) {
			out.insert(id, convert(node, mesh, scale, settings));
		}
	}
	Ok(out)
}

/// Orders names the way Unity's editor does: numbers by value, and letters whatever their case.
pub(crate) fn natural(a: &str, b: &str) -> Ordering {
	let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
	loop {
		let number = |s: &mut std::iter::Peekable<std::str::Chars<'_>>| {
			let mut n = 0u64;
			while let Some(d) = s.peek().and_then(|c| c.to_digit(10)) {
				n = n.saturating_mul(10).saturating_add(u64::from(d));
				s.next();
			}
			n
		};
		let digit = |c: Option<&char>| c.is_some_and(char::is_ascii_digit);
		let order = if digit(a.peek()) && digit(b.peek()) {
			number(&mut a).cmp(&number(&mut b))
		} else {
			match (a.next(), b.next()) {
				(None, None) => return Ordering::Equal,
				(x, y) => x.map(|c| c.to_ascii_lowercase()).cmp(&y.map(|c| c.to_ascii_lowercase())),
			}
		};
		if order.is_ne() {
			return order;
		}
	}
}

/// The objects Unity makes of a model, as a prefab that is built on the model sees them.
pub fn objects(library: &Library, guid: &str, asset: &Asset) -> Result<Flat, String> {
	let data = asset.data.as_ref().filter(|d| !d.starts_with(b"%YAML")).ok_or("not a model")?;
	let scene = ufbx::load_memory(
		data,
		ufbx::LoadOpts {
			ignore_animation: true,
			ignore_geometry: true,
			space_conversion: ufbx::SpaceConversion::AdjustTransforms,
			target_axes: ufbx::CoordinateAxes {
				right: ufbx::CoordinateAxis::PositiveX,
				up: ufbx::CoordinateAxis::PositiveY,
				front: ufbx::CoordinateAxis::PositiveZ,
			},
			..Default::default()
		},
	)
	.map_err(|e| format!("FBX: {}", e.description))?;
	let meta = yaml::parse(&asset.meta);
	let importer = meta.get("ModelImporter");
	let settings = ImportSettings::new(&asset.meta);
	let unit = if settings.use_file_scale { scene.settings.unit_meters } else { 1.0 } * f64::from(settings.scale);
	let sorted = importer.get("meshes").get("sortHierarchyByName").i64() != Some(0);
	let keep_top = importer.get("meshes").get("preserveHierarchy").flag();
	let file = asset.path.rsplit('/').next().unwrap_or("");
	let name = file.rsplit_once('.').map_or(file, |n| n.0);

	let mut names = HashMap::new();
	let mut nodes: Vec<(&ufbx::Node, String, Option<usize>)> = Vec::new();
	let top = &scene.root_node;
	// A single object at the top takes the place of the file itself.
	let top: &ufbx::Node = match top.children.iter().next() {
		Some(only) if top.children.len() == 1 && !keep_top => only,
		_ => top,
	};
	let mut stack = vec![(top, "//RootNode/root".to_string(), None)];
	while let Some((node, path, parent)) = stack.pop() {
		names.insert(node.element.element_id, nodes.len());
		let mut below = node
			.children
			.iter()
			.map(|c| (&**c, format!("{path}/{}", &*c.element.name), Some(nodes.len())))
			.collect::<Vec<_>>();
		if sorted {
			below.sort_by(|a, b| natural(&a.0.element.name, &b.0.element.name));
		}
		stack.extend(below.into_iter().rev());
		nodes.push((node, path, parent));
	}

	let mut out = Flat::default();
	let id = |kind: &str, i: usize| match kind {
		"GameObject" => file_id(kind, &nodes[i].1, 0),
		_ => file_id(kind, &format!("{}/{kind}", nodes[i].1), 0),
	};
	let link = |id: i64| Yaml::Map(vec![("fileID".into(), Yaml::Text(id.to_string()))]);
	let outside = |id: i64, guid: &str| {
		Yaml::Map(vec![
			("fileID".into(), Yaml::Text(id.to_string())),
			("guid".into(), Yaml::Text(guid.to_string())),
		])
	};
	let numbers = |keys: &str, v: &[f64]| {
		Yaml::Map(
			keys.chars()
				.zip(v)
				.map(|(k, v)| (k.to_string(), Yaml::Text((*v as f32).to_string())))
				.collect(),
		)
	};
	let materials = Materials::new(library, importer, asset);
	for (i, (node, _, parent)) in nodes.iter().enumerate() {
		let mut parts = vec![("Transform", 4, Vec::new())];
		let t = &node.local_transform;
		let (p, r, s) = (t.translation, t.rotation, t.scale);
		parts[0].2 = vec![
			("m_LocalPosition", numbers("xyz", &[-p.x * unit, p.y * unit, p.z * unit])),
			("m_LocalRotation", numbers("xyzw", &[r.x, -r.y, -r.z, r.w])),
			("m_LocalScale", numbers("xyz", &[s.x, s.y, s.z])),
			(
				"m_Children",
				Yaml::List(
					(0..nodes.len())
						.filter(|c| nodes[*c].2 == Some(i))
						.map(|c| link(id("Transform", c)))
						.collect(),
				),
			),
			("m_Father", link(parent.map_or(0, |p| id("Transform", p)))),
		];
		if let Some(mesh) = &node.mesh {
			let shown = Yaml::Text(i64::from(node.visible).to_string());
			let mesh_id = outside(file_id("Mesh", &node.element.name, 0), guid);
			let slots = Yaml::List(
				node.materials
					.iter()
					.map(|m| materials.find(&m.element.name).map_or_else(|| link(0), |g| outside(2100000, &g)))
					.collect(),
			);
			if mesh.skin_deformers.is_empty() && mesh.blend_deformers.is_empty() {
				parts.push(("MeshFilter", 33, vec![("m_Mesh", mesh_id)]));
				parts.push(("MeshRenderer", 23, vec![("m_Enabled", shown), ("m_Materials", slots)]));
			} else {
				let bones = mesh.skin_deformers.iter().take(1).flat_map(|s| s.clusters.iter()).map(|c| {
					let bone = c.bone_node.as_ref().and_then(|b| names.get(&b.element.element_id));
					link(bone.map_or(0, |b| id("Transform", *b)))
				});
				let bones = bones.collect::<Vec<_>>();
				let root = bones.first().cloned().unwrap_or(link(0));
				parts.push((
					"SkinnedMeshRenderer",
					137,
					vec![
						("m_Enabled", shown),
						("m_Materials", slots),
						("m_Mesh", mesh_id),
						("m_Bones", Yaml::List(bones)),
						("m_RootBone", root),
						("m_BlendShapeWeights", Yaml::List(Vec::new())),
					],
				));
			}
		}
		if parent.is_none() && importer.get("animationType").i64().unwrap_or(0) >= 2 {
			let avatar = outside(9000000, guid);
			parts.push(("Animator", 95, vec![("m_Enabled", Yaml::Text("1".into())), ("m_Avatar", avatar)]));
		}
		let game = id("GameObject", i);
		let listed = parts
			.iter()
			.map(|(kind, ..)| Yaml::Map(vec![("component".into(), link(id(kind, i)))]));
		let title = if parent.is_none() {
			name.to_string()
		} else {
			node.element.name.to_string()
		};
		let fields = vec![
			("m_Component", Yaml::List(listed.collect())),
			("m_Name", Yaml::Text(title)),
			("m_IsActive", Yaml::Text("1".into())),
		];
		for (kind, class, mut fields) in std::iter::once(("GameObject", 1, fields)).chain(parts) {
			if class != 1 {
				fields.push(("m_GameObject", link(game)));
			}
			out.docs.push(Document {
				class,
				id: id(kind, i),
				kind: kind.to_string(),
				body: Yaml::Map(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect()),
				stripped: false,
			});
		}
	}
	Ok(out)
}

/// Which material file each material name of a model stands for.
struct Materials<'a> {
	given: HashMap<String, String>,
	library: &'a Library,
	folder: &'a str,
}

impl<'a> Materials<'a> {
	fn new(library: &'a Library, importer: &Yaml, asset: &'a Asset) -> Self {
		let given = importer.get("externalObjects").items().iter().filter_map(|e| {
			let guid = e.get("second").get("guid").text();
			(!guid.is_empty()).then(|| (e.get("first").get("name").text().to_string(), guid.to_string()))
		});
		Self {
			given: given.collect(),
			library,
			folder: asset.path.rsplit_once('/').map_or("", |p| p.0),
		}
	}

	/// The one the model names, else the closest file of that name, as Unity looks for it.
	fn find(&self, name: &str) -> Option<String> {
		if let Some(g) = self.given.get(name) {
			return Some(g.clone());
		}
		let file = format!("/{name}.mat");
		let close = |path: &str| path.bytes().zip(self.folder.bytes()).take_while(|(a, b)| a == b).count();
		let all = self.library.assets.iter().filter(|(_, a)| a.path.ends_with(&file));
		all.max_by_key(|(g, a)| (close(&a.path), std::cmp::Reverse(a.path.len()), g.as_str()))
			.map(|(g, _)| g.clone())
	}
}

struct Corners {
	position: Vec<Vec3>,
	normal: Vec<Vec3>,
	uv: Vec<Vec2>,
	tangent: Vec<Vec4>,
}

impl bevy_mikktspace::Geometry for Corners {
	fn num_faces(&self) -> usize {
		self.position.len() / 3
	}
	fn num_vertices_of_face(&self, _: usize) -> usize {
		3
	}
	fn position(&self, face: usize, vert: usize) -> [f32; 3] {
		self.position[face * 3 + vert].into()
	}
	fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
		self.normal[face * 3 + vert].into()
	}
	fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
		self.uv[face * 3 + vert].into()
	}
	fn set_tangent(&mut self, t: Option<bevy_mikktspace::TangentSpace>, face: usize, vert: usize) {
		self.tangent[face * 3 + vert] = t.map_or(Vec4::new(1.0, 0.0, 0.0, 1.0), |t| t.tangent_encoded().into());
	}
}

fn convert(node: &ufbx::Node, mesh: &ufbx::Mesh, scale: f64, settings: &ImportSettings) -> Mesh {
	let geo = &node.geometry_to_node;
	let point = |v: ufbx::Vec3| flip(ufbx::transform_position(geo, v)) * scale as f32;
	let normal_matrix = ufbx::matrix_for_normals(geo);

	// One entry for each corner of each triangle, submesh by submesh.
	let mut corner = Vec::new();
	let mut ends = Vec::new();
	let mut tri = vec![0u32; mesh.max_face_triangles * 3];
	// Unity numbers submeshes in the order in which the faces first use them.
	let mut parts = mesh
		.material_parts
		.iter()
		.filter(|p| !p.face_indices.is_empty())
		.collect::<Vec<_>>();
	parts.sort_by_key(|p| p.face_indices.iter().min().copied());
	for part in parts {
		for face in &part.face_indices {
			let n = ufbx::triangulate_face(&mut tri, mesh, mesh.faces[*face as usize]) as usize;
			for t in tri[..n * 3].as_chunks::<3>().0 {
				// Unity drops triangles whose corners are one vertex to it.
				let [a, b, c] = [t[0], t[1], t[2]].map(|i| {
					let i = i as usize;
					let uv = if mesh.vertex_uv.exists {
						mesh.vertex_uv[i]
					} else {
						Default::default()
					};
					let n = if mesh.vertex_normal.exists {
						mesh.vertex_normal[i]
					} else {
						Default::default()
					};
					let p = mesh.vertex_position[i];
					[p.x, p.y, p.z, n.x, n.y, n.z, uv.x, uv.y].map(|v| v as f32)
				});
				if a == b || b == c || c == a {
					continue;
				}
				corner.extend([t[0], t[2], t[1]]);
			}
		}
		ends.push((corner.len(), part.index as usize));
	}
	let mut c = Corners {
		position: corner.iter().map(|i| point(mesh.vertex_position[*i as usize])).collect(),
		normal: corner
			.iter()
			.map(|i| match mesh.vertex_normal.exists {
				true => flip(ufbx::transform_direction(&normal_matrix, mesh.vertex_normal[*i as usize])).normalize_or_zero(),
				false => Vec3::Y,
			})
			.collect(),
		uv: corner
			.iter()
			.map(|i| match mesh.vertex_uv.exists {
				true => {
					let v = mesh.vertex_uv[*i as usize];
					Vec2::new(v.x as f32, v.y as f32)
				}
				false => Vec2::ZERO,
			})
			.collect(),
		tangent: vec![Vec4::ZERO; corner.len()],
	};
	if mesh.vertex_uv.exists {
		let _ = bevy_mikktspace::generate_tangents(&mut c);
	}

	// Corners that agree in every channel become one vertex.
	let mut out = Mesh {
		name: node.element.name.to_string(),
		..Default::default()
	};
	let more_uvs: [Option<&ufbx::VertexVec2>; 3] =
		std::array::from_fn(|i| mesh.uv_sets.get(i + 1).map(|set| &set.vertex_uv).filter(|uv| uv.exists));
	let mut seen: HashMap<[u32; 20], u32> = HashMap::new();
	let mut control = Vec::new();
	let mut at = 0;
	for (end, slot) in ends {
		let mut indices = Vec::with_capacity(end - at);
		for k in at..end {
			let v = mesh.vertex_indices[corner[k] as usize];
			let color = mesh.vertex_color.exists.then(|| {
				let c = mesh.vertex_color[corner[k] as usize];
				Vec4::new(c.x as f32, c.y as f32, c.z as f32, c.w as f32)
			});
			let more = more_uvs.map(|uv| {
				uv.map_or(Vec2::ZERO, |uv| {
					let v = uv[corner[k] as usize];
					Vec2::new(v.x as f32, v.y as f32)
				})
			});
			let mut key = [0u32; 20];
			key[0] = v;
			let floats = c.normal[k]
				.to_array()
				.into_iter()
				.chain(c.uv[k].to_array())
				.chain(c.tangent[k].to_array());
			for (k, f) in key[1..].iter_mut().zip(
				floats
					.chain(color.unwrap_or_default().to_array())
					.chain(more.into_iter().flat_map(|v| v.to_array())),
			) {
				*k = f.to_bits();
			}
			let next = control.len() as u32;
			let index = *seen.entry(key).or_insert(next);
			if index == next {
				control.push(v);
				out.positions.push(c.position[k]);
				out.normals.push(c.normal[k]);
				if mesh.vertex_uv.exists {
					out.uvs.push(c.uv[k]);
					out.tangents.push(c.tangent[k]);
				}
				out.colors.extend(color);
				for ((uv, list), v) in more_uvs.iter().zip(&mut out.more_uvs).zip(more) {
					list.extend(uv.map(|_| v));
				}
			}
			indices.push(index);
		}
		at = end;
		// Unity leaves out materials that no face uses.
		if !indices.is_empty() {
			out.submeshes.push(indices);
			out.source_materials
				.push(node.materials.get(slot).map(|m| m.element.name.to_string()).unwrap_or_default());
		}
	}
	skin(mesh, scale, settings, &control, &mut out);
	shapes(mesh, geo, scale, &control, &mut out);
	out
}

fn skin(mesh: &ufbx::Mesh, scale: f64, settings: &ImportSettings, control: &[u32], out: &mut Mesh) {
	let Some(skin) = mesh.skin_deformers.iter().next() else { return };
	for cluster in &skin.clusters {
		out.bone_names
			.push(cluster.bone_node.as_ref().map_or(String::new(), |n| n.element.name.to_string()));
		out.bindposes.push(matrix(&cluster.mesh_node_to_bone, scale));
	}
	for v in control {
		let sv = &skin.vertices[*v as usize];
		let all = &skin.weights.as_ref()[sv.weight_begin as usize..][..sv.num_weights as usize];
		let mut w = all.iter().map(|w| (w.cluster_index as u16, w.weight as f32)).collect::<Vec<_>>();
		w.sort_by(|a, b| b.1.total_cmp(&a.1));
		w.truncate(settings.max_bones);
		w.retain(|w| w.1 >= settings.min_weight);
		let sum = w.iter().map(|w| w.1).sum::<f32>();
		let (mut j, mut k) = ([0; 4], [0.0; 4]);
		for (i, w) in w.iter().enumerate() {
			(j[i], k[i]) = (w.0, w.1 / sum);
		}
		out.joints.push(j);
		out.weights.push(k);
	}
}

fn shapes(mesh: &ufbx::Mesh, geo: &ufbx::Matrix, scale: f64, control: &[u32], out: &mut Mesh) {
	for deformer in &mesh.blend_deformers {
		for channel in &deformer.channels {
			let Some(shape) = channel.keyframes.iter().last().map(|k| &k.shape) else {
				continue;
			};
			let mut moved = vec![Vec3::ZERO; mesh.num_vertices];
			for (v, d) in shape.offset_vertices.iter().zip(&shape.position_offsets) {
				moved[*v as usize] = flip(ufbx::transform_direction(geo, *d)) * scale as f32;
			}
			// Some tools name only the shape itself.
			let name = [&channel.element.name, &shape.element.name].into_iter().find(|n| !n.is_empty());
			out.shapes.push(Shape {
				name: name.map_or(String::new(), |n| n.to_string()),
				positions: control.iter().map(|v| moved[*v as usize]).collect(),
				normals: Vec::new(),
			});
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_are_ordered_like_in_the_editor() {
		let mut names = ["Hair_10", "ArmWarmer", "Hair_2", "armature", "Body"];
		names.sort_by(|a, b| natural(a, b));
		assert_eq!(names, ["armature", "ArmWarmer", "Body", "Hair_2", "Hair_10"]);
	}
}
