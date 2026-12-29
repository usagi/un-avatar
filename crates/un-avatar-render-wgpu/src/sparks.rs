//! アバターが持つ粒を、面にして描く。動きの計算は `particles` が受け持つ。

use super::{
	bursts::{Burst, Bursts, Spot},
	particles::{Color, Host, Place, Ribbon, Shown, System},
	*,
};
use glam::{EulerRot, Mat3, Vec2};
use std::{
	collections::{BTreeMap, HashMap, HashSet},
	sync::mpsc::{Receiver, TryRecvError},
};
use un_avatar_core::{UnaDocument, UnaSceneSnapshot, UnaTextureFilterMode, UnaTextureSampler, UnaTextureWrapMode};

/// 1フレームで描く頂点の上限。
const MOST_VERTICES: usize = 400_000;

/// 見る側。Unity の座標で持つ。
pub(super) struct View {
	at: Vec3,
	right: Vec3,
	up: Vec3,
	forward: Vec3,
	/// 1 m 先で見える幅と高さの平均。
	spread: f32,
}

fn mirrored(v: Vec3) -> Vec3 {
	Vec3::new(-v.x, v.y, v.z)
}

impl View {
	pub(super) fn new(at: Vec3, target: Vec3, fov: f32, aspect: f32) -> Self {
		let (at, target) = (mirrored(at), mirrored(target));
		let forward = (target - at).normalize_or(Vec3::Z);
		let right = Vec3::Y.cross(forward).normalize_or(Vec3::X);
		Self {
			at,
			right,
			up: forward.cross(right),
			forward,
			spread: (fov / 2.).tan() * (1. + aspect),
		}
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Blend {
	Over,
	/// 色に不透明度を掛け終えた画像。
	Ready,
	Add,
	AddReady,
	Solid,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Kind {
	blend: Blend,
	/// 表・裏のどちらを描かないか。Unity の番号のまま。
	cull: u8,
	depth: bool,
}

/// 材質から、描くのに要る所だけを取った物。
struct Look {
	kind: Kind,
	color: Color,
	emission: [f32; 3],
	cutoff: f32,
	/// 画像の縮尺とずれ。
	tiling: [f32; 4],
	material: usize,
	queue: i64,
}

fn linear(v: f32) -> f32 {
	if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn floats<const N: usize>(v: &Value) -> Option<[f32; N]> {
	let list = v.as_array().filter(|l| l.len() == N)?;
	let mut out = [0.; N];
	for (out, v) in out.iter_mut().zip(list) {
		*out = v.as_f64()? as f32;
	}
	Some(out)
}

impl Look {
	fn read(v: &Value) -> Option<Self> {
		let number = |key: &str| v[key].as_f64();
		let shader = v["shader"].as_str().unwrap_or_default();
		let material = v["material"].as_u64()? as usize;
		// 後ろの景色を曲げるだけの材質は、描く物がない。
		if number("_DistortionEnabled").is_some_and(|v| v > 0.5) {
			return None;
		}
		let queue = v["queue"].as_i64();
		let (source, target) = (number("_SrcBlend").unwrap_or(1.) as i64, number("_DstBlend").unwrap_or(0.) as i64);
		let short = shader.rsplit('/').next().unwrap_or_default();
		let legacy = shader.contains("Particles/") && !shader.starts_with("Particles/");
		let standard = shader.starts_with("Particles/Standard");
		let blend = match () {
			_ if standard => match (source, target) {
				(1, 0) => Blend::Solid,
				(1, 1) => Blend::AddReady,
				(_, 1) => Blend::Add,
				(1, _) => Blend::Ready,
				_ => Blend::Over,
			},
			_ if legacy && short.starts_with("Additive (Soft)") => Blend::AddReady,
			_ if legacy && (short.starts_with("Additive") || short.contains("Additive")) => Blend::Add,
			// 掛け合わせる塗りは、透けた窓では表せない。
			_ if legacy && short.starts_with("Multiply") => return None,
			_ if legacy && short.contains("Premultiply") => Blend::Ready,
			_ if legacy || shader.starts_with("UI/") || shader.starts_with("Sprites/") || short.contains("Transparent") => Blend::Over,
			_ if target == 1 => Blend::Add,
			_ if target != 0 || queue.is_some_and(|q| q >= 2500) => Blend::Over,
			_ => Blend::Solid,
		};
		let clear = blend != Blend::Solid;
		let tint = if legacy {
			floats(&v["_TintColor"]).or(Some([0.5; 4]))
		} else {
			floats(&v["_Color"])
		};
		let mut color: Color = tint.unwrap_or([1.; 4]);
		color[..3].iter_mut().for_each(|c| *c = linear(*c));
		if legacy && !shader.starts_with("Mobile/") {
			color.iter_mut().for_each(|c| *c *= 2.);
		} else if legacy {
			color = [1.; 4];
		}
		let glows = number("_EmissionEnabled").is_some_and(|v| v > 0.5);
		let cuts = standard && number("_Mode") == Some(1.);
		Some(Self {
			kind: Kind {
				blend,
				cull: if standard { number("_Cull").unwrap_or(2.) as u8 } else { 0 },
				depth: !clear && number("_ZWrite").unwrap_or(1.) > 0.5,
			},
			color,
			emission: floats::<4>(&v["_EmissionColor"])
				.filter(|_| glows)
				.map_or([0.; 3], |[r, g, b, _]| [r, g, b].map(linear)),
			cutoff: if cuts { number("_Cutoff").unwrap_or(0.5) as f32 } else { -1. },
			tiling: floats(&v["tiling"]).unwrap_or([1., 1., 0., 0.]),
			material,
			queue: queue.unwrap_or(if clear { 3000 } else { 2000 }),
		})
	}
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
	Billboard,
	Stretch,
	Horizontal,
	Vertical,
	Mesh,
}

/// 面の向き・大きさの決め方。
struct Drawn {
	style: Style,
	/// 0 画面、1 世界、2 仕掛け、3 見る側、4 進む向き。
	align: i64,
	roll: bool,
	sort: i64,
	order: i64,
	smallest: f32,
	largest: f32,
	length: f32,
	by_speed: f32,
	pivot: Vec3,
	flip: Vec2,
	/// 色を見た目どおりに直してから掛けるか。
	corrects: bool,
	mesh: Solid,
}

/// 描ける形。Unity が元から持つ物だけ。
#[derive(Default)]
struct Solid {
	points: Vec<(Vec3, Vec2)>,
	triangles: Vec<u32>,
	size: Vec3,
}

impl Solid {
	fn named(name: &str) -> Option<Self> {
		let grid = |across: u32, down: u32, at: &dyn Fn(Vec2) -> Vec3| {
			let mut out = Self::default();
			for y in 0..=down {
				for x in 0..=across {
					let uv = Vec2::new(x as f32 / across as f32, y as f32 / down as f32);
					out.points.push((at(uv), uv));
				}
			}
			for y in 0..down {
				for x in 0..across {
					let i = y * (across + 1) + x;
					let above = i + across + 1;
					out.triangles.extend([i, above, above + 1, i, above + 1, i + 1]);
				}
			}
			let ends = out
				.points
				.iter()
				.fold((Vec3::MAX, Vec3::MIN), |(a, b), (p, _)| (a.min(*p), b.max(*p)));
			out.size = ends.1 - ends.0;
			out
		};
		Some(match name {
			"Quad" => grid(1, 1, &|uv| (uv - 0.5).extend(0.)),
			"Plane" => grid(1, 1, &|uv| Vec3::new(5. - uv.x * 10., 0., 5. - uv.y * 10.)),
			"Sphere" => grid(24, 16, &|uv| {
				let (s, c) = (uv.x * std::f32::consts::TAU).sin_cos();
				let (high, flat) = ((uv.y - 0.5) * std::f32::consts::PI).sin_cos();
				Vec3::new(c * flat, high, s * flat) / 2.
			}),
			_ => return None,
		})
	}
}

impl Drawn {
	fn read(v: &Value, mesh: &str) -> Option<Self> {
		let number = |key: &str, or: f64| v[key].as_f64().unwrap_or(or) as f32;
		let part = |key: &str, axis: &str| v[key][axis].as_f64().unwrap_or(0.) as f32;
		let style = match number("m_RenderMode", 0.) as i64 {
			0 => Style::Billboard,
			1 => Style::Stretch,
			2 => Style::Horizontal,
			3 => Style::Vertical,
			4 => Style::Mesh,
			_ => return None,
		};
		Some(Self {
			style,
			align: number("m_RenderAlignment", 0.) as i64,
			roll: number("m_AllowRoll", 1.) > 0.5,
			sort: number("m_SortMode", 0.) as i64,
			order: number("m_SortingOrder", 0.) as i64,
			smallest: number("m_MinParticleSize", 0.),
			largest: number("m_MaxParticleSize", 0.5),
			length: number("m_LengthScale", 2.),
			by_speed: number("m_VelocityScale", 0.),
			pivot: Vec3::new(part("m_Pivot", "x"), part("m_Pivot", "y"), part("m_Pivot", "z")),
			flip: Vec2::new(part("m_Flip", "x"), part("m_Flip", "y")),
			corrects: number("m_ApplyActiveColorSpace", 1.) > 0.5,
			mesh: if style == Style::Mesh {
				Solid::named(mesh)?
			} else {
				Default::default()
			},
		})
	}

	/// 粒1つの点。位置は Unity の世界の座標、画像の位置は左下から。
	fn points(&self, p: &Shown, view: &View, own: Quat, mut put: impl FnMut(Vec3, Vec2)) {
		// 画面に対する大きさを、決められた幅に収める。
		let depth = (p.position - view.at).dot(view.forward).max(0.01);
		let widest = p.size.x.abs().max(p.size.y.abs());
		let mut size = p.size;
		if self.style != Style::Mesh && widest > 1e-6 {
			let whole = view.spread * depth;
			size *= widest.min(self.largest * whole).max(self.smallest * whole) / widest;
		}
		let away = (p.position - view.at).normalize_or(view.forward);
		let look = |forward: Vec3, up: Vec3| {
			let right = up.cross(forward).normalize_or(view.right);
			Mat3::from_cols(right, forward.cross(right), forward)
		};
		let screen = if self.roll {
			Mat3::from_cols(view.right, view.up, view.forward)
		} else {
			look(view.forward, Vec3::Y)
		};
		let heading = p.velocity.normalize_or(view.forward);
		let mirror = Vec2::new(
			if p.mirror.x < self.flip.x { -1. } else { 1. },
			if p.mirror.y < self.flip.y { -1. } else { 1. },
		);
		let side = |uv: Vec2| (uv - 0.5) * mirror + 0.5;
		if self.style == Style::Mesh {
			let basis = match self.align {
				1 => Mat3::IDENTITY,
				2 => Mat3::from_quat(own),
				3 => look(away, view.up),
				4 => look(heading, Vec3::Y),
				_ => screen,
			};
			let turn = Quat::from_euler(EulerRot::YXZ, p.turn.y, p.turn.x, p.turn.z);
			for (at, uv) in &self.mesh.points {
				let at = turn * ((*at + self.pivot * self.mesh.size) * size);
				put(p.position + basis * (at * p.scale), side(*uv));
			}
			return;
		}
		const CORNERS: [Vec2; 4] = [Vec2::new(0., 1.), Vec2::new(1., 1.), Vec2::new(1., 0.), Vec2::new(0., 0.)];
		if self.style == Style::Stretch {
			let back = -heading * (self.length * size.x * p.scale.x + self.by_speed * p.velocity.length());
			let up = heading.cross(away).normalize_or(view.up) * size.y * p.scale.y;
			for uv in CORNERS {
				put(p.position + back * uv.x + up * (uv.y - 0.5), side(uv));
			}
			return;
		}
		// Unity は、水平と垂直の面だけ小さく描く。
		let flat = std::f32::consts::FRAC_1_SQRT_2;
		let level = Vec3::new(view.right.x, 0., view.right.z).normalize_or(Vec3::X);
		let (basis, shrink, scale_first) = match (self.style, self.align) {
			(Style::Horizontal, _) => (Mat3::from_cols(Vec3::X, Vec3::Z, -Vec3::Y), flat, false),
			(Style::Vertical, _) => (Mat3::from_cols(level, Vec3::Y, level.cross(Vec3::Y)), flat, false),
			(_, 1) => (Mat3::IDENTITY, 1., false),
			(_, 2) => (Mat3::from_quat(own), 1., false),
			(_, 3) => (look(away, view.up), 1., true),
			(_, 4) => {
				let up = heading.cross(Vec3::X).normalize_or(Vec3::Y);
				(Mat3::from_cols(Vec3::X, up, Vec3::X.cross(up)), 1., true)
			}
			_ => (screen, 1., false),
		};
		let turn = Quat::from_euler(EulerRot::ZXY, -p.turn.z, -p.turn.x, p.turn.y);
		let pivot = Vec3::new(self.pivot.x, self.pivot.y, -self.pivot.z);
		for uv in CORNERS {
			let at = turn * (((uv - 0.5).extend(0.) + pivot) * size);
			let at = if scale_first {
				basis * (at * p.scale)
			} else {
				basis * at * p.scale
			};
			put(p.position + at * shrink, side(uv));
		}
	}
}

/// 尾の点ごとの、両わきの位置。
fn sides(ribbon: &Ribbon, view: &View) -> Vec<[Vec3; 2]> {
	let points = &ribbon.points;
	let mut last = view.up;
	(0..points.len())
		.map(|i| {
			let along = points[i.saturating_sub(1)].position - points[(i + 1).min(points.len() - 1)].position;
			let side = along.cross(view.forward).normalize_or(last);
			last = side;
			let half = side * points[i].width / 2.;
			[points[i].position + half, points[i].position - half]
		})
		.collect()
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
	position: [f32; 3],
	uv: [f32; 2],
	color: Color,
	extra: [f32; 4],
}

struct Draw {
	kind: Kind,
	material: usize,
	range: std::ops::Range<u32>,
	key: (i64, i64, f32),
}

struct Emitter {
	node: usize,
	id: String,
	system: System,
	drawn: Option<Drawn>,
	/// 粒と尾の材質。
	looks: [Option<Look>; 2],
	visible: bool,
}

#[derive(Default)]
pub(super) struct Sparks {
	of: Option<(std::sync::Weak<RwLock<UnaDocument>>, (usize, usize))>,
	emitters: Vec<Emitter>,
	/// 粒を渡す側と、受ける側と、何番目の受け渡しか。
	feeds: Vec<(usize, usize, usize)>,
	locals: Vec<Mat4>,
	fresh: bool,
	/// 手の合図が決める、物の見え方。
	pub signs: BTreeMap<usize, bool>,
	/// 前に見え方を調べた時の `signs`。
	followed: BTreeMap<usize, bool>,
	at: Option<Instant>,
	vertices: Vec<Vertex>,
	indices: Vec<u32>,
	draws: Vec<Draw>,
	picture_limit: Option<u32>,
	pictures: HashMap<usize, wgpu::BindGroup>,
	/// 別のスレッドで開いている画像。
	opening: HashMap<usize, Receiver<Picture>>,
	gpu: Option<Gpu>,
	bursts: Bursts,
}

/// アプリが作る絵の番号。アバターの材質とぶつからないよう、後ろから使う。
fn burst_picture(kind: Burst) -> usize {
	usize::MAX - kind as usize
}

impl Sparks {
	/// `head` と `eye` はアバターの座標。
	pub(super) fn burst(&mut self, kind: Burst, head: Vec3, unit: f32, eye: Vec3) {
		let head = mirrored(head);
		self.bursts.add(kind, Spot { head, unit }, mirrored(eye) - head);
	}

	pub(super) fn set_texture_limit(&mut self, requested: Option<u32>, device_limit: u32) {
		let limit = requested.unwrap_or(device_limit).min(device_limit).max(1);
		if self.picture_limit != Some(limit) {
			self.picture_limit = Some(limit);
			self.opening.clear();
			self.pictures.clear();
			self.fresh = true;
		}
	}

	pub(super) fn load(&mut self, doc: &UnaDocument, owner: &Arc<RwLock<UnaDocument>>) {
		let list = doc.unavatar.as_ref().and_then(|u| u.source["particles"].as_array());
		let of = (Arc::downgrade(owner), list.map_or((0, 0), |l| (l.as_ptr() as usize, l.len())));
		if self.of.as_ref().is_some_and(|(owner, list)| owner.ptr_eq(&of.0) && *list == of.1) {
			return;
		}
		*self = Self {
			of: Some(of),
			picture_limit: self.picture_limit,
			gpu: self.gpu.take(),
			signs: std::mem::take(&mut self.signs),
			bursts: std::mem::take(&mut self.bursts),
			..Default::default()
		};
		let (Some(list), Some(scene)) = (list, &doc.scene) else { return };
		let nodes: HashMap<&str, usize> = scene
			.nodes
			.iter()
			.enumerate()
			.filter_map(|(i, n)| Some((n.source_node_id.as_deref()?, i)))
			.collect();
		for v in list {
			let Some(id) = v["nodeId"].as_str() else { continue };
			let (Some(&node), Some(system)) = (nodes.get(id), System::read(&v["system"])) else {
				continue;
			};
			self.emitters.push(Emitter {
				node,
				id: id.to_string(),
				system,
				drawn: Drawn::read(&v["renderer"], v["mesh"].as_str().unwrap_or_default()).filter(|_| v["enabled"] != false),
				looks: [0, 1].map(|i| Look::read(&v["materials"][i])),
				visible: false,
			});
		}
		for (from, emitter) in self.emitters.iter().enumerate() {
			for (nth, sub) in emitter.system.subs().iter().enumerate() {
				let to = self.emitters.iter().position(|e| e.id == sub.node).filter(|to| *to != from);
				self.feeds.extend(to.map(|to| (from, to, nth)));
			}
		}
		for (i, emitter) in self.emitters.iter_mut().enumerate() {
			emitter.system.driven = self.feeds.iter().any(|f| f.1 == i);
			emitter.system.feeds = self.feeds.iter().any(|f| f.0 == i);
		}
		// 渡す側を先に進める。
		let depth = |mut at: usize| {
			let mut n = 0;
			while let Some(up) = self.feeds.iter().find(|f| f.1 == at).filter(|_| n < 8) {
				(at, n) = (up.0, n + 1);
			}
			n
		};
		let depths: Vec<_> = self.feeds.iter().map(|f| depth(f.1)).collect();
		let mut order: Vec<_> = self.feeds.iter().copied().zip(depths).collect();
		order.sort_by_key(|(_, depth)| *depth);
		self.feeds = order.into_iter().map(|(feed, _)| feed).collect();
		self.fresh = true;
	}

	pub(super) fn waits(&self) -> bool {
		self.fresh || self.signs != self.followed
	}

	/// 見える物を調べ、要る画像を開き始める。
	pub(super) fn see(&mut self, scene: &UnaSceneSnapshot) {
		self.fresh = false;
		self.followed.clone_from(&self.signs);
		if self.emitters.is_empty() {
			return;
		}
		let parents = scene_parent_indices(scene);
		let seen = |node: usize| {
			let shown = |i: &usize| self.signs.get(i).copied().unwrap_or(scene.nodes[*i].visible);
			std::iter::successors(Some(node), |i| parents.get(*i).copied().flatten())
				.take(scene.nodes.len())
				.all(|i| shown(&i))
		};
		self.locals = self
			.emitters
			.iter()
			.map(|e| Mat4::from_cols_array(&scene.nodes[e.node].transform))
			.collect();
		for e in &mut self.emitters {
			e.visible = seen(e.node);
			for look in e.looks.iter().flatten().filter(|_| e.visible) {
				if !self.pictures.contains_key(&look.material) {
					self.opening
						.entry(look.material)
						.or_insert_with(|| Picture::open(scene, look.material, self.picture_limit.unwrap_or(u32::MAX)));
				}
			}
		}
	}

	pub(super) fn update(&mut self, draw: bool, world: &[Mat4], view: &View) {
		self.vertices.clear();
		self.indices.clear();
		self.draws.clear();
		if !draw || (self.emitters.is_empty() && self.bursts.is_empty()) {
			self.at = None;
			return;
		}
		let now = Instant::now();
		let seconds = self
			.at
			.replace(now)
			.map_or(0., |at| now.saturating_duration_since(at).as_secs_f32());
		self.step(seconds, world);
		self.build(world, view);
		// 止まっていた間の分は進めない。
		self.bursts.step(seconds.min(0.1));
		self.build_bursts(view);
	}

	fn build_bursts(&mut self, view: &View) {
		let depth = |at: Vec3| (at - view.at).dot(view.forward);
		let mut cards: Vec<_> = self.bursts.cards().filter(|c| depth(c.at) > 0.01).collect();
		cards.sort_by(|a, b| depth(b.at).total_cmp(&depth(a.at)));
		// 同じ絵が続く所を、1回で描く。
		for cards in cards.chunk_by(|a, b| a.kind == b.kind) {
			let first = self.indices.len() as u32;
			for card in cards {
				let base = self.vertices.len() as u32;
				if base as usize + 4 > MOST_VERTICES {
					break;
				}
				for (x, y) in [(-1., 1.), (1., 1.), (1., -1.), (-1., -1.)] {
					let on_screen = card.across * x + card.up * y;
					let at = card.at + view.right * on_screen.x + view.up * on_screen.y;
					self.vertices.push(Vertex {
						position: mirrored(at).to_array(),
						uv: [(x + 1.) / 2., (1. - y) / 2.],
						color: card.color,
						extra: [0., 0., 0., -1.],
					});
				}
				self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
			}
			let range = first..self.indices.len() as u32;
			if !range.is_empty() {
				self.draws.push(Draw {
					kind: Kind {
						blend: Blend::Over,
						cull: 0,
						depth: false,
					},
					material: burst_picture(cards[0].kind),
					range,
					key: (i64::MAX, 0, 0.),
				});
			}
		}
	}

	fn step(&mut self, seconds: f32, world: &[Mat4]) {
		for (e, local) in self.emitters.iter_mut().zip(&self.locals) {
			match world.get(e.node).filter(|_| e.visible) {
				Some(world) => e.system.advance(seconds, Place::of(world, local)),
				None => e.system.stop(),
			}
		}
		let mut given: Option<(usize, [Vec<Host>; 2])> = None;
		let mut alive: HashMap<usize, HashSet<u32>> = HashMap::new();
		for &(from, to, nth) in &self.feeds {
			let hosts = match given.take() {
				Some((of, hosts)) if of == from => hosts,
				_ => self.emitters[from].system.hosts(),
			};
			alive.entry(to).or_default().extend(hosts[0].iter().map(Host::seed));
			let [giver, taker] = self.emitters.get_disjoint_mut([from, to]).expect("different emitters");
			taker.system.feed(seconds, &hosts, &giver.system.subs()[nth]);
			given = Some((from, hosts));
		}
		for (to, alive) in alive {
			self.emitters[to].system.forget(&alive);
		}
	}

	fn build(&mut self, world: &[Mat4], view: &View) {
		for (e, local) in self.emitters.iter().zip(&self.locals) {
			let (Some(drawn), Some(place)) = (&e.drawn, world.get(e.node)) else {
				continue;
			};
			if e.system.is_empty() {
				continue;
			}
			let place = Place::of(place, local);
			let distance = (place.position - view.at).length();
			let tone = |c: Color, look: &Look| {
				let c = if drawn.corrects {
					[linear(c[0]), linear(c[1]), linear(c[2]), c[3]]
				} else {
					c
				};
				std::array::from_fn(|i| c[i] * look.color[i])
			};
			let vertex = |at: Vec3, uv: Vec2, color: Color, look: &Look| {
				let [w, h, x, y] = look.tiling;
				let [r, g, b] = look.emission;
				Vertex {
					position: mirrored(at).to_array(),
					uv: [uv.x * w + x, 1. - (uv.y * h + y)],
					color,
					extra: [r, g, b, look.cutoff],
				}
			};
			for (tail, look) in e.looks.iter().enumerate().filter_map(|(i, l)| Some((i == 1, l.as_ref()?))) {
				let first = self.indices.len() as u32;
				if tail {
					for ribbon in e.system.ribbons() {
						let base = self.vertices.len() as u32;
						if base as usize + ribbon.points.len() * 2 > MOST_VERTICES {
							break;
						}
						for (i, (p, sides)) in ribbon.points.iter().zip(sides(&ribbon, view)).enumerate() {
							let color = tone(p.color, look);
							for (at, v) in sides.into_iter().zip([p.across, 0.]) {
								self.vertices.push(vertex(at, Vec2::new(p.along, v), color, look));
							}
							if i > 0 {
								let i = base + i as u32 * 2;
								self.indices.extend([i - 2, i - 1, i, i, i - 1, i + 1]);
							}
						}
					}
				} else {
					let mut shown: Vec<Shown> = e.system.shown().collect();
					match drawn.sort {
						1 => shown.sort_by(|a, b| b.position.distance(view.at).total_cmp(&a.position.distance(view.at))),
						2 => shown.sort_by(|a, b| b.age.total_cmp(&a.age)),
						3 => shown.sort_by(|a, b| a.age.total_cmp(&b.age)),
						_ => {}
					}
					let triangles: &[u32] = if drawn.style == Style::Mesh {
						&drawn.mesh.triangles
					} else {
						&[0, 1, 2, 0, 2, 3]
					};
					for p in shown.iter().filter(|p| p.color[3] > 0. || look.kind.blend != Blend::Over) {
						let base = self.vertices.len() as u32;
						if base as usize + drawn.mesh.points.len().max(4) > MOST_VERTICES {
							break;
						}
						let color = tone(p.color, look);
						let [x, y, w, h] = p.part;
						drawn.points(p, view, place.rotation, |at, uv| {
							let uv = Vec2::new(x + uv.x * w, 1. - y - (1. - uv.y) * h);
							self.vertices.push(vertex(at, uv, color, look));
						});
						self.indices.extend(triangles.iter().map(|i| base + i));
					}
				}
				let range = first..self.indices.len() as u32;
				if !range.is_empty() {
					self.draws.push(Draw {
						kind: look.kind,
						material: look.material,
						range,
						key: (if look.queue < 2500 { 0 } else { 1 + drawn.order }, look.queue, -distance),
					});
				}
			}
		}
		self.draws
			.sort_by(|a, b| a.key.partial_cmp(&b.key).unwrap_or(std::cmp::Ordering::Equal));
	}

	pub(super) fn upload(
		&mut self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		globals: &wgpu::BindGroupLayout,
		format: wgpu::TextureFormat,
		samples: u32,
	) {
		self.opening.retain(|material, open| match open.try_recv() {
			Ok(picture) => {
				let gpu = self.gpu.get_or_insert_with(|| Gpu::new(device));
				self.pictures.insert(*material, gpu.picture(device, queue, &picture));
				false
			}
			Err(e) => e == TryRecvError::Empty,
		});
		if self.draws.is_empty() {
			return;
		}
		let gpu = self.gpu.get_or_insert_with(|| Gpu::new(device));
		for (_, kind) in super::bursts::BURSTS {
			let material = burst_picture(kind);
			if !self.pictures.contains_key(&material) && self.draws.iter().any(|d| d.material == material) {
				let (side, data) = kind.picture();
				let picture = Picture {
					mips: crate::texture_pipeline::picture_mips(&data, side, side),
					plain: false,
					how: UnaTextureSampler {
						wrap_s: UnaTextureWrapMode::ClampToEdge,
						wrap_t: UnaTextureWrapMode::ClampToEdge,
						..Default::default()
					},
				};
				self.pictures.insert(material, gpu.picture(device, queue, &picture));
			}
		}
		if gpu.target != Some((format, samples)) {
			gpu.target = Some((format, samples));
			gpu.pipelines.clear();
		}
		for draw in &self.draws {
			if !gpu.pipelines.contains_key(&draw.kind) {
				let made = gpu.pipeline(device, globals, draw.kind, format, samples);
				gpu.pipelines.insert(draw.kind, made);
			}
		}
		for (slot, data, usage) in [
			(0, bytemuck::cast_slice::<_, u8>(&self.vertices), wgpu::BufferUsages::VERTEX),
			(1, bytemuck::cast_slice(&self.indices), wgpu::BufferUsages::INDEX),
		] {
			if gpu.buffers[slot].as_ref().is_none_or(|b| b.size() < data.len() as u64) {
				gpu.buffers[slot] = Some(device.create_buffer(&wgpu::BufferDescriptor {
					label: Some("sparks"),
					size: (data.len() as u64).next_power_of_two().max(4096),
					usage: usage | wgpu::BufferUsages::COPY_DST,
					mapped_at_creation: false,
				}));
			}
			queue.write_buffer(gpu.buffers[slot].as_ref().expect("made above"), 0, data);
		}
	}

	pub(super) fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, globals: &'a wgpu::BindGroup) {
		let Some(gpu) = self.gpu.as_ref().filter(|_| !self.draws.is_empty()) else {
			return;
		};
		let [Some(vertices), Some(indices)] = &gpu.buffers else { return };
		pass.set_bind_group(0, globals, &[]);
		pass.set_vertex_buffer(0, vertices.slice(..));
		pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
		for draw in &self.draws {
			if let (Some(pipeline), Some(picture)) = (gpu.pipelines.get(&draw.kind), self.pictures.get(&draw.material)) {
				pass.set_pipeline(pipeline);
				pass.set_bind_group(1, picture, &[]);
				pass.draw_indexed(draw.range.clone(), 0, 0..1);
			}
		}
	}
}

/// 粒の画像。体や服と違って読み込みの計画に入っていないので、使う時に開く。
struct Picture {
	mips: Vec<(u32, u32, Vec<u8>)>,
	/// 見た目の色ではなく、値そのものとして読む画像か。
	plain: bool,
	how: UnaTextureSampler,
}

impl Picture {
	fn open(scene: &UnaSceneSnapshot, material: usize, limit: u32) -> Receiver<Self> {
		let index = scene.materials.get(material).and_then(|m| m.base_color_texture_index);
		let image = index
			.and_then(|i| scene.images.get(i))
			.filter(|i| i.width > 0 && i.height > 0)
			.cloned();
		let source = index.and_then(|i| scene.image_sources.get(i)?.clone());
		let (send, open) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			let image = image.or_else(|| crate::mesh_pass::decode_encoded_source_image(source.as_ref()?));
			let mips = image.map_or_else(
				|| vec![(1, 1, vec![255; 4])],
				|image| {
					let (w, h) = (image.width, image.height);
					let levels = crate::texture_pipeline::particle_mips(image, limit);
					let (width, height, _) = levels[0];
					if (w, h) != (width, height) {
						eprintln!("[UNA particles] material {material}: {w}x{h} -> {width}x{height} (effective limit {limit})");
					}
					levels
				},
			);
			// 受け取る側は、別のアバターに替わると先にいなくなる。
			let _ = send.send(Self {
				mips,
				plain: source.as_ref().is_some_and(|s| s.srgb == Some(false)),
				how: source.and_then(|s| s.sampler).unwrap_or_default(),
			});
		});
		open
	}
}

struct Gpu {
	shader: wgpu::ShaderModule,
	pictures: wgpu::BindGroupLayout,
	pipelines: HashMap<Kind, wgpu::RenderPipeline>,
	target: Option<(wgpu::TextureFormat, u32)>,
	buffers: [Option<wgpu::Buffer>; 2],
}

impl Gpu {
	fn new(device: &wgpu::Device) -> Self {
		Self {
			shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
				label: Some("sparks"),
				source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("../shaders/sparks.wgsl"))),
			}),
			pictures: device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
				label: Some("sparks"),
				entries: &[
					wgpu::BindGroupLayoutEntry {
						binding: 0,
						visibility: wgpu::ShaderStages::FRAGMENT,
						ty: wgpu::BindingType::Texture {
							sample_type: wgpu::TextureSampleType::Float { filterable: true },
							view_dimension: wgpu::TextureViewDimension::D2,
							multisampled: false,
						},
						count: None,
					},
					wgpu::BindGroupLayoutEntry {
						binding: 1,
						visibility: wgpu::ShaderStages::FRAGMENT,
						ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
						count: None,
					},
				],
			}),
			pipelines: HashMap::new(),
			target: None,
			buffers: [None, None],
		}
	}

	fn picture(&self, device: &wgpu::Device, queue: &wgpu::Queue, picture: &Picture) -> wgpu::BindGroup {
		let (width, height, _) = picture.mips[0];
		let how = picture.how;
		let texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("spark picture"),
			size: wgpu::Extent3d {
				width,
				height,
				depth_or_array_layers: 1,
			},
			mip_level_count: picture.mips.len() as u32,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: if picture.plain {
				wgpu::TextureFormat::Rgba8Unorm
			} else {
				wgpu::TextureFormat::Rgba8UnormSrgb
			},
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		// Upload directly from each level instead of cloning the whole atlas chain.
		for (level, (w, h, bytes)) in picture.mips.iter().enumerate() {
			crate::mesh_pass::write_texture_level(device, queue, &texture, level as u32, (*w, *h), (*w * 4, *h), bytes, None);
		}
		let wrap = |mode| match mode {
			UnaTextureWrapMode::ClampToEdge => wgpu::AddressMode::ClampToEdge,
			UnaTextureWrapMode::MirrorOnce | UnaTextureWrapMode::MirroredRepeat => wgpu::AddressMode::MirrorRepeat,
			UnaTextureWrapMode::Repeat => wgpu::AddressMode::Repeat,
		};
		let filter = |mode| {
			if mode == UnaTextureFilterMode::Nearest {
				wgpu::FilterMode::Nearest
			} else {
				wgpu::FilterMode::Linear
			}
		};
		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			address_mode_u: wrap(how.wrap_s),
			address_mode_v: wrap(how.wrap_t),
			mag_filter: filter(how.mag_filter),
			min_filter: filter(how.min_filter),
			mipmap_filter: wgpu::MipmapFilterMode::Linear,
			..Default::default()
		});
		device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("spark picture"),
			layout: &self.pictures,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::Sampler(&sampler),
				},
			],
		})
	}

	fn pipeline(
		&self,
		device: &wgpu::Device,
		globals: &wgpu::BindGroupLayout,
		kind: Kind,
		format: wgpu::TextureFormat,
		samples: u32,
	) -> wgpu::RenderPipeline {
		let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("sparks"),
			bind_group_layouts: &[Some(globals), Some(&self.pictures)],
			immediate_size: 0,
		});
		let over = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
		let add = wgpu::BlendState {
			color: wgpu::BlendComponent {
				dst_factor: wgpu::BlendFactor::One,
				..over.color
			},
			..over
		};
		let (entry, blend) = match kind.blend {
			Blend::Over => ("fs_over", Some(over)),
			Blend::Ready => ("fs_ready", Some(over)),
			Blend::Add => ("fs_add", Some(add)),
			Blend::AddReady => ("fs_add_ready", Some(add)),
			Blend::Solid => ("fs_solid", None),
		};
		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("sparks"),
			layout: Some(&layout),
			cache: None,
			vertex: wgpu::VertexState {
				module: &self.shader,
				entry_point: Some("vs_main"),
				compilation_options: Default::default(),
				buffers: &[wgpu::VertexBufferLayout {
					array_stride: std::mem::size_of::<Vertex>() as u64,
					step_mode: wgpu::VertexStepMode::Vertex,
					attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32x4,3=>Float32x4],
				}],
			},
			fragment: Some(wgpu::FragmentState {
				module: &self.shader,
				entry_point: Some(entry),
				compilation_options: Default::default(),
				targets: &[Some(wgpu::ColorTargetState {
					format,
					blend,
					write_mask: wgpu::ColorWrites::ALL,
				})],
			}),
			primitive: wgpu::PrimitiveState {
				topology: wgpu::PrimitiveTopology::TriangleList,
				// 点は Unity の並びのまま。画面で見る向きも Unity と同じなので、表は右回りになる。
				front_face: wgpu::FrontFace::Cw,
				cull_mode: match kind.cull {
					1 => Some(wgpu::Face::Front),
					2 => Some(wgpu::Face::Back),
					_ => None,
				},
				..Default::default()
			},
			depth_stencil: Some(wgpu::DepthStencilState {
				format: wgpu::TextureFormat::Depth24PlusStencil8,
				depth_write_enabled: Some(kind.depth),
				depth_compare: Some(wgpu::CompareFunction::LessEqual),
				stencil: wgpu::StencilState::default(),
				bias: wgpu::DepthBiasState::default(),
			}),
			multisample: wgpu::MultisampleState {
				count: samples,
				..Default::default()
			},
			multiview_mask: None,
		})
	}
}

#[cfg(test)]
#[path = "sparks_tests.rs"]
mod tests;
