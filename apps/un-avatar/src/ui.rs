//! 窓の描画。共通の部品と上部をここに置き、画面ごとの中身は `ui/` に分ける。

use crate::i18n::Msg;
use crate::state::{Action, AppState, Tab};
use crate::theme::{ResolvedPalette, Richness};
use std::sync::Arc;
use unuit::{Bounds, area};
use unuit_ui::Mode;
use unuit_ui::software::{Canvas, Fonts, Run, mix_rgb};
use unuit_ui::standard::{Prepared, Surface};

mod fitting;
pub(crate) mod pages;
mod stage;

pub const HEADER_H: f32 = 64.;

pub struct FontSet {
	pub regular: Fonts,
	pub bold: Fonts,
	/// 見出しの明朝。
	pub display: Fonts,
	pub backdrop: Backdrop,
	pub edit: Option<EditView>,
	pub has_japanese: bool,
}

/// 書いている欄が、どう描かれたか。押した場所の文字と、変換候補を出す場所を決めるのに使う。
pub struct EditView {
	pub action: Action,
	pub run: Arc<Run>,
	/// 文字の見える範囲。
	pub inner: Bounds,
	pub scroll: f32,
	/// 欄の左端から、書いている場所まで。
	pub anchor: f32,
}

/// 光のにじむ背景と舞台の照明。変わった時だけ描き直し、ふだんは写すだけにする。
#[derive(Default)]
pub struct Backdrop {
	key: Option<(usize, usize, u32, ResolvedPalette, Option<(usize, usize)>)>,
	pixels: Vec<u32>,
}

/// 中身を送れる範囲。
#[derive(Clone, Copy)]
struct Region {
	bounds: Bounds,
}

#[derive(Clone, Copy)]
pub struct FocusTarget {
	pub action: Action,
	pub bounds: Bounds,
	pub clip: Option<Bounds>,
	pub list: bool,
}
impl FocusTarget {
	pub fn reveal(self) -> f32 {
		let Some(c) = self.clip else { return 0. };
		if self.bounds.y < c.y {
			self.bounds.y - c.y
		} else {
			(self.bounds.bottom() - c.bottom()).max(0.)
		}
	}
}
pub struct FrameOutput {
	pub focus: Vec<FocusTarget>,
	pub body: Option<Bounds>,
	pub anchor: Option<f32>,
	pub hits: Vec<(Action, Bounds)>,
	pub max_scroll: f32,
	/// 左の一覧の場所と、送れる量。
	pub list_rect: Option<Bounds>,
	pub list_max: f32,
}

struct Painter<'a> {
	pixels: &'a mut [u32],
	stride: usize,
	scale: f32,
	fonts: &'a mut FontSet,
	p: ResolvedPalette,
	state: &'a AppState,
	hits: Vec<(Action, Bounds)>,
	focus: Vec<FocusTarget>,
	in_list: bool,
	anchor: Option<f32>,
	clip: Option<Bounds>,
	region: Option<Region>,
	list: Option<(Region, f32)>,
}

impl<'a> Painter<'a> {
	fn canvas(&mut self, bold: bool) -> Canvas<'_> {
		let f = if bold { &mut self.fonts.bold } else { &mut self.fonts.regular };
		Canvas::new(self.pixels, self.stride, self.scale, f).expect("valid frame buffer")
	}

	fn with_clip<R>(&mut self, b: Bounds, draw: impl FnOnce(&mut Self) -> R) -> R {
		let prev = self.clip;
		// 枠の中の枠は、外の枠からはみ出させない。
		self.clip = Some(prev.map_or(b, |outer| {
			let (x, y) = (b.x.max(outer.x), b.y.max(outer.y));
			area(
				x,
				y,
				(b.right().min(outer.right()) - x).max(0.),
				(b.bottom().min(outer.bottom()) - y).max(0.),
			)
		}));
		let out = draw(self);
		self.clip = prev;
		out
	}

	fn run_clipped<R>(&mut self, bold: bool, f: impl FnOnce(&mut Canvas<'_>) -> R) -> R {
		let clip = self.clip;
		let mut c = self.canvas(bold);
		if let Some(cb) = clip {
			c.clipped(cb, f).expect("valid clip")
		} else {
			f(&mut c)
		}
	}

	fn fill_bg(&mut self, color: u32) {
		self.run_clipped(false, |c| c.fill_bg(color));
	}

	fn rect(&mut self, b: Bounds, r: f32, color: u32, alpha: f32, stroke: f32) {
		self.run_clipped(false, |c| c.rect_alpha(b, r, color, alpha, stroke));
	}

	fn grad(&mut self, b: Bounds, r: f32, start: u32, end: u32, angle: f32, alpha: f32) {
		self.run_clipped(false, |c| c.rect_gradient(b, r, start, end, angle, alpha));
	}

	fn glow(&mut self, b: Bounds, r: f32, spread: f32, color: u32, alpha: f32) {
		self.run_clipped(false, |c| c.glow(b, r, spread, color, alpha));
	}

	fn circle(&mut self, cx: f32, cy: f32, r: f32, color: u32, alpha: f32, stroke: f32) {
		self.run_clipped(false, |c| c.circle(cx, cy, r, color, alpha, stroke));
	}

	fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, t: f32, color: u32, alpha: f32) {
		self.run_clipped(false, |c| c.line(x0, y0, x1, y1, t, color, alpha));
	}

	fn text_w(&mut self, text: &str, size: f32, bold: bool) -> f32 {
		let mut c = self.canvas(bold);
		c.text_size(text, size, 0.).map(|(w, _)| w).unwrap_or(0.)
	}

	fn text(&mut self, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool, color: u32, label: &str) {
		if w <= 1. || h <= 1. || label.is_empty() {
			return;
		}
		let b = area(x, y, w, h);
		self.run_clipped(bold, |c| {
			if let Ok(run) = c.prepare(label, size, h, Mode::End(w)) {
				c.text(b, &run, color, 0.);
			}
		});
	}

	fn text_center(&mut self, b: Bounds, size: f32, bold: bool, color: u32, label: &str) {
		if b.w <= 1. || label.is_empty() {
			return;
		}
		self.run_clipped(bold, |c| {
			if let Ok(run) = c.prepare(label, size, b.h, Mode::End(b.w)) {
				let tw = run.plan().lines().next().map_or(0., |l| l.width());
				let aligned = area(b.x + (b.w - tw) * 0.5, b.y, b.w, b.h);
				c.text(aligned, &run, color, 0.);
			}
		});
	}

	fn hit(&mut self, action: Action, b: Bounds) {
		// A stage portrait and its badge are two hit areas for one keyboard stop.
		if matches!(action, Action::OpenLog(_)) || !self.focus.iter().any(|t| t.action == action) {
			self.focus.push(FocusTarget {
				action,
				bounds: b,
				clip: self.clip,
				list: self.in_list,
			});
		}
		if let Some(cb) = self.clip {
			let l = b.x.max(cb.x);
			let t = b.y.max(cb.y);
			let r = b.right().min(cb.right());
			let bot = b.bottom().min(cb.bottom());
			if r > l && bot > t {
				self.hits.push((action, area(l, t, r - l, bot - t)));
			}
		} else {
			self.hits.push((action, b));
		}
	}

	fn heading(&mut self, b: Bounds, size: f32, color: u32, label: &str) {
		let mut c = Canvas::new(self.pixels, self.stride, self.scale, &mut self.fonts.display).expect("valid frame buffer");
		if let Ok(run) = c.prepare(label, size, b.h, Mode::End(b.w)) {
			c.text(b, &run, color, 0.);
		}
	}

	/// 幅で折り返す。入り切らない最後の行は、描く側が末尾を省く。
	fn wrap(&mut self, text: &str, size: f32, bold: bool, width: f32, max_lines: usize) -> Vec<String> {
		let mut lines = vec![String::new()];
		// 欧文は語で、和文は字で切る。
		let mut units: Vec<String> = Vec::new();
		for ch in text.chars().map(|c| if c == '\n' { ' ' } else { c }) {
			match units.last_mut() {
				Some(last) if ch.is_ascii() && ch != ' ' && last.ends_with(|c: char| c.is_ascii() && c != ' ') => last.push(ch),
				Some(last) if "、。」』）！？ー…".contains(ch) => last.push(ch),
				_ => units.push(ch.to_string()),
			}
		}
		for unit in units {
			let line = lines.last().expect("one line exists");
			let next = format!("{line}{unit}");
			if !line.is_empty() && lines.len() < max_lines && self.text_w(&next, size, bold) > width {
				lines.push(unit.trim_start().to_string());
			} else {
				*lines.last_mut().expect("one line exists") = next;
			}
		}
		lines
	}

	/// 静かな板。
	fn plate(&mut self, b: Bounds, action: Action, solid: bool) {
		let p = self.p;
		let hot = self.is_hot(action);
		let fill = if self.is_down(action) {
			p.card_selected
		} else if hot {
			p.card_hover
		} else {
			p.card_elevated
		};
		self.rect(b, 12., fill, if solid || hot { 0.86 } else { 0.30 }, 0.);
		self.rect(b, 12., if hot { p.text_secondary } else { p.border }, 0.9, 1.);
	}

	/// スライダーの溝とつまみ。`at` は 0 から 1。
	pub(super) fn track(&mut self, b: Bounds, action: Action, at: f32) {
		let c = self.p;
		let (cy, x) = (b.center().1, b.x + b.w * at);
		self.rect(area(b.x, cy - 2.5, b.w, 5.), 2.5, c.input_bg, 1., 0.);
		self.rect(area(b.x, cy - 2.5, b.w, 5.), 2.5, c.border, 0.9, 1.);
		self.rect(area(b.x, cy - 2.5, (b.w * at).max(5.), 5.), 2.5, c.key_primary, 0.95, 0.);
		let r = if self.is_hot(action) || self.is_down(action) { 9.5 } else { 8.5 };
		self.circle(x, cy, r, c.text, 1., 0.);
		self.circle(x, cy, r, c.key_primary, 1., 2.);
		self.hit(action, b);
	}

	/// 金は、いま必要な次の一手だけに使う。
	fn key_button(&mut self, b: Bounds, label: &str, action: Action, gold: bool) {
		if gold {
			let gk = self.p.gold_key;
			let hot = self.is_hot(action);
			let face = area(b.x, b.y + if self.is_down(action) { 1. } else { 0. }, b.w, b.h - 1.);
			if self.p.is_dark {
				self.glow(b, 13., 12., gk.face_bottom, 0.20);
			}
			self.grad(
				face,
				13.,
				if hot { mix_rgb(gk.face_top, 0xffffff, 0.2) } else { gk.face_top },
				gk.face_bottom,
				90.,
				1.,
			);
			self.text_center(face, 15., true, gk.ink, label);
		} else {
			self.plate(b, action, true);
			self.text_center(b, 13., true, self.p.text, label);
		}
		self.hit(action, b);
	}

	fn is_hot(&self, action: Action) -> bool {
		self.state.hovered == Some(action)
	}

	fn is_down(&self, action: Action) -> bool {
		self.state.pressed == Some(action)
	}

	fn brand_art(&mut self, dst: Bounds, radius: f32) {
		let p = self.p;
		self.glow(dst, radius, 10., p.key_primary, if p.is_dark { 0.24 } else { 0.16 });
		if let Some(art) = &self.state.brand {
			let rgba = art.rgba.as_slice();
			let w = art.width;
			let h = art.height;
			let clip = self.clip;
			let f = &mut self.fonts.regular;
			let mut c = Canvas::new(self.pixels, self.stride, self.scale, f).expect("valid frame buffer");
			if let Some(cb) = clip {
				let _ = c.clipped(cb, |c| c.blit_rgba(rgba, w, h, dst, 255));
			} else {
				let _ = c.blit_rgba(rgba, w, h, dst, 255);
			}
		} else {
			self.rect(dst, radius, p.key_primary, 1., 0.);
		}
	}

	fn draw_atmosphere(&mut self, x: f32, y: f32, w: f32, h: f32) {
		let p = self.p;
		if p.richness == Richness::UnSimple {
			return;
		}
		// True 1-call elliptical radial gradients via UNUIT 2.0 `expressive`.
		let strength = (p.atmo.glow_strength as f32 / 255.) * if p.richness == Richness::UnRich { 0.42 } else { 0.22 };
		let glows = [
			(x + w * 0.16, y + h * 0.06, w * 0.48, h * 0.46, p.atmo.glow_a),
			(x + w * 0.86, y + h * 0.16, w * 0.44, h * 0.44, p.atmo.glow_b),
			(x + w * 0.56, y + h * 0.94, w * 0.46, h * 0.40, p.atmo.glow_c),
		];
		self.run_clipped(false, |c| {
			for (cx, cy, rx, ry, col) in glows {
				c.radial_gradient(cx, cy, rx.max(1.), ry.max(1.), col, strength, col, 0.);
			}
		});
	}
}

/// キーボードで選んでいる操作の枠。
fn draw_focus(ui: &mut Painter<'_>) {
	let Some(b) = ui
		.state
		.focused
		.and_then(|f| ui.hits.iter().rev().find(|(a, _)| *a == f))
		.map(|(_, b)| *b)
	else {
		return;
	};
	let ring = area(b.x - 3., b.y - 3., b.w + 6., b.h + 6.);
	ui.rect(ring, 14., ui.p.border_focus, 0.96, 2.);
}

pub fn render(pixels: &mut [u32], width_px: usize, height_px: usize, scale: f32, fonts: &mut FontSet, state: &AppState) -> FrameOutput {
	let w = width_px as f32 / scale;
	let h = height_px as f32 / scale;
	let p = state.palette();

	let mut ui = Painter {
		pixels,
		stride: width_px,
		scale,
		fonts,
		p,
		state,
		hits: Vec::with_capacity(64),
		focus: Vec::with_capacity(64),
		in_list: false,
		anchor: None,
		clip: None,
		region: None,
		list: None,
	};

	let lights = (state.tab == Tab::Home).then(|| {
		let selected = state
			.stage_selected()
			.and_then(|id| state.renderers.iter().position(|r| r.id == id))
			.unwrap_or(0);
		(state.renderers.len(), selected)
	});
	let key = Some((width_px, height_px, scale.to_bits(), p, lights));
	if ui.fonts.backdrop.key == key {
		ui.pixels.copy_from_slice(&ui.fonts.backdrop.pixels);
	} else {
		ui.fill_bg(p.bg);
		ui.draw_atmosphere(0., 0., w, h);
		if let Some((count, selected)) = lights {
			stage::draw_lights(&mut ui, &stage::Layout::new(w, h, count), selected);
		}
		ui.fonts.backdrop.pixels = ui.pixels.to_vec();
		ui.fonts.backdrop.key = key;
	}
	if let Some(room) = &state.fitting {
		if !room.editor.as_ref().is_some_and(|ed| ed.typing) {
			ui.fonts.edit = None;
		}
		fitting::draw(&mut ui, room, w, h);
		draw_focus(&mut ui);
		return FrameOutput {
			focus: ui.focus,
			body: None,
			anchor: None,
			hits: ui.hits,
			max_scroll: 0.,
			list_rect: None,
			list_max: 0.,
		};
	}
	draw_header(&mut ui, w);
	if state.active_field.is_none() {
		ui.fonts.edit = None;
	}

	let max_scroll = match state.tab {
		Tab::Home => stage::draw(&mut ui, w, h),
		Tab::Avatars => pages::avatars(&mut ui, w, h),
		Tab::Settings => pages::preferences(&mut ui, w, h),
	};
	if state.ask.is_none() {
		let (body, side) = (ui.region, ui.list);
		let mut indicator = |b: Bounds, offset: f32, max: f32| {
			if max <= 0. {
				return;
			}
			let height = (b.h * b.h / (max + b.h)).clamp(18., b.h.max(18.));
			let y = b.y + (b.h - height) * (offset / max).clamp(0., 1.);
			ui.rect(area(b.right() + 3., y, 3., height), 1.5, ui.p.text_muted, 0.8, 0.);
		};
		if let Some(region) = body {
			indicator(region.bounds, state.current_scroll(), max_scroll);
		}
		if let Some((list, max)) = side {
			indicator(list.bounds, state.list_scroll[AppState::tab_index(state.tab)], max);
		}
	}
	draw_toast(&mut ui, w, h);
	pages::ask(&mut ui, w, h);
	draw_focus(&mut ui);
	FrameOutput {
		focus: ui.focus,
		anchor: ui.anchor,
		body: ui.region.map(|r| r.bounds),
		hits: ui.hits,
		max_scroll,
		list_rect: ui.list.map(|(r, _)| r.bounds),
		list_max: ui.list.map_or(0., |(_, max)| max),
	}
}

/// 全画面で共通の上部。U.N. Connect と同じ形にそろえてある。
fn draw_header(ui: &mut Painter<'_>, fw: f32) {
	let s = ui.state;
	let p = ui.p;
	ui.brand_art(area(32., 17., 30., 30.), 8.);
	ui.text(74., 17., 120., 30., 15., true, p.text, "U.N. Avatar");
	let tab = |ui: &mut Painter<'_>, x: f32, tab: Tab, msg: Msg| -> f32 {
		let label = s.i18n.tr(msg);
		let active = s.tab == tab;
		let action = Action::Nav(tab);
		let w = ui.text_w(label, 14., active) + 30.;
		let color = if active || ui.is_hot(action) { p.text } else { p.text_secondary };
		ui.text(x + 15., 12., w, 40., 14., active, color, label);
		if active {
			ui.rect(area(x + 15., 47., w - 30., 2.), 1., p.text, 1., 0.);
		}
		ui.hit(action, area(x, 12., w, 40.));
		w
	};
	let mut x = 196.;
	for (t, msg) in [(Tab::Home, Msg::NavStage), (Tab::Avatars, Msg::NavAvatars)] {
		x += tab(ui, x, t, msg);
	}
	let settings = ui.text_w(s.tr(Msg::NavSettings), 14., s.tab == Tab::Settings) + 30.;
	tab(ui, fw - 17. - settings, Tab::Settings, Msg::NavSettings);
}

fn draw_toast(ui: &mut Painter<'_>, fw: f32, fh: f32) {
	let Some(text) = ui.state.status_banner.clone() else { return };
	let p = ui.p;
	let w = (ui.text_w(&text, 13., true) + 74.).min(fw - 64.);
	let b = area((fw - w) * 0.5, fh - 150., w, 50.);
	ui.glow(b, 12., 14., 0x000000, 0.3);
	ui.rect(b, 12., p.card_elevated, 1., 0.);
	ui.rect(b, 12., p.key_primary, 0.8, 1.1);
	ui.text(b.x + 18., b.y, b.w - 66., b.h, 13., true, p.text, &text);
	let close = area(b.right() - 42., b.y + 9., 32., 32.);
	ui.text_center(close, 16., false, p.text_secondary, "×");
	ui.hit(Action::DismissNote, close);
}
