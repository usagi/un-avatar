//! 合図やキーで1度だけ飛ばす粒。アバターが持つ粒と違い、絵も動きもここで作るので、どのアバターでも出せる。

use glam::{Vec2, Vec3};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Burst {
	Hearts,
	Stars,
	Sparkles,
	Confetti,
}

pub(crate) const BURSTS: [(&str, Burst); 4] = [
	("hearts", Burst::Hearts),
	("stars", Burst::Stars),
	("sparkles", Burst::Sparkles),
	("confetti", Burst::Confetti),
];

/// 続けて頼まれても、これより増やさない。
const MOST: usize = 600;

/// 出す場所。Unity の座標。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
	pub head: Vec3,
	/// 腰から頭までの長さ。小さなアバターでは、粒も小さくする。
	pub unit: f32,
}

struct Speck {
	kind: Burst,
	at: Vec3,
	speed: Vec3,
	size: f32,
	color: [f32; 3],
	turn: f32,
	spin: f32,
	/// 揺れや瞬きの、始まりの位置。
	phase: f32,
	/// 出るまで待つ秒数は、負の値で持つ。
	age: f32,
	life: f32,
	unit: f32,
}

/// 描く板1枚。`across` と `up` は、画面の右と上を軸にした半分の辺。
pub(super) struct Card {
	pub kind: Burst,
	pub at: Vec3,
	pub across: Vec2,
	pub up: Vec2,
	pub color: [f32; 4],
}

#[derive(Default)]
pub(super) struct Bursts {
	specks: Vec<Speck>,
	seed: u32,
}

impl Bursts {
	fn random(&mut self, from: f32, to: f32) -> f32 {
		self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
		from + (to - from) * ((self.seed >> 8) as f32 / (1 << 24) as f32)
	}

	pub fn is_empty(&self) -> bool {
		self.specks.is_empty()
	}

	/// `toward` は、見る人のいる向き。
	pub fn add(&mut self, kind: Burst, spot: Spot, toward: Vec3) {
		let count = match kind {
			Burst::Hearts => 22,
			Burst::Stars => 26,
			Burst::Sparkles => 48,
			Burst::Confetti => 90,
		};
		let u = spot.unit;
		let front = Vec3::new(toward.x, 0., toward.z).normalize_or(Vec3::Z);
		let side = Vec3::Y.cross(front);
		for _ in 0..count.min(MOST.saturating_sub(self.specks.len())) {
			let place = |x: f32, y: f32, z: f32| spot.head + (side * x + Vec3::Y * y + front * z) * u;
			let angle = self.random(0., TAU);
			let (x, y, z) = (self.random(-1., 1.), self.random(0., 1.), self.random(-0.3, 0.6));
			let (at, speed, size, life, wait) = match kind {
				// 胸の両わきから、ふわりと上がる。
				Burst::Hearts => {
					let x = x.signum() * (0.25 + 0.75 * x.abs());
					(
						place(x, y * 0.9 - 1.1, z),
						Vec3::Y * self.random(0.45, 0.85),
						(0.1, 0.21),
						(1.8, 2.8),
						0.9,
					)
				}
				// 頭の後ろから四方へ弾け、落ちる。
				Burst::Stars => {
					let out = side * angle.cos() * 1.5 + Vec3::Y * (angle.sin() * 1.1 + 1.);
					(place(0., 0.1, -0.2), out * self.random(0.7, 1.3), (0.09, 0.18), (1.3, 2.), 0.15)
				}
				// 体のまわりで瞬く。
				Burst::Sparkles => (place(x * 1.1, y * 2. - 1.4, z), Vec3::Y * 0.06, (0.14, 0.36), (0.6, 1.1), 1.2),
				// 頭より上から降る。
				Burst::Confetti => (
					place(x * 1.6, 0.9 + y * 0.9, z),
					Vec3::Y * -self.random(0.6, 1.1),
					(0.05, 0.085),
					(2.6, 3.6),
					0.5,
				),
			};
			let color = match kind {
				Burst::Confetti => {
					const PAPER: [[f32; 3]; 6] = [
						[1., 0.1, 0.2],
						[1., 0.5, 0.02],
						[1., 0.85, 0.05],
						[0.1, 0.75, 0.25],
						[0.05, 0.45, 1.],
						[0.75, 0.2, 0.9],
					];
					PAPER[(self.random(0., 6.) as usize).min(5)]
				}
				_ => [self.random(0.82, 1.); 3],
			};
			let speck = Speck {
				kind,
				at,
				speed: speed * u,
				size: self.random(size.0, size.1) * u,
				color,
				turn: if kind == Burst::Hearts { self.random(-0.35, 0.35) } else { angle },
				spin: if kind == Burst::Stars {
					self.random(-3., 3.)
				} else {
					self.random(-7., 7.)
				},
				phase: self.random(0., TAU),
				age: -self.random(0., wait),
				life: self.random(life.0, life.1),
				unit: u,
			};
			self.specks.push(speck);
		}
	}

	pub fn step(&mut self, seconds: f32) {
		for s in &mut self.specks {
			s.age += seconds;
			if s.age <= 0. {
				continue;
			}
			match s.kind {
				Burst::Stars => s.speed.y -= 2.2 * s.unit * seconds,
				Burst::Confetti => s.at.x += (s.age * 2.6 + s.phase).sin() * 0.35 * s.unit * seconds,
				Burst::Hearts => s.at.x += (s.age * 3. + s.phase).sin() * 0.16 * s.unit * seconds,
				Burst::Sparkles => {}
			}
			s.at += s.speed * seconds;
			if matches!(s.kind, Burst::Stars) {
				s.turn += s.spin * seconds;
			}
		}
		self.specks.retain(|s| s.age < s.life);
	}

	pub fn cards(&self) -> impl Iterator<Item = Card> {
		self.specks.iter().filter(|s| s.age > 0.).map(|s| {
			let t = s.age / s.life;
			// 弾むように現れ、終わりに薄くなる。
			let pop = (s.age / 0.18).min(1.);
			let pop = pop * (2. - pop) * (1. + 0.25 * (pop * PI).sin());
			let fade = ((1. - t) / 0.3).min(1.);
			let half = s.size / 2.;
			let (width, height, turn, alpha) = match s.kind {
				Burst::Sparkles => {
					let shine = (t * PI).sin();
					(half * shine, half * shine, 0., 1.)
				}
				// 紙がひるがえると、細く見える。
				Burst::Confetti => (
					half,
					half * 1.5 * (s.age * s.spin + s.phase).cos(),
					s.turn + s.age * s.spin * 0.2,
					fade,
				),
				Burst::Hearts => (half * pop, half * pop, s.turn + (s.age * 3. + s.phase).sin() * 0.15, fade),
				Burst::Stars => (half * pop, half * pop, s.turn, fade),
			};
			let axis = Vec2::from_angle(turn);
			let [r, g, b] = s.color;
			Card {
				kind: s.kind,
				at: s.at,
				across: axis * width,
				up: axis.perp() * height,
				color: [r, g, b, alpha],
			}
		})
	}
}

impl Burst {
	/// 粒の絵。どんな背景でも見えるよう、白い縁を付ける。
	pub(super) fn picture(self) -> (u32, Vec<u8>) {
		const SIDE: u32 = 128;
		const RIM: f32 = 0.09;
		let mut out = Vec::with_capacity((SIDE * SIDE * 4) as usize);
		let edge = 1.5 * 2. / SIDE as f32;
		let inside = |d: f32| (0.5 - d / edge).clamp(0., 1.);
		for y in 0..SIDE {
			for x in 0..SIDE {
				let p = Vec2::new(x as f32 + 0.5, SIDE as f32 - y as f32 - 0.5) / SIDE as f32 * 2. - 1.;
				let shine = (0.5 + p.y * 0.5).clamp(0., 1.);
				let (d, low, high) = match self {
					Self::Hearts => (heart(p), [226., 20., 92.], [255., 92., 150.]),
					Self::Stars => (star(p), [255., 176., 0.], [255., 222., 60.]),
					Self::Sparkles => (glint(p), [255., 214., 110.], [255., 240., 170.]),
					Self::Confetti => ((p.x.abs() - 0.94).max(p.y.abs() - 0.94), [255.; 3], [255.; 3]),
				};
				let fill = if self == Self::Confetti { 1. } else { inside(d + RIM) };
				for i in 0..3 {
					let tone = low[i] + (high[i] - low[i]) * shine;
					out.push((255. + (tone - 255.) * fill).round() as u8);
				}
				out.push((inside(d) * 255.).round() as u8);
			}
		}
		(SIDE, out)
	}
}

/// 縁までの距離。内側が負。
fn heart(p: Vec2) -> f32 {
	let p = Vec2::new(p.x.abs(), p.y + 0.86) / 1.62;
	let d = if p.x + p.y > 1. {
		p.distance(Vec2::new(0.25, 0.75)) - std::f32::consts::SQRT_2 / 4.
	} else {
		let to = p - Vec2::splat(0.5 * (p.x + p.y).max(0.));
		p.distance(Vec2::Y).min(to.length()) * (p.x - p.y).signum()
	};
	d * 1.62
}

fn star(p: Vec2) -> f32 {
	const OUT: f32 = 0.96;
	const IN: f32 = 0.46;
	let step = TAU / 5.;
	let a = (p.x.atan2(p.y) + step / 2.).rem_euclid(step) - step / 2.;
	let q = Vec2::new(a.sin().abs(), a.cos()) * p.length();
	let (tip, dent) = (Vec2::new(0., OUT), Vec2::from_angle(PI / 2. - step / 2.) * IN);
	let along = dent - tip;
	let near = tip + along * ((q - tip).dot(along) / along.length_squared()).clamp(0., 1.);
	// 中心は、縁の線から見て右にある。
	q.distance(near) * if along.perp_dot(q - tip) < 0. { -1. } else { 1. }
}

/// 4つの先を持つ、きらめき。
fn glint(p: Vec2) -> f32 {
	let q = p.abs();
	(q.x.sqrt() + q.y.sqrt() - 0.98) * 0.55
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_burst_starts_near_the_avatar_and_ends() {
		for (_, kind) in BURSTS {
			for unit in [0.12, 0.6] {
				let mut b = Bursts::default();
				let head = Vec3::new(3., unit * 2.5, -1.);
				b.add(kind, Spot { head, unit }, Vec3::NEG_Z);
				let mut most = 0;
				for _ in 0..300 {
					b.step(1. / 60.);
					for card in b.cards() {
						assert!(card.at.distance(head) < unit * 6., "{kind:?} {:?}", card.at);
						assert!(card.across.length() < unit * 0.2 && (0. ..=1.).contains(&card.color[3]));
					}
					most = most.max(b.cards().count());
				}
				assert!(most > 5, "{kind:?} {most}");
				assert!(b.is_empty(), "{kind:?}");
			}
		}
	}

	#[test]
	fn pressing_again_and_again_does_not_pile_up() {
		let mut b = Bursts::default();
		for _ in 0..100 {
			b.add(Burst::Confetti, Spot { head: Vec3::Y, unit: 0.6 }, Vec3::Z);
		}
		assert_eq!(b.specks.len(), MOST);
	}

	#[test]
	fn pictures_are_filled_in_the_middle_and_clear_at_the_corners() {
		for (name, kind) in BURSTS {
			let (side, data) = kind.picture();
			let alpha = |x: u32, y: u32| data[((y * side + x) * 4 + 3) as usize];
			assert_eq!(alpha(side / 2, side / 2), 255, "{name}");
			assert_eq!([alpha(0, 0), alpha(side - 1, 0), alpha(0, side - 1)], [0; 3], "{name}");
			let filled = data.chunks(4).filter(|p| p[3] > 127).count() as f32 / (side * side) as f32;
			assert!((0.1..0.95).contains(&filled), "{name} {filled}");
		}
	}
}
