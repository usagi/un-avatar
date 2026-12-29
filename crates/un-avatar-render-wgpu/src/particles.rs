//! 粒。Unity の Particle System の設定を読み、同じ動き方で動かす。
//!
//! 計算は Unity の座標（左手系）のまま行い、描く直前に x を裏返す。乱数の並びは Unity と違うので、
//! 1粒ずつは一致しない。数・速さ・広がり・色の変わり方が合う。

use glam::{EulerRot, Mat3, Mat4, Quat, Vec2, Vec3};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// 1つの仕掛けが持てる粒の数。
const MOST: usize = 20_000;
/// これより長い間が空いた時は、その分を進めない。
const LONGEST: f32 = 1.;
const STEP: f32 = 1. / 50.;
const GRAVITY: Vec3 = Vec3::new(0., -9.81, 0.);

pub(super) type Color = [f32; 4];

trait Mix: Copy {
	fn mix(self, other: Self, t: f32) -> Self;
	fn read(v: &Value) -> Option<Self>;
}

impl Mix for f32 {
	fn mix(self, other: Self, t: f32) -> Self {
		self + (other - self) * t
	}
	fn read(v: &Value) -> Option<Self> {
		v.as_f64().map(|v| v as f32).filter(|v| v.is_finite())
	}
}

impl Mix for Color {
	fn mix(self, other: Self, t: f32) -> Self {
		std::array::from_fn(|i| self[i].mix(other[i], t))
	}
	fn read(v: &Value) -> Option<Self> {
		let v = v.as_array().filter(|v| v.len() == 4)?;
		let mut out = [0.; 4];
		for (out, v) in out.iter_mut().zip(v) {
			*out = f32::read(v)?;
		}
		Some(out)
	}
}

/// 決まった値か、時間で変わる値か、粒ごとに選ぶ値。
#[derive(Clone, Debug)]
enum Range<T> {
	One(T),
	Curve(Vec<T>),
	Between(Box<[Self; 2]>),
	/// 並びのどこかを、粒ごとに選ぶ。
	Any(Vec<T>),
}

impl<T: Mix> Range<T> {
	fn read(v: &Value) -> Option<Self> {
		if let Some(one) = T::read(v) {
			return Some(Self::One(one));
		}
		let samples = |v: &Value| {
			let list = v["curve"].as_array()?.iter().map(T::read).collect::<Option<Vec<_>>>()?;
			(!list.is_empty()).then_some(list)
		};
		if let [a, b] = v["between"].as_array().map(Vec::as_slice).unwrap_or_default() {
			return Some(Self::Between(Box::new([Self::read(a)?, Self::read(b)?])));
		}
		samples(&v["any"]).map(Self::Any).or_else(|| samples(v).map(Self::Curve))
	}

	/// `time` は 0 から 1 の進み具合、`pick` は粒ごとに決まった 0 から 1 の値。
	fn at(&self, time: f32, pick: f32) -> T {
		let along = |list: &[T], t: f32| {
			let x = t.clamp(0., 1.) * (list.len() - 1) as f32;
			let i = x as usize;
			list[i].mix(list[(i + 1).min(list.len() - 1)], x.fract())
		};
		match self {
			Self::One(v) => *v,
			Self::Curve(list) => along(list, time),
			Self::Any(list) => along(list, pick),
			Self::Between(ends) => ends[0].at(time, pick).mix(ends[1].at(time, pick), pick),
		}
	}
}

type Number = Range<f32>;

/// 軸ごとの値。
struct Axes([Number; 3]);

impl Axes {
	fn read(v: &Value, names: [&str; 3]) -> Self {
		Self(names.map(|n| Number::read(&v[n]).unwrap_or(Range::One(0.))))
	}
	fn at(&self, time: f32, seed: u32, channel: u32) -> Vec3 {
		let at = |i: usize| self.0[i].at(time, pick(seed, channel + i as u32));
		Vec3::new(at(0), at(1), at(2))
	}
}

/// 粒ごと・用途ごとに決まった 0 から 1 の値。
fn pick(seed: u32, channel: u32) -> f32 {
	let mut x = seed ^ channel.wrapping_mul(0x9E37_79B9);
	x = (x ^ (x >> 16)).wrapping_mul(0x85EB_CA6B);
	x = (x ^ (x >> 13)).wrapping_mul(0xC2B2_AE35);
	((x ^ (x >> 16)) >> 8) as f32 / 16_777_216.
}

fn number(v: &Value, key: &str, or: f32) -> f32 {
	f32::read(&v[key]).unwrap_or(or)
}
fn flag(v: &Value, key: &str) -> bool {
	number(v, key, 0.) > 0.5
}
fn range(v: &Value, key: &str, or: f32) -> Number {
	Number::read(&v[key]).unwrap_or(Range::One(or))
}
fn vec3(v: &Value, or: f32) -> Vec3 {
	Vec3::new(number(v, "x", or), number(v, "y", or), number(v, "z", or))
}
fn span(v: &Value) -> Vec2 {
	Vec2::new(number(v, "x", 0.), number(v, "y", 1.))
}

/// 用途ごとの乱数の番号。軸を持つ物は続く3つを使う。
mod channel {
	pub const LIFE: u32 = 1;
	pub const SPEED: u32 = 2;
	pub const SIZE: u32 = 3;
	pub const TURN: u32 = 6;
	pub const COLOR: u32 = 9;
	pub const PULL: u32 = 10;
	pub const FLIP: u32 = 11;
	pub const DRIFT: u32 = 12;
	pub const ORBIT: u32 = 15;
	pub const RADIAL: u32 = 18;
	pub const PACE: u32 = 19;
	pub const FORCE: u32 = 20;
	pub const LIMIT: u32 = 23;
	pub const DRAG: u32 = 26;
	pub const LIFE_SIZE: u32 = 27;
	pub const LIFE_COLOR: u32 = 30;
	pub const SPIN: u32 = 31;
	pub const FAST_SIZE: u32 = 34;
	pub const FAST_COLOR: u32 = 37;
	pub const FAST_SPIN: u32 = 38;
	pub const FRAME: u32 = 41;
	pub const FRAMES: u32 = 42;
	pub const ROW: u32 = 43;
	pub const NOISE: u32 = 44;
	pub const MIRROR: u32 = 47;
	pub const SHAPE: u32 = 60;
}

struct Burst {
	time: f32,
	count: Number,
	/// 0 は、終わりまで繰り返す。
	cycles: u32,
	interval: f32,
	chance: f32,
}

struct Shape {
	kind: i64,
	radius: f32,
	thickness: f32,
	angle: f32,
	length: f32,
	arc: f32,
	donut: f32,
	/// 箱の内側の空き。
	hollow: Vec3,
	position: Vec3,
	rotation: Quat,
	scale: Vec3,
	random_direction: f32,
	outward: f32,
	jitter: f32,
	align: bool,
}

struct Velocity {
	linear: Axes,
	orbital: Axes,
	center: Axes,
	radial: Number,
	pace: Number,
	world: bool,
}

struct Limit {
	all: Number,
	axes: Option<Axes>,
	dampen: f32,
	drag: Number,
	drag_by_size: bool,
	drag_by_speed: bool,
}

struct Noise {
	strength: Axes,
	separate: bool,
	frequency: f32,
	damping: bool,
	octaves: u32,
	octave_strength: f32,
	octave_scale: f32,
	scroll: Number,
}

struct Sheet {
	tiles: [u32; 2],
	one_row: bool,
	random_row: bool,
	row: u32,
	over: Number,
	start: Number,
	cycles: f32,
	/// 0 は寿命、1 は速さ、2 は1秒あたりの枚数で進む。
	by: i64,
	fps: f32,
	speeds: Vec2,
}

/// 速さで決まる値と、その速さの幅。
struct BySpeed<T> {
	of: T,
	speeds: Vec2,
}

impl<T> BySpeed<T> {
	fn time(&self, speed: f32) -> f32 {
		((speed - self.speeds.x) / (self.speeds.y - self.speeds.x).max(1e-6)).clamp(0., 1.)
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scaling {
	/// 親までの拡大をすべて受ける。
	Hierarchy,
	Local,
	/// 出る場所だけが拡大を受ける。
	Shape,
}

/// 仕掛け1つ分の設定。
struct Spec {
	duration: f32,
	speed: f32,
	looping: bool,
	prewarm: bool,
	delay: Number,
	world: bool,
	scaling: Scaling,
	limit: usize,
	life: Number,
	start_speed: Number,
	start_size: Axes,
	size_3d: bool,
	start_turn: Axes,
	turn_3d: bool,
	start_color: Range<Color>,
	gravity: Number,
	flip_turn: f32,
	per_second: Number,
	per_meter: Number,
	bursts: Vec<Burst>,
	shape: Option<Shape>,
	velocity: Option<Velocity>,
	force: Option<(Axes, bool)>,
	limits: Option<Limit>,
	noise: Option<Noise>,
	size: Option<(Axes, bool)>,
	color: Option<Range<Color>>,
	spin: Option<(Axes, bool)>,
	fast_size: Option<BySpeed<(Axes, bool)>>,
	fast_color: Option<BySpeed<Range<Color>>>,
	fast_spin: Option<BySpeed<(Axes, bool)>>,
	sheet: Option<Sheet>,
	trail: Option<Trail>,
	pub subs: Vec<Sub>,
}

/// 粒の後ろに残る尾か、粒どうしを結ぶ帯。
struct Trail {
	ribbon: bool,
	ribbons: usize,
	/// 帯の端を、仕掛けの位置まで延ばす。
	attach: bool,
	ratio: f32,
	life: Number,
	step: f32,
	world: bool,
	die: bool,
	width_by_size: bool,
	life_by_size: bool,
	inherit_color: bool,
	color: Range<Color>,
	width: Number,
	color_along: Range<Color>,
	texture: i64,
	texture_scale: Vec2,
}

/// 粒の出方に合わせて動く、別の仕掛け。
pub(super) struct Sub {
	pub node: String,
	/// 粒が生きている間ずっとか、消えた時だけか。
	pub on_death: bool,
	inherits: u32,
	chance: f32,
}

/// まとめて1つの値か、軸ごとか。Unity は、まとめた値を最後の軸か最初の軸の名前で持つ。
fn axes_or_one(v: &Value, names: [&str; 3], one: &str) -> (Axes, bool) {
	let separate = flag(v, "separateAxes");
	(if separate { Axes::read(v, names) } else { Axes::read(v, [one; 3]) }, separate)
}

impl Spec {
	fn read(v: &Value) -> Option<Self> {
		let part = |name: &str| Some(&v[name]).filter(|p| p.is_object());
		let main = part("InitialModule")?;
		let emission = part("EmissionModule");
		let burst = |b: &Value| Burst {
			time: number(b, "time", 0.),
			count: range(b, "countCurve", 0.),
			cycles: number(b, "cycleCount", 1.).max(0.) as u32,
			interval: number(b, "repeatInterval", 0.01).max(0.001),
			chance: number(b, "probability", 1.),
		};
		// ほかの形の表面から出す設定は、その形を持っていないので出さない。
		if part("ShapeModule").is_some_and(|s| !matches!(number(s, "type", 0.) as i64, 0..=5 | 7..=12 | 15..=18)) {
			return None;
		}
		let shape = part("ShapeModule").map(|s| Shape {
			kind: number(s, "type", 0.) as i64,
			radius: number(&s["radius"], "value", number(s, "radius", 1.)),
			thickness: number(s, "radiusThickness", 1.).clamp(0., 1.),
			angle: number(s, "angle", 25.).to_radians(),
			length: number(s, "length", 5.),
			arc: number(&s["arc"], "value", number(s, "arc", 360.)).to_radians(),
			donut: number(s, "donutRadius", 0.2),
			hollow: vec3(&s["boxThickness"], 0.),
			position: vec3(&s["m_Position"], 0.),
			rotation: euler(vec3(&s["m_Rotation"], 0.) * std::f32::consts::PI / 180.),
			scale: vec3(&s["m_Scale"], 1.),
			random_direction: number(s, "randomDirectionAmount", 0.),
			outward: number(s, "sphericalDirectionAmount", 0.),
			jitter: number(s, "randomPositionAmount", 0.),
			align: flag(s, "alignToDirection"),
		});
		const XYZ: [&str; 3] = ["x", "y", "z"];
		const SIZE: [&str; 3] = ["curve", "y", "z"];
		const TURN: [&str; 3] = ["x", "y", "curve"];
		let size_3d = flag(main, "size3D");
		let turn_3d = flag(main, "rotation3D");
		Some(Self {
			duration: number(v, "lengthInSec", 5.).max(0.05),
			speed: number(v, "simulationSpeed", 1.).clamp(0., 100.),
			looping: flag(v, "looping"),
			prewarm: flag(v, "prewarm"),
			delay: range(v, "startDelay", 0.),
			// 別の物を基準にする設定も、世界に残る物として扱う。
			world: flag(v, "moveWithTransform"),
			scaling: match number(v, "scalingMode", 1.) as i64 {
				0 => Scaling::Hierarchy,
				2 => Scaling::Shape,
				_ => Scaling::Local,
			},
			limit: (number(main, "maxNumParticles", 1000.).max(0.) as usize).min(MOST),
			life: range(main, "startLifetime", 5.),
			start_speed: range(main, "startSpeed", 5.),
			start_size: Axes::read(
				main,
				if size_3d {
					["startSize", "startSizeY", "startSizeZ"]
				} else {
					["startSize"; 3]
				},
			),
			size_3d,
			start_turn: Axes::read(main, ["startRotationX", "startRotationY", "startRotation"]),
			turn_3d,
			start_color: Range::read(&main["startColor"]).unwrap_or(Range::One([1.; 4])),
			gravity: range(main, "gravityModifier", 0.),
			flip_turn: number(main, "randomizeRotationDirection", 0.),
			per_second: emission.map_or(Range::One(0.), |e| range(e, "rateOverTime", 0.)),
			per_meter: emission.map_or(Range::One(0.), |e| range(e, "rateOverDistance", 0.)),
			bursts: emission
				.and_then(|e| e["m_Bursts"].as_array())
				.map(|all| all.iter().map(burst).collect())
				.unwrap_or_default(),
			shape,
			velocity: part("VelocityModule").map(|m| Velocity {
				linear: Axes::read(m, XYZ),
				orbital: Axes::read(m, ["orbitalX", "orbitalY", "orbitalZ"]),
				center: Axes::read(m, ["orbitalOffsetX", "orbitalOffsetY", "orbitalOffsetZ"]),
				radial: range(m, "radial", 0.),
				pace: range(m, "speedModifier", 1.),
				world: flag(m, "inWorldSpace"),
			}),
			force: part("ForceModule").map(|m| (Axes::read(m, XYZ), flag(m, "inWorldSpace"))),
			limits: part("ClampVelocityModule").map(|m| Limit {
				all: range(m, "magnitude", 1.),
				axes: flag(m, "separateAxis").then(|| Axes::read(m, XYZ)),
				dampen: number(m, "dampen", 0.).clamp(0., 1.),
				drag: range(m, "drag", 0.),
				drag_by_size: flag(m, "multiplyDragByParticleSize"),
				drag_by_speed: flag(m, "multiplyDragByParticleVelocity"),
			}),
			noise: part("NoiseModule").map(|m| {
				let separate = flag(m, "separateAxes");
				Noise {
					strength: Axes::read(
						m,
						if separate {
							["strength", "strengthY", "strengthZ"]
						} else {
							["strength"; 3]
						},
					),
					separate,
					frequency: number(m, "frequency", 0.5),
					damping: flag(m, "damping"),
					octaves: number(m, "octaves", 1.).clamp(1., 4.) as u32,
					octave_strength: number(m, "octaveMultiplier", 0.5),
					octave_scale: number(m, "octaveScale", 2.),
					scroll: range(m, "scrollSpeed", 0.),
				}
			}),
			size: part("SizeModule").map(|m| axes_or_one(m, SIZE, "curve")),
			color: part("ColorModule").and_then(|m| Range::read(&m["gradient"])),
			spin: part("RotationModule").map(|m| axes_or_one(m, TURN, "curve")),
			fast_size: part("SizeBySpeedModule").map(|m| BySpeed {
				of: axes_or_one(m, SIZE, "curve"),
				speeds: span(&m["range"]),
			}),
			fast_color: part("ColorBySpeedModule").and_then(|m| {
				Some(BySpeed {
					of: Range::read(&m["gradient"])?,
					speeds: span(&m["range"]),
				})
			}),
			fast_spin: part("RotationBySpeedModule").map(|m| BySpeed {
				of: axes_or_one(m, TURN, "curve"),
				speeds: span(&m["range"]),
			}),
			sheet: part("UVModule").map(|m| Sheet {
				tiles: ["tilesX", "tilesY"].map(|k| number(m, k, 1.).clamp(1., 512.) as u32),
				one_row: flag(m, "animationType"),
				random_row: number(m, "rowMode", 1.) as i64 == 1,
				row: number(m, "rowIndex", 0.).max(0.) as u32,
				over: range(m, "frameOverTime", 0.),
				start: range(m, "startFrame", 0.),
				cycles: number(m, "cycles", 1.),
				by: number(m, "timeMode", 0.) as i64,
				fps: number(m, "fps", 30.),
				speeds: span(&m["speedRange"]),
			}),
			trail: part("TrailModule").map(|m| Trail {
				ribbon: flag(m, "mode"),
				ribbons: number(m, "ribbonCount", 1.).max(1.) as usize,
				attach: flag(m, "attachRibbonsToTransform"),
				ratio: number(m, "ratio", 1.),
				life: range(m, "lifetime", 1.),
				step: number(m, "minVertexDistance", 0.2).max(0.001),
				world: flag(m, "worldSpace"),
				die: flag(m, "dieWithParticles"),
				width_by_size: flag(m, "sizeAffectsWidth"),
				life_by_size: flag(m, "sizeAffectsLifetime"),
				inherit_color: flag(m, "inheritParticleColor"),
				color: Range::read(&m["colorOverLifetime"]).unwrap_or(Range::One([1.; 4])),
				width: range(m, "widthOverTrail", 1.),
				color_along: Range::read(&m["colorOverTrail"]).unwrap_or(Range::One([1.; 4])),
				texture: number(m, "textureMode", 0.) as i64,
				texture_scale: Vec2::new(number(&m["textureScale"], "x", 1.), number(&m["textureScale"], "y", 1.)),
			}),
			subs: part("SubModule")
				.and_then(|m| m["subEmitters"].as_array())
				.into_iter()
				.flatten()
				.filter_map(|s| {
					let kind = number(s, "type", 0.) as i64;
					if !matches!(kind, 0 | 2) {
						return None;
					}
					Some(Sub {
						node: s["emitter"].as_str()?.to_string(),
						on_death: kind == 2,
						inherits: number(s, "properties", 0.) as u32,
						chance: number(s, "emitProbability", 1.),
					})
				})
				.collect(),
		})
	}
}

/// Unity は Z、X、Y の順に回す。
fn euler(radians: Vec3) -> Quat {
	Quat::from_euler(EulerRot::YXZ, radians.y, radians.x, radians.z)
}

/// 仕掛けが置かれた場所。
#[derive(Clone, Copy)]
pub(super) struct Place {
	pub position: Vec3,
	pub rotation: Quat,
	/// 親までの拡大をすべて掛けた物。
	pub lossy: Vec3,
	/// 自分だけの拡大。
	pub local: Vec3,
}

impl Place {
	/// 描く側の行列から読む。
	pub(super) fn of(world: &Mat4, local: &Mat4) -> Self {
		let mirror = Mat4::from_scale(Vec3::new(-1., 1., 1.));
		let (lossy, rotation, position) = (mirror * *world * mirror).to_scale_rotation_translation();
		Self {
			position,
			rotation: if rotation.is_finite() {
				rotation.normalize()
			} else {
				Quat::IDENTITY
			},
			lossy,
			local: local.to_scale_rotation_translation().0,
		}
	}
}

/// 粒が動く空間。
struct Frame {
	at: Place,
	scale: Vec3,
	shape_scale: Vec3,
	world: bool,
}

fn safe(v: Vec3) -> Vec3 {
	Vec3::from_array(v.to_array().map(|v| if v.abs() < 1e-6 { 1e-6 } else { v }))
}

impl Frame {
	fn new(spec: &Spec, at: Place) -> Self {
		let (scale, shape_scale) = match spec.scaling {
			Scaling::Hierarchy => (at.lossy, Vec3::ONE),
			Scaling::Local => (at.local, Vec3::ONE),
			Scaling::Shape => (Vec3::ONE, at.lossy),
		};
		Self {
			at,
			scale: safe(scale),
			shape_scale,
			world: spec.world,
		}
	}
	/// 仕掛けから見た向き。
	fn own(&self, v: Vec3) -> Vec3 {
		if self.world { self.at.rotation * (v * self.scale) } else { v }
	}
	/// 世界から見た向き。
	fn outer(&self, v: Vec3) -> Vec3 {
		if self.world {
			v
		} else {
			(self.at.rotation.inverse() * v) / self.scale
		}
	}
	/// 粒が動く空間の点を、世界の点にする。
	fn point(&self, v: Vec3) -> Vec3 {
		if self.world {
			v
		} else {
			self.at.position + self.at.rotation * (v * self.scale)
		}
	}
	fn turn(&self, v: Vec3, world: bool) -> Vec3 {
		// 世界の向きで決めた力や速さにも、仕掛けの拡大が掛かる。
		if world { self.outer(v * self.scale) } else { self.own(v) }
	}
}

#[derive(Clone)]
struct Particle {
	seed: u32,
	age: f32,
	life: f32,
	position: Vec3,
	velocity: Vec3,
	/// 力とは別に、いまの瞬間だけ加わる速さ。
	drift: Vec3,
	size: Vec3,
	turn: Vec3,
	spin: f32,
	color: Color,
	pull: f32,
	/// 前に見た時の、世界での位置。
	seen: Vec3,
	trail: Vec<Mark>,
}

/// 尾が通った点と、その時刻。
#[derive(Clone, Copy)]
struct Mark {
	at: Vec3,
	born: f32,
}

/// 別の仕掛けへ渡す、粒の様子。
pub(super) struct Host {
	seed: u32,
	from: Vec3,
	to: Vec3,
	color: Color,
	size: Vec3,
	turn: Vec3,
	/// 残りの秒数。
	left: f32,
	/// 世界で見た、いまの速さ。
	velocity: Vec3,
	/// 粒を出した仕掛けの向き。
	facing: Quat,
}

/// 尾か帯。位置は Unity の世界の座標で、先頭から。
pub(super) struct Ribbon {
	pub points: Vec<Knot>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Knot {
	pub position: Vec3,
	pub width: f32,
	pub color: Color,
	/// 画像の横の位置。
	pub along: f32,
	/// 画像の縦の縮尺。
	pub across: f32,
}

/// いつ、いくつ出すかの進み。
#[derive(Clone, Default)]
struct Clock {
	time: f32,
	/// 出始めるまでの残り。
	wait: f32,
	/// 繰り返しの何回目か。
	cycle: u32,
	/// 次に出る粒までの端数。時間の分と、動いた距離の分。
	owed: [f64; 2],
}

/// 刻みのどこで（0 から 1）、仕掛けの進み具合がいくつの時に出たか。
struct Birth {
	when: f32,
	time: f32,
}

impl Clock {
	fn new(spec: &Spec, seed: u32) -> Self {
		Self {
			wait: spec.delay.at(0., pick(seed, 0)).max(0.),
			..Default::default()
		}
	}

	fn run(&mut self, spec: &Spec, seed: u32, dt: f32, far: f32) -> Vec<Birth> {
		let mut born = Vec::new();
		let waited = self.wait.min(dt);
		self.wait -= waited;
		let mut left = dt - waited;
		// 1回分の終わりをまたぐ時は、そこで分ける。
		while left > 0. && (spec.looping || self.cycle == 0) {
			let now = left.min(spec.duration - self.time);
			self.part(spec, seed, now, far * now / dt, |when, time| {
				if born.len() < MOST {
					born.push(Birth {
						when: 1. - (left - now * when) / dt,
						time,
					});
				}
			});
			left -= now;
			self.time += now;
			if self.time >= spec.duration - 1e-6 {
				self.time = 0.;
				self.cycle += 1;
			}
		}
		born
	}

	fn part(&mut self, spec: &Spec, seed: u32, dt: f32, far: f32, mut born: impl FnMut(f32, f32)) {
		let t = self.time / spec.duration;
		let shake = pick(seed, self.cycle.wrapping_mul(977));
		let amounts = [
			f64::from(spec.per_second.at(t, shake).max(0.) * dt),
			f64::from(spec.per_meter.at(t, shake).max(0.) * far),
		];
		for (owed, amount) in self.owed.iter_mut().zip(amounts) {
			let first = 1. - *owed;
			let total = *owed + amount;
			*owed = total.fract();
			for i in 0..(total as usize).min(MOST) {
				born((((first + i as f64) / amount) as f32).clamp(0., 1.), t);
			}
		}
		let end = self.time + dt;
		for (i, burst) in spec.bursts.iter().enumerate() {
			let first = ((self.time - burst.time) / burst.interval).ceil().max(0.) as u32;
			for n in first.. {
				let at = burst.time + n as f32 * burst.interval;
				if at >= end || (burst.cycles > 0 && n >= burst.cycles) {
					break;
				}
				let key = seed ^ self.cycle.wrapping_mul(7919) ^ n.wrapping_mul(104_729) ^ (i as u32) << 20;
				if pick(key, 2) < burst.chance {
					let count = burst.count.at(at / spec.duration, pick(key, 3)).round().max(0.) as usize;
					for _ in 0..count.min(MOST) {
						born(((at - self.time) / dt).max(0.), t);
					}
				}
			}
		}
	}
}

/// 描くための、いまの姿。位置と向きは Unity の世界の座標。
#[derive(Clone, Copy, Debug)]
pub(super) struct Shown {
	pub position: Vec3,
	pub velocity: Vec3,
	pub size: Vec3,
	/// 仕掛けの拡大。向きを決めた後に掛かる。
	pub scale: Vec3,
	pub turn: Vec3,
	pub color: Color,
	/// 画像のどこを使うか。左上の位置と、幅・高さ。
	pub part: [f32; 4],
	pub mirror: Vec2,
	pub age: f32,
}

/// 出る前に進めておく時間の限り。長い仕掛けでも、最初の1コマで止まらないように。
const PREWARM: f32 = 20.;

pub(super) struct System {
	spec: Spec,
	particles: Vec<Particle>,
	clock: Clock,
	/// 粒に付いて出す時の、粒ごとの進み。
	hosted: HashMap<u32, Clock>,
	/// ほかの仕掛けの粒から出る。自分からは出さない。
	pub driven: bool,
	/// 消えた粒を、ほかの仕掛けが受け取る。
	pub feeds: bool,
	/// 粒が消えた後に残る尾。
	left: Vec<Particle>,
	/// 前に渡してから消えた粒。
	gone: Vec<Host>,
	now: f32,
	last: Option<Place>,
	seed: u32,
	scroll: f32,
}

impl System {
	pub(super) fn read(v: &Value) -> Option<Self> {
		Some(Self {
			spec: Spec::read(v)?,
			particles: Vec::new(),
			clock: Default::default(),
			hosted: HashMap::new(),
			driven: false,
			feeds: true,
			left: Vec::new(),
			gone: Vec::new(),
			now: 0.,
			last: None,
			seed: 1,
			scroll: 0.,
		})
	}

	pub(super) fn subs(&self) -> &[Sub] {
		&self.spec.subs
	}

	/// 見えなくなった。次に見えた時は、始めからになる。
	pub(super) fn stop(&mut self) {
		self.particles.clear();
		self.left.clear();
		self.gone.clear();
		self.hosted.clear();
		self.last = None;
	}

	pub(super) fn advance(&mut self, seconds: f32, at: Place) {
		if self.last.is_none() {
			self.seed = self.seed.wrapping_mul(0x9E37_79B1).wrapping_add(0x7F4A_7C15);
			(self.scroll, self.now) = (0., 0.);
			self.last = Some(at);
			self.clock = Clock::new(&self.spec, self.seed);
			if self.spec.prewarm && self.spec.looping && !self.driven {
				self.clock.wait = 0.;
				self.run(self.spec.duration.min(PREWARM), at);
			}
		}
		self.run(seconds.clamp(0., LONGEST) * self.spec.speed, at);
		self.last = Some(at);
	}

	fn run(&mut self, seconds: f32, at: Place) {
		let from = self.last.unwrap_or(at);
		let steps = (seconds / STEP).ceil().max(1.);
		let dt = seconds / steps;
		for i in 0..steps as usize {
			let part = |i: usize| Place {
				position: from.position.lerp(at.position, i as f32 / steps),
				rotation: from.rotation.slerp(at.rotation, i as f32 / steps),
				..at
			};
			self.step(dt, part(i), part(i + 1));
		}
	}

	fn step(&mut self, dt: f32, from: Place, to: Place) {
		if dt <= 0. {
			return;
		}
		self.now += dt;
		let frame = Frame::new(&self.spec, to);
		for p in &mut self.particles {
			drive(&self.spec, &frame, p, dt, self.scroll);
		}
		self.trails(&frame);
		let (keeps, feeds) = (
			self.spec.trail.as_ref().is_some_and(|t| !t.die && !t.ribbon),
			self.feeds && !self.spec.subs.is_empty(),
		);
		if keeps || feeds {
			for p in self.particles.iter().filter(|p| p.age >= p.life) {
				if feeds {
					self.gone.push(host(&self.spec, &frame, p));
				}
				if keeps && p.trail.len() > 1 {
					self.left.push(p.clone());
				}
			}
		}
		self.particles.retain(|p| p.age < p.life);
		if let Some(n) = &self.spec.noise {
			self.scroll += n.scroll.at(self.clock.time / self.spec.duration, 0.5) * dt;
		}
		if self.driven {
			return;
		}
		let far = from.position.distance(to.position);
		for birth in self.clock.run(&self.spec, self.seed, dt, far) {
			let place = Place {
				position: from.position.lerp(to.position, birth.when),
				rotation: from.rotation.slerp(to.rotation, birth.when),
				..to
			};
			self.spawn(&birth, dt, place, to, None);
		}
	}

	fn spawn(&mut self, birth: &Birth, dt: f32, place: Place, now: Place, host: Option<(&Host, u32)>) {
		if self.particles.len() >= self.spec.limit {
			return;
		}
		self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
		let frame = Frame::new(&self.spec, now);
		let mut p = begin(&self.spec, &Frame::new(&self.spec, place), self.seed, birth.time);
		if let Some((host, inherits)) = host {
			let to = host.from.lerp(host.to, birth.when);
			let bend = host.bend(now.rotation);
			let (bend, center) = if frame.world {
				(bend, place.position)
			} else {
				(now.rotation.inverse() * bend * now.rotation, Vec3::ZERO)
			};
			p.position = center + bend * (p.position - center);
			p.velocity = bend * p.velocity;
			p.position += if frame.world {
				to - place.position
			} else {
				frame.outer(to - now.position)
			};
			if inherits & 1 != 0 {
				p.color.iter_mut().zip(host.color).for_each(|(c, b)| *c *= b);
			}
			if inherits & 2 != 0 {
				p.size *= host.size;
			}
			if inherits & 4 != 0 {
				p.turn += host.turn;
			}
			if inherits & 8 != 0 {
				p.life *= host.left;
			}
		}
		p.seen = frame.point(p.position);
		self.mark(&mut p, &frame);
		drive(&self.spec, &frame, &mut p, dt * (1. - birth.when), self.scroll);
		if p.age < p.life {
			self.particles.push(p);
		}
	}

	/// ほかの仕掛けへ渡す、生きている粒と、前に渡してから消えた粒。
	pub(super) fn hosts(&mut self) -> [Vec<Host>; 2] {
		let Some(at) = self.last else { return Default::default() };
		let frame = Frame::new(&self.spec, at);
		let alive = self.particles.iter_mut().map(|p| {
			let host = host(&self.spec, &frame, p);
			p.seen = host.to;
			host
		});
		[alive.collect(), std::mem::take(&mut self.gone)]
	}

	/// ほかの仕掛けの粒から出す。
	pub(super) fn feed(&mut self, seconds: f32, hosts: &[Vec<Host>; 2], sub: &Sub) {
		let Some(at) = self.last else { return };
		let dt = seconds.clamp(1e-4, LONGEST) * self.spec.speed;
		let lucky = |h: &&Host| pick(h.seed, 71) < sub.chance;
		for host in hosts[usize::from(sub.on_death)].iter().filter(lucky) {
			let births = if sub.on_death {
				// 消えた時は、始めにまとめて出す分だけ。
				let mut clock = Clock::default();
				let mut births = Vec::new();
				clock.part(&self.spec, host.seed, 1e-5, 0., |_, time| births.push(Birth { when: 1., time }));
				births
			} else {
				let mut clock = self.hosted.remove(&host.seed).unwrap_or_else(|| Clock::new(&self.spec, host.seed));
				let births = clock.run(&self.spec, host.seed, dt, host.from.distance(host.to));
				self.hosted.insert(host.seed, clock);
				births
			};
			for birth in &births {
				self.spawn(birth, dt, at, at, Some((host, sub.inherits)));
			}
		}
	}

	/// もういない粒の進みを捨てる。
	pub(super) fn forget(&mut self, alive: &HashSet<u32>) {
		self.hosted.retain(|seed, _| alive.contains(seed));
	}

	fn mark(&self, p: &mut Particle, frame: &Frame) {
		if let Some(t) = self.spec.trail.as_ref().filter(|t| !t.ribbon && pick(p.seed, 70) < t.ratio) {
			let at = if t.world { frame.point(p.position) } else { p.position };
			p.trail.push(Mark { at, born: self.now });
		}
	}

	fn trails(&mut self, frame: &Frame) {
		let Some(t) = self.spec.trail.as_ref().filter(|t| !t.ribbon) else {
			return;
		};
		let now = self.now;
		let lasts = |p: &Particle| {
			let life = t.life.at(p.time().min(1.), pick(p.seed, 72)) * p.life;
			if t.life_by_size { life * size_now(&self.spec, p).x } else { life }
		};
		for p in self.particles.iter_mut().filter(|p| !p.trail.is_empty()) {
			let at = if t.world { frame.point(p.position) } else { p.position };
			if p.trail.last().is_none_or(|m| m.at.distance(at) >= t.step) {
				p.trail.push(Mark { at, born: now });
			}
			let before = now - lasts(p);
			fade(&mut p.trail, before);
		}
		for p in &mut self.left {
			let before = now - lasts(p);
			fade(&mut p.trail, before);
			if p.trail.last().is_some_and(|m| m.born < before) {
				p.trail.clear();
			}
		}
		self.left.retain(|p| p.trail.len() > 1);
	}

	/// 尾と帯の形。
	pub(super) fn ribbons(&self) -> Vec<Ribbon> {
		let (Some(t), Some(at)) = (&self.spec.trail, self.last) else {
			return Vec::new();
		};
		let frame = Frame::new(&self.spec, at);
		let grow = (frame.scale.x * frame.scale.y * frame.scale.z).abs().cbrt();
		let raw = |p: &Particle, at: Vec3| {
			let size = if t.width_by_size { size_now(&self.spec, p).x } else { 1. };
			let mut color = if t.inherit_color { color_now(&self.spec, p) } else { [1.; 4] };
			let by = t.color.at(p.time().min(1.), pick(p.seed, 73));
			color.iter_mut().zip(by).for_each(|(c, b)| *c *= b);
			Knot {
				position: at,
				width: size * grow,
				color,
				along: 0.,
				across: t.texture_scale.y,
			}
		};
		let mut out = Vec::new();
		if t.ribbon {
			for i in 0..t.ribbons {
				let mut points: Vec<Knot> = self
					.particles
					.iter()
					.skip(i)
					.step_by(t.ribbons)
					.map(|p| raw(p, frame.point(p.position)))
					.collect();
				if let (true, Some(last)) = (t.attach, points.last().copied()) {
					points.push(Knot {
						position: at.position,
						..last
					});
				}
				out.push(self.finish(t, points, 0.5));
			}
		} else {
			let alive = self.particles.iter().map(|p| (p, true));
			for (p, alive) in alive
				.chain(self.left.iter().map(|p| (p, false)))
				.filter(|(p, _)| !p.trail.is_empty())
			{
				let place = |v: Vec3| if t.world { v } else { frame.point(v) };
				let head = alive.then(|| raw(p, frame.point(p.position)));
				let points = head.into_iter().chain(p.trail.iter().rev().map(|m| raw(p, place(m.at)))).collect();
				out.push(self.finish(t, points, pick(p.seed, 74)));
			}
		}
		out.retain(|r| r.points.len() > 1);
		out
	}

	/// 先頭からの長さに合わせて、太さ・色・画像の位置を決める。
	fn finish(&self, t: &Trail, mut points: Vec<Knot>, pick: f32) -> Ribbon {
		points.dedup_by(|b, a| a.position.distance_squared(b.position) < 1e-12);
		let mut far = 0.;
		let lengths: Vec<f32> = (0..points.len())
			.map(|i| {
				far += if i > 0 {
					points[i].position.distance(points[i - 1].position)
				} else {
					0.
				};
				far
			})
			.collect();
		let last = points.len().saturating_sub(1).max(1) as f32;
		for (i, (p, length)) in points.iter_mut().zip(lengths).enumerate() {
			let share = length / far.max(1e-6);
			p.width *= t.width.at(share, pick);
			let by = t.color_along.at(share, pick);
			p.color.iter_mut().zip(by).for_each(|(c, b)| *c *= b);
			p.along = t.texture_scale.x
				* match t.texture {
					1 => length,
					2 => i as f32 / last,
					3 => i as f32,
					_ => share,
				};
		}
		Ribbon { points }
	}

	pub(super) fn is_empty(&self) -> bool {
		self.particles.is_empty() && self.left.is_empty()
	}

	/// いま見える粒。古い順。
	pub(super) fn shown(&self) -> impl Iterator<Item = Shown> + '_ {
		let frame = self.last.map(|at| Frame::new(&self.spec, at));
		self.particles.iter().filter_map(move |p| {
			let frame = frame.as_ref()?;
			let velocity = p.velocity + p.drift;
			let position = frame.point(p.position);
			let velocity = if frame.world {
				velocity
			} else {
				frame.at.rotation * (velocity * frame.scale)
			};
			let mirror = |axis| pick(p.seed, channel::MIRROR + axis);
			Some(Shown {
				position,
				velocity,
				size: size_now(&self.spec, p),
				scale: frame.scale.abs(),
				turn: p.turn,
				color: color_now(&self.spec, p),
				part: self.spec.sheet.as_ref().map_or([0., 0., 1., 1.], |s| s.part(p)),
				mirror: Vec2::new(mirror(0), mirror(1)),
				age: p.age,
			})
		})
	}
}

impl Particle {
	fn time(&self) -> f32 {
		self.age / self.life
	}
	fn speed(&self) -> f32 {
		(self.velocity + self.drift).length()
	}
}

/// 古い点を捨てる。境目をまたぐ1つだけは残す。
fn fade(trail: &mut Vec<Mark>, before: f32) {
	let old = trail.partition_point(|m| m.born <= before);
	trail.drain(..old.saturating_sub(1));
}

fn host(spec: &Spec, frame: &Frame, p: &Particle) -> Host {
	Host {
		seed: p.seed,
		from: p.seen,
		to: frame.point(p.position),
		color: color_now(spec, p),
		size: size_now(spec, p),
		turn: p.turn,
		left: (p.life - p.age).max(0.),
		velocity: if frame.world {
			p.velocity + p.drift
		} else {
			frame.at.rotation * ((p.velocity + p.drift) * frame.scale)
		},
		facing: frame.at.rotation,
	}
}

impl Host {
	pub(super) fn seed(&self) -> u32 {
		self.seed
	}

	/// 粒から出る粒は、仕掛けの向きではなく、元の粒の進む向きに出る。`own` から、その向きまでの回転。
	///
	/// 上の向きは Unity で測って合わせた。進む向きを受け手から見て、z 軸に沿うほど y、横へ向くほど z になる。
	fn bend(&self, own: Quat) -> Quat {
		let placed = self.facing.inverse() * own;
		let front = (own.inverse() * self.velocity).normalize_or_zero();
		if front == Vec3::ZERO {
			return placed * own.inverse();
		}
		let side = Vec3::new(0., front.z.abs(), 1. - front.z.abs()).cross(front).normalize_or(Vec3::X);
		own * Quat::from_mat3(&Mat3::from_cols(side, front.cross(side), front)) * placed * own.inverse()
	}
}

fn begin(spec: &Spec, frame: &Frame, seed: u32, time: f32) -> Particle {
	let at = |r: &Number, channel| r.at(time, pick(seed, channel));
	let (mut position, mut direction) = spec.shape.as_ref().map_or((Vec3::ZERO, Vec3::Z), |s| s.pick(seed));
	position *= frame.shape_scale;
	let mut turn = if spec.turn_3d {
		spec.start_turn.at(time, seed, channel::TURN)
	} else {
		Vec3::new(0., 0., at(&spec.start_turn.0[2], channel::TURN))
	};
	if spec.shape.as_ref().is_some_and(|s| s.align) {
		let look = euler(Vec3::new(direction.y.clamp(-1., 1.).asin(), (-direction.x).atan2(-direction.z), 0.));
		let (y, x, z) = (look * euler(turn)).to_euler(EulerRot::YXZ);
		turn = Vec3::new(x, y, z);
	}
	let spin = if pick(seed, channel::FLIP) < spec.flip_turn { -1. } else { 1. };
	direction *= at(&spec.start_speed, channel::SPEED);
	if frame.world {
		position = frame.at.position + frame.at.rotation * (position * frame.scale);
	}
	let size = if spec.size_3d {
		// 3つの軸は、同じくじを引く。
		Vec3::from_array(std::array::from_fn(|i| spec.start_size.0[i].at(time, pick(seed, channel::SIZE))))
	} else {
		Vec3::splat(at(&spec.start_size.0[0], channel::SIZE))
	};
	Particle {
		seed,
		age: 0.,
		life: at(&spec.life, channel::LIFE).max(1e-4),
		position,
		// 出る形を使わない仕掛けでは、始めの速さに拡大が掛からない。
		velocity: if frame.world && spec.shape.is_none() {
			frame.at.rotation * direction
		} else {
			frame.own(direction)
		},
		drift: Vec3::ZERO,
		size,
		turn: turn * spin,
		spin,
		color: spec.start_color.at(time, pick(seed, channel::COLOR)),
		pull: at(&spec.gravity, channel::PULL),
		seen: Vec3::ZERO,
		trail: Vec::new(),
	}
}

fn drive(spec: &Spec, frame: &Frame, p: &mut Particle, dt: f32, scroll: f32) {
	let t = p.time();
	let own = |r: &Number, channel| r.at(t, pick(p.seed, channel));
	p.velocity += frame.outer(GRAVITY * p.pull) * dt;
	if let Some((force, world)) = &spec.force {
		p.velocity += frame.turn(force.at(t, p.seed, channel::FORCE), *world) * dt;
	}
	p.drift = Vec3::ZERO;
	let mut pace = 1.;
	if let Some(v) = &spec.velocity {
		p.drift += frame.turn(v.linear.at(t, p.seed, channel::DRIFT), v.world);
		pace = own(&v.pace, channel::PACE);
	}
	if let Some(limit) = &spec.limits {
		let total = p.velocity + p.drift;
		// 1/30 秒ごとに、はみ出した分の決まった割合を削る。
		let keep = (1. - limit.dampen).powf(dt * 30.);
		let held = |v: f32, most: f32| {
			if v.abs() > most {
				v.signum() * (most + (v.abs() - most) * keep)
			} else {
				v
			}
		};
		let mut next = match &limit.axes {
			Some(axes) => {
				let most = axes.at(t, p.seed, channel::LIMIT);
				Vec3::new(held(total.x, most.x), held(total.y, most.y), held(total.z, most.z))
			}
			None => {
				let speed = total.length();
				total * (held(speed, own(&limit.all, channel::LIMIT)) / speed.max(1e-6))
			}
		};
		let speed = next.length();
		let mut drag = own(&limit.drag, channel::DRAG);
		if drag > 0. && speed > 1e-6 {
			if limit.drag_by_size {
				let half = size_now(spec, p).max_element() / 2.;
				drag *= std::f32::consts::PI * half * half;
			}
			if limit.drag_by_speed {
				drag *= speed * speed;
			}
			next *= (1. - drag * dt / speed).max(0.);
		}
		p.velocity = next - p.drift;
	}
	if let Some(noise) = &spec.noise {
		let mut strength = noise.strength.at(t, p.seed, channel::NOISE);
		if !noise.separate {
			strength = Vec3::splat(strength.x);
		}
		p.drift += noise.at(p.position, scroll) * strength;
	}
	let mut moved = (p.velocity + p.drift) * pace * dt;
	if let Some(v) = &spec.velocity {
		// 仕掛けを中心にした回りと広がり。
		let center = v.center.at(t, p.seed, channel::ORBIT + 40);
		let center = if frame.world {
			frame.at.position + frame.own(center)
		} else {
			center
		};
		let from = p.position - center;
		let around = v.orbital.at(t, p.seed, channel::ORBIT);
		let radial = own(&v.radial, channel::RADIAL);
		if around != Vec3::ZERO {
			let axis = if frame.world { frame.at.rotation * around } else { around };
			let turned = Quat::from_scaled_axis(axis * pace * dt) * from;
			moved += turned - from;
			p.velocity = Quat::from_scaled_axis(axis * pace * dt) * p.velocity;
			p.drift += axis.cross(from);
		}
		if radial != 0. {
			let out = from.normalize_or_zero() * radial;
			moved += out * pace * dt;
			p.drift += out;
		}
	}
	p.position += moved;
	for (spin, time, channel) in [
		spec.spin.as_ref().map(|s| (s, t, channel::SPIN)),
		spec.fast_spin.as_ref().map(|s| (&s.of, s.time(p.speed()), channel::FAST_SPIN)),
	]
	.into_iter()
	.flatten()
	{
		let turn = spin.0.at(time, p.seed, channel);
		p.turn += if spin.1 { turn } else { Vec3::new(0., 0., turn.x) } * p.spin * dt;
	}
	p.age += dt;
}

fn size_now(spec: &Spec, p: &Particle) -> Vec3 {
	let mut size = p.size;
	for (more, time, channel) in [
		spec.size.as_ref().map(|s| (s, p.time(), channel::LIFE_SIZE)),
		spec.fast_size.as_ref().map(|s| (&s.of, s.time(p.speed()), channel::FAST_SIZE)),
	]
	.into_iter()
	.flatten()
	{
		let value = more.0.at(time, p.seed, channel);
		size *= if more.1 { value } else { Vec3::splat(value.x) };
	}
	size
}

fn color_now(spec: &Spec, p: &Particle) -> Color {
	let mut color = p.color;
	let mut tint = |by: Color| color.iter_mut().zip(by).for_each(|(c, b)| *c *= b);
	if let Some(c) = &spec.color {
		tint(c.at(p.time(), pick(p.seed, channel::LIFE_COLOR)));
	}
	if let Some(c) = &spec.fast_color {
		tint(c.of.at(c.time(p.speed()), pick(p.seed, channel::FAST_COLOR)));
	}
	color
}

impl Sheet {
	fn part(&self, p: &Particle) -> [f32; 4] {
		let [across, down] = self.tiles;
		let count = if self.one_row { across } else { across * down };
		let start = self.start.at(0., pick(p.seed, channel::FRAME));
		let over = |t: f32| self.over.at(t, pick(p.seed, channel::FRAMES));
		let along = match self.by {
			1 => over(((p.speed() - self.speeds.x) / (self.speeds.y - self.speeds.x).max(1e-6)).clamp(0., 1.)),
			2 => p.age * self.fps / count as f32,
			_ => over((p.time() * self.cycles).fract()),
		};
		let frame = (((start + along) * count as f32).max(0.) as u32) % count;
		let (x, y) = match self.one_row {
			true if self.random_row => (frame, ((pick(p.seed, channel::ROW) * down as f32) as u32).min(down - 1)),
			true => (frame, self.row.min(down - 1)),
			false => (frame % across, frame / across),
		};
		let (w, h) = (1. / across as f32, 1. / down as f32);
		[x as f32 * w, y as f32 * h, w, h]
	}
}

impl Shape {
	fn pick(&self, seed: u32) -> (Vec3, Vec3) {
		use std::f32::consts::TAU;
		let r = |i: u32| pick(seed, channel::SHAPE + i);
		let ball = |i: u32| {
			let z = r(i) * 2. - 1.;
			let (s, c) = (r(i + 1) * TAU).sin_cos();
			let flat = (1. - z * z).sqrt();
			Vec3::new(c * flat, s * flat, z)
		};
		// 厚みの内側から外側まで、体積か面積で均等に散らす。
		let inner = 1. - self.thickness;
		let depth = |power: i32, i: u32| (inner.powi(power) + (1. - inner.powi(power)) * r(i)).powf(1. / power as f32);
		let round = |i: u32| {
			let (s, c) = (r(i) * self.arc).sin_cos();
			Vec3::new(c, s, 0.)
		};
		let (mut at, mut to) = match self.kind {
			0..=3 => {
				let mut out = ball(0);
				if self.arc < TAU {
					out = round(1) * (1. - out.z * out.z).sqrt() + Vec3::Z * out.z;
				}
				if self.kind >= 2 {
					out.z = out.z.abs();
				}
				let shell = self.kind % 2 == 1;
				(out * self.radius * if shell { 1. } else { depth(3, 2) }, out)
			}
			4 | 7 | 8 | 9 => {
				let side = round(0);
				let far = if matches!(self.kind, 7 | 9) { 1. } else { depth(2, 1) };
				let (s, c) = (self.angle * far).sin_cos();
				let out = side * s + Vec3::Z * c;
				let base = side * far * self.radius;
				let along = if matches!(self.kind, 8 | 9) { r(2) * self.length } else { 0. };
				(base + out * along, out)
			}
			10 | 11 => {
				let out = round(0);
				(out * self.radius * if self.kind == 11 { 1. } else { depth(2, 1) }, out)
			}
			12 => (Vec3::X * (r(0) * 2. - 1.) * self.radius, Vec3::Y),
			15 | 16 => {
				let mut at = Vec3::new(r(0), r(1), r(2)) - 0.5;
				let axis = (r(3) * 3.).min(2.) as usize;
				// 面なら1つの軸、辺なら2つの軸を、端にそろえる。
				for i in (0..3).filter(|i| (*i == axis) == (self.kind == 15)) {
					let half = 0.5 * (1. - r(5 + i as u32) * self.hollow[i]);
					at[i] = if r(8 + i as u32) < 0.5 { -half } else { half };
				}
				(at, Vec3::Z)
			}
			17 => {
				let side = round(0);
				let (s, c) = (r(1) * TAU).sin_cos();
				let out = side * c + Vec3::Z * s;
				(side * self.radius + out * self.donut * depth(2, 2), out)
			}
			18 => (Vec3::new(r(0) - 0.5, r(1) - 0.5, 0.), Vec3::Z),
			5 => (Vec3::new(r(0), r(1), r(2)) - 0.5, Vec3::Z),
			_ => (Vec3::ZERO, Vec3::Z),
		};
		if self.random_direction > 0. {
			// 円すいでは、開いた角度の中だけで散らす。
			let any = if matches!(self.kind, 4 | 7 | 8 | 9) {
				let (s, c) = (self.angle * r(11).sqrt()).sin_cos();
				let (y, x) = (r(12) * TAU).sin_cos();
				Vec3::new(x * s, y * s, c)
			} else {
				ball(11)
			};
			to = to.lerp(any, self.random_direction).normalize_or(Vec3::Z);
		}
		if self.outward > 0. {
			to = to.lerp(at.normalize_or(to), self.outward).normalize_or(Vec3::Z);
		}
		if self.jitter > 0. {
			at += (Vec3::new(r(13), r(14), r(15)) * 2. - 1.) * self.jitter;
		}
		(
			self.position + self.rotation * (at * self.scale),
			self.rotation * (to * self.scale).normalize_or(to),
		)
	}
}

impl Noise {
	/// 渦になる向きの場。1つの軸の散らばりを、Unity と同じ大きさにそろえてある。
	fn at(&self, position: Vec3, scroll: f32) -> Vec3 {
		let (mut sum, mut total, mut strength, mut frequency) = (Vec3::ZERO, 0f32, 1., self.frequency);
		for _ in 0..self.octaves {
			sum += curl(position * frequency + Vec3::new(0., 0., scroll)) * strength;
			total += strength * strength;
			strength *= self.octave_strength;
			frequency *= self.octave_scale;
		}
		sum / total.sqrt().max(1e-6) * if self.damping { 1. } else { self.frequency }
	}
}

fn gradient(cell: [i32; 3], salt: u32) -> Vec3 {
	let key =
		(cell[0] as u32).wrapping_mul(73_856_093) ^ (cell[1] as u32).wrapping_mul(19_349_663) ^ (cell[2] as u32).wrapping_mul(83_492_791);
	Vec3::new(pick(key, salt), pick(key, salt + 1), pick(key, salt + 2)) * 2. - 1.
}

/// なめらかなゆらぎと、その傾き。
fn waves(at: Vec3, salt: u32) -> Vec3 {
	let base = at.floor();
	let f = at - base;
	let fade = f * f * f * (f * (f * 6. - 15.) + 10.);
	let slope = f * f * (f * (f - 2.) + 1.) * 30.;
	let mut out = Vec3::ZERO;
	for corner in 0..8 {
		let on = Vec3::new((corner & 1) as f32, (corner >> 1 & 1) as f32, (corner >> 2) as f32);
		let cell = (base + on).to_array().map(|v| v as i32);
		let g = gradient(cell, salt);
		let value = g.dot(f - on);
		let near = |i: usize| if on[i] > 0.5 { fade[i] } else { 1. - fade[i] };
		let rise = |i: usize| if on[i] > 0.5 { slope[i] } else { -slope[i] };
		let w = [near(0), near(1), near(2)];
		out += g * w[0] * w[1] * w[2] + Vec3::new(rise(0) * w[1] * w[2], w[0] * rise(1) * w[2], w[0] * w[1] * rise(2)) * value;
	}
	out
}

fn curl(at: Vec3) -> Vec3 {
	let [a, b, c] = [waves(at, 101), waves(at + 31.7, 104), waves(at + 57.3, 107)];
	Vec3::new(c.y - b.z, a.z - c.x, b.x - a.y) * CURL
}

/// Unity の揺らぎの大きさ（強さ 1 で、軸ごとの散らばりが約 1.25）に合わせる倍率。
const CURL: f32 = 1.77;

#[cfg(test)]
#[path = "particles_tests.rs"]
mod tests;
