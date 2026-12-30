//! 本物のキーボード・マウス・ゲームパッドの動きを、アバターの手元の仮の機器と手に映す。
//!
//! 打った文字は残さない。読み取った所でどのキーを光らせるかに変え、放すまでだけ覚える。
//! 位置は体を基準にし (+X は本人の左、+Y は上、+Z は前、原点は両肩の間)、長さは腕が 52 cm の人の m で持つ。

use glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use std::{
	hash::{BuildHasher, Hasher},
	time::Instant,
};
use un_avatar_core::{InputDevices as Config, PointerShape};
use winit::keyboard::KeyCode;

/// 基準にする腕の長さ (m)。
pub(super) const ARM: f32 = 0.52;
const PITCH: f32 = 0.019;
/// 離したことが届かなかったキーを、離したことにするまでの秒。
const FORGET: f32 = 10.;
/// ためしの動きの秒。
const TRIAL: f32 = 12.;

#[rustfmt::skip]
const ROWS: [&[(KeyCode, f32)]; 5] = {
	use KeyCode::*;
	[
		&[(Backquote, 1.), (Digit1, 1.), (Digit2, 1.), (Digit3, 1.), (Digit4, 1.), (Digit5, 1.), (Digit6, 1.), (Digit7, 1.), (Digit8, 1.), (Digit9, 1.), (Digit0, 1.), (Minus, 1.), (Equal, 1.), (Backspace, 2.)],
		&[(Tab, 1.5), (KeyQ, 1.), (KeyW, 1.), (KeyE, 1.), (KeyR, 1.), (KeyT, 1.), (KeyY, 1.), (KeyU, 1.), (KeyI, 1.), (KeyO, 1.), (KeyP, 1.), (BracketLeft, 1.), (BracketRight, 1.), (Backslash, 1.5)],
		&[(CapsLock, 1.75), (KeyA, 1.), (KeyS, 1.), (KeyD, 1.), (KeyF, 1.), (KeyG, 1.), (KeyH, 1.), (KeyJ, 1.), (KeyK, 1.), (KeyL, 1.), (Semicolon, 1.), (Quote, 1.), (Enter, 2.25)],
		&[(ShiftLeft, 2.25), (KeyZ, 1.), (KeyX, 1.), (KeyC, 1.), (KeyV, 1.), (KeyB, 1.), (KeyN, 1.), (KeyM, 1.), (Comma, 1.), (Period, 1.), (Slash, 1.), (ShiftRight, 2.75)],
		&[(ControlLeft, 1.25), (SuperLeft, 1.25), (AltLeft, 1.25), (Space, 6.25), (AltRight, 1.25), (SuperRight, 1.25), (ContextMenu, 1.25), (ControlRight, 1.25)],
	]
};
const KEYS: usize = 14 + 14 + 13 + 12 + 8;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
	code: KeyCode,
	/// 左奥からの中心 (キー1つ分を1とする)。
	at: Vec2,
	width: f32,
	/// 0 が本人の左手。
	hand: usize,
	/// 0 が人差し指、3 が小指。
	finger: usize,
	/// 混ぜる時に選ぶ、文字と数字のキーか。
	plain: bool,
}

fn keys() -> [Key; KEYS] {
	let mut out = [Key {
		code: KeyCode::Space,
		at: Vec2::ZERO,
		width: 1.,
		hand: 0,
		finger: 0,
		plain: false,
	}; KEYS];
	let mut i = 0;
	for (row, list) in ROWS.iter().enumerate() {
		let mut x = 0.;
		for (n, &(code, width)) in list.iter().enumerate() {
			let (hand, finger) = match (row, n) {
				(4, _) => (usize::from(n > 3), if code == KeyCode::Space { 0 } else { 3 }),
				(_, 0 | 1) => (0, 3),
				(_, 2) => (0, 2),
				(_, 3) => (0, 1),
				(_, 4 | 5) => (0, 0),
				(_, 6 | 7) => (1, 0),
				(_, 8) => (1, 1),
				(_, 9) => (1, 2),
				_ => (1, 3),
			};
			out[i] = Key {
				code,
				at: Vec2::new(x + width / 2., row as f32),
				width,
				hand,
				finger,
				plain: row < 4 && (1..=10).contains(&n),
			};
			x += width;
			i += 1;
		}
	}
	out
}

/// 手元の板に無いキーは、近い所の物にする。
fn on_board(code: KeyCode) -> KeyCode {
	use KeyCode::*;
	match code {
		Escape | IntlBackslash => Backquote,
		F1 | Numpad1 => Digit1,
		F2 | Numpad2 => Digit2,
		F3 | Numpad3 => Digit3,
		F4 | Numpad4 => Digit4,
		F5 | Numpad5 => Digit5,
		F6 | Numpad6 => Digit6,
		F7 | Numpad7 => Digit7,
		F8 | Numpad8 => Digit8,
		F9 | Numpad9 => Digit9,
		F10 | Numpad0 => Digit0,
		F11 | NumpadSubtract => Minus,
		F12 | NumpadAdd | IntlYen => Equal,
		Delete | Insert | Home | NumLock => Backspace,
		End | PageUp | PageDown | NumpadMultiply | NumpadDivide => Backslash,
		NumpadEnter => Enter,
		IntlRo | ArrowUp | NumpadDecimal => ShiftRight,
		ArrowLeft => SuperRight,
		ArrowDown => ContextMenu,
		ArrowRight => ControlRight,
		NonConvert | Lang2 => AltLeft,
		Convert | KanaMode | Lang1 => AltRight,
		_ => code,
	}
}

/// 手を持っていく先。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reach {
	pub at: Vec3,
	pub grip: Grip,
	/// 人差し指から小指までの曲げ (度)。
	pub curls: [[f32; 3]; 4],
	/// 親指の先を向ける所。
	pub thumb: Option<Vec3>,
	pub pad: bool,
	/// 手を、見る人の側へ傾ける角 (ラジアン)。
	pub lean: f32,
}

/// `Reach::at` に合わせる、手の場所。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grip {
	Tip(usize),
	Palm,
}

/// ゲームパッドの今。左右の棒は右と上が正。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Pad {
	pub sticks: [Vec2; 2],
	pub triggers: [f32; 2],
	/// A・B・X・Y、上・下・左・右、L・R、棒の押し込み左・右、戻る・始める。
	pub buttons: [bool; 14],
}

impl Pad {
	fn used(&self, was: &Self) -> bool {
		self.buttons != was.buttons || self.sticks.iter().chain([&Vec2::from(self.triggers)]).any(|v| v.length() > 0.3)
	}
}

#[derive(Default)]
struct Mouse {
	at: Vec2,
	goal: Vec2,
	held: [bool; 3],
	press: [f32; 3],
	wheel: f32,
	turned: f32,
	/// トラックボールの玉。これから転がす長さ、今の向き、転がした長さ (右と手前が正)。
	roll: Vec2,
	ball: Quat,
	rolled: Vec2,
}

pub(crate) struct Devices {
	config: Config,
	paused: bool,
	keys: [Key; KEYS],
	/// 押している本物のキーと、光らせているキー。
	held: Vec<(KeyCode, usize, f32)>,
	press: [f32; KEYS],
	/// それぞれの手が最後に押したキーと、その時。
	last: [Option<(usize, f32)>; 2],
	mouse: Mouse,
	mouse_at: f32,
	pad: Pad,
	pad_at: f32,
	desk_at: f32,
	/// 机の物とゲームパッドの、見えている度合い。
	shown: [f32; 2],
	trial: Option<(f32, f32)>,
	start: Instant,
	clock: f32,
	chance: u64,
	reader: reader::Reader,
}

impl Default for Devices {
	fn default() -> Self {
		Self {
			config: Default::default(),
			paused: false,
			keys: keys(),
			held: Vec::new(),
			press: [0.; KEYS],
			last: [None; 2],
			mouse: Default::default(),
			mouse_at: -9.,
			pad: Default::default(),
			pad_at: -9.,
			desk_at: -9.,
			shown: [0.; 2],
			trial: None,
			start: Instant::now(),
			clock: 0.,
			chance: std::hash::RandomState::new().build_hasher().finish() | 1,
			reader: Default::default(),
		}
	}
}

impl Devices {
	pub fn configure(&mut self, config: Config) {
		if config.shuffle != self.config.shuffle || !config.keyboard {
			self.let_go();
		}
		if !config.any() {
			self.trial = None;
		}
		self.config = config;
	}

	/// 打つのを映すのを止める。機器と手はそのまま残す。
	pub fn pause(&mut self) -> bool {
		self.paused = !self.paused;
		self.let_go();
		self.paused
	}

	fn let_go(&mut self) {
		self.held.clear();
		self.mouse.held = [false; 3];
		self.last = [None; 2];
	}

	/// 本物のキーボードとマウスを読む必要があるか。
	pub fn paused_when_configured(&self) -> Option<bool> {
		self.config.any().then_some(self.paused)
	}
	pub fn listens(&self) -> bool {
		!self.paused && (self.config.keyboard || self.config.mouse)
	}

	pub fn over_camera(&self) -> bool {
		self.config.over_camera
	}

	/// 本物には触らず、使っている様子をしばらく見せる。
	pub fn try_out(&mut self) {
		self.trial = self.config.any().then_some((self.clock, self.clock));
	}

	/// 描くか、手を動かす物があるか。
	pub fn active(&self) -> bool {
		self.config.any() || self.shown.iter().any(|v| *v > 0.)
	}

	fn roll(&mut self, below: usize) -> usize {
		self.chance ^= self.chance << 13;
		self.chance ^= self.chance >> 7;
		self.chance ^= self.chance << 17;
		(self.chance >> 16) as usize % below.max(1)
	}

	pub fn key(&mut self, code: KeyCode, down: bool) {
		if self.paused || !self.config.keyboard {
			return;
		}
		let found = self.held.iter().position(|(held, ..)| *held == code);
		if !down {
			if let Some(i) = found {
				self.held.swap_remove(i);
			}
			return;
		}
		if let Some(i) = found {
			self.held[i].2 = self.clock;
			return;
		}
		let shown = if self.config.shuffle {
			let busy = self.on_mouse();
			let free: Vec<usize> = (0..KEYS)
				.filter(|i| self.keys[*i].plain && !(busy && self.keys[*i].hand == 1) && self.held.iter().all(|(_, held, _)| held != i))
				.collect();
			if free.is_empty() {
				return;
			}
			free[self.roll(free.len())]
		} else {
			let code = on_board(code);
			let Some(i) = self.keys.iter().position(|k| k.code == code) else {
				return;
			};
			i
		};
		self.held.push((code, shown, self.clock));
		// 速い打ちでも、押した所が必ず見えるようにする。
		self.press[shown] = self.press[shown].max(0.6);
		let hand = if self.keys[shown].code == KeyCode::Space && !self.on_mouse() {
			1
		} else {
			self.keys[shown].hand
		};
		self.last[hand] = Some((shown, self.clock));
		self.desk_at = self.clock;
	}

	pub fn mouse_moved(&mut self, delta: (f64, f64)) {
		if self.paused || !self.config.mouse {
			return;
		}
		let delta = Vec2::new(delta.0 as f32, delta.1 as f32).clamp_length_max(400.);
		if delta.is_finite() {
			if self.trackball() {
				self.mouse.roll = (self.mouse.roll + delta * 0.00006).clamp_length_max(0.06);
			} else {
				self.mouse.goal = (self.mouse.goal + delta * 0.00004).clamp(Vec2::new(-0.045, -0.03), Vec2::new(0.045, 0.03));
			}
			self.touch_mouse();
		}
	}

	pub fn mouse_button(&mut self, button: u32, down: bool) {
		// winit の番号: 1 が左、2 が中、3 が右。
		let slot = match button {
			0 | 1 => 0,
			3 => 1,
			2 => 2,
			_ => return,
		};
		if !self.paused && self.config.mouse {
			self.mouse.held[slot] = down;
			if down {
				self.mouse.press[slot] = self.mouse.press[slot].max(0.6);
			}
			self.touch_mouse();
		}
	}

	pub fn wheel(&mut self, turns: f32) {
		if !self.paused && self.config.mouse && turns.is_finite() {
			self.mouse.wheel += turns.clamp(-3., 3.);
			self.touch_mouse();
		}
	}

	fn touch_mouse(&mut self) {
		self.mouse_at = self.clock;
		self.desk_at = self.clock;
	}

	fn trackball(&self) -> bool {
		self.config.pointer == PointerShape::Trackball
	}

	/// 本人の右手がマウスにあるか。
	fn on_mouse(&self) -> bool {
		self.config.mouse && (!self.config.keyboard || self.last[1].is_none_or(|(_, at)| self.mouse_at >= at || self.clock - at > 1.5))
	}

	fn wants_pad(&self) -> bool {
		self.config.gamepad && (!(self.config.keyboard || self.config.mouse) || self.pad_at > self.desk_at)
	}

	pub fn step(&mut self, now: Instant) {
		let clock = now.duration_since(self.start).as_secs_f32();
		let dt = (clock - self.clock).clamp(0., 0.1);
		self.clock = clock;
		if self.config.gamepad && !self.paused && self.trial.is_none() {
			let pad = self.reader.read(clock).unwrap_or_default();
			self.take_pad(pad);
		}
		self.trial_step();
		self.held.retain(|(.., at)| clock - at < FORGET);
		let near = |speed: f32| 1. - (-dt * speed).exp();
		for (i, press) in self.press.iter_mut().enumerate() {
			let goal = if self.held.iter().any(|(_, k, _)| *k == i) { 1. } else { 0. };
			*press += (goal - *press) * near(if goal > *press { 60. } else { 18. });
		}
		let mouse = &mut self.mouse;
		for (press, held) in mouse.press.iter_mut().zip(mouse.held) {
			*press += (f32::from(u8::from(held)) - *press) * near(25.);
		}
		mouse.at += (mouse.goal - mouse.at) * near(22.);
		mouse.goal *= (-dt * 0.8).exp();
		let turn = mouse.wheel * near(12.);
		mouse.wheel -= turn;
		mouse.turned = (mouse.turned + turn) % 1000.;
		let roll = mouse.roll * near(20.);
		mouse.roll -= roll;
		mouse.rolled = (mouse.rolled + roll) % 1000.;
		// 玉の上の面が、指の動く方へ進む。本人の右は -X、手前は -Z。
		let way = Vec3::new(-roll.x, 0., -roll.y);
		mouse.ball = (Quat::from_scaled_axis(Vec3::Y.cross(way) / BALL) * mouse.ball).normalize();
		let pad = self.wants_pad();
		let goals = [(self.config.keyboard || self.config.mouse) && !pad, pad];
		for (shown, goal) in self.shown.iter_mut().zip(goals) {
			let step = dt / 0.25;
			*shown = if goal { (*shown + step).min(1.) } else { (*shown - step).max(0.) };
		}
	}

	fn take_pad(&mut self, pad: Pad) {
		if pad.used(&self.pad) {
			self.pad_at = self.clock;
		}
		self.pad = pad;
	}

	fn trial_step(&mut self) {
		let Some((from, next)) = self.trial else { return };
		let t = self.clock - from;
		let kinds: Vec<u8> = [self.config.keyboard, self.config.mouse, self.config.gamepad]
			.iter()
			.zip(0..)
			.filter(|(on, _)| **on)
			.map(|(_, i)| i)
			.collect();
		if t >= TRIAL || kinds.is_empty() {
			self.trial = None;
			self.let_go();
			self.pad = Default::default();
			return;
		}
		let paused = std::mem::take(&mut self.paused);
		match kinds[((t / TRIAL * kinds.len() as f32) as usize).min(kinds.len() - 1)] {
			0 if self.clock >= next => {
				self.held.clear();
				let i = self.roll(KEYS);
				self.key(self.keys[i].code, true);
				self.trial = Some((from, self.clock + 0.09 + self.roll(12) as f32 * 0.01));
			}
			0 => {}
			1 => {
				self.held.clear();
				if self.trackball() {
					self.mouse.roll = Vec2::new((t * 1.9).sin(), (t * 3.1).cos()) * 0.006;
				} else {
					self.mouse.goal = Vec2::new((t * 2.6).sin() * 0.04, (t * 3.7).cos() * 0.024);
				}
				self.mouse.held = [t % 1.1 < 0.15, t % 2.3 > 2.1, false];
				self.touch_mouse();
			}
			_ => {
				let turn = |speed: f32| Vec2::new((t * speed).cos(), (t * speed).sin());
				let mut buttons = [false; 14];
				buttons[(t * 2.5) as usize % 4] = t * 2.5 % 1. < 0.4;
				self.take_pad(Pad {
					sticks: [turn(3.1), turn(-2.3) * 0.8],
					triggers: [0., (t * 4.).sin().max(0.)],
					buttons,
				});
			}
		}
		self.paused = paused;
	}

	fn tilt(&self) -> f32 {
		if self.config.tilt.is_finite() {
			self.config.tilt.clamp(0., 45.).to_radians()
		} else {
			0.
		}
	}

	/// 机の面。傾きの軸は、手首の少し先に置く。
	fn desk(&self) -> Mat4 {
		Mat4::from_rotation_translation(Quat::from_rotation_x(self.tilt()), Vec3::new(0., -0.27, 0.40))
	}

	fn board(&self) -> Mat4 {
		self.desk() * Mat4::from_translation(Vec3::new(if self.config.mouse { 0.055 } else { 0. }, 0., 0.03))
	}

	fn key_top(key: &Key) -> Vec3 {
		Vec3::new((7.5 - key.at.x) * PITCH, 0., (2. - key.at.y) * PITCH)
	}

	fn mouse_place(&self) -> Mat4 {
		let at = if self.trackball() { Vec2::ZERO } else { self.mouse.at };
		self.mat() * Mat4::from_translation(Vec3::new(-at.x, 0.004, -at.y))
	}

	fn mat(&self) -> Mat4 {
		self.desk() * Mat4::from_translation(Vec3::new(if self.config.keyboard { -0.19 } else { -0.15 }, -0.018, 0.01))
	}

	fn pad_place(&self) -> Mat4 {
		let lean = self.pad.sticks[0].x * 0.03;
		Mat4::from_rotation_translation(
			Quat::from_euler(glam::EulerRot::ZXY, lean, (-28f32).to_radians(), 0.),
			Vec3::new(0., -0.22, 0.30),
		)
	}

	/// 本人の左手・右手の行き先。`None` の手は、選んだ形で休む。
	pub(super) fn reach(&self) -> [Option<Reach>; 2] {
		if !self.config.any() {
			return [None; 2];
		}
		if self.wants_pad() {
			let place = self.pad_place();
			return [0, 1].map(|hand| {
				let s = if hand == 0 { 1. } else { -1. };
				let stick = PAD_STICKS[hand];
				let mut thumb = Vec3::new(stick.x, 0.022, stick.y) + self.stick_lean(hand) * 0.006;
				if let Some(i) = (0..8).filter(|i| usize::from(*i < 4) == hand).find(|i| self.pad.buttons[*i]) {
					thumb = pad_button(i) + Vec3::Y * 0.004;
				}
				let pull = self.pad.triggers[hand].max(f32::from(u8::from(self.pad.buttons[8 + hand])) * 0.5);
				Some(Reach {
					at: place.transform_point3(Vec3::new(s * 0.062, -0.004, -0.02)),
					grip: Grip::Palm,
					curls: [
						[30. + pull * 10., 38. + pull * 22., 18.],
						[52., 60., 30.],
						[55., 62., 30.],
						[55., 60., 30.],
					],
					thumb: Some(place.transform_point3(thumb)),
					pad: true,
					lean: 0.,
				})
			});
		}
		[0, 1].map(|hand| {
			if hand == 1 && self.on_mouse() {
				let [left, right, middle] = self.mouse.press;
				let spin = (self.mouse.wheel * 8.).clamp(-8., 8.);
				if self.trackball() {
					// 指は玉の上を行き来する。中指は少し遅れて付いて来る。
					let stroke = (self.mouse.rolled / 0.011).map(f32::sin);
					let late = (self.mouse.rolled.y / 0.011 - 0.7).sin();
					let top = Vec3::new(0.007 - stroke.x * 0.004, 1., 0.006 - stroke.y * 0.007);
					let on = BALL_AT + Vec3::new(top.x, (BALL * BALL - top.x * top.x - top.z * top.z).sqrt() + 0.003, top.z);
					let place = self.mouse_place();
					let press = |at: Vec3, down: f32| at + Vec3::X * (0.006 - down * 0.003);
					let thumb = if middle > 0.1 || self.mouse.wheel.abs() > 0.05 {
						press(THUMB_WHEEL, middle) + Vec3::Z * (self.mouse.turned * 3.).sin() * 0.004
					} else if right > left {
						press(THUMB_KEYS[1], right)
					} else {
						press(THUMB_KEYS[0], left)
					};
					return Some(Reach {
						at: place.transform_point3(on),
						grip: Grip::Tip(0),
						curls: [
							[16. + stroke.y * 4., 30. + stroke.y * 5., 16.],
							[17. + late * 4., 33. + late * 5., 18.],
							[26., 30., 16.],
							[30., 32., 16.],
						],
						thumb: Some(place.transform_point3(thumb)),
						pad: false,
						// 手のひらを台の背に預けるぶん、手首を下げる。
						lean: self.tilt() - 0.3,
					});
				}
				return Some(Reach {
					at: self.mouse_place().transform_point3(Vec3::new(0., 0.036, -0.018)),
					grip: Grip::Palm,
					curls: [
						[6. + left * 9. + middle * 6. + spin, 14. + left * 5., 8.],
						[6. + right * 9., 15. + right * 5., 8.],
						[14., 24., 12.],
						[18., 28., 14.],
					],
					thumb: None,
					pad: false,
					lean: self.tilt(),
				});
			}
			if !self.config.keyboard {
				return None;
			}
			let hit = self.last[hand].filter(|(_, at)| self.clock - at < 0.9).map(|(i, _)| i);
			let home = self.keys.iter().position(|k| k.code == [KeyCode::KeyF, KeyCode::KeyJ][hand]);
			let wide = |i: usize| self.keys[i].code == KeyCode::Space;
			// 空白のキーは親指で打つ。手は定位置のまま、少し沈める。
			let goal = hit.filter(|i| !wide(*i)).or(home)?;
			let dip = hit.filter(|i| wide(*i)).map_or(0., |i| self.press[i] * 0.006);
			let key = &self.keys[goal];
			let mut curls = [[24., 34., 18.]; 4];
			for (i, k) in self.keys.iter().enumerate().filter(|(i, k)| k.hand == hand && !wide(*i)) {
				let down = self.press[i];
				curls[k.finger][0] = f32::max(curls[k.finger][0], 24. + down * 13.);
			}
			let at = Self::key_top(key) + Vec3::Y * (0.004 - self.press[goal] * 0.004 - dip);
			Some(Reach {
				at: self.board().transform_point3(at),
				grip: Grip::Tip(key.finger),
				curls,
				thumb: None,
				pad: false,
				lean: self.tilt(),
			})
		})
	}

	fn stick_lean(&self, hand: usize) -> Vec3 {
		// パッドの右は本人の右、つまり -X。
		Vec3::new(-self.pad.sticks[hand].x, 0., self.pad.sticks[hand].y)
	}

	/// 今の形を、体から世界への変換 `place` で置いて `out` に足す。
	pub(super) fn draw(&self, place: Mat4, out: &mut Vec<Vertex>) {
		let [desk, pad] = self.shown.map(|v| v * self.config.opacity.clamp(0.05, 1.));
		if desk > 0. && self.config.keyboard {
			let m = place * self.board();
			let width = 7.5 * PITCH + 0.006;
			block(
				out,
				m,
				Vec3::new(0., -0.013, 0.),
				Vec3::new(width, 0.007, 2.5 * PITCH + 0.006),
				0.003,
				tint(CASE, desk),
			);
			for (key, press) in self.keys.iter().zip(self.press) {
				let half = Vec3::new(key.width * PITCH / 2. - 0.0012, 0.004, PITCH / 2. - 0.0012);
				let at = Self::key_top(key) - Vec3::Y * (0.004 + press * 0.004);
				let base = if key.plain { CAP } else { SIDE };
				block(out, m, at, half, 0.0022, tint(mix(base, LIT, press), desk));
			}
		}
		if desk > 0. && self.config.mouse && self.trackball() {
			self.draw_trackball(place * self.mouse_place(), desk, out);
		} else if desk > 0. && self.config.mouse {
			let m = place * self.mouse_place();
			let mat = place * self.mat();
			block(out, mat, Vec3::ZERO, Vec3::new(0.085, 0.0015, 0.07), 0.001, tint(CASE, desk));
			let [left, right, middle] = self.mouse.press;
			blob(out, m, Vec3::ZERO, Vec3::new(0.031, 0.036, 0.055), true, |p| {
				let color = if p.z > 0.012 && p.y > 0.004 {
					mix(CAP, LIT, if p.x > 0. { left } else { right })
				} else {
					CAP
				};
				tint(color, desk)
			});
			let spin = Mat4::from_translation(Vec3::new(0., 0.026, 0.032)) * Mat4::from_rotation_x(self.mouse.turned * 0.5);
			for turn in 0..3 {
				let m = m * spin * Mat4::from_rotation_x(turn as f32 * std::f32::consts::FRAC_PI_3);
				block(
					out,
					m,
					Vec3::ZERO,
					Vec3::new(0.0032, 0.0085, 0.0048),
					0.0004,
					tint(mix(CASE, LIT, middle), desk),
				);
			}
		}
		if pad > 0. {
			let m = place * self.pad_place();
			let shell = |_: Vec3| tint(CAP, pad);
			blob(out, m, Vec3::ZERO, Vec3::new(0.07, 0.019, 0.036), false, shell);
			for s in [1., -1.] {
				let grip = m * Mat4::from_rotation_translation(Quat::from_rotation_y(s * -0.35), Vec3::new(s * 0.058, -0.006, -0.026));
				blob(out, grip, Vec3::ZERO, Vec3::new(0.021, 0.019, 0.05), false, shell);
			}
			for hand in 0..2 {
				let s = if hand == 0 { 1. } else { -1. };
				let at = PAD_STICKS[hand];
				let lean = self.stick_lean(hand);
				let click = f32::from(u8::from(self.pad.buttons[10 + hand]));
				let turn = Quat::from_rotation_arc(Vec3::Y, (Vec3::Y + lean * 0.4).normalize());
				let stick = m * Mat4::from_rotation_translation(turn, Vec3::new(at.x, 0.014, at.y));
				blob(out, stick, Vec3::Y * 0.008, Vec3::new(0.0095, 0.004, 0.0095), false, |_| {
					tint(mix(CASE, LIT, lean.length().min(1.).max(click)), pad)
				});
				let pull = self.pad.triggers[hand];
				let shoulder = f32::from(u8::from(self.pad.buttons[8 + hand]));
				blob(
					out,
					m,
					Vec3::new(s * 0.044, 0.007, 0.029 - shoulder * 0.002),
					Vec3::new(0.018, 0.005, 0.009),
					false,
					|_| tint(mix(SIDE, LIT, shoulder), pad),
				);
				blob(
					out,
					m,
					Vec3::new(s * 0.044, -0.005, 0.030 - pull * 0.005),
					Vec3::new(0.014, 0.007, 0.011),
					false,
					|_| tint(mix(SIDE, LIT, pull), pad),
				);
			}
			for (i, down) in self.pad.buttons[..8].iter().enumerate() {
				let down = f32::from(u8::from(*down));
				blob(
					out,
					m,
					pad_button(i) - Vec3::Y * down * 0.002,
					Vec3::new(0.0052, 0.004, 0.0052),
					false,
					|_| tint(mix(CASE, LIT, down), pad),
				);
			}
			for (i, x) in [(12, 0.012), (13, -0.012)] {
				let down = f32::from(u8::from(self.pad.buttons[i]));
				blob(out, m, Vec3::new(x, 0.018, 0.012), Vec3::new(0.0042, 0.003, 0.003), false, |_| {
					tint(mix(CASE, LIT, down), pad)
				});
			}
		}
	}
}

impl Devices {
	fn draw_trackball(&self, m: Mat4, desk: f32, out: &mut Vec<Vertex>) {
		let [left, right, middle] = self.mouse.press;
		// 親指の側が高く、小指と指先の側へ下がる。親指の所はくぼませる。
		let warp = |p: Vec3| {
			let near = (-((p.z + 0.002) / 0.034).powi(2)).exp();
			let x = if p.x > 0. { p.x * (1. - 0.2 * near) } else { p.x };
			let y = p.y * (1. + 0.24 * p.x / SHELL.x) * (1. - 0.28 * (p.z / SHELL.z).max(0.));
			Vec3::new(x, y, p.z)
		};
		blob_warped(out, m, Vec3::ZERO, SHELL, true, [36, 16], warp, |_| tint(CAP, desk));
		blob(
			out,
			m,
			BALL_AT - Vec3::Y * 0.003,
			Vec3::new(BALL + 0.0035, 0.0065, BALL + 0.0035),
			false,
			|_| tint(CASE, desk),
		);
		sphere(out, m * Mat4::from_rotation_translation(self.mouse.ball, BALL_AT), BALL, |speck| {
			tint(if speck { SPECK } else { BALL_RED }, desk)
		});
		for (at, down) in THUMB_KEYS.into_iter().zip([left, right]) {
			blob(out, m, at - Vec3::X * down * 0.002, Vec3::new(0.0055, 0.0095, 0.012), false, |_| {
				tint(mix(SIDE, LIT, down), desk)
			});
		}
		for z in [0.034, 0.010] {
			blob(out, m, Vec3::new(-0.036, 0.018, z), Vec3::new(0.007, 0.006, 0.010), false, |_| {
				tint(SIDE, desk)
			});
		}
		let spin = m * Mat4::from_translation(THUMB_WHEEL) * Mat4::from_rotation_y(self.mouse.turned * 0.5);
		for turn in 0..3 {
			let m = spin * Mat4::from_rotation_y(turn as f32 * std::f32::consts::FRAC_PI_3);
			block(
				out,
				m,
				Vec3::ZERO,
				Vec3::new(0.0075, 0.0028, 0.0043),
				0.0004,
				tint(mix(CASE, LIT, middle), desk),
			);
		}
	}
}

/// トラックボールの本体の半分の大きさ、玉の半径と場所、親指のボタン (左・右) とホイールの場所。
const SHELL: Vec3 = Vec3::new(0.046, 0.044, 0.080);
const BALL: f32 = 0.0235;
const BALL_AT: Vec3 = Vec3::new(-0.004, 0.032, 0.036);
const THUMB_KEYS: [Vec3; 2] = [Vec3::new(0.035, 0.024, 0.020), Vec3::new(0.034, 0.026, -0.026)];
const THUMB_WHEEL: Vec3 = Vec3::new(0.033, 0.029, -0.003);

const PAD_STICKS: [Vec2; 2] = [Vec2::new(0.044, 0.012), Vec2::new(-0.024, -0.012)];

/// 右のボタン4つ (下・右・左・上) と、左の十字 (上・下・左・右)。
fn pad_button(i: usize) -> Vec3 {
	let (middle, way) = if i < 4 {
		(Vec2::new(-0.046, 0.012), [(0., -1.), (-1., 0.), (1., 0.), (0., 1.)][i])
	} else {
		(Vec2::new(0.024, -0.012), [(0., 1.), (0., -1.), (1., 0.), (-1., 0.)][i - 4])
	};
	let at = middle + Vec2::from(way) * 0.0095;
	Vec3::new(at.x, 0.0165, at.y)
}

// 光の量で持つ色。
const CASE: Vec3 = Vec3::new(0.045, 0.05, 0.065);
const CAP: Vec3 = Vec3::new(0.80, 0.82, 0.87);
const SIDE: Vec3 = Vec3::new(0.42, 0.46, 0.55);
const BALL_RED: Vec3 = Vec3::new(0.42, 0.018, 0.03);
const SPECK: Vec3 = Vec3::new(0.75, 0.35, 0.33);
const LIT: Vec3 = Vec3::new(0.10, 0.45, 1.0);

fn mix(a: Vec3, b: Vec3, t: f32) -> Vec3 {
	a.lerp(b, t.clamp(0., 1.))
}

fn tint(color: Vec3, opacity: f32) -> [f32; 4] {
	color.extend(opacity).to_array()
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Vertex {
	pub position: [f32; 3],
	pub normal: [f32; 3],
	pub color: [f32; 4],
}

fn triangle(out: &mut Vec<Vertex>, points: [Vec3; 3], normals: [Vec3; 3], colors: [[f32; 4]; 3]) {
	for i in 0..3 {
		out.push(Vertex {
			position: points[i].to_array(),
			normal: normals[i].normalize_or_zero().to_array(),
			color: colors[i],
		});
	}
}

/// 上がすぼんだ箱。
fn block(out: &mut Vec<Vertex>, m: Mat4, at: Vec3, half: Vec3, inset: f32, color: [f32; 4]) {
	let ring = |y: f32, cut: f32| {
		[(-1., -1.), (-1., 1.), (1., 1.), (1., -1.)]
			.map(|(x, z)| m.transform_point3(at + Vec3::new(x * (half.x - cut), y, z * (half.z - cut))))
	};
	let (low, high) = (ring(-half.y, 0.), ring(half.y, inset));
	let mut quad = |p: [Vec3; 4]| {
		let n = (p[1] - p[0]).cross(p[2] - p[0]);
		triangle(out, [p[0], p[1], p[2]], [n; 3], [color; 3]);
		triangle(out, [p[0], p[2], p[3]], [n; 3], [color; 3]);
	};
	quad(high);
	quad([low[3], low[2], low[1], low[0]]);
	for i in 0..4 {
		let j = (i + 1) % 4;
		quad([low[i], low[j], high[j], high[i]]);
	}
}

/// 角の取れた丸い塊。`flat` なら下半分を平らにする。
fn blob(out: &mut Vec<Vertex>, m: Mat4, at: Vec3, half: Vec3, flat: bool, color: impl Fn(Vec3) -> [f32; 4]) {
	blob_warped(out, m, at, half, flat, [20, 10], |p| p, color);
}

/// `warp` で形を変えた塊。面の向きも合わせて変える。
#[allow(clippy::too_many_arguments)]
fn blob_warped(
	out: &mut Vec<Vertex>,
	m: Mat4,
	at: Vec3,
	half: Vec3,
	flat: bool,
	[around, up]: [usize; 2],
	warp: impl Fn(Vec3) -> Vec3,
	color: impl Fn(Vec3) -> [f32; 4],
) {
	let slope = |p: Vec3| {
		Mat3::from_cols_array_2d(&[Vec3::X, Vec3::Y, Vec3::Z].map(|d| ((warp(p + d * 1e-3) - warp(p - d * 1e-3)) / 2e-3).to_array()))
	};
	let bend = |v: f32| v.signum() * v.abs().powf(0.8);
	let point = |i: usize, j: usize| {
		let (a, b) = (
			i as f32 / around as f32 * std::f32::consts::TAU,
			(j as f32 / up as f32 - 0.5) * std::f32::consts::PI,
		);
		let round = Vec3::new(bend(b.cos()) * bend(a.cos()), bend(b.sin()), bend(b.cos()) * bend(a.sin()));
		let y = if flat { round.y.max(0.) } else { round.y };
		let n = if flat && round.y <= 0. && b < -0.01 {
			Vec3::NEG_Y
		} else {
			round / half
		};
		let p = Vec3::new(round.x, y, round.z) * half;
		(at + warp(p), slope(p).inverse().transpose() * n)
	};
	for i in 0..around {
		for j in 0..up {
			let corner = [point(i, j), point(i, j + 1), point(i + 1, j + 1), point(i + 1, j)];
			let middle = corner.iter().map(|c| c.0).sum::<Vec3>() / 4. - at;
			let color = color(middle);
			let world = corner.map(|(p, n)| (m.transform_point3(p), m.transform_vector3(n)));
			for t in [[0, 1, 2], [0, 2, 3]] {
				triangle(out, t.map(|k| world[k].0), t.map(|k| world[k].1), [color; 3]);
			}
		}
	}
}

/// 回っているのが分かるように、斑点を散らした玉。
fn sphere(out: &mut Vec<Vertex>, m: Mat4, radius: f32, color: impl Fn(bool) -> [f32; 4]) {
	const AROUND: usize = 40;
	const UP: usize = 24;
	let point = |i: usize, j: usize| {
		let (a, b) = (
			i as f32 / AROUND as f32 * std::f32::consts::TAU,
			(j as f32 / UP as f32 - 0.5) * std::f32::consts::PI,
		);
		Vec3::new(b.cos() * a.cos(), b.sin(), b.cos() * a.sin())
	};
	for i in 0..AROUND {
		for j in 0..UP {
			let corner = [point(i, j), point(i, j + 1), point(i + 1, j + 1), point(i + 1, j)];
			let color = color((i * 7 + j * 13 + i * j * 5) % 11 == 0);
			for t in [[0, 1, 2], [0, 2, 3]] {
				triangle(
					out,
					t.map(|k| m.transform_point3(corner[k] * radius)),
					t.map(|k| m.transform_vector3(corner[k])),
					[color; 3],
				);
			}
		}
	}
}

#[cfg(windows)]
mod reader {
	use super::Pad;
	use glam::Vec2;
	use windows::Win32::UI::Input::XboxController::*;

	#[derive(Default)]
	pub(super) struct Reader {
		slot: Option<u32>,
		look_at: f32,
	}

	impl Reader {
		/// つながっているゲームパッドの今。無い時は、2秒ごとにだけ探す。
		pub fn read(&mut self, clock: f32) -> Option<Pad> {
			if let Some(pad) = self.slot.and_then(state) {
				return Some(pad);
			}
			self.slot = None;
			if clock < self.look_at {
				return None;
			}
			self.look_at = clock + 2.;
			let (slot, pad) = (0..4).find_map(|slot| Some((slot, state(slot)?)))?;
			self.slot = Some(slot);
			Some(pad)
		}
	}

	fn state(slot: u32) -> Option<Pad> {
		let mut state = XINPUT_STATE::default();
		(unsafe { XInputGetState(slot, &mut state) } == 0).then(|| {
			let g = state.Gamepad;
			let stick = |x: i16, y: i16, dead: XINPUT_GAMEPAD_BUTTON_FLAGS| {
				let v = Vec2::new(f32::from(x), f32::from(y));
				let dead = f32::from(dead.0);
				(v.normalize_or_zero() * ((v.length() - dead) / (32767. - dead)).max(0.)).clamp_length_max(1.)
			};
			let order = [
				XINPUT_GAMEPAD_A,
				XINPUT_GAMEPAD_B,
				XINPUT_GAMEPAD_X,
				XINPUT_GAMEPAD_Y,
				XINPUT_GAMEPAD_DPAD_UP,
				XINPUT_GAMEPAD_DPAD_DOWN,
				XINPUT_GAMEPAD_DPAD_LEFT,
				XINPUT_GAMEPAD_DPAD_RIGHT,
				XINPUT_GAMEPAD_LEFT_SHOULDER,
				XINPUT_GAMEPAD_RIGHT_SHOULDER,
				XINPUT_GAMEPAD_LEFT_THUMB,
				XINPUT_GAMEPAD_RIGHT_THUMB,
				XINPUT_GAMEPAD_BACK,
				XINPUT_GAMEPAD_START,
			];
			Pad {
				sticks: [
					stick(g.sThumbLX, g.sThumbLY, XINPUT_GAMEPAD_LEFT_THUMB_DEADZONE),
					stick(g.sThumbRX, g.sThumbRY, XINPUT_GAMEPAD_RIGHT_THUMB_DEADZONE),
				],
				triggers: [g.bLeftTrigger, g.bRightTrigger].map(|t| f32::from(t) / 255.),
				buttons: order.map(|b| g.wButtons.contains(b)),
			}
		})
	}
}

#[cfg(not(windows))]
mod reader {
	#[derive(Default)]
	pub(super) struct Reader;

	impl Reader {
		pub fn read(&mut self, _: f32) -> Option<super::Pad> {
			None
		}
	}
}

#[cfg(test)]
#[path = "input_devices_tests.rs"]
mod tests;
