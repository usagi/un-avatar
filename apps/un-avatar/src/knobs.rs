//! アバターの設定項目の表。画面・保存・動いているレンダラーへの反映は、すべてこの表から決まる。

use crate::i18n::Msg;
use crate::profiles::AvatarProfile;
use serde_json::{Value as Json, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
	Basic,
	Motion,
	Sway,
	Look,
	Keys,
	Output,
}

pub const SECTIONS: [(Section, Msg); 6] = [
	(Section::Basic, Msg::SectionBasic),
	(Section::Motion, Msg::SectionMotion),
	(Section::Sway, Msg::SectionSway),
	(Section::Look, Msg::SectionLook),
	(Section::Keys, Msg::SectionKeys),
	(Section::Output, Msg::SectionOutput),
];

/// まとめて1つの命令で伝える単位。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
	Color,
	Light,
	Bloom,
	Shadow,
	Outline,
	Arm,
	Speed,
	Window,
	Video,
	WardrobeFx,
	Receive,
	Walk,
	Signs,
	Idle,
	Clips,
	Sway,
	Keys,
	Devices,
	/// 舞台で動かしているダイヤル。設定ではなく、いまの姿だけを変える。
	Dial,
}

pub enum Kind {
	Slider {
		min: f64,
		max: f64,
		step: f64,
		default: f64,
		unit: Msg,
	},
	Switch {
		default: bool,
	},
	/// 2つの言葉のどちらかを書くスイッチ。書かれていなければ切。
	Words {
		off: &'static str,
		on: &'static str,
	},
	/// 値と名前。先頭が既定。
	Choice(&'static [(&'static str, Msg)]),
	/// 数で書く選択肢。先頭が既定。
	Number(&'static [(f64, Msg)]),
	/// 色で書く選択肢。明るさに比例した赤・緑・青。先頭が既定。
	Tint(&'static [([f64; 3], Msg)]),
}

pub struct Knob {
	pub section: Section,
	pub path: &'static [&'static str],
	pub label: Msg,
	pub note: Option<Msg>,
	pub kind: Kind,
	/// 舞台に出たまま変えられるなら、その命令。`None` は、次に呼んだ時から。
	pub live: Option<Group>,
	/// このスイッチが入っている時だけ見せる。
	pub needs: Option<&'static [&'static str]>,
}

pub const SWAY: &[&str] = &["physics", "dynamics", "enabled"];
/// 手元の機器。どれか1つでも出していれば見せる物と、机の物を出していれば見せる物の印。
const DEVICES: &[&str] = &["input_devices"];
const DESK: &[&str] = &["input_devices", "desk"];
const KEYBOARD: &[&str] = &["input_devices", "keyboard"];
const MOUSE: &[&str] = &["input_devices", "mouse"];
const GAMEPAD: &[&str] = &["input_devices", "gamepad"];
pub const SHUFFLE: &[&str] = &["input_devices", "shuffle"];
const BLOOM: &[&str] = &["effects", "post", "bloom", "enabled"];
const SHADOW: &[&str] = &["effects", "avatar", "contact_shadow", "enabled"];
const OUTLINE: &[&str] = &["effects", "avatar", "outline", "policy"];
const OUTLINE_WIDTH: &[&str] = &["effects", "avatar", "outline", "width"];
const OUTLINE_COLOR: &[&str] = &["effects", "avatar", "outline", "color"];
pub const LOOK: &[&str] = &["environment", "color", "look"];
pub const LOOK_AMOUNT: &[&str] = &["environment", "color", "intensity"];

macro_rules! knob {
	($section:ident, $path:expr, $label:ident, $note:expr, $kind:expr, $live:expr, $needs:expr) => {
		Knob {
			section: Section::$section,
			path: &$path,
			label: Msg::$label,
			note: $note,
			kind: $kind,
			live: $live,
			needs: $needs,
		}
	};
}

const fn slide(min: f64, max: f64, step: f64, default: f64, unit: Msg) -> Kind {
	Kind::Slider {
		min,
		max,
		step,
		default,
		unit,
	}
}

pub const KNOBS: &[Knob] = &[
	knob!(
		Motion,
		["motion", "idle"],
		KnobIdle,
		Some(Msg::KnobIdleNote),
		Kind::Switch { default: true },
		Some(Group::Idle),
		None
	),
	knob!(
		Motion,
		["arm_pose", "mode"],
		KnobArm,
		Some(Msg::KnobArmNote),
		Kind::Choice(&[("off", Msg::ArmOff), ("desk", Msg::ArmDesk), ("gamepad", Msg::ArmPad)]),
		Some(Group::Arm),
		None
	),
	knob!(
		Sway,
		["physics", "dynamics", "enabled"],
		KnobSway,
		Some(Msg::KnobSwayNote),
		Kind::Switch { default: true },
		Some(Group::Sway),
		None
	),
	knob!(
		Motion,
		["motion", "hand_signs"],
		KnobSigns,
		Some(Msg::KnobSignsNote),
		Kind::Switch { default: false },
		Some(Group::Signs),
		None
	),
	knob!(
		Motion,
		["motion", "apply_vmc_root_translation"],
		KnobWalk,
		Some(Msg::KnobWalkNote),
		Kind::Switch { default: false },
		Some(Group::Walk),
		None
	),
	knob!(
		Motion,
		["input_devices", "keyboard"],
		KnobKeyboard,
		None,
		Kind::Switch { default: false },
		Some(Group::Devices),
		None
	),
	knob!(
		Motion,
		["input_devices", "shuffle"],
		KnobShuffle,
		Some(Msg::KnobShuffleNote),
		Kind::Switch { default: true },
		Some(Group::Devices),
		Some(KEYBOARD)
	),
	knob!(
		Motion,
		["input_devices", "mouse"],
		KnobMouse,
		None,
		Kind::Switch { default: false },
		Some(Group::Devices),
		None
	),
	knob!(
		Motion,
		["input_devices", "pointer"],
		KnobPointer,
		None,
		Kind::Choice(&[("mouse", Msg::PointerMouse), ("trackball", Msg::PointerBall)]),
		Some(Group::Devices),
		Some(MOUSE)
	),
	knob!(
		Motion,
		["input_devices", "gamepad"],
		KnobGamepad,
		Some(Msg::KnobGamepadNote),
		Kind::Switch { default: false },
		Some(Group::Devices),
		None
	),
	knob!(
		Motion,
		["input_devices", "opacity"],
		KnobOpacity,
		None,
		slide(0.1, 1., 0.05, 1., Msg::UnitPlain),
		Some(Group::Devices),
		Some(DEVICES)
	),
	knob!(
		Motion,
		["input_devices", "tilt"],
		KnobTilt,
		None,
		slide(0., 45., 1., 20., Msg::UnitDegree),
		Some(Group::Devices),
		Some(DESK)
	),
	knob!(
		Motion,
		["input_devices", "over_camera"],
		KnobOverCamera,
		Some(Msg::KnobOverCameraNote),
		Kind::Switch { default: false },
		Some(Group::Devices),
		Some(DEVICES)
	),
	knob!(
		Look,
		["environment", "color", "exposure"],
		KnobExposure,
		None,
		slide(-2., 2., 0.05, 0., Msg::UnitPlain),
		Some(Group::Color),
		None
	),
	knob!(
		Look,
		["environment", "color", "contrast"],
		KnobContrast,
		None,
		slide(0., 2., 0.05, 1., Msg::UnitPlain),
		Some(Group::Color),
		None
	),
	knob!(
		Look,
		["environment", "color", "saturation"],
		KnobSaturation,
		None,
		slide(0., 2., 0.05, 1., Msg::UnitPlain),
		Some(Group::Color),
		None
	),
	knob!(
		Look,
		["environment", "color", "look"],
		KnobLook,
		None,
		Kind::Choice(&[
			("neutral", Msg::LookNeutral),
			("warm", Msg::LookWarm),
			("cool", Msg::LookCool),
			("film", Msg::LookFilm),
			("soft", Msg::LookSoft),
			("pop", Msg::LookPop)
		]),
		Some(Group::Color),
		None
	),
	knob!(
		Look,
		["environment", "color", "intensity"],
		KnobLookAmount,
		None,
		slide(0., 1., 0.05, 0., Msg::UnitPlain),
		Some(Group::Color),
		Some(LOOK)
	),
	knob!(
		Look,
		["environment", "lighting", "directional", "intensity"],
		KnobLight,
		None,
		slide(0., 3., 0.05, 1., Msg::UnitPlain),
		Some(Group::Light),
		None
	),
	knob!(
		Look,
		["environment", "lighting", "directional", "azimuth_deg"],
		KnobLightTurn,
		None,
		slide(-180., 180., 5., 0., Msg::UnitDegree),
		Some(Group::Light),
		None
	),
	knob!(
		Look,
		["environment", "lighting", "directional", "elevation_deg"],
		KnobLightHeight,
		None,
		slide(-20., 90., 5., 33.84, Msg::UnitDegree),
		Some(Group::Light),
		None
	),
	knob!(
		Look,
		["environment", "lighting", "environment", "intensity"],
		KnobAmbient,
		Some(Msg::KnobAmbientNote),
		slide(0., 2., 0.05, 0.35, Msg::UnitPlain),
		Some(Group::Light),
		None
	),
	knob!(
		Look,
		["effects", "avatar", "contact_shadow", "enabled"],
		KnobShadow,
		None,
		Kind::Switch { default: false },
		Some(Group::Shadow),
		None
	),
	knob!(
		Look,
		["effects", "avatar", "contact_shadow", "strength"],
		KnobShadowAmount,
		None,
		slide(0., 1., 0.05, 0.35, Msg::UnitPlain),
		Some(Group::Shadow),
		Some(SHADOW)
	),
	knob!(
		Look,
		["effects", "avatar", "outline", "policy"],
		KnobOutline,
		Some(Msg::KnobOutlineNote),
		Kind::Words {
			off: "authored",
			on: "override"
		},
		Some(Group::Outline),
		None
	),
	knob!(
		Look,
		["effects", "avatar", "outline", "width"],
		KnobOutlineWidth,
		None,
		slide(0.001, 0.02, 0.001, 0.003, Msg::UnitMillimetre),
		Some(Group::Outline),
		Some(OUTLINE)
	),
	knob!(
		Look,
		["effects", "avatar", "outline", "color"],
		KnobOutlineColor,
		None,
		Kind::Tint(&[
			([0.02, 0.01, 0.03], Msg::TintBlack),
			([1., 1., 1.], Msg::TintWhite),
			([1., 0.3, 0.5], Msg::TintPink),
			([0.15, 0.5, 1.], Msg::TintBlue),
			([1., 0.75, 0.1], Msg::TintYellow)
		]),
		Some(Group::Outline),
		Some(OUTLINE)
	),
	knob!(
		Look,
		["effects", "post", "bloom", "enabled"],
		KnobBloom,
		None,
		Kind::Switch { default: false },
		Some(Group::Bloom),
		None
	),
	knob!(
		Look,
		["effects", "post", "bloom", "strength"],
		KnobBloomAmount,
		None,
		slide(0., 1.5, 0.05, 0.35, Msg::UnitPlain),
		Some(Group::Bloom),
		Some(BLOOM)
	),
	knob!(
		Output,
		["window", "transparent"],
		KnobClear,
		Some(Msg::KnobClearNote),
		Kind::Switch { default: false },
		None,
		None
	),
	knob!(
		Output,
		["window", "decorations"],
		KnobFrame,
		None,
		Kind::Switch { default: true },
		Some(Group::Window),
		None
	),
	knob!(
		Output,
		["window", "always_on_top"],
		KnobTop,
		None,
		Kind::Switch { default: false },
		Some(Group::Window),
		None
	),
	knob!(
		Output,
		["window", "input_passthrough"],
		KnobThrough,
		Some(Msg::KnobThroughNote),
		Kind::Switch { default: false },
		Some(Group::Window),
		None
	),
	knob!(
		Output,
		["render_quality", "aa"],
		KnobEdge,
		None,
		Kind::Choice(&[
			("off", Msg::EdgeOff),
			("fxaa", Msg::EdgeLight),
			("smaa", Msg::EdgeMiddle),
			("msaa", Msg::EdgeBest)
		]),
		None,
		None
	),
	knob!(
		Output,
		["runtime", "target_fps"],
		KnobSpeed,
		None,
		Kind::Number(&[
			(60., Msg::Speed60),
			(30., Msg::Speed30),
			(120., Msg::Speed120),
			(144., Msg::Speed144)
		]),
		Some(Group::Speed),
		None
	),
	knob!(
		Output,
		["render_quality", "texture_resolution_limit"],
		KnobTexture,
		Some(Msg::KnobTextureNote),
		Kind::Choice(&[
			("off", Msg::TextureOff),
			("auto", Msg::TextureAuto),
			("4k", Msg::Texture4k),
			("2k", Msg::Texture2k),
			("1k", Msg::Texture1k)
		]),
		None,
		None
	),
	knob!(
		Output,
		["render_quality", "render_backend"],
		KnobBackend,
		Some(Msg::KnobBackendNote),
		Kind::Choice(&[
			("vulkan", Msg::BackendVulkan),
			("dx12", Msg::BackendDx12),
			("auto", Msg::BackendAuto)
		]),
		None,
		None
	),
];

/// 映像の大きさ。窓と OBS の両方に使う。
pub const SIZES: [(u32, u32); 5] = [(1280, 720), (1920, 1080), (1080, 1920), (1080, 1080), (960, 540)];

impl Knob {
	pub fn number(&self, p: &AvatarProfile) -> f64 {
		match self.kind {
			Kind::Slider { min, max, default, .. } => p.number(self.path).unwrap_or(default).clamp(min, max),
			Kind::Number(list) => p.number(self.path).unwrap_or(list[0].0),
			_ => 0.,
		}
	}

	pub fn on(&self, p: &AvatarProfile) -> bool {
		if let Kind::Words { on, .. } = self.kind {
			return p.text(self.path) == on;
		}
		// 窓の項目は、旧い設定では一番上に書かれている。
		let old = match self.path {
			["window", key] => p.flag(&[key]),
			_ => None,
		};
		let default = matches!(self.kind, Kind::Switch { default: true });
		p.flag(self.path).or(old).unwrap_or(default)
	}

	pub fn chosen(&self, p: &AvatarProfile) -> usize {
		match self.kind {
			Kind::Choice(list) => list.iter().position(|(value, _)| *value == p.text(self.path)).unwrap_or(0),
			Kind::Number(list) => list
				.iter()
				.position(|(value, _)| (value - self.number(p)).abs() < 0.5)
				.unwrap_or(usize::MAX),
			Kind::Tint(list) => match p.color(self.path) {
				Some(now) => list
					.iter()
					.position(|(value, _)| (0..3).all(|i| (value[i] - now[i]).abs() < 0.005))
					.unwrap_or(usize::MAX),
				None => 0,
			},
			_ => 0,
		}
	}

	pub fn shown(&self, p: &AvatarProfile) -> bool {
		match self.needs {
			None => true,
			Some(LOOK) => !matches!(p.text(LOOK), "" | "neutral"),
			Some(OUTLINE) => knob_at(OUTLINE).on(p),
			Some(DEVICES) => devices_on(p),
			Some(DESK) => [KEYBOARD, MOUSE].iter().any(|path| knob_at(path).on(p)),
			Some(path) => p.flag(path).unwrap_or(false),
		}
	}

	pub fn is_default(&self, p: &AvatarProfile) -> bool {
		match self.kind {
			Kind::Slider { default, step, .. } => (self.number(p) - default).abs() < step * 0.5,
			_ => true,
		}
	}

	/// つまみの位置（0〜1）から値を決めて書く。
	pub fn slide_to(&self, p: &mut AvatarProfile, at: f64) {
		if let Kind::Slider { min, max, step, .. } = self.kind {
			self.put(p, min + (max - min) * at.clamp(0., 1.), step);
		}
	}

	pub fn nudge(&self, p: &mut AvatarProfile, steps: f64) {
		if let Kind::Slider { step, .. } = self.kind {
			self.put(p, self.number(p) + step * steps, step);
		}
	}

	fn put(&self, p: &mut AvatarProfile, value: f64, step: f64) {
		if let Kind::Slider { min, max, .. } = self.kind {
			// 刻みに丸め、小数の端数をファイルに残さない。
			let round = ((value / step).round() * step * 1000.).round() / 1000.;
			p.set(self.path, round.clamp(min, max));
		}
	}

	pub fn reset(&self, p: &mut AvatarProfile) {
		p.remove(self.path);
	}

	pub fn toggle(&self, p: &mut AvatarProfile) {
		let next = !self.on(p);
		if let Kind::Words { off, on } = self.kind {
			p.set(self.path, if next { on } else { off });
			// 元の黒い細い線は、暗い背景では見えない。初めて入れた時は、入ったと分かる線にする。
			if next && self.path == OUTLINE && p.get(OUTLINE_COLOR).is_none() && p.get(OUTLINE_WIDTH).is_none() {
				p.set(OUTLINE_WIDTH, 0.006);
				p.set(OUTLINE_COLOR, toml_edit::Array::from_iter([1., 1., 1.]));
			}
			return;
		}
		// 旧い書き方も残っていると、レンダラーがどちらを使うか分からなくなる。
		if let ["window", key] = self.path {
			p.remove(&[key]);
		}
		p.set(self.path, next);
	}

	pub fn choose(&self, p: &mut AvatarProfile, index: usize) {
		match self.kind {
			Kind::Choice(list) => {
				if let Some((value, _)) = list.get(index) {
					p.set(self.path, *value);
				}
			}
			Kind::Number(list) => {
				if let Some((value, _)) = list.get(index) {
					p.set(self.path, *value);
				}
			}
			Kind::Tint(list) => {
				if let Some((value, _)) = list.get(index) {
					p.set(self.path, toml_edit::Array::from_iter(*value));
				}
			}
			_ => {}
		}
		// 色合いは、効き具合が 0 のままでは変わらない。
		if self.path == LOOK && index > 0 && p.number(LOOK_AMOUNT).unwrap_or(0.) == 0. {
			p.set(LOOK_AMOUNT, 0.6);
		}
	}
}

pub fn knob_at(path: &[&str]) -> &'static Knob {
	KNOBS.iter().find(|k| k.path == path).expect("listed knob")
}

/// 手元の機器を、どれか1つでも出しているか。
pub fn devices_on(p: &AvatarProfile) -> bool {
	[KEYBOARD, MOUSE, GAMEPAD].iter().any(|path| knob_at(path).on(p))
}

pub fn video_size(p: &AvatarProfile) -> (u32, u32) {
	let side = |key: &str, default: f64| p.number(&["window", key]).unwrap_or(default) as u32;
	(side("width", 800.), side("height", 600.))
}

pub fn video_on(p: &AvatarProfile) -> bool {
	p.flag(&["output", "spout2", "enabled"])
		.or_else(|| p.flag(&["spout", "enabled"]))
		.unwrap_or(false)
}

/// いまの設定を、動いているレンダラーに伝える命令。
pub const FX_STYLE: &[&str] = &["wardrobe", "transition", "effect"];
pub const FX_WAIT: &[&str] = &["wardrobe", "transition", "wait_for_sign"];
pub const FX_VOLUME: &[&str] = &["wardrobe", "transition", "sign_volume"];
pub const FX_ANIM: &[&str] = &["wardrobe", "transition", "sign_animated"];
pub const FX_AUDIO: &[&str] = &["wardrobe", "transition", "sign_audio"];
pub const FX_SIGN: &[&str] = &["wardrobe", "transition", "sign_png"];
pub const FX_CHOICES: [(&str, Msg); 5] = [
	("dissolve", Msg::FxDissolve),
	("wipe", Msg::FxWipe),
	("fade", Msg::FxFade),
	("pan", Msg::FxPan),
	("none", Msg::FxNone),
];

pub fn wardrobe_style(p: &AvatarProfile) -> &'static str {
	FX_CHOICES
		.iter()
		.find(|(id, _)| *id == p.text(FX_STYLE))
		.unwrap_or(&FX_CHOICES[0])
		.0
}

pub fn live_command(group: Group, p: &AvatarProfile) -> Json {
	let number = |path: &[&str]| knob_at(path).number(p);
	let on = |path: &[&str]| knob_at(path).on(p);
	match group {
		Group::Color => json!({
			"command": "set_environment_color",
			"exposure": number(&["environment", "color", "exposure"]),
			"contrast": number(&["environment", "color", "contrast"]),
			"saturation": number(&["environment", "color", "saturation"]),
			"look": match p.text(LOOK) { "" => "neutral", look => look },
			"intensity": number(LOOK_AMOUNT),
			"temperature": p.number(&["environment", "color", "temperature"]).unwrap_or(0.),
			"tint": p.number(&["environment", "color", "tint"]).unwrap_or(0.),
		}),
		Group::Light => json!({
			"command": "set_lighting",
			"environment_intensity": number(&["environment", "lighting", "environment", "intensity"]),
			"directional_intensity": number(&["environment", "lighting", "directional", "intensity"]),
			"directional_azimuth_deg": number(&["environment", "lighting", "directional", "azimuth_deg"]),
			"directional_elevation_deg": number(&["environment", "lighting", "directional", "elevation_deg"]),
		}),
		Group::Bloom => {
			json!({ "command": "set_bloom", "enabled": on(BLOOM), "strength": number(&["effects", "post", "bloom", "strength"]) })
		}
		Group::Shadow => {
			json!({ "command": "set_contact_shadow", "enabled": on(SHADOW), "strength": number(&["effects", "avatar", "contact_shadow", "strength"]) })
		}
		Group::Outline => json!({
			"command": "set_avatar_outline",
			"policy": match p.text(OUTLINE) { "" => "authored", policy => policy },
			"width": p.number(OUTLINE_WIDTH).unwrap_or_else(|| number(OUTLINE_WIDTH)),
			"color": p.color(OUTLINE_COLOR).unwrap_or([0.02, 0.01, 0.03]),
		}),
		Group::Arm => {
			let pose = p.json(&["arm_pose"]);
			json!({ "command": "reload_arm_pose", "pose": if pose.is_null() { json!({ "mode": "off" }) } else { pose } })
		}
		Group::Devices => json!({ "command": "set_input_devices", "devices": {
			"keyboard": on(KEYBOARD),
			"mouse": on(MOUSE),
			"pointer": match p.text(&["input_devices", "pointer"]) { "" => "mouse", shape => shape },
			"gamepad": on(GAMEPAD),
			"opacity": number(&["input_devices", "opacity"]),
			"tilt": number(&["input_devices", "tilt"]),
			"shuffle": on(SHUFFLE),
			"over_camera": on(&["input_devices", "over_camera"]),
		} }),
		Group::Speed => json!({ "command": "set_target_fps", "target_fps": number(&["runtime", "target_fps"]) }),
		Group::Window => json!({
			"command": "set_window",
			"decorations": on(&["window", "decorations"]),
			"always_on_top": on(&["window", "always_on_top"]),
			"input_passthrough": on(&["window", "input_passthrough"]),
		}),
		Group::WardrobeFx => {
			json!({"command":"set_wardrobe_effect", "effect":wardrobe_style(p), "sign_png":p.text(FX_SIGN),"wait_for_sign":p.flag(FX_WAIT).unwrap_or(false),"sign_volume":p.number(FX_VOLUME).unwrap_or(100.).clamp(0.,100.) as u8})
		}
		Group::Video => {
			let (w, h) = video_size(p);
			let side = |key: &str, fallback: u32| p.number(&["output", "spout2", key]).map_or(fallback, |n| n as u32);
			let name = Some(p.text(&["output", "spout2", "name"])).filter(|n| !n.is_empty());
			json!({ "command": "set_spout_output", "enabled": video_on(p), "name": name, "width": side("width", w), "height": side("height", h) })
		}
		Group::Receive => {
			let list = p.json(&["motion", "unmotion_zenoh", "subscriptions"]);
			let connect = Some(p.text(&["motion", "unmotion_zenoh", "connect"])).filter(|c| !c.is_empty());
			json!({
				"command": "set_motion_receivers",
				"vmc_address": p.vmc().then(|| p.vmc_address()),
				"unmotion_zenoh_enabled": p.unmotion(),
				"unmotion_zenoh_key": p.unmotion_key(),
				"unmotion_zenoh_connect": connect,
				"unmotion_zenoh_subscriptions": if list.is_array() { list } else { json!([]) },
			})
		}
		Group::Sway => crate::sway::command(p, on(SWAY)),
		Group::Keys => crate::keys::command(p, false),
		Group::Dial => Json::Null,
		Group::Signs => json!({ "command": "set_hand_signs", "enabled": on(&["motion", "hand_signs"]) }),
		Group::Clips => {
			let list = p.json(&["motion", "clips"]);
			json!({ "command": "set_motion_clips", "clips": if list.is_array() { list } else { json!([]) } })
		}
		Group::Idle => json!({ "command": "set_idle", "enabled": p.json(&["motion", "idle"]).as_bool().unwrap_or(true) }),
		Group::Walk => json!({ "command": "set_apply_vmc_root_translation", "enabled": on(&["motion", "apply_vmc_root_translation"]) }),
	}
}

pub const GROUPS: [Group; 18] = [
	Group::Color,
	Group::Light,
	Group::Bloom,
	Group::Shadow,
	Group::Outline,
	Group::Arm,
	Group::Speed,
	Group::Window,
	Group::Video,
	Group::WardrobeFx,
	Group::Receive,
	Group::Walk,
	Group::Signs,
	Group::Idle,
	Group::Clips,
	Group::Sway,
	Group::Keys,
	Group::Devices,
];

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	fn profile(text: &str) -> AvatarProfile {
		AvatarProfile::parse(PathBuf::from("a.toml"), text).unwrap()
	}

	#[test]
	fn devices_start_hidden_and_shuffled() {
		let p = profile("");
		let sent = |p: &AvatarProfile| live_command(Group::Devices, p)["devices"].clone();
		assert!(!devices_on(&p) && !knob_at(SHUFFLE).shown(&p) && !knob_at(&["input_devices", "opacity"]).shown(&p));
		let off = un_avatar_core::InputDevices::default();
		assert_eq!(serde_json::from_value::<un_avatar_core::InputDevices>(sent(&p)).unwrap(), off);
		let mut p = profile("");
		knob_at(MOUSE).toggle(&mut p);
		assert!(devices_on(&p) && !knob_at(SHUFFLE).shown(&p) && knob_at(&["input_devices", "tilt"]).shown(&p));
		knob_at(KEYBOARD).toggle(&mut p);
		assert!(knob_at(SHUFFLE).shown(&p) && knob_at(SHUFFLE).on(&p));
		// ファイルから読んでも、窓から伝えても、同じ設定になる。
		let read: un_avatar_core::InputDevices = serde_json::from_value(p.json(&["input_devices"])).unwrap();
		assert_eq!(serde_json::from_value::<un_avatar_core::InputDevices>(sent(&p)).unwrap(), read);
	}

	#[test]
	fn sliders_write_clean_steps_and_can_return_to_the_default() {
		let mut p = profile("");
		let knob = knob_at(&["environment", "color", "exposure"]);
		knob.slide_to(&mut p, 0.63);
		assert_eq!(p.number(knob.path), Some(0.5));
		knob.nudge(&mut p, 1.);
		assert_eq!(p.number(knob.path), Some(0.55));
		knob.nudge(&mut p, 999.);
		assert_eq!(p.number(knob.path), Some(2.));
		knob.reset(&mut p);
		assert!(knob.is_default(&p) && p.number(knob.path).is_none());
	}

	#[test]
	fn a_colour_look_is_visible_as_soon_as_it_is_chosen() {
		let mut p = profile("");
		let knob = knob_at(LOOK);
		assert!(!knob_at(LOOK_AMOUNT).shown(&p));
		knob.choose(&mut p, 1);
		assert!(knob_at(LOOK_AMOUNT).shown(&p));
		let sent = live_command(Group::Color, &p);
		assert_eq!((sent["look"].as_str(), sent["intensity"].as_f64()), (Some("warm"), Some(0.6)));
	}

	#[test]
	fn an_outline_shows_its_width_and_colour_only_while_it_is_on() {
		let mut p = profile("");
		let (switch, width, color) = (knob_at(OUTLINE), knob_at(OUTLINE_WIDTH), knob_at(OUTLINE_COLOR));
		assert!(!switch.on(&p) && !width.shown(&p));
		assert_eq!(live_command(Group::Outline, &p)["policy"].as_str(), Some("authored"));
		switch.toggle(&mut p);
		assert!(switch.on(&p) && width.shown(&p) && color.shown(&p));
		assert_eq!((width.number(&p), color.chosen(&p)), (0.006, 1));
		width.nudge(&mut p, -1.);
		color.choose(&mut p, 2);
		assert_eq!(color.chosen(&p), 2);
		let sent = live_command(Group::Outline, &p);
		assert_eq!(
			sent,
			json!({ "command": "set_avatar_outline", "policy": "override", "width": 0.005, "color": [1., 0.3, 0.5] })
		);
		switch.toggle(&mut p);
		assert_eq!(p.text(OUTLINE), "authored");
		// 選んだ線は、切って入れ直しても残る。
		switch.toggle(&mut p);
		assert_eq!((width.number(&p), color.chosen(&p)), (0.005, 2));
	}

	#[test]
	fn old_window_flags_are_read_and_replaced() {
		let mut p = profile("transparent = true\ndecorations = false\n[window]\nwidth = 640\n");
		let clear = knob_at(&["window", "transparent"]);
		assert!(clear.on(&p) && !knob_at(&["window", "decorations"]).on(&p));
		clear.toggle(&mut p);
		assert!(!clear.on(&p) && p.flag(&["transparent"]).is_none());
		assert_eq!(video_size(&p), (640, 600));
	}

	#[test]
	fn receivers_keep_every_subscription() {
		let p = profile(
			"[motion.vmc_udp]\nenabled = true\nport = 5000\n[motion.unmotion_zenoh]\nenabled = true\n[[motion.unmotion_zenoh.subscriptions]]\nid = \"a\"\n[[motion.unmotion_zenoh.subscriptions]]\nid = \"b\"\nlan_enabled = true\n",
		);
		let sent = live_command(Group::Receive, &p);
		assert_eq!(sent["vmc_address"].as_str(), Some("0.0.0.0:5000"));
		assert_eq!(sent["unmotion_zenoh_subscriptions"][1]["lan_enabled"].as_bool(), Some(true));
		assert_eq!(sent["unmotion_zenoh_key"].as_str(), Some("a"));
	}
}
