#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod archive;
mod backend;
mod dresser;
mod dressing;
mod fidelity;
mod fitting;
#[cfg(test)]
mod fitting_test;
mod history;
mod i18n;
mod icons;
mod keys;
mod knobs;
mod link;
mod midi;
mod picture;
mod profiles;
mod single;
mod stage;
mod state;
mod sway;
mod terms;
mod theme;
mod tray;
mod ui;
mod unpm_guard;
mod wardrobe;

use crate::theme::ThemePreference;
use backend::{AppEvent, BackendCmd, BackendEvent, spawn_backend};
use state::{Action, AppState, FieldId, Tab};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tray::TrayController;
use ui::FontSet;
use unuit::Bounds;
use unuit_ui::controls::{self, Act, Controls, Target, Typing};
use unuit_ui::software::{FontArc, Fonts, Typeface};
use unuit_ui::standard::Prepared;
use unuit_ui::{Clipboard, ImeAnchor, Reply, SystemClipboard};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Icon as WindowIcon, Theme as WinitTheme, Window, WindowId};

/// UN アプリの標準のキー。探す・更新は、この画面にはない。
const CONTROLS: Controls = controls::STANDARD.pick(&[Act::Save, Act::Close]);

fn load_font_set() -> Result<FontSet, String> {
	let display = Fonts::system_typeface(Typeface { serif: true, bold: true }).map_err(|e| format!("load heading fonts: {e}"))?;

	// 和文の本文と太字は、メイリオより先に游ゴシックを使う。`Fonts::system` は逆の順に選ぶ。
	#[cfg(windows)]
	{
		let load_path = |p: &Path| -> Option<FontArc> {
			let bytes = std::fs::read(p).ok()?;
			FontArc::try_from_vec(bytes).ok()
		};
		let windir = PathBuf::from(std::env::var_os("WINDIR").ok_or("missing WINDIR")?).join("Fonts");
		let reg_latin = ["segoeui.ttf", "arial.ttf"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let bold_latin = ["segoeuib.ttf", "arialbd.ttf"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let reg_ja = ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]
			.into_iter()
			.find_map(|f| load_path(&windir.join(f)));
		let bold_ja = ["YuGothB.ttc", "meiryob.ttc", "meiryo.ttc", "YuGothM.ttc"]
			.into_iter()
			.find_map(|f| load_path(&windir.join(f)));

		let mut regular = match reg_latin.clone() {
			Some(f) => Fonts::new(f),
			None => Fonts::system().map_err(|e| format!("load system fonts: {e}"))?,
		};
		let has_japanese = if let Some(ja) = reg_ja.clone() {
			regular.add_fallback(ja);
			true
		} else {
			regular.ensure_japanese().is_ok()
		};
		regular.tabular_digits(true);

		let mut bold = match bold_latin.or(reg_latin) {
			Some(f) => Fonts::new(f),
			None => Fonts::system().map_err(|e| format!("load bold fallback fonts: {e}"))?,
		};
		if let Some(ja) = bold_ja.or(reg_ja) {
			bold.add_fallback(ja);
		} else {
			let _ = bold.ensure_japanese();
		}
		bold.tabular_digits(true);

		return Ok(FontSet {
			regular,
			bold,
			display,
			backdrop: Default::default(),
			edit: None,
			has_japanese,
		});
	}

	#[cfg(not(windows))]
	{
		let mut regular = Fonts::system().map_err(|e| format!("load system fonts: {e}"))?;
		let has_japanese = regular.missing("あ日本語").is_none();
		regular.tabular_digits(true);
		let mut bold = Fonts::system_typeface(Typeface { serif: false, bold: true }).map_err(|e| format!("load bold fonts: {e}"))?;
		bold.tabular_digits(true);
		Ok(FontSet {
			regular,
			bold,
			display,
			backdrop: Default::default(),
			edit: None,
			has_japanese,
		})
	}
}

fn save_rgb_png(path: &Path, pixels: &[u32], width: usize, height: usize) -> Result<(), String> {
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
	}
	let file = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
	let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
	encoder.set_color(png::ColorType::Rgb);
	encoder.set_depth(png::BitDepth::Eight);
	let mut writer = encoder.write_header().map_err(|e| format!("png header: {e}"))?;
	let mut rgb = Vec::with_capacity(width * height * 3);
	for &px in pixels {
		rgb.push(((px >> 16) & 255) as u8);
		rgb.push(((px >> 8) & 255) as u8);
		rgb.push((px & 255) as u8);
	}
	writer.write_image_data(&rgb).map_err(|e| format!("png data: {e}"))?;
	Ok(())
}

/// Replay two transparent Renderer captures through the actual stage without loading a profile.
#[test]
fn release_stage_replay() {
	let Some(dir) = std::env::var_os("UNA_RELEASE_STAGE").map(PathBuf::from) else {
		return;
	};
	let looks: Vec<_> = ["base", "dress"]
		.into_iter()
		.map(|id| {
			let rgba = image::open(dir.join(format!("{id}.png"))).unwrap().to_rgba8();
			// Match PreviewImage::crop in the Renderer. A full transparent canvas would lift the feet off the stage.
			let canvas = rgba.dimensions();
			let (mut left, mut top) = canvas;
			let (mut right, mut bottom) = (0, 0);
			for (x, y, _) in rgba.enumerate_pixels().filter(|(_, _, p)| p[3] > 3) {
				left = left.min(x);
				top = top.min(y);
				right = right.max(x + 1);
				bottom = bottom.max(y + 1);
			}
			assert!(right > left && bottom > top, "empty Renderer capture: {id}");
			let size = (right - left, bottom - top);
			let rgba = image::imageops::crop_imm(&rgba, left, top, size.0, size.1).to_image().into_raw();
			let picture = picture::Picture {
				canvas,
				origin: (left, top),
				size,
				rgba,
			};
			wardrobe::Look {
				id: id.into(),
				picture,
				worn: true,
			}
		})
		.collect();
	let mut fonts = load_font_set().unwrap();
	let (w, h) = (1440, 960);
	let mut buf = vec![0u32; w * h];
	for (locale, lang) in [("ja-JP", "ja"), ("en-US", "en")] {
		for look in &looks {
			let mut s = AppState::preview_sample(Tab::Home, ThemePreference::AnnularEclipse, locale);
			s.profiles.truncate(1);
			s.profiles[0].set_name("Dr.USAGI");
			s.profiles[0].set(&["avatar_path"], "models/stage.unavatar");
			s.renderers.truncate(1);
			let r = &mut s.renderers[0];
			r.profile_name = "Dr.USAGI".into();
			r.live.outfits = vec![("base".into(), String::new()), ("dress".into(), "Field Drape".into())];
			r.live.outfit = Some(look.id.clone());
			r.live.dials.clear();
			r.live.faces.clear();
			s.stage.looks.insert(r.profile_id.clone(), looks.clone());
			s.stage.actors.entry(r.id).or_default().show(look.picture.clone());
			ui::render(&mut buf, w, h, 1.0, &mut fonts, &s);
			save_rgb_png(&dir.join(format!("stage-{}-{lang}.png", look.id)), &buf, w, h).unwrap();
			if look.id == "base" {
				s.tab = Tab::Avatars;
				s.section = knobs::Section::Look;
				ui::render(&mut buf, w, h, 1.0, &mut fonts, &s);
				save_rgb_png(&dir.join(format!("look-{lang}.png")), &buf, w, h).unwrap();
			}
		}
	}
}

/// 画面の見本を画像にする。説明書や見た目の確認に使う。
fn render_screens(out_dir: &Path, shots: &[(&str, Tab, ThemePreference, &str, fn(&mut AppState))]) -> Result<(), String> {
	let mut fonts = load_font_set()?;
	let (w, h) = (1360usize, 820usize);
	let mut buf = vec![0u32; w * h];
	for (name, tab, theme, locale, set) in shots {
		let mut state = AppState::preview_sample(*tab, theme.clone(), locale);
		set(&mut state);
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		save_rgb_png(&out_dir.join(name), &buf, w, h)?;
		println!("Saved {}", out_dir.join(name).display());
	}
	Ok(())
}

/// 手元の機器を出した「動き」。
fn with_devices(s: &mut AppState) {
	s.section = knobs::Section::Motion;
	let p = &mut s.profiles[0];
	for path in [["input_devices", "keyboard"], ["input_devices", "mouse"]] {
		knobs::knob_at(&path).toggle(p);
	}
	s.set_current_scroll(560.);
}

/// 利用条件まで送った、VRM の「基本」。
fn with_terms(s: &mut AppState) {
	use terms::{Business, Change, Content, Terms, Who};
	s.renderers.clear();
	let sample = Terms {
		author: "Sample Studio".into(),
		contact: "https://example.com/contact".into(),
		who: Some(Who::Everyone),
		business: Some(Business::Personal),
		credit: Some(true),
		change: Some(Change::Keep),
		redistribute: Some(false),
		refused: vec![Content::Violent, Content::Sexual, Content::Political, Content::Hateful],
		license: String::new(),
		links: vec!["https://example.com/license".into()],
	};
	s.about.insert(
		"rin".into(),
		wardrobe::About {
			terms: Some(sample),
			fidelity: None,
		},
	);
	s.set_current_scroll(420.);
}

/// 通知簿まで送った、VRChat のアバターの「基本」。
fn with_fidelity(s: &mut AppState) {
	s.renderers.clear();
	let toon = |shader: &str| serde_json::json!({ "extras": { "UN_avatar_material": { "family": if shader.is_empty() { "" } else { "liltoon" }, "sourceShader": shader } } });
	let menu = |kind: &str| serde_json::json!({ "shortType": "VRCExpressionsMenuControl", "fields": { "Control": { "type": kind } } });
	let grain = |shader: &str, shape: i32| serde_json::json!({ "system": { "ShapeModule": { "type": shape } }, "materials": [{ "shader": shader }] });
	let mut materials = vec![toon("lilToon"); 14];
	materials.push(toon(""));
	let sample = serde_json::json!({
		"materials": materials,
		"extensions": { "UN_avatar": {
			"dynamics": vec![serde_json::json!({}); 28],
			"nodeConstraints": [{ "kind": "parent" }, { "kind": "parent" }, { "kind": "unity_look_at" }],
			"particles": [grain("UI/Default", 0), grain("UI/Default", 0), grain("Sample/Hologram", 0), grain("UI/Default", 6)],
			"modularAvatar": { "components": [menu("Toggle"), menu("TwoAxisPuppet")] },
			"leftOut": { "AudioSource": 2 },
		} },
	});
	s.about.insert(
		"rin".into(),
		wardrobe::About {
			terms: None,
			fidelity: un_avatar_core::fidelity::read(&sample),
		},
	);
	s.set_current_scroll(420.);
}

/// 別の PC を探し、1台を選んだところ。
fn with_link(s: &mut AppState, step: link::Step) {
	use link::Pc;
	s.section = knobs::Section::Motion;
	let pc = |name: &str, ip: &str| Pc {
		name: name.into(),
		senders: vec![vec![format!("{ip}:47447")]],
	};
	s.link = Some(link::Link {
		owner: "rin".into(),
		name: "STUDIO-PC".into(),
		senders: vec![vec!["192.0.2.10:47447".into()]],
		code: link::Secret("ABCD-EFGH-JKMN".into()),
		step,
		found: Some(vec![pc("STUDIO-PC", "192.0.2.10"), pc("LAPTOP", "192.0.2.11"), Pc::default()]),
	});
}

fn render_preview_screenshots(out_dir: &Path) -> Result<(), String> {
	use ThemePreference::{AnnularEclipse as Annular, LunarEclipse as Lunar, MidnightSun as Sun};
	use knobs::Section;
	use state::{Ask, Pref};
	render_screens(
		out_dir,
		&[
			("stage-annular.png", Tab::Home, Annular, "ja-JP", |_| {}),
			("stage-empty-sun.png", Tab::Home, Sun, "ja-JP", |s| s.renderers.clear()),
			("avatar-basic.png", Tab::Avatars, Annular, "ja-JP", |_| {}),
			("avatar-sign.png", Tab::Avatars, Annular, "ja-JP", |s| {
				let p = &mut s.profiles[s.selected_profile];
				p.set(knobs::FX_SIGN, "Channel.webm");
				p.set(knobs::FX_ANIM, true);
				p.set(knobs::FX_AUDIO, true);
				p.set(knobs::FX_WAIT, true);
				s.set_current_scroll(240.);
			}),
			("avatar-sign-en.png", Tab::Avatars, Lunar, "en-US", |s| {
				let p = &mut s.profiles[s.selected_profile];
				p.set(knobs::FX_SIGN, "Channel.webm");
				p.set(knobs::FX_ANIM, true);
				p.set(knobs::FX_AUDIO, true);
				p.set(knobs::FX_WAIT, true);
				s.set_current_scroll(240.);
			}),
			("avatar-motion.png", Tab::Avatars, Lunar, "ja-JP", |s| s.section = Section::Motion),
			("avatar-link-legacy.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.section = Section::Motion;
				let p = &mut s.profiles[s.selected_profile];
				let raw = format!(
					"[profile]\nid = {:?}\ndisplay_name = {:?}\n[motion.unmotion_zenoh]\nenabled = true\nconnect = '192.0.2.15:47447'\nkey = 'un-motion/frame'\n",
					p.id,
					p.name()
				);
				*p = profiles::AvatarProfile::parse(p.path.clone(), &raw).expect("legacy preview");
			}),
			("avatar-link.png", Tab::Avatars, Annular, "ja-JP", |s| {
				with_link(s, link::Step::Idle)
			}),
			("avatar-link-refused-en.png", Tab::Avatars, Sun, "en-US", |s| {
				with_link(s, link::Step::Refused)
			}),
			("avatar-link-none.png", Tab::Avatars, Lunar, "ja-JP", |s| {
				with_link(s, link::Step::Idle);
				*s.link.as_mut().unwrap() = link::Link {
					owner: "rin".into(),
					found: Some(Vec::new()),
					..Default::default()
				};
			}),
			("avatar-look.png", Tab::Avatars, Annular, "ja-JP", |s| s.section = Section::Look),
			("avatar-look-sun.png", Tab::Avatars, Sun, "ja-JP", |s| s.section = Section::Look),
			("avatar-sway.png", Tab::Avatars, Annular, "ja-JP", |s| s.section = Section::Sway),
			("avatar-sway-en.png", Tab::Avatars, Sun, "en-US", |s| {
				s.section = Section::Sway;
				s.sway_part = Some(1);
			}),
			("avatar-outfits.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.profiles[0].set_model("C:/Avatars/Rin.vrm");
				s.profiles[0].add_outfits(&["C:/Avatars/Rin_yukata.vrm".into(), "C:/Avatars/Rin_winter.vrm".into()]);
				s.profiles[0].name_outfit(1, "浴衣");
			}),
			("avatar-motions.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.section = Section::Motion;
				s.profiles[0].add_motions(&["C:/Avatars/Pose_peace.vrma".into(), "C:/Avatars/Dance_loop.vrma".into()]);
				s.profiles[0].repeat_motion(1);
			}),
			("avatar-devices.png", Tab::Avatars, Annular, "ja-JP", with_devices),
			("avatar-devices-en.png", Tab::Avatars, Sun, "en-US", with_devices),
			("ask-plain.png", Tab::Avatars, Annular, "ja-JP", |s| {
				with_devices(s);
				s.ask = Some(Ask::Unshuffle);
			}),
			("avatar-terms.png", Tab::Avatars, Annular, "ja-JP", with_terms),
			("avatar-terms-en.png", Tab::Avatars, Sun, "en-US", with_terms),
			("avatar-fidelity.png", Tab::Avatars, Annular, "ja-JP", with_fidelity),
			("avatar-fidelity-en.png", Tab::Avatars, Sun, "en-US", with_fidelity),
			("avatar-keys.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.section = Section::Keys;
				let p = &mut s.profiles[0];
				keys::assign(p, &keys::Target::Burst("hearts".into()), &keys::Trigger::Sign("heart".into()));
				keys::assign(p, &keys::Target::Burst("confetti".into()), &keys::Trigger::Sign("clap".into()));
				keys::assign(p, &keys::Target::Burst("confetti".into()), &keys::Trigger::Key("F9".into()));
			}),
			("avatar-keys-clash.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.section = Section::Keys;
				for (i, key) in [(0, "F9"), (0, "Escape"), (1, "F9")] {
					let to = if key == "F9" { "confetti" } else { "hearts" };
					keys::assign(&mut s.profiles[i], &keys::Target::Burst(to.into()), &keys::Trigger::Key(key.into()));
				}
				s.renderers[0].live.taken_keys = vec!["F9".into()];
				s.settings.renderer_close_hotkey = "Escape".into();
			}),
			("avatar-keys-listen-en.png", Tab::Avatars, Sun, "en-US", |s| {
				s.section = Section::Keys;
				s.listening = Some(keys::Target::Burst("hearts".into()));
			}),
			("avatar-output.png", Tab::Avatars, Annular, "ja-JP", |s| s.section = Section::Output),
			("avatar-output-en.png", Tab::Avatars, Lunar, "en-US", |s| {
				s.section = Section::Output
			}),
			("dress.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.dressing = Some(dressing::Dressing::sample())
			}),
			("dress-reading.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.dressing.insert(dressing::Dressing::sample()).busy = Some(dressing::Busy::Reading)
			}),
			("dress-how-en.png", Tab::Avatars, Sun, "en-US", |s| {
				s.dressing.insert(dressing::Dressing::sample()).view = dressing::View::Outfit(0)
			}),
			("dress-mix.png", Tab::Avatars, Annular, "ja-JP", |s| {
				s.dressing.insert(dressing::Dressing::sample()).view = dressing::View::Mix(0)
			}),
			("dress-mix-en.png", Tab::Avatars, Sun, "en-US", |s| {
				let d = s.dressing.insert(dressing::Dressing::sample());
				(d.view, d.target, d.mixes[0].name) = (dressing::View::Mix(0), Some("Rin.unavatar".into()), "White boots".into());
			}),
			("dress-empty.png", Tab::Avatars, Lunar, "ja-JP", |s| {
				s.dressing.insert(dressing::Dressing::default()).files = vec!["RibbonDress_Rin.zip".into()]
			}),
			("ask-exit.png", Tab::Avatars, Annular, "ja-JP", |s| s.ask = Some(Ask::PutAway(2))),
			("settings-look.png", Tab::Settings, Lunar, "ja-JP", |_| {}),
			("settings-start.png", Tab::Settings, Annular, "ja-JP", |s| {
				s.pref = Pref::Start;
				s.settings.system_tray_enabled = true;
			}),
			("settings-records.png", Tab::Settings, Annular, "ja-JP", |s| s.pref = Pref::Records),
			("settings-about-en.png", Tab::Settings, Sun, "en-US", |s| s.pref = Pref::About),
		],
	)
}

struct ShellApp {
	window: Option<Arc<Window>>,
	surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
	fonts: FontSet,
	state: AppState,
	backend: mpsc::Sender<BackendCmd>,
	tray: TrayController,
	hits: Vec<(Action, Bounds)>,
	focus_order: Vec<ui::FocusTarget>,
	body: Option<Bounds>,
	max_scroll: f32,
	list_rect: Option<Bounds>,
	list_max: f32,
	/// 変換を受け取っている欄。
	ime_for: Option<FieldId>,
	search_ime: bool,
	ime_anchor: ImeAnchor,
	/// 欄の文字をなぞって選んでいる。
	selecting: bool,
	point_later: Option<(f32, bool)>,
	/// つまんでいるスライダーと、その溝の場所。
	sliding: Option<(usize, Bounds)>,
	clipboard: SystemClipboard,
	cursor: (f32, f32),
	scale: f32,
	mods: ModifiersState,
	last_dark: Option<bool>,
	/// 舞台を見ていると本体に伝えてある、絵の大きさ。
	watching: Option<(u32, u32, u32)>,
	/// 届いた絵を、次にまとめて描く時刻。
	picture_due: Option<Instant>,
	picture_painted: Instant,
}

impl ShellApp {
	fn fit_event(&mut self, event: &WindowEvent) -> bool {
		use Action::Fit;
		use fitting::Op;
		if let Some(ed) = self.state.fitting.as_mut().and_then(|r| r.editor.as_mut()).filter(|e| e.typing) {
			match event {
				WindowEvent::Ime(ime) => {
					let _ = ed.search.ime(ime);
					ed.hover(None);
					ed.filter();
					return true;
				}
				WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
					let _ = ed.search.keyboard(event, self.mods, &mut self.clipboard);
					return true;
				}
				_ => {}
			}
		}
		match event {
			WindowEvent::CursorMoved { position, .. } => {
				self.cursor = (position.x as f32 / self.scale, position.y as f32 / self.scale);
				let hit = self.hit_test(self.cursor.0, self.cursor.1);
				if let Some(ed) = self.state.fitting.as_mut().and_then(|r| r.editor.as_mut()) {
					if let Some(Fit(Op::Slide(i))) = self.state.pressed {
						if let Some((_, b)) = self.hits.iter().find(|(a, _)| Some(*a) == self.state.pressed) {
							ed.slide(i, ((self.cursor.0 - b.x) / b.w * 100.).round().clamp(0., 100.) as u8, false)
						}
						return true;
					}
					if hit != self.state.hovered && self.state.pressed.is_none() {
						ed.hover(hit)
					}
				}
				return false;
			}
			WindowEvent::Focused(false) | WindowEvent::CursorLeft { .. } => {
				if let Some(ed) = self.state.fitting.as_mut().and_then(|r| r.editor.as_mut()) {
					ed.hover(None)
				}
				self.state.pressed = None;
				self.state.hovered = None;
			}
			WindowEvent::MouseInput {
				button: MouseButton::Left,
				state,
				..
			} => {
				let hit = self.hit_test(self.cursor.0, self.cursor.1);
				let down = self.state.pressed;
				if hit == Some(Fit(Op::Overview)) || down == Some(Fit(Op::Overview)) {
					if *state == ElementState::Pressed {
						self.state.pressed = hit;
					} else {
						if hit == down
							&& let Some((_, b)) = self.hits.iter().find(|(a, _)| Some(*a) == hit)
							&& let Some(room) = self.state.fitting.as_mut()
							&& room.live
						{
							room.proof.track = false;
							room.lens
								.locate((self.cursor.0 - b.x) / b.w, (self.cursor.1 - b.y) / b.h, b.w / b.h);
							room.proof.update(room.lens);
						}
						self.state.pressed = None;
					}
					return true;
				}
				if let Some(ed) = self.state.fitting.as_mut().and_then(|r| r.editor.as_mut()) {
					ed.hover(None);
					if hit == Some(Fit(Op::Search))
						&& *state == ElementState::Pressed
						&& ed.typing
						&& let Some(view) = self
							.fonts
							.edit
							.as_ref()
							.filter(|v| v.action == Fit(Op::Search) && v.run.plan().display() == ed.search.value())
					{
						let _ = ed
							.search
							.point(view.run.plan(), self.cursor.0 - view.inner.x, view.scroll, self.mods.shift_key());
					}
					if let Some(action @ Fit(op @ (Op::Slide(_) | Op::Pick))) = hit
						&& let Some((_, b)) = self.hits.iter().find(|(a, _)| *a == action)
					{
						let x = (self.cursor.0 - b.x) / b.w;
						let y = (self.cursor.1 - b.y) / b.h;
						if *state == ElementState::Pressed {
							self.state.pressed = hit;
							if let Op::Slide(i) = op {
								ed.slide(i, (100. * x).round().clamp(0., 100.) as u8, true)
							}
						} else {
							if op == Op::Pick && hit == down {
								ed.pick(x, y)
							}
							self.state.pressed = None;
						}
						return true;
					}
				}
				return false;
			}
			WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
				let live = self.state.fitting.as_ref().is_some_and(|r| r.live);
				let Some(ed) = self.state.fitting.as_mut().and_then(|r| r.editor.as_mut()) else {
					if event.logical_key == Key::Named(NamedKey::Escape) {
						self.state.apply(Fit(Op::Back))
					}
					return true;
				};
				if live {
					match event.logical_key {
						Key::Named(NamedKey::Escape) => self.state.apply(Fit(Op::Live)),
						Key::Named(key @ (NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
							if let Some((_, b)) = self.hits.iter().find(|(a, _)| *a == Fit(Op::Overview))
								&& let Some(room) = self.state.fitting.as_mut()
							{
								let (dx, dy) = match key {
									NamedKey::ArrowLeft => (-1., 0.),
									NamedKey::ArrowRight => (1., 0.),
									NamedKey::ArrowUp => (0., -1.),
									_ => (0., 1.),
								};
								room.proof.track = false;
								room.lens.pan(dx, dy, b.w / b.h);
								room.proof.update(room.lens);
							}
						}
						Key::Character(ref key) if matches!(key.as_str(), "1" | "2" | "4" | "6") => {
							self.state.apply(Fit(Op::Magnify(key.as_bytes()[0] - b'0')))
						}
						Key::Named(NamedKey::Tab) => self.move_focus(self.mods.shift_key()),
						Key::Named(NamedKey::Enter | NamedKey::Space) => {
							if let Some(a @ Fit(Op::Live | Op::Back | Op::Magnify(_) | Op::Locate | Op::Proof)) = self.state.focused {
								self.state.apply(a)
							}
						}
						_ => {}
					}
					return true;
				}
				if ed.typing {
					if event.logical_key == Key::Named(NamedKey::Tab) && !ed.search.composing() {
						ed.typing = false;
					} else {
						match ed.search.keyboard(event, self.mods, &mut self.clipboard) {
							Ok(Reply::Submit) => ed.typing = false,
							Ok(Reply::Forward) if event.logical_key == Key::Named(NamedKey::Escape) => ed.typing = false,
							_ => {}
						}
					}
					ed.hover(None);
					ed.filter();
					return true;
				}
				let action = match &event.logical_key {
					Key::Named(NamedKey::Escape) if ed.trial.is_some() || ed.light.is_some() => {
						ed.hover(None);
						return true;
					}
					Key::Named(NamedKey::Escape) => Fit(Op::Back),
					Key::Named(NamedKey::Tab) => {
						self.move_focus(self.mods.shift_key());
						if let Some(ed) = self.state.fitting.as_mut().and_then(|r| r.editor.as_mut()) {
							ed.hover(self.state.focused)
						}
						return true;
					}
					Key::Named(NamedKey::Enter | NamedKey::Space) => {
						if let Some(a) = self.state.focused {
							a
						} else {
							return true;
						}
					}
					Key::Named(k @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) => {
						if let Some(Fit(Op::Slide(i))) = self.state.focused {
							let v = ed.values[i]
								.saturating_add_signed(if *k == NamedKey::ArrowLeft { -1 } else { 1 })
								.min(100);
							ed.hover(None);
							ed.slide(i, v, !event.repeat)
						}
						return true;
					}
					Key::Character(s) if self.mods.control_key() => match s.to_ascii_lowercase().as_str() {
						"s" => Fit(Op::Save),
						"z" => Fit(Op::Undo),
						"y" => Fit(Op::Redo),
						_ => return true,
					},
					_ => return true,
				};
				self.state.apply(action);
				self.flush_backend_cmds();
			}
			WindowEvent::CloseRequested
				if self
					.state
					.fitting
					.as_ref()
					.and_then(|r| r.editor.as_ref())
					.is_some_and(|e| e.dirty()) =>
			{
				self.state.apply(Fit(Op::Back))
			}
			WindowEvent::DroppedFile(_) | WindowEvent::MouseWheel { .. } => {}
			_ => return false,
		}
		true
	}

	fn hit_test(&self, x: f32, y: f32) -> Option<Action> {
		self.hits.iter().rev().find(|(_, b)| b.contains(x, y)).map(|(a, _)| *a)
	}

	fn flush_backend_cmds(&mut self) {
		for cmd in std::mem::take(&mut self.state.pending_cmds) {
			let _ = self.backend.send(cmd);
		}
		if let Some(text) = self.state.to_copy.take() {
			let done = self.clipboard.write(&text);
			self.state.copied(done.map_err(|e| format!("{e:?}")));
		}
	}

	/// 舞台が目に入る間だけ、姿を送ってもらう。
	fn sync_watch(&mut self) {
		let seen = self
			.window
			.as_ref()
			.filter(|w| w.is_visible() != Some(false) && w.is_minimized() != Some(true));
		let want = seen
			.filter(|_| {
				self.state.fitting.as_ref().is_none_or(|r| r.live) && self.state.tab != Tab::Settings && !self.state.renderers.is_empty()
			})
			.map(|w| {
				let size = w.inner_size();
				// 画面に出る大きさより細かい絵は要らない。
				let high = (size.height as f32 * 0.72) as u32;
				// 揺れを見る間だけ、なめらかに送ってもらう。
				let every = self.state.picture_every().as_millis() as u32;
				((size.width as f32 * 0.9) as u32, high.clamp(240, 900), every)
			});
		if want != self.watching {
			self.watching = want;
			let _ = self.backend.send(BackendCmd::WatchStage(want));
		}
	}

	fn slide_to_cursor(&mut self) {
		let Some((knob, track)) = self.sliding else { return };
		self.state.slide(knob, (self.cursor.0 - track.x) / track.w);
		self.flush_backend_cmds();
		if let Some(w) = &self.window {
			w.request_redraw();
		}
	}

	fn move_focus(&mut self, back: bool) {
		let n = self.focus_order.len();
		if n == 0 {
			return;
		}
		let at = self.state.focused.and_then(|f| self.focus_order.iter().position(|t| t.action == f));
		let next = match (at, back) {
			(Some(i), false) => (i + 1) % n,
			(Some(i), true) => (i + n - 1) % n,
			(None, false) => 0,
			(None, true) => n - 1,
		};
		let target = self.focus_order[next];
		self.scroll_by(target.list, target.reveal());
		self.state.focused = Some(target.action);
	}
	fn scroll_by(&mut self, list: bool, dy: f32) {
		if list {
			let pos = &mut self.state.list_scroll[AppState::tab_index(self.state.tab)];
			*pos = (*pos + dy).clamp(0., self.list_max);
		} else {
			self.state
				.set_current_scroll((self.state.current_scroll() + dy).clamp(0., self.max_scroll));
		}
		if let Some(w) = &self.window {
			w.request_redraw();
		}
	}

	/// 欄を移る時は、前の欄の変換を終わらせてから次を始める。
	fn sync_ime(&mut self) {
		let now = self.state.active_field.as_ref().map(|(id, _)| *id);
		let searching = self
			.state
			.fitting
			.as_ref()
			.and_then(|r| r.editor.as_ref())
			.is_some_and(|e| e.typing);
		if now == self.ime_for && searching == self.search_ime {
			return;
		}
		self.ime_anchor.reset();
		if let Some(w) = &self.window {
			if self.ime_for.is_some() || self.search_ime {
				w.set_ime_allowed(false);
			}
			if now.is_some() || searching {
				w.set_ime_allowed(true);
			}
		}
		self.ime_for = now;
		self.search_ime = searching;
	}

	/// 書いている欄の、押した場所へ移る。まだ描いていない欄なら、描いた後で移る。
	fn point_field(&mut self, x: f32, extend: bool) {
		let Some((id, field)) = &mut self.state.active_field else { return };
		let view = self
			.fonts
			.edit
			.as_ref()
			.filter(|e| e.action == Action::FocusField(*id) && e.run.plan().display() == field.value());
		let Some(view) = view else {
			self.point_later = Some((x, extend));
			return;
		};
		let _ = field.point(view.run.plan(), x - view.inner.x, view.scroll, extend);
		if let Some(w) = &self.window {
			w.request_redraw();
		}
	}

	fn show_window(&self) {
		if let Some(w) = &self.window {
			w.set_visible(true);
			w.set_minimized(false);
			w.focus_window();
			w.request_redraw();
		}
	}

	fn save_placement(&mut self) {
		if let Some(w) = &self.window {
			if w.is_minimized() == Some(true) || w.is_maximized() {
				return;
			}
			let sz = w.inner_size();
			let lw = (sz.width as f32 / self.scale).round().max(0.) as u32;
			let lh = (sz.height as f32 / self.scale).round().max(0.) as u32;
			let pos = w.outer_position().ok().map(|p| (p.x, p.y));
			self.state.persist_window_placement(pos, (lw, lh));
		}
	}

	fn request_exit(&mut self, event_loop: &ActiveEventLoop) {
		if !self.state.exit_now {
			self.state.leave();
		}
		// 保存していない変更があれば、窓を見せてたずねる。
		if !self.state.exit_now {
			self.show_window();
			return;
		}
		self.save_placement();
		let _ = self.backend.send(BackendCmd::Shutdown {
			// 描画が残ると、ファイルが空かず、更新できない。
			stop_renderers: self.state.settings.stop_all_on_console_exit || self.state.for_update,
		});
		if let Some(w) = &self.window {
			w.set_visible(false);
		}
		event_loop.exit();
	}

	fn paint(&mut self) {
		let (Some(win), Some(surface)) = (&self.window, &mut self.surface) else {
			return;
		};
		let dark = self.state.palette().is_dark;
		if self.last_dark != Some(dark) {
			win.set_theme(Some(if dark { WinitTheme::Dark } else { WinitTheme::Light }));
			self.last_dark = Some(dark);
		}
		self.tray.sync(
			self.state.settings.system_tray_enabled,
			self.state.brand.as_ref(),
			&self.state.i18n,
			self.state.renderers.len(),
		);
		let size = win.inner_size();
		if size.width == 0 || size.height == 0 {
			return;
		}
		let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
			return;
		};
		if surface.resize(w, h).is_err() {
			return;
		}
		let Ok(mut buffer) = surface.buffer_mut() else {
			return;
		};
		let out = ui::render(
			&mut buffer,
			size.width as usize,
			size.height as usize,
			self.scale,
			&mut self.fonts,
			&self.state,
		);
		self.hits = out.hits;
		self.focus_order = out.focus;
		self.body = out.body;
		if std::mem::take(&mut self.state.jump_pending)
			&& let (Some(y), Some(b)) = (out.anchor, out.body)
		{
			self.state
				.set_current_scroll((self.state.current_scroll() + y - b.y - 6.).clamp(0., out.max_scroll));
			win.request_redraw();
		}
		if self.state.focused.is_some_and(|f| !self.hits.iter().any(|(a, _)| *a == f)) {
			self.state.focused = None;
		}
		self.max_scroll = out.max_scroll;
		(self.list_rect, self.list_max) = (out.list_rect, out.list_max);
		let cur = self.state.current_scroll();
		if cur > self.max_scroll {
			self.state.set_current_scroll(self.max_scroll);
			win.request_redraw();
		}
		let list = &mut self.state.list_scroll[AppState::tab_index(self.state.tab)];
		if *list > self.list_max {
			*list = self.list_max;
			win.request_redraw();
		}
		let _ = buffer.present();
		self.sync_ime();
		if let Some((x, extend)) = self.point_later.take()
			&& self.fonts.edit.is_some()
		{
			self.point_field(x, extend);
		}
		if let (Some(view), Some(w)) = (&self.fonts.edit, &self.window) {
			self.ime_anchor.place(w, view.inner.x + view.anchor, view.inner.y, view.inner.h);
		}
		// 別の理由で描いた時に、届いていた絵も一緒に出ている。
		(self.picture_due, self.picture_painted) = (None, Instant::now());
	}
}

fn window_title(version: &str) -> String {
	format!("U.N. Avatar - {version}")
}

impl ApplicationHandler<AppEvent> for ShellApp {
	fn resumed(&mut self, event_loop: &ActiveEventLoop) {
		if self.window.is_some() {
			return;
		}
		let title = window_title(&self.state.version);
		let start_visible = !(self.state.settings.system_tray_enabled && self.state.settings.start_minimized_to_tray);
		let init_w = self.state.settings.window_w.unwrap_or(1360).max(980) as f64;
		let init_h = self.state.settings.window_h.unwrap_or(820).max(640) as f64;
		let mut attrs = Window::default_attributes()
			.with_title(title)
			.with_visible(start_visible)
			.with_inner_size(winit::dpi::LogicalSize::new(init_w, init_h))
			.with_min_inner_size(winit::dpi::LogicalSize::new(980.0, 640.0));
		if let (Some(wx), Some(wy)) = (self.state.settings.window_x, self.state.settings.window_y) {
			if wx > -10000 && wy > -10000 && wx < 20000 && wy < 20000 {
				attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(wx, wy));
			}
		}
		if let Some(brand) = &self.state.brand {
			if let Ok(icon) = WindowIcon::from_rgba(brand.rgba.clone(), brand.width as u32, brand.height as u32) {
				attrs = attrs.with_window_icon(Some(icon));
			}
		}
		let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
		// Safe OS theme detection via winit (no Win32 unsafe calls).
		if let Some(wt) = window.theme() {
			self.state.os_dark = Some(wt == WinitTheme::Dark);
		}
		let dark = self.state.palette().is_dark;
		window.set_theme(Some(if dark { WinitTheme::Dark } else { WinitTheme::Light }));
		let context = softbuffer::Context::new(window.clone()).expect("create softbuffer context");
		let surface = softbuffer::Surface::new(&context, window.clone()).expect("create softbuffer surface");
		self.scale = window.scale_factor() as f32;
		self.last_dark = Some(dark);
		self.window = Some(window.clone());
		self.surface = Some(surface);
		self.tray.sync(
			self.state.settings.system_tray_enabled,
			self.state.brand.as_ref(),
			&self.state.i18n,
			self.state.renderers.len(),
		);
		if self.state.settings.auto_launch_selected_on_startup && !self.state.profiles.is_empty() {
			self.state.apply(Action::Launch(self.state.selected_profile));
		}
		self.flush_backend_cmds();
		window.request_redraw();
	}

	fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
		if self.state.exit_now {
			self.request_exit(event_loop);
			return;
		}
		self.sync_watch();
		let now = Instant::now();
		if let Some(room) = &mut self.state.fitting {
			if room.tick(now)
				&& let Some(w) = &self.window
			{
				w.request_redraw()
			}
		}
		let shown = self.state.status_banner.is_some();
		let banner = self.state.age_banner(now);
		if self.state.dressing.as_ref().is_some_and(|d| d.progress().is_some()) {
			self.picture_due.get_or_insert(now + Duration::from_millis(100));
		}
		let due = self.picture_due.is_some_and(|due| now >= due);
		if (due || (shown && banner.is_none()))
			&& let Some(w) = &self.window
		{
			w.request_redraw();
		}
		if due {
			self.picture_due = None;
		}
		let fitting = self
			.state
			.fitting
			.as_ref()
			.filter(|r| r.waiting())
			.map(|_| now + Duration::from_millis(35));
		event_loop.set_control_flow(
			self.picture_due
				.into_iter()
				.chain(banner)
				.chain(fitting)
				.min()
				.map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
		);
	}

	fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
		match event {
			AppEvent::Backend(ev @ BackendEvent::Picture { .. }) => {
				self.state.handle_backend_event(ev);
				self.flush_backend_cmds();
				self.picture_due
					.get_or_insert(self.picture_painted + self.state.picture_every() - Duration::from_millis(10));
			}
			AppEvent::Backend(ev) => {
				self.state.handle_backend_event(ev);
				// 知らせを受けて出た頼み事は、次の操作を待たずに送る。
				self.flush_backend_cmds();
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			AppEvent::TrayShow => self.show_window(),
			AppEvent::TrayStopAll => {
				self.state.recall.clear();
				let _ = self.backend.send(BackendCmd::StopAll);
			}
			AppEvent::TrayQuit => self.request_exit(event_loop),
			AppEvent::UpdateQuit => {
				self.state.leave_for_update();
				if self.state.exit_now {
					return self.request_exit(event_loop);
				}
				self.show_window();
				// たずねている間は、UNPM を待たせない。答えて終われば、更新は続く。
				if let Err(error) = un_packagemanager::decline_close() {
					self.state
						.log(state::LogLevel::Warn, format!("UNPM was not told that the app stays open: {error}"));
				}
			}
		}
	}

	fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
		if self.state.fitting.is_some() && self.fit_event(&event) {
			if let Some(w) = &self.window {
				w.request_redraw()
			}
			return;
		}
		match event {
			WindowEvent::CloseRequested => {
				if self.state.settings.system_tray_enabled
					&& self.state.settings.close_to_tray_while_running
					&& !self.state.renderers.is_empty()
				{
					if let Some(w) = &self.window {
						w.set_visible(false);
					}
				} else {
					self.request_exit(event_loop);
				}
			}
			// ほかの窓へ移ったら、舞台のキーを休ませたままにしない。
			WindowEvent::Focused(false) if self.state.listening.is_some() => {
				self.state.stop_listening();
				self.flush_backend_cmds();
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::Focused(true) => {
				self.state.answer_request();
				self.flush_backend_cmds();
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::ThemeChanged(wt) => {
				self.state.os_dark = Some(wt == WinitTheme::Dark);
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
			WindowEvent::Resized(_) => {
				if let Some(w) = &self.window {
					if self.state.settings.system_tray_enabled && self.state.settings.minimize_to_tray && w.is_minimized() == Some(true) {
						w.set_visible(false);
					} else {
						w.request_redraw();
					}
				}
			}
			WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
				self.scale = scale_factor as f32;
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::RedrawRequested => self.paint(),
			WindowEvent::CursorMoved { position, .. } => {
				self.cursor = (position.x as f32 / self.scale, position.y as f32 / self.scale);
				if self.sliding.is_some() {
					self.slide_to_cursor();
					return;
				}
				if self.selecting {
					self.point_field(self.cursor.0, true);
					return;
				}
				let hit = self.hit_test(self.cursor.0, self.cursor.1);
				if hit != self.state.hovered {
					self.state.hovered = hit;
					if let Some(w) = &self.window {
						w.set_cursor(match hit {
							Some(Action::FocusField(_)) => CursorIcon::Text,
							Some(_) => CursorIcon::Pointer,
							None => CursorIcon::Default,
						});
						w.request_redraw();
					}
				}
			}
			WindowEvent::DroppedFile(path) => {
				self.state.receive(&path);
				self.flush_backend_cmds();
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::CursorLeft { .. } => {
				if self.state.hovered.take().is_some() || self.state.pressed.take().is_some() {
					if let Some(w) = &self.window {
						w.request_redraw();
					}
				}
			}
			WindowEvent::MouseInput {
				state: btn_state,
				button: MouseButton::Left,
				..
			} => {
				let hit = self.hit_test(self.cursor.0, self.cursor.1);
				match btn_state {
					ElementState::Pressed => {
						self.state.pressed = hit;
						self.state.focused = None;
						if let Some(action @ Action::Slide(knob)) = hit
							&& let Some((_, track)) = self.hits.iter().rev().find(|(a, _)| *a == action)
						{
							self.state.commit_active_field();
							self.sliding = Some((knob, *track));
							self.slide_to_cursor();
						}
						if let Some(Action::FocusField(id)) = hit {
							let same = self.state.active_field.as_ref().is_some_and(|(now, _)| *now == id);
							self.state.focus_field(id);
							self.state.focused = Some(Action::FocusField(id));
							self.sync_ime();
							self.selecting = true;
							self.point_field(self.cursor.0, same && self.mods.shift_key());
						}
						if hit.is_none() && self.state.active_field.is_some() {
							self.state.commit_active_field();
							self.sync_ime();
							self.flush_backend_cmds();
						}
						if let Some(w) = &self.window {
							w.request_redraw();
						}
					}
					ElementState::Released => {
						self.selecting = false;
						if let Some((knob, _)) = self.sliding.take() {
							self.state.slide_ended(knob);
							self.flush_backend_cmds();
						}
						let down = self.state.pressed.take();
						let mut dirty = down.is_some();
						if down.is_some() && down == hit {
							if let Some(action) = hit {
								self.state.apply(action);
								self.sync_ime();
								self.flush_backend_cmds();
								dirty = true;
							}
						}
						if dirty {
							if let Some(w) = &self.window {
								w.request_redraw();
							}
						}
					}
				}
			}
			WindowEvent::MouseWheel { delta, .. } => {
				let dy = match delta {
					MouseScrollDelta::LineDelta(_, y) => -y * 42.0,
					MouseScrollDelta::PixelDelta(pos) => -pos.y as f32 / self.scale,
				};
				if self.state.ask.is_some() {
					return;
				}
				if self.list_rect.is_some_and(|r| r.contains(self.cursor.0, self.cursor.1)) {
					let list = &mut self.state.list_scroll[AppState::tab_index(self.state.tab)];
					*list = (*list + dy).clamp(0., self.list_max);
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				if !self.body.is_some_and(|b| b.contains(self.cursor.0, self.cursor.1)) {
					return;
				}
				let cur = self.state.current_scroll();
				let next = (cur + dy).clamp(0., self.max_scroll);
				if (next - cur).abs() > 0.5 {
					self.state.set_current_scroll(next);
					if let Some(w) = &self.window {
						w.request_redraw();
					}
				}
			}
			WindowEvent::Ime(ime) => {
				if let Some((_, ref mut field)) = self.state.active_field {
					let _ = field.ime(&ime);
					if let Some(w) = &self.window {
						w.request_redraw();
					}
				}
			}
			// 変換を決めた Enter を、放すまで覚えている。
			WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
				if let Some((_, field)) = &mut self.state.active_field {
					let _ = field.keyboard(&event, self.mods, &mut self.clipboard);
				}
			}
			WindowEvent::KeyboardInput { event, .. } => {
				// たずねている間は、答えだけを受け取る。
				if self.state.ask.is_some() {
					match &event.logical_key {
						Key::Named(NamedKey::Escape) => self.state.apply(Action::Answer(2)),
						Key::Named(NamedKey::Tab) => self.move_focus(self.mods.shift_key()),
						Key::Named(NamedKey::Enter | NamedKey::Space) => {
							// 窓の後ろの操作は、たずねている間は動かさない。
							if let Some(action @ Action::Answer(_)) = self.state.focused.take() {
								self.state.apply(action);
							}
						}
						_ => {}
					}
					self.flush_backend_cmds();
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				if self.state.listening.is_some() {
					if let PhysicalKey::Code(code) = event.physical_key
						&& !event.repeat
					{
						self.state.heard_key(code, self.mods);
					}
					self.flush_backend_cmds();
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				let typing = match &self.state.active_field {
					None => Typing::No,
					Some((_, field)) if field.composing() => Typing::Composing,
					Some(_) => Typing::Field,
				};
				let act = controls::key(&event.logical_key, event.physical_key, self.mods)
					.and_then(|input| CONTROLS.key(input, event.repeat, typing));
				if act == Some(Target::App(Act::Save)) && self.state.tab == Tab::Avatars {
					// 文字を入力している途中でも、その文字ごと保存する。
					if self.state.active_field.is_some() {
						self.state.commit_active_field();
						self.sync_ime();
					}
					self.state.apply(Action::Save);
					self.flush_backend_cmds();
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				if typing == Typing::Field && event.logical_key == Key::Named(NamedKey::Tab) {
					self.state.commit_active_field();
					self.sync_ime();
					self.move_focus(self.mods.shift_key());
					self.flush_backend_cmds();
					return;
				}
				if self.state.active_field.is_some() {
					let (mut commit, mut dirty) = (false, true);
					if let Some((_, ref mut field)) = self.state.active_field {
						match field.keyboard(&event, self.mods, &mut self.clipboard) {
							Ok(Reply::Submit) => commit = true,
							Ok(Reply::Forward) => commit = event.logical_key == Key::Named(NamedKey::Escape),
							Ok(_) => {}
							// 貼り付けられない物などは、何も変えない。
							Err(_) => dirty = false,
						}
					}
					if commit {
						self.state.commit_active_field();
						self.sync_ime();
						self.flush_backend_cmds();
					}
					if dirty {
						if let Some(w) = &self.window {
							w.request_redraw();
						}
					}
					return;
				}

				if let Key::Named(key @ (NamedKey::PageUp | NamedKey::PageDown)) = event.logical_key {
					let list = self
						.state
						.focused
						.and_then(|f| self.focus_order.iter().find(|t| t.action == f))
						.map_or_else(
							|| self.list_rect.is_some_and(|b| b.contains(self.cursor.0, self.cursor.1)),
							|t| t.list,
						);
					if let Some(b) = if list { self.list_rect } else { self.body } {
						self.scroll_by(list, (b.h - 40.).max(1.) * if key == NamedKey::PageUp { -1. } else { 1. });
					}
					return;
				}
				// Global shortcuts when not editing a text field.
				let mut dirty = true;
				match &event.logical_key {
					// 修飾キーと一緒なら、ほかの割り当て。
					Key::Character(c) if matches!(c.as_str(), "1" | "2" | "3") && !(self.mods - ModifiersState::SHIFT).is_empty() => {
						dirty = false
					}
					Key::Character(c) => match c.to_ascii_lowercase().as_str() {
						"1" => self.state.apply(Action::Nav(Tab::Home)),
						"2" => self.state.apply(Action::Nav(Tab::Avatars)),
						"3" => self.state.apply(Action::Nav(Tab::Settings)),
						_ => dirty = false,
					},
					Key::Named(NamedKey::Tab) => self.move_focus(self.mods.shift_key()),
					Key::Named(key @ (NamedKey::ArrowLeft | NamedKey::ArrowRight))
						if matches!(self.state.focused, Some(Action::Slide(_))) =>
					{
						if let Some(Action::Slide(knob)) = self.state.focused {
							self.state.nudge(knob, if *key == NamedKey::ArrowLeft { -1. } else { 1. });
						}
					}
					Key::Named(NamedKey::Enter | NamedKey::Space) if self.state.focused.is_some() => {
						if let Some(action) = self.state.focused.filter(|f| self.hits.iter().any(|(a, _)| a == f)) {
							self.state.apply(action);
							self.sync_ime();
						}
					}
					Key::Named(NamedKey::Escape) => {
						self.state.focused = None;
						self.state.status_banner = None;
					}
					_ => dirty = false,
				}
				if dirty {
					self.flush_backend_cmds();
					if let Some(w) = &self.window {
						w.request_redraw();
					}
				}
			}
			_ => {}
		}
	}
}

fn main() {
	let args: Vec<String> = std::env::args().skip(1).collect();
	if let Some(idx) = args.iter().position(|a| a == "--preview-screenshot") {
		let dir = args.get(idx + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("preview"));
		if let Err(err) = render_preview_screenshots(&dir) {
			eprintln!("{err}");
			std::process::exit(1);
		}
		return;
	}
	// UNPM `.unpm-transaction` startup guard (fail-closed before reading settings or spawning renderers).
	match unpm_guard::check_current_exe() {
		unpm_guard::GuardStatus::Clear => {}
		unpm_guard::GuardStatus::Interrupted | unpm_guard::GuardStatus::CheckFailed(_) => {
			let i18n = i18n::I18n::new("system", true);
			let _ = rfd::MessageDialog::new()
				.set_level(rfd::MessageLevel::Error)
				.set_title(i18n.tr(i18n::Msg::GuardBlockedTitle))
				.set_description(i18n.tr(i18n::Msg::GuardBlockedBody))
				.show();
			std::process::exit(1);
		}
	}
	// An avatar's own menu asks for the page of that avatar.
	let page = args
		.iter()
		.position(|a| a == "--open-profile-manifest")
		.and_then(|at| args.get(at + 1))
		.map(std::path::Path::new);
	let title = window_title(env!("CARGO_PKG_VERSION"));
	let place = un_avatar_core::config_dir();
	let Some(_only) = single::claim(&place, page, || single::show_existing(&title)) else {
		return;
	};

	let fonts = load_font_set().expect("load fonts");
	let event_loop = EventLoop::<AppEvent>::with_user_event().build().expect("create event loop");
	let proxy = event_loop.create_proxy();
	let (backend, worker) = spawn_backend(proxy.clone());
	let mut state = AppState::new(fonts.has_japanese, None);
	if let Some(path) = page {
		state.open_avatar_file(path);
	}
	let quit = proxy.clone();
	if let Err(error) = un_packagemanager::on_close_request(move || {
		let _ = quit.send_event(AppEvent::UpdateQuit);
	}) {
		state.log(state::LogLevel::Warn, format!("UNPM cannot close this app for an update: {error}"));
	}
	let tray = TrayController::new(proxy);

	let mut app = ShellApp {
		window: None,
		surface: None,
		fonts,
		state,
		backend,
		tray,
		hits: Vec::new(),
		focus_order: Vec::new(),
		body: None,
		max_scroll: 0.,
		list_rect: None,
		list_max: 0.,
		ime_for: None,
		search_ime: false,
		ime_anchor: ImeAnchor::default(),
		selecting: false,
		point_later: None,
		sliding: None,
		clipboard: SystemClipboard::default(),
		cursor: (0., 0.),
		scale: 1.,
		mods: ModifiersState::empty(),
		last_dark: None,
		watching: None,
		picture_due: None,
		picture_painted: Instant::now(),
	};
	let _ = event_loop.run_app(&mut app);
	// 窓はもう見えない。アバターの片付けが終わるのを待つ。
	drop(app);
	let _ = worker.join();
}

#[cfg(test)]
mod navigation_tests {
	use super::*;
	use crate::knobs::Section;

	fn sample() -> AppState {
		AppState::preview_sample(Tab::Avatars, ThemePreference::AnnularEclipse, "ja-JP")
	}

	#[test]
	fn scroll_belongs_to_profile_section_and_preference() {
		let mut s = sample();
		s.set_current_scroll(156.);
		s.apply(Action::SelectSection(Section::Motion));
		assert_eq!(s.current_scroll(), 0.);
		s.set_current_scroll(440.);
		for _ in 0..10 {
			s.apply(Action::SelectAvatar(1));
			assert_eq!(s.current_scroll(), 0.);
			s.apply(Action::SelectAvatar(0));
			assert_eq!(s.current_scroll(), 440.);
			s.apply(Action::SelectSection(Section::Basic));
			assert_eq!(s.current_scroll(), 156.);
			s.apply(Action::SelectSection(Section::Motion));
		}
		s.apply(Action::Nav(Tab::Settings));
		s.apply(Action::SelectPref(state::Pref::Start));
		s.set_current_scroll(72.);
		s.apply(Action::SelectPref(state::Pref::Look));
		assert_eq!(s.current_scroll(), 0.);
		s.apply(Action::SelectPref(state::Pref::Start));
		assert_eq!(s.current_scroll(), 72.);
	}
	#[test]
	fn output_failure_precedes_normal_motion() {
		let mut s = sample();
		let name = s.renderers[1].profile_name.clone();
		s.renderers[1].spout_failing = true;
		let (title, detail) = s.stage_heading();
		assert!(title.contains("Spout2") && title.contains('1') && detail.contains(&name));
		s.renderers[0].spout_failing = true;
		assert!(s.stage_heading().0.contains('2'));
	}
	#[test]
	fn undo_deletion_preserves_entire_mix() {
		let mut d = dressing::Dressing::sample();
		let original = d.mixes.clone();
		assert!(!original.is_empty());
		d.view = dressing::View::Mix(0);
		d.drop_mix();
		assert_eq!(d.mixes.len() + 1, original.len());
		d.restore_mix();
		assert_eq!(d.mixes, original);
		assert!(d.removed_mix.is_none());
	}
	#[test]
	fn log_selection_survives_new_rows() {
		let mut s = sample();
		s.log(state::LogLevel::Error, "one".into());
		let id = s.logs.last().unwrap().id;
		s.log(state::LogLevel::Info, "two".into());
		s.apply(Action::OpenLog(id));
		s.apply(Action::CopyLog);
		assert_eq!(s.to_copy.as_deref(), Some("one"));
		s.apply(Action::CloseLog);
		assert!(s.log_detail.is_none());
	}

	#[test]
	fn tabs_stay_visible_and_disjoint_from_body_and_list() {
		let mut fonts = load_font_set().unwrap();
		for (w, h, scale) in [(980, 640, 1.), (1130, 700, 1.5), (1180, 700, 1.), (1360, 820, 2.), (1920, 1080, 1.)] {
			let (pw, ph) = ((w as f32 * scale) as usize, (h as f32 * scale) as usize);
			let mut buf = vec![0; pw * ph];
			for (lang, theme) in [("ja-JP", ThemePreference::AnnularEclipse), ("en-US", ThemePreference::MidnightSun)] {
				let mut s = AppState::preview_sample(Tab::Avatars, theme, lang);
				with_devices(&mut s);
				s.archived = (0..14)
					.map(|i| archive::Archived {
						file: PathBuf::new(),
						id: format!("archived-{i}"),
						name: i.to_string(),
					})
					.collect();
				for (section, _) in knobs::SECTIONS {
					s.section = section;
					s.set_current_scroll(0.);
					let first = ui::render(&mut buf, pw, ph, scale, &mut fonts, &s);
					let last = first.focus.iter().find(|t| t.action == Action::PutBack(13)).unwrap();
					assert!(last.list);
					s.list_scroll[AppState::tab_index(Tab::Avatars)] = first.list_max;
					s.set_current_scroll(first.max_scroll);
					let end = ui::render(&mut buf, pw, ph, scale, &mut fonts, &s);
					assert!(end.hits.iter().any(|(a, _)| *a == Action::PutBack(13)));
					let tabs = |frame: &ui::FrameOutput| {
						frame
							.hits
							.iter()
							.filter_map(|(a, b)| matches!(a, Action::SelectSection(_)).then_some((b.x, b.y, b.w, b.h)))
							.collect::<Vec<_>>()
					};
					let header = tabs(&first);
					assert_eq!(header.len(), 6);
					assert_eq!(header, tabs(&end));
					let body = end.body.unwrap();
					assert!(body.h > 120.);
					for (x, y, width, height) in header {
						assert!(x >= body.x && x + width <= body.right() + 0.01 && y + height < body.y);
					}
				}
			}
		}
	}
}
