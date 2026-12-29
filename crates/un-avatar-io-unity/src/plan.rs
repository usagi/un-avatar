//! What to take off for an outfit. These are only first guesses, which the person dressing the avatar can change.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use glam::{Mat4, Vec3};

use crate::contents::Dressed;
use crate::dress::{Set, bone_nodes, humanoid, is_drawn, load_meshes, mesh_of, wear};
use crate::fbx::Mesh;
use crate::package::Library;
use crate::payload;
use crate::reactive::Reactions;
use crate::scene::Component;
use crate::yaml::Yaml;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	/// Skin, face, ears, tail: always stays.
	Body,
	Hair,
	/// Stays unless the outfit brings its own.
	Underwear,
	Clothes,
}

/// One of the avatar's own objects that can be seen.
#[derive(Clone, Debug)]
pub struct Part {
	pub path: String,
	pub name: String,
	pub kind: Kind,
}

/// Where on the body a part mostly is, from the top down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
	Head,
	Top,
	Bottom,
	Hands,
	Feet,
}

impl Place {
	fn of(region: &str) -> Self {
		match region {
			"Head" | "Neck" => Self::Head,
			"Hand" => Self::Hands,
			"Hips" | "UpperLeg" => Self::Bottom,
			"LowerLeg" | "Foot" => Self::Feet,
			_ => Self::Top,
		}
	}
}

/// One thing that an outfit brings.
#[derive(Clone, Debug)]
pub struct Piece {
	/// Below the root of the outfit.
	pub path: String,
	pub name: String,
	/// Every place that a good part of it is in, the most covered one first.
	pub places: Vec<Place>,
}

/// A way to make the body thinner so that it stays inside its clothes.
#[derive(Clone, Debug)]
pub struct Shrink {
	pub path: String,
	pub name: String,
	/// From 0 to 100, as the avatar comes.
	pub value: f32,
}

#[derive(Clone, Debug)]
pub struct Plan {
	pub parts: Vec<Part>,
	pub shrinks: Vec<Shrink>,
	/// What each outfit brings.
	pub pieces: Vec<Vec<Piece>>,
	/// The avatar as it comes, then each outfit by itself, in the order given, then each mix.
	pub sets: Vec<Set>,
	/// Outfits that are not made for this avatar: none of their bones are the avatar's.
	pub strangers: Vec<usize>,
	/// How many materials and meshes in use are in none of the packages.
	pub missing: usize,
}

/// Splits `HairSide_Ribbon` into lower-case words.
fn words(name: &str) -> Vec<String> {
	let mut out: Vec<String> = Vec::new();
	let mut before = ' ';
	for c in name.chars() {
		if !c.is_alphanumeric() {
			before = ' ';
			continue;
		}
		let starts = !before.is_alphanumeric() || (c.is_uppercase() && before.is_lowercase()) || c.is_numeric() != before.is_numeric();
		if starts || out.is_empty() {
			out.push(String::new());
		}
		if let Some(w) = out.last_mut() {
			w.extend(c.to_lowercase());
		}
		before = c;
	}
	out
}

fn kind(name: &str) -> Kind {
	let words = words(name);
	let word = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
	let part = |list: &[&str]| list.iter().any(|p| name.to_lowercase().contains(p));
	let ornament = part(&["ring", "pin", "ribbon", "acc", "band", "bow", "clip", "tie", "リボン", "飾"]);
	if ornament {
		return Kind::Clothes;
	}
	if part(&["hair", "髪"]) || word(&["ahoge", "bang", "bangs", "ponytail", "twintail", "braid"]) {
		return Kind::Hair;
	}
	if part(&["underwear", "panties", "panty", "下着", "ショーツ", "ブラジャー"]) || word(&["bra", "shorts", "pantsu"]) {
		return Kind::Underwear;
	}
	let skin = [
		"body", "skin", "face", "ear", "ears", "tail", "eartail", "eye", "eyes", "eyelash", "brow", "teeth", "tooth", "tongue", "nail",
		"nails", "kemomimi",
	];
	if word(&skin) || words == ["head"] || part(&["素体", "顔", "体", "耳", "尻尾", "しっぽ", "爪"]) {
		return Kind::Body;
	}
	Kind::Clothes
}

/// Whether a shape hides a part of the body under clothes, going by its name.
fn shrinks(name: &str) -> bool {
	let lower = name.to_lowercase();
	let part = |list: &[&str]| list.iter().any(|p| lower.contains(p));
	// Sizes that the person may have chosen, and headings that some authors put between shapes.
	if part(&[
		"===", "---", "big", "small", "long", "slim", "thin", "push", "nail", "heel", "size", "nipple", "大き", "小さ", "細",
	]) {
		return false;
	}
	if part(&[
		"shrink",
		"kuikomi",
		"sock",
		"tights",
		"stocking",
		"縮",
		"ニーソ",
		"靴下",
		"タイツ",
		"食い込",
		"くいこ",
	]) {
		return true;
	}
	let places = [
		"neck", "chest", "spine", "belly", "hip", "hips", "shoulder", "arm", "upperarm", "lowerarm", "elbow", "wrist", "hand", "finger",
		"leg", "upperleg", "lowerleg", "thigh", "knee", "ankle", "foot", "toe", "toes",
	];
	let words = words(name);
	let place = |w: &String| places.contains(&w.as_str());
	let side =
		|w: &String| matches!(w.as_str(), "l" | "r" | "off" | "left" | "right" | "upper" | "lower") || w.chars().all(|c| c.is_numeric());
	// `knee_L` or `Foot_OFF`. What follows in another language says the same again.
	let mut plain = words.iter().filter(|w| w.is_ascii()).peekable();
	plain.peek().is_some() && plain.clone().any(place) && plain.all(|w| place(w) || side(w))
}

/// Where on the body something is: a humanoid bone without its side, with fingers counted as the hand and so on.
fn region(bone: &str) -> &str {
	let bone = bone.strip_prefix("Left").or_else(|| bone.strip_prefix("Right")).unwrap_or(bone);
	match bone {
		_ if ["Thumb", "Index", "Middle", "Ring", "Little"].iter().any(|f| bone.starts_with(f)) => "Hand",
		"Toes" => "Foot",
		"Eye" | "Jaw" => "Head",
		"UpperChest" | "Shoulder" => "Chest",
		other => other,
	}
}

/// What a top covers, however long its sleeves are.
const TRUNK: [&str; 4] = ["Chest", "Spine", "Hips", "UpperArm"];

/// The space that clothes fill, in cells of 3 cm.
#[derive(Default)]
struct Space(HashSet<[i32; 3]>);

impl Space {
	fn cell(p: Vec3) -> [i32; 3] {
		(p / 0.03).floor().as_ivec3().to_array()
	}
	fn add(&mut self, p: Vec3) {
		self.0.insert(Self::cell(p));
	}
	/// Whether something is there or in a cell next to it.
	fn near(&self, p: Vec3) -> bool {
		let [x, y, z] = Self::cell(p);
		(-1..=1).any(|i| (-1..=1).any(|j| (-1..=1).any(|k| self.0.contains(&[x + i, y + j, z + k]))))
	}
	fn share<'a>(&self, points: impl Iterator<Item = &'a Vec3>) -> f32 {
		let (mut all, mut near) = (0, 0);
		for p in points {
			all += 1;
			near += u32::from(self.near(*p));
		}
		near as f32 / all.max(1) as f32
	}
}

/// Test both directions on each axis. An open sole or a nearby surface alone
/// must not score like a point surrounded by footwear.
fn enclosure(p: Vec3, triangles: &[[Vec3; 3]]) -> u32 {
	let mut mask = 0u8;
	for &[a, b, c] in triangles {
		let e = b - a;
		let f = c - a;
		let n = e.cross(f);
		let u = (p - a).cross(f);
		let v = e.cross(p - a);
		for axis in 0..3 {
			let det = n[axis];
			if det.abs() < 1e-10 {
				continue;
			}
			let (s, t) = (u[axis] / det, v[axis] / det);
			if s >= 0. && t >= 0. && s + t <= 1. {
				let distance = n.dot(a - p) / det;
				if distance.abs() < 0.16 {
					mask |= 1 << (2 * axis + usize::from(distance > 0.));
				}
			}
		}
		if mask == 63 {
			break;
		}
	}
	mask.count_ones()
}

/// Only consider local changes of pose. A collapse of the foot would also
/// improve containment, but leaves holes at the opening of the shoe.
fn fit_foot<'a>(mesh: &'a Mesh, points: &[Vec3], transform: Mat4, feet: &[usize], triangles: &[[Vec3; 3]]) -> Option<&'a str> {
	if feet.len() < 32 || triangles.is_empty() {
		return None;
	}
	let score = |delta: &[Vec3]| {
		let samples = feet.iter().step_by(feet.len().div_ceil(128));
		let count = samples.len();
		samples
			.map(|&i| {
				enclosure(
					points[i] + delta.get(i).map_or(Vec3::ZERO, |d| transform.transform_vector3(*d)),
					triangles,
				)
			})
			.sum::<u32>() as f32
			/ (6 * count) as f32
	};
	let baseline = score(&[]);
	if baseline > 0.75 {
		return None;
	}
	let mut best = baseline + 0.20;
	let mut result = None;
	for shape in &mesh.shapes {
		let ds = &shape.positions;
		if ds.len() != points.len() {
			continue;
		}
		let energy = |i: usize| ds[i].length_squared();
		let local = feet.iter().map(|&i| energy(i)).sum::<f32>();
		if local < 0.000025 * feet.len() as f32 || local < 0.9 * (0..ds.len()).map(energy).sum::<f32>() {
			continue;
		}
		let mut before = 0.;
		let mut after = 0.;
		for tri in mesh.submeshes.iter().flat_map(|s| s.chunks_exact(3)) {
			let [i, j, k] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
			if [i, j, k].iter().any(|&i| i >= points.len() || energy(i) < 1e-6) {
				continue;
			}
			let area = |a: Vec3, b: Vec3, c: Vec3| (b - a).cross(c - a).length();
			before += area(points[i], points[j], points[k]);
			let at = |v| points[v] + transform.transform_vector3(ds[v]);
			after += area(at(i), at(j), at(k));
		}
		if before <= 0. || !(0.8..=1.2).contains(&(after / before)) {
			continue;
		}
		let value = score(ds);

		if value > best && value >= 0.75 {
			best = value;
			result = Some(shape.name.as_str());
		}
	}
	result
}

/// How much of a mesh is in each region, adding up to at most 1.
type Spread = HashMap<String, f32>;

/// A smaller share than this is only an edge that reaches over.
const SOME: f32 = 0.1;

/// `mixes` say which outfits are worn together, and what is left `off`.
pub fn plan(library: &mut Library, avatar: &str, outfits: &[&str], mixes: &[Set]) -> Result<Plan, String> {
	let dressed = Dressed::new(library, avatar, outfits)?;
	let (strangers, missing) = (dressed.strangers(library), dressed.missing(library));
	let Dressed { scene, base, roots } = dressed;
	let meshes = load_meshes(library, &scene, &mut Vec::new());
	library.pace.check()?;

	// Which region each node is in: its own, or that of the nearest bone above it.
	let bones = humanoid(library, &scene, base);
	let mut place = vec![None; scene.nodes.len()];
	for (bone, path) in bones.as_object().into_iter().flatten() {
		if let Some(n) = path.as_str().and_then(|p| scene.find(0, p)) {
			place[n] = Some(region(bone).to_string());
		}
	}
	let names = (0..base)
		.filter_map(|n| Some((scene.nodes[n].name.clone(), place[n].clone()?)))
		.collect::<HashMap<_, _>>();
	let bone = |i: i64| scene.find(0, bones[payload::HUMAN_BONES.get(usize::try_from(i).ok()?)?].as_str()?);
	for (on, node) in payload::attachments(&scene, &bone) {
		place[node] = place[node].take().or_else(|| {
			let mut up = std::iter::successors(Some(on), |n| scene.nodes[*n].parent);
			up.find_map(|n| place[n].clone())
		});
	}
	for n in base..scene.nodes.len() {
		if place[n].is_none() {
			place[n] = names.get(&scene.nodes[n].name).cloned();
		}
	}
	// Parents always come before their children.
	for n in 1..scene.nodes.len() {
		if place[n].is_none() {
			place[n] = scene.nodes[n].parent.and_then(|p| place[p].clone());
		}
	}
	// Shares of the regions, with each vertex counting as much as `weight` says.
	let share = |c: &Component, mesh: &Mesh, weight: &dyn Fn(usize) -> f32| -> Spread {
		let nodes = bone_nodes(&scene, c, mesh);
		let mut sums = vec![0.0f32; nodes.len()];
		for (v, (j, w)) in mesh.joints.iter().zip(&mesh.weights).enumerate() {
			let much = weight(v);
			for i in 0..4 {
				if let Some(s) = sums.get_mut(j[i] as usize) {
					*s += w[i] * much;
				}
			}
		}
		let all = sums.iter().sum::<f32>().max(1e-6);
		let mut out = Spread::new();
		for (node, sum) in nodes.iter().zip(sums) {
			if let Some(p) = node.and_then(|n| place[n].clone()) {
				*out.entry(p).or_default() += sum / all;
			}
		}
		out
	};
	let spread = |c: &Component| -> Spread {
		let mut out = Spread::new();
		let Some(mesh) = mesh_of(&scene, c).and_then(|k| meshes.get(&k)) else {
			return out;
		};
		if c.kind != "SkinnedMeshRenderer" || mesh.joints.is_empty() {
			out.extend(place[c.node].clone().map(|p| (p, 1.0)));
			return out;
		}
		share(c, mesh, &|_| 1.0)
	};
	let mut world: Vec<Mat4> = Vec::new();
	for n in &scene.nodes {
		let own = Mat4::from_scale_rotation_translation(n.scale, n.rotation, n.translation);
		world.push(n.parent.map_or(own, |p| world[p] * own));
	}
	let points = |c: &Component| -> Vec<Vec3> {
		let Some(mesh) = mesh_of(&scene, c).and_then(|k| meshes.get(&k)) else {
			return Vec::new();
		};
		if c.kind != "SkinnedMeshRenderer" || mesh.joints.is_empty() {
			return mesh.positions.iter().map(|p| world[c.node].transform_point3(*p)).collect();
		}
		let nodes = bone_nodes(&scene, c, mesh);
		let bones = nodes
			.iter()
			.zip(&mesh.bindposes)
			.map(|(n, b)| n.map_or(Mat4::ZERO, |n| world[n] * *b))
			.collect::<Vec<_>>();
		let each = mesh.positions.iter().zip(mesh.joints.iter().zip(&mesh.weights));
		let place = |(p, (j, w)): (&Vec3, (&[u16; 4], &[f32; 4]))| {
			let part = |i: usize| bones.get(j[i] as usize).map_or(Vec3::ZERO, |b| b.transform_point3(*p) * w[i]);
			(0..4).map(part).sum()
		};
		each.map(place).collect()
	};
	let seen = |c: &Component| {
		let mut up = std::iter::successors(Some(c.node), |n| scene.nodes[*n].parent);
		is_drawn(c) && c.enabled() && up.all(|n| scene.nodes[n].active)
	};

	let face = payload::descriptor(&scene).and_then(|c| scene.node(c, c.body.get("VisemeSkinnedMesh")));
	let (mut parts, mut spreads, mut all, mut moved) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
	// Where the parts are, and the skin of each region.
	let mut feet = Vec::new();
	let (mut spots, mut skin) = (Vec::new(), HashMap::<String, Vec<Vec3>>::new());
	for c in scene.components.iter().filter(|c| c.node < base && seen(c)) {
		let name = scene.nodes[c.node].name.clone();
		let kind = if Some(c.node) == face { Kind::Body } else { kind(&name) };
		if kind == Kind::Body && Some(c.node) != face && c.kind == "SkinnedMeshRenderer" {
			let set = c.body.get("m_BlendShapeWeights").items();
			let mesh = mesh_of(&scene, c).and_then(|k| meshes.get(&k));
			for (i, s) in mesh
				.iter()
				.flat_map(|m| m.shapes.iter().enumerate())
				.filter(|(_, s)| shrinks(&s.name))
			{
				let value = set.get(i).and_then(Yaml::f32).unwrap_or(0.0);
				let by = |v: usize| s.positions.get(v).map_or(0.0, |p| p.length());
				moved.push(mesh.map_or_else(Spread::new, |m| share(c, m, &by)));
				all.push(Shrink {
					path: scene.path(c.node),
					name: s.name.clone(),
					value,
				});
			}
		}
		let at = points(c);
		if kind == Kind::Body
			&& Some(c.node) != face
			&& let Some(mesh) = mesh_of(&scene, c).and_then(|k| meshes.get(&k))
		{
			let nodes = bone_nodes(&scene, c, mesh);
			let mut foot = Vec::new();
			for (i, (p, (j, w))) in at.iter().zip(mesh.joints.iter().zip(&mesh.weights)).enumerate() {
				let most = (1..4).fold(0, |m, i| if w[i] > w[m] { i } else { m });
				if let Some(r) = nodes.get(j[most] as usize).copied().flatten().and_then(|n| place[n].clone()) {
					if r == "Foot" {
						foot.push(i);
					}
					skin.entry(r).or_default().push(*p);
				}
			}
			if foot.len() >= 32 && !mesh.shapes.is_empty() {
				feet.push((c, mesh, spots.len(), foot));
			}
		}
		spots.push(at);
		parts.push(Part {
			path: scene.path(c.node),
			name,
			kind,
		});
		spreads.push(spread(c));
	}

	let mut sets = vec![Set {
		name: scene.nodes[0].name.clone(),
		..Set::default()
	}];
	// What the outfits bring, with where it is.
	let mut brought = Vec::new();
	let mut pieces = vec![Vec::new(); roots.len()];
	for c in scene.components.iter().filter(|c| c.node >= base && seen(c)) {
		let o = roots.partition_point(|r| *r <= c.node) - 1;
		let (path, root) = (scene.path(c.node), scene.path(roots[o]));
		let path = path[root.len()..].trim_start_matches('/').to_string();
		let mut shares = BTreeMap::<Place, f32>::new();
		for (region, share) in spread(c) {
			*shares.entry(Place::of(&region)).or_default() += share;
		}
		let mut places = shares.into_iter().filter(|(_, share)| *share >= 0.25).collect::<Vec<_>>();
		places.sort_by(|a, b| b.1.total_cmp(&a.1));
		let name = scene.nodes[c.node].name.clone();
		brought.push((
			o,
			path.clone(),
			kind(&name),
			points(c),
			mesh_of(&scene, c).and_then(|k| meshes.get(&k)),
		));
		pieces[o].push(Piece {
			path,
			name,
			places: places.into_iter().map(|p| p.0).collect(),
		});
	}
	let reactions = Reactions::read(library, &scene);
	let alone = roots.iter().enumerate().map(|(o, root)| Set {
		name: scene.nodes[*root].name.clone(),
		outfits: vec![o],
		..Set::default()
	});
	for mut set in alone.chain(mixes.iter().cloned()) {
		let worn = brought
			.iter()
			.filter(|(o, path, ..)| set.outfits.contains(o) && !set.off.iter().any(|(p, off)| p == o && off == path));
		let (mut space, mut kinds) = (Space::default(), Vec::new());
		let mut each = set.outfits.iter().map(|o| (*o, Space::default())).collect::<BTreeMap<_, _>>();
		let mut triangles = Vec::new();
		let ceiling = feet
			.iter()
			.flat_map(|(_, _, i, vs)| vs.iter().map(|&v| spots[*i][v].y))
			.fold(f32::NEG_INFINITY, f32::max)
			+ 0.05;
		for (o, _, kind, points, mesh) in worn {
			kinds.push(*kind);
			if let Some(own) = each.get_mut(o) {
				points.iter().for_each(|p| own.add(*p));
			}
			if matches!(kind, Kind::Clothes | Kind::Underwear) {
				points.iter().for_each(|p| space.add(*p));
				if let Some(mesh) = mesh
					&& !feet.is_empty()
				{
					for t in mesh.submeshes.iter().flat_map(|s| s.chunks_exact(3)) {
						if let (Some(&a), Some(&b), Some(&c)) =
							(points.get(t[0] as usize), points.get(t[1] as usize), points.get(t[2] as usize))
							&& a.y.min(b.y).min(c.y) < ceiling
						{
							triangles.push([a, b, c]);
						}
					}
				}
			}
		}
		let covered = skin.iter().filter(|(_, points)| space.share(points.iter()) >= 0.4);
		let covered = covered.map(|(r, _)| r.as_str()).collect::<BTreeSet<_>>();
		for ((part, spread), at) in parts.iter().zip(&spreads).zip(&spots) {
			let sum = |test: &dyn Fn(&str) -> bool| spread.iter().filter(|(p, _)| test(p)).map(|(_, share)| share).sum::<f32>();
			let under = sum(&|p| covered.contains(p));
			let goes = match part.kind {
				Kind::Body => false,
				Kind::Hair => kinds.contains(&Kind::Hair),
				Kind::Underwear => kinds.contains(&Kind::Underwear) && under >= 0.5,
				// What is on the head goes only for something in the same place.
				Kind::Clothes if sum(&|p| matches!(p, "Head" | "Neck")) >= 0.5 => space.share(at.iter()) >= 0.5,
				// Two tops at once look wrong, however long their sleeves are.
				Kind::Clothes => under >= 0.5 || covered.contains("Chest") && sum(&|p| TRUNK.contains(&p)) >= 0.25,
			};
			if goes {
				set.hide.push(part.path.clone());
			}
		}
		// A shape goes back once the clothes over it are gone, unless other clothes there are still on.
		let clothes = parts.iter().zip(&spreads).filter(|(p, _)| p.kind == Kind::Clothes);
		let (off, on): (Vec<_>, Vec<_>) = clothes.partition(|(p, _)| set.hide.contains(&p.path));
		let over = |list: &[(&Part, &Spread)], place: &String| list.iter().any(|(_, s)| s.get(place).is_some_and(|share| *share >= SOME));
		for (shrink, spread) in all.iter().zip(&moved).filter(|(s, _)| s.value != 0.0) {
			let share = |test: &dyn Fn(&String) -> bool| spread.iter().filter(|(p, _)| test(p)).map(|(_, share)| share).sum::<f32>();
			if share(&|p| over(&off, p) && !over(&on, p)) >= 0.5 {
				set.shapes.push((shrink.path.clone(), shrink.name.clone(), 0.0));
			}
		}
		// An outfit changes the body for all of its parts, even for those that are left out. Such a shape stays only
		// where the same outfit is still worn: a foot must not stand on its toes in the flat shoes of another.
		if !set.off.is_empty() {
			let start = |outfits: Vec<usize>| {
				let set = Set {
					outfits,
					off: set.off.clone(),
					..Set::default()
				};
				reactions.start(&wear(&scene, &roots, &set, &reactions)).shapes
			};
			let (mut kept, mut lost) = (start(Vec::new()).into_keys().collect::<BTreeSet<_>>(), BTreeSet::new());
			for (o, space) in &each {
				for key in start(vec![*o]).into_keys().filter(|k| k.0 < base) {
					let drawn = scene.components.iter().find(|c| c.node == key.0 && is_drawn(c));
					let Some((at, mesh)) = drawn.and_then(|c| Some((points(c), mesh_of(&scene, c).and_then(|k| meshes.get(&k))?))) else {
						continue;
					};
					let Some(shape) = mesh.shapes.iter().find(|s| s.name == key.1) else {
						continue;
					};
					let moves = |v: &usize| shape.positions.get(*v).is_some_and(|d| d.length() > 1e-5);
					let moved = (0..at.len()).filter(moves).map(|v| &at[v]);
					let covered = space.share(moved) >= 0.5;
					if covered { &mut kept } else { &mut lost }.insert(key);
				}
			}
			set.still = lost
				.difference(&kept)
				.map(|(node, name)| (scene.path(*node), name.clone()))
				.collect();
		}
		for (c, mesh, idx, vertices) in &feet {
			let path = scene.path(c.node);
			// Replacing a combined leg/foot mask can expose toes. Never retain
			// the entire mask just to fit shoes: it can also remove the knee.
			let released = all.iter().zip(&moved).any(|(shape, regions)| {
				shape.path == path
					&& regions.get("Foot").is_some_and(|v| *v >= SOME && *v <= 1.0 - SOME)
					&& set.shapes.iter().any(|(p, k, v)| *p == path && *k == shape.name && *v == 0.)
			});
			if !released {
				continue;
			}
			if let Some(key) = fit_foot(mesh, &spots[*idx], world[c.node], vertices, &triangles)
				&& !set.shapes.iter().any(|(p, k, _)| *p == path && k == key)
			{
				set.shapes.push((path, key.to_owned(), 100.));
			}
		}
		sets.push(set);
	}
	Ok(Plan {
		strangers,
		missing,
		parts,
		shrinks: all,
		pieces,
		sets,
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn foot_pose_must_improve_coverage_without_collapsing_the_surface() {
		let mut shell = Vec::new();
		for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
			let u = Vec3::new(axis.y, axis.z, axis.x);
			let v = axis.cross(u);
			for sign in [-1., 1.] {
				let origin = axis * sign * 0.03;
				shell.push([origin - 0.1 * (u + v), origin + 0.1 * (u - v), origin + 0.1 * v]);
			}
		}
		let patch = [Vec3::ZERO, Vec3::X * 0.01, Vec3::Z * 0.01];
		let points: Vec<_> = patch.into_iter().cycle().take(36).map(|p| p + Vec3::Y * 0.06).collect();
		let mut mesh = Mesh::default();
		mesh.submeshes.push((0..36).collect());
		let feet = (0..36).collect::<Vec<_>>();
		mesh.shapes.push(crate::fbx::Shape {
			name: "A".into(),
			positions: points.iter().map(|p| -*p).collect(),
			..Default::default()
		});
		assert_eq!(fit_foot(&mesh, &points, Mat4::IDENTITY, &feet, &shell), None);
		mesh.shapes.push(crate::fbx::Shape {
			name: "B".into(),
			positions: vec![-Vec3::Y * 0.06; 36],
			..Default::default()
		});
		assert_eq!(fit_foot(&mesh, &points, Mat4::IDENTITY, &feet, &shell), Some("B"));
		assert_eq!(fit_foot(&mesh, &points, Mat4::IDENTITY, &feet, &[]), None);
	}
	#[test]
	fn enclosure_needs_opposing_surfaces() {
		let panel = [Vec3::new(-0.1, -0.1, 0.03), Vec3::new(0.1, -0.1, 0.03), Vec3::new(0., 0.1, 0.03)];
		assert_eq!(enclosure(Vec3::ZERO, &[panel, panel]), 1);
		assert_eq!(enclosure(Vec3::ZERO, &[panel, panel.map(|v| -v)]), 2);
		assert_eq!(enclosure(Vec3::X, &[panel]), 0);
		assert_eq!(enclosure(Vec3::ZERO, &[[Vec3::ZERO; 3]]), 0);
	}

	/// A prefab with one renderer. An outfit also has an object that changes the body, away from what it is for.
	fn prefab(part: &str, changes: Option<&str>) -> String {
		let object = |id: i64, name: &str, up: i64, component: &str, children: &str| {
			format!(
				"--- !u!1 &{id}\nGameObject:\n  m_Component:\n  - component: {{fileID: {t}}}\n{component}  m_Name: {name}\n  m_IsActive: 1\n--- !u!4 &{t}\nTransform:\n  m_GameObject: {{fileID: {id}}}\n  m_Father: {{fileID: {up}}}\n{children}",
				t = id + 1
			)
		};
		let mut text = String::from("%YAML 1.1\n");
		text += &object(10, "Root", 0, "", "  m_Children:\n  - {fileID: 21}\n  - {fileID: 31}\n");
		text += &object(20, part, 11, "  - component: {fileID: 22}\n", "");
		text += "--- !u!137 &22\nSkinnedMeshRenderer:\n  m_GameObject: {fileID: 20}\n  m_Enabled: 1\n  m_Mesh: {fileID: 4300000, guid: mesh, type: 2}\n";
		text += &object(30, "Setup", 11, "  - component: {fileID: 32}\n", "");
		if let Some(shape) = changes {
			text += &format!(
				"--- !u!114 &32\nMonoBehaviour:\n  m_GameObject: {{fileID: 30}}\n  m_Enabled: 1\n  m_Script: {{fileID: 11500000, guid: 2db441f589c3407bb6fb5f02ff8ab541, type: 3}}\n  m_shapes:\n  - Object:\n      referencePath: Body\n    ShapeName: {shape}\n    ChangeType: 1\n    Value: 100\n"
			);
		}
		text
	}

	#[test]
	fn a_body_does_not_keep_the_shape_for_shoes_that_are_left_out() {
		let point = [0.0f32, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.2, 0.0];
		let point = point
			.iter()
			.flat_map(|v| v.to_le_bytes())
			.map(|b| format!("{b:02x}"))
			.collect::<String>();
		let mesh = format!(
			"%YAML 1.1\n--- !u!43 &4300000\nMesh:\n  m_Name: Foot\n  m_SubMeshes:\n  - firstByte: 0\n    indexCount: 3\n    topology: 0\n    baseVertex: 0\n  m_Shapes:\n    vertices:\n    - vertex: {{x: 0, y: 0.5, z: 0}}\n      index: 2\n    shapes:\n    - firstVertex: 0\n      vertexCount: 1\n    channels:\n    - name: heel\n      frameIndex: 0\n      frameCount: 1\n  m_BindPose: []\n  m_MeshCompression: 0\n  m_IndexFormat: 0\n  m_IndexBuffer: 000001000200\n  m_VertexData:\n    m_VertexCount: 3\n    m_Channels:\n    - {{stream: 0, offset: 0, format: 0, dimension: 3}}\n    m_DataSize: 36\n    _typelessdata: {point}\n"
		);
		let mut library = Library::default();
		for (guid, text) in [
			("mesh", mesh),
			("avatar", prefab("Body", None)),
			("pumps", prefab("Pumps", Some("heel"))),
			("boots", prefab("Boots", None)),
		] {
			library.bundle(guid, format!("{guid}.prefab"), String::new(), text.as_bytes());
		}
		let mix = |off: (usize, &str)| Set {
			outfits: vec![0, 1],
			off: vec![(off.0, off.1.to_string())],
			..Set::default()
		};
		let plan = plan(&mut library, "avatar", &["pumps", "boots"], &[mix((0, "Pumps")), mix((1, "Boots"))]).unwrap();
		assert_eq!(
			plan.pieces.iter().map(|p| p[0].path.as_str()).collect::<Vec<_>>(),
			["Pumps", "Boots"]
		);
		// The boots of the other outfit are at the same place, but they are not what the foot is raised for.
		assert_eq!(plan.sets[3].still, [("Body".to_string(), "heel".to_string())]);
		assert!(plan.sets[4].still.is_empty() && plan.sets[1].still.is_empty());
	}

	#[test]
	fn names_tell_skin_from_clothes() {
		let of = |list: &[&str]| list.iter().map(|n| kind(n)).collect::<Vec<_>>();
		assert_eq!(of(&["Body_base", "eartail", "Ear", "Nail", "素体"]), [Kind::Body; 5]);
		assert_eq!(of(&["BackHair", "hair_front", "Hair_Combined"]), [Kind::Hair; 3]);
		assert_eq!(
			of(&["Earrings", "HairPin", "HeadPhone_Neck", "HairSideRibbon", "Knee-Socks"]),
			[Kind::Clothes; 5]
		);
	}

	#[test]
	fn only_shapes_that_hide_the_body_are_let_go() {
		for yes in [
			"Knee socks_____ニーソ専用",
			"Shrink_Foot",
			"Foot_OFF",
			"Knee_OFF_L",
			"toes2",
			"knee_L",
			"UpperLeg_KuikomiL",
			"Elbow_____肘",
		] {
			assert!(shrinks(yes), "{yes}");
		}
		for no in [
			"Breasts_push_up",
			"Waist_slim",
			"Nail_point",
			"bra_off_____ブラジャー_off",
			"Neck_Long_____首_長く",
			"breast2",
		] {
			assert!(!shrinks(no), "{no}");
		}
	}
}
