//! 「アバター」と「設定」— 左で選び、右で中身と次の一手を見る。U.N. Connect と同じ形。

use super::{EditView, HEADER_H, Painter, Region};
use crate::fidelity::{counts, part, reason};
use crate::i18n::Msg;
use crate::keys::{self, Target};
use crate::knobs::{self, KNOBS, Kind, SECTIONS, SIZES, Section};
use crate::link::{Link, Step};
use crate::profiles::{AvatarProfile, Past};
use crate::stage::Condition;
use crate::state::{Action, AppState, Ask, Dot, FieldId, LogFilter, LogLevel, Pref, SWAY_SLIDE, SettingToggle, ThemeOption};
use crate::sway::{self, FEELS, PARTS, SWAY_KNOBS};
use crate::terms::{Business, Change, Content, Terms, Who};
use crate::theme::{AppKeyColor, ResolvedPalette, ThemeId, ThemePreference};
use un_avatar_core::fidelity::{Fidelity, Grade};
use unuit::{Bounds, area};
use unuit_ui::Mode;
use unuit_ui::software::mix_rgb;
use unuit_ui::standard::{Prepared, Surface};

mod dress;

const MARGIN: f32 = 32.;
const ROW: f32 = 54.;
/// 読みやすい行の長さ。
const TEXT: f32 = 640.;

struct Page {
	list: Bounds,
	detail: Bounds,
}

fn open(ui: &mut Painter<'_>, fw: f32, fh: f32, title: &str, sub: &str) -> Page {
	ui.heading(area(MARGIN, HEADER_H + 14., fw - MARGIN * 2., 44.), 32., ui.p.text, title);
	ui.text(
		MARGIN + 1.,
		HEADER_H + 60.,
		fw - MARGIN * 2.,
		24.,
		15.,
		false,
		ui.p.text_secondary,
		sub,
	);
	let top = HEADER_H + 108.;
	let height = (fh - top - 16.).max(120.);
	let list = area(MARGIN, top, if fw >= 1180. { 300. } else { 250. }, height);
	let x = list.right() + 34.;
	ui.rect(area(list.right() + 16., top, 1., height), 0., ui.p.border, 0.55, 0.);
	Page {
		list,
		detail: area(x, top, fw - MARGIN - x, height),
	}
}

enum Item<'a> {
	Head(&'a str),
	Row {
		action: Action,
		on: bool,
		dot: Option<Dot>,
		title: String,
		note: String,
	},
	Button(&'a str, Action),
}

fn list(ui: &mut Painter<'_>, b: Bounds, items: &[Item<'_>]) {
	let start = b.y - ui.state.list_scroll[crate::state::AppState::tab_index(ui.state.tab)];
	let mut y = start;
	ui.in_list = true;
	ui.with_clip(b, |ui| {
		for item in items {
			match item {
				Item::Head(text) => {
					y += 14.;
					ui.text(b.x + 14., y, b.w - 20., 26., 13., true, ui.p.text_muted, text);
					y += 30.;
				}
				Item::Button(label, action) => {
					let w = ui.text_w(label, 13., true) + 36.;
					ui.key_button(area(b.x + 4., y + 8., w, 42.), label, *action, false);
					y += 58.;
				}
				Item::Row {
					action,
					on,
					dot,
					title,
					note,
				} => {
					let r = area(b.x, y, b.w - 6., ROW - 4.);
					if *on {
						ui.rect(r, 12., ui.p.card_selected, 0.95, 0.);
						ui.rect(area(r.x + 1., r.y + 13., 3., r.h - 26.), 1.5, ui.p.key_primary, 0.95, 0.);
					} else if ui.is_hot(*action) {
						ui.rect(r, 12., ui.p.card_hover, 0.55, 0.);
					}
					let mut x = r.x + 16.;
					if let Some(dot) = dot {
						draw_dot(ui, x + 4., r.y + r.h * 0.5, *dot);
						x += 20.;
					}
					let w = r.right() - x - 10.;
					if note.is_empty() {
						ui.text(x, r.y, w, r.h, 14., *on, ui.p.text, title);
					} else {
						ui.text(x, r.y + 5., w, 21., 14., *on, ui.p.text, title);
						ui.text(
							x,
							r.y + 26.,
							w,
							18.,
							12.,
							false,
							if *dot == Some(Dot::Need) { ui.p.warning } else { ui.p.text_muted },
							note,
						);
					}
					ui.hit(*action, r);
					y += ROW;
				}
			}
		}
	});
	ui.in_list = false;
	ui.list = Some((Region { bounds: b }, (y - start - b.h).max(0.)));
}

/// 色だけに頼らず、塗り・輪・三角でも見分けられるようにする。
fn draw_dot(ui: &mut Painter<'_>, x: f32, y: f32, dot: Dot) {
	match dot {
		Dot::Good => ui.circle(x, y, 4.2, ui.p.live, 1., 0.),
		Dot::Off => ui.circle(x, y, 4., ui.p.text_muted, 1., 1.4),
		Dot::Need => {
			let c = ui.p.warning;
			ui.run_clipped(false, |k| {
				k.polygon_alpha(&[[x, y - 5.4], [x + 5.6, y + 4.4], [x - 5.6, y + 4.4]], c, 1.)
			});
		}
	}
}

/// 右側を上から順に置いていく筆。
struct Pen<'p, 'a> {
	ui: &'p mut Painter<'a>,
	x: f32,
	y: f32,
	w: f32,
}

impl Pen<'_, '_> {
	fn column(&self) -> f32 {
		self.w.min(TEXT)
	}

	fn gap(&mut self, h: f32) {
		self.y += h;
	}

	fn title(&mut self, text: &str) {
		self.ui.text(self.x, self.y, self.w, 32., 21., true, self.ui.p.text, text);
		self.y += 40.;
	}

	fn head(&mut self, text: &str) {
		self.y += 16.;
		self.ui.text(self.x, self.y, self.w, 24., 15., true, self.ui.p.text, text);
		self.y += 32.;
	}

	fn para(&mut self, text: &str) {
		self.lines(text, 13.5, self.ui.p.text_secondary, 4);
		self.y += 6.;
	}

	fn small_head(&mut self, text: &str) {
		self.y += 4.;
		self.ui.text(self.x, self.y, self.w, 22., 13., true, self.ui.p.text_secondary, text);
		self.y += 28.;
	}

	/// 気を付けること。長い文は折り返す。
	fn warn(&mut self, text: &str) {
		draw_dot(self.ui, self.x + 5., self.y + 11., Dot::Need);
		let w = self.column();
		for line in self.ui.wrap(text, 13.5, false, w - 20., 4) {
			self.ui
				.text(self.x + 20., self.y, w - 20., 22., 13.5, false, self.ui.p.warning, &line);
			self.y += 22.;
		}
		self.y += 12.;
	}

	fn hint(&mut self, text: &str) {
		self.lines(text, 12.5, self.ui.p.text_muted, 3);
	}

	fn lines(&mut self, text: &str, size: f32, color: u32, max: usize) {
		let w = self.column();
		for line in self.ui.wrap(text, size, false, w, max) {
			self.ui.text(self.x, self.y, w, 22., size, false, color, &line);
			self.y += 22.;
		}
		self.y += 6.;
	}

	fn state(&mut self, dot: Dot, text: &str) {
		draw_dot(self.ui, self.x + 5., self.y + 12., dot);
		let color = if dot == Dot::Need { self.ui.p.warning } else { self.ui.p.text };
		self.ui.text(self.x + 20., self.y, self.w - 20., 24., 14., false, color, text);
		self.y += 32.;
	}

	/// 横に並ぶボタン。金は、次の一手の1つだけ。
	fn buttons(&mut self, items: &[(&str, Action, bool)]) {
		let mut x = self.x;
		for (label, action, gold) in items {
			let w = self.ui.text_w(label, if *gold { 15. } else { 13. }, true) + if *gold { 48. } else { 36. };
			if x + w > self.x + self.w && x > self.x {
				x = self.x;
				self.y += 54.;
			}
			self.ui.key_button(area(x, self.y, w, 44.), label, *action, *gold);
			x += w + 10.;
		}
		self.y += 56.;
	}

	/// 選ぶ部品。選択は印と太字で示し、金は使わない。
	fn choices(&mut self, items: &[(&str, Action, bool)]) {
		let p = self.ui.p;
		let mut x = self.x;
		for (label, action, on) in items {
			let w = (self.ui.text_w(label, 13., *on) + 48.).min(self.w);
			if x + w > self.x + self.w && x > self.x {
				x = self.x;
				self.y += 46.;
			}
			let b = area(x, self.y, w, 38.);
			let hot = self.ui.is_hot(*action);
			self.ui.rect(
				b,
				11.,
				if *on {
					mix_rgb(p.card_selected, p.key_bright, 0.22)
				} else {
					p.card_elevated
				},
				if *on {
					1.
				} else if hot {
					0.8
				} else {
					0.35
				},
				0.,
			);
			self.ui
				.rect(b, 11., if *on { p.key_primary } else { p.border }, 0.9, if *on { 1.4 } else { 1. });
			let (cx, cy) = (b.x + 17., b.y + 19.);
			if *on {
				self.ui.line(cx - 4., cy, cx - 1., cy + 3.5, 1.7, p.text, 1.);
				self.ui.line(cx - 1., cy + 3.5, cx + 5., cy - 4., 1.7, p.text, 1.);
			} else {
				self.ui.circle(cx, cy, 4.2, p.text_muted, 0.8, 1.2);
			}
			self.ui.text(
				b.x + 31.,
				b.y,
				b.w - 34.,
				38.,
				13.,
				*on,
				if *on { p.text } else { p.text_secondary },
				label,
			);
			self.ui.hit(*action, b);
			x += w + 8.;
		}
		self.y += 50.;
	}

	/// 横に並ぶ入力欄。
	fn fields(&mut self, items: &[(&str, FieldId)]) {
		let gap = 16.;
		let w = ((self.column() - gap * (items.len() - 1) as f32) / items.len() as f32).min(TEXT);
		for (i, (label, id)) in items.iter().enumerate() {
			let x = self.x + i as f32 * (w + gap);
			self.ui.text(x, self.y, w, 20., 12.5, true, self.ui.p.text_secondary, label);
			self.ui.field(area(x, self.y + 23., w, 40.), *id);
		}
		self.y += 78.;
	}

	fn switch(&mut self, label: &str, note: &str, on: bool, action: Action) {
		let p = self.ui.p;
		let tall = if note.is_empty() { 42. } else { 52. };
		let b = area(self.x, self.y, self.column(), tall);
		if self.ui.is_hot(action) {
			self.ui.rect(b, 12., p.card_hover, 0.4, 0.);
		}
		let track = area(b.x + 4., b.y + (tall - 24.) * 0.5, 42., 24.);
		self.ui.rect(track, 12., if on { p.live } else { p.input_bg }, 1., 0.);
		self.ui.rect(track, 12., if on { p.live } else { p.text_muted }, 1., 1.2);
		self.ui.circle(
			if on { track.right() - 12. } else { track.x + 12. },
			track.y + 12.,
			8.,
			if on { p.bg } else { p.text_muted },
			1.,
			0.,
		);
		if note.is_empty() {
			self.ui.text(b.x + 60., b.y, b.w - 66., tall, 14., true, p.text, label);
		} else {
			self.ui.text(b.x + 60., b.y + 4., b.w - 66., 22., 14., true, p.text, label);
			self.ui.text(b.x + 60., b.y + 26., b.w - 66., 20., 12.5, false, p.text_muted, note);
		}
		self.ui.hit(action, b);
		self.y += tall + 6.;
	}

	fn fact(&mut self, label: &str, value: &str) {
		self.ui.text(self.x, self.y, 150., 32., 13., false, self.ui.p.text_muted, label);
		self.ui
			.text(self.x + 150., self.y, self.column() - 150., 32., 13.5, false, self.ui.p.text, value);
		self.y += 32.;
	}

	/// 名前・溝・値・「戻す」の1行。
	fn slider(&mut self, index: usize, label: &str, at: f32, shown: &str, is_default: bool) {
		let c = self.ui.p;
		let w = self.column();
		self.ui.text(self.x, self.y, 150., 40., 13.5, false, c.text, label);
		let track = area(self.x + 156., self.y + 4., (w - 156. - 150.).max(80.), 32.);
		self.ui.track(track, Action::Slide(index), at);
		self.ui.text(track.right() + 18., self.y, 56., 40., 13.5, true, c.text, shown);
		if !is_default {
			let reset = self.ui.state.tr(Msg::KnobReset);
			let b = area(track.right() + 76., self.y + 4., self.ui.text_w(reset, 12.5, false) + 18., 32.);
			let color = if self.ui.is_hot(Action::KnobReset(index)) {
				c.text
			} else {
				c.text_muted
			};
			self.ui.text_center(b, 12.5, false, color, reset);
			self.ui.hit(Action::KnobReset(index), b);
		}
		self.y += 42.;
	}

	/// 切り替える物の名前と、割り当てたキー。キーの札を押すと外れる。
	fn key_row(&mut self, index: usize, name: &str, given: &[(usize, String)], listening: bool) {
		let (c, s) = (self.ui.p, self.ui.state);
		let w = self.column();
		if listening {
			self.ui.rect(area(self.x - 6., self.y, w + 6., 44.), 12., c.card_selected, 1., 0.);
			self.ui.rect(area(self.x - 6., self.y, w + 6., 44.), 12., c.key_primary, 1., 1.4);
		}
		self.ui.text(self.x + 4., self.y, 180., 44., 14., false, c.text, name);
		let (mut x, right) = (self.x + 194., self.x + w);
		let (label, action) = if listening {
			(Msg::KeysStop, Action::StopListening)
		} else {
			(Msg::KeysAdd, Action::Listen(index))
		};
		let button_w = self.ui.text_w(s.tr(label), 13., true) + 30.;
		let button = area(right - button_w - 4., self.y + 5., button_w, 34.);
		self.ui.key_button(button, s.tr(label), action, false);
		if listening {
			let text = format!("{}　{}", s.tr(Msg::KeysListen), s.tr(Msg::KeysListenNote));
			self.ui.text(x, self.y, button.x - x - 10., 44., 13., true, c.text, &text);
			self.y += 50.;
			return;
		}
		for (at, shown) in given {
			let chip_w = self.ui.text_w(shown, 13., true) + 44.;
			if x + chip_w > button.x - 8. && x > self.x + 194. {
				x = self.x + 194.;
				self.y += 40.;
			}
			let chip = area(x, self.y + 5., chip_w, 34.);
			let action = Action::DropKey(*at);
			let hot = self.ui.is_hot(action);
			self.ui.rect(chip, 9., if hot { c.card_hover } else { c.card_elevated }, 1., 0.);
			self.ui.rect(chip, 9., if hot { c.text_secondary } else { c.border }, 1., 1.);
			self.ui.text(chip.x + 12., chip.y, chip.w - 36., chip.h, 13., true, c.text, shown);
			let (cx, cy) = (chip.right() - 16., chip.y + 17.);
			let ink = if hot { c.text } else { c.text_muted };
			self.ui.line(cx - 4., cy - 4., cx + 4., cy + 4., 1.5, ink, 1.);
			self.ui.line(cx - 4., cy + 4., cx + 4., cy - 4., 1.5, ink, 1.);
			self.ui.hit(action, chip);
			x += chip_w + 8.;
		}
		self.y += 50.;
	}

	/// 表にある項目を1つ置く。
	fn knob(&mut self, index: usize) {
		let s = self.ui.state;
		let Some(p) = s.current_profile() else { return };
		let knob = &KNOBS[index];
		let label = s.tr(knob.label);
		let note = knob.note.map(|n| s.tr(n)).unwrap_or_default();
		match knob.kind {
			Kind::Switch { .. } | Kind::Words { .. } => self.switch(label, note, knob.on(p), Action::Knob(index)),
			Kind::Choice(list) => {
				self.head(label);
				if !note.is_empty() {
					self.hint(note);
				}
				let now = knob.chosen(p);
				let items: Vec<_> = list
					.iter()
					.enumerate()
					.map(|(i, (_, name))| (s.tr(*name), Action::KnobChoice(index, i), i == now))
					.collect();
				self.choices(&items);
			}
			Kind::Number(list) => {
				self.head(label);
				let now = knob.chosen(p);
				let items: Vec<_> = list
					.iter()
					.enumerate()
					.map(|(i, (_, name))| (s.tr(*name), Action::KnobChoice(index, i), i == now))
					.collect();
				self.choices(&items);
			}
			Kind::Tint(list) => {
				self.head(label);
				let now = knob.chosen(p);
				let items: Vec<_> = list
					.iter()
					.enumerate()
					.map(|(i, (_, name))| (s.tr(*name), Action::KnobChoice(index, i), i == now))
					.collect();
				self.choices(&items);
			}
			Kind::Slider { min, max, unit, .. } => {
				let value = knob.number(p);
				let shown = s.i18n.format(
					unit,
					&[(
						"value",
						&if unit == Msg::UnitMillimetre {
							format!("{:.0}", value * 1000.)
						} else if max > 20. {
							format!("{value:.0}")
						} else {
							format!("{value:.2}")
						},
					)],
				);
				self.slider(index, label, ((value - min) / (max - min)) as f32, &shown, knob.is_default(p));
				if !note.is_empty() {
					self.hint(note);
				}
			}
		}
	}

	fn knobs(&mut self, section: Section, wanted: impl Fn(&[&str]) -> bool) {
		let Some(p) = self.ui.state.current_profile() else { return };
		for (i, knob) in KNOBS.iter().enumerate() {
			if knob.section == section && knob.shown(p) && wanted(knob.path) {
				self.knob(i);
			}
		}
	}
}

/// 右側を描き、余った長さ（送れる量）を返す。
fn detail(ui: &mut Painter<'_>, b: Bounds, draw: impl FnOnce(&mut Pen<'_, '_>)) -> f32 {
	ui.region = Some(Region { bounds: b });
	let scroll = ui.state.current_scroll();
	// 輪郭の枠が切れないよう、少し内側から描く。
	ui.with_clip(area(b.x - 8., b.y - 4., b.w + 14., b.h + 4.), |ui| {
		let mut pen = Pen {
			ui,
			x: b.x,
			y: b.y + 2. - scroll,
			w: b.w,
		};
		draw(&mut pen);
		(pen.y + scroll - b.bottom()).max(0.)
	})
}

/// 保存の帯。右側の下端に固定し、中身と重ならないよう残りの領域を返す。
fn save_bar<'a>(
	ui: &mut Painter<'_>,
	b: Bounds,
	note: &str,
	main: (&'a str, Action),
	other: impl IntoIterator<Item = (&'a str, Action)>,
) -> Bounds {
	let bar = area(b.x, b.bottom() - 60., b.w, 60.);
	ui.rect(bar, 14., ui.p.card_elevated, 0.96, 0.);
	ui.rect(bar, 14., ui.p.border, 0.9, 1.);
	let mut x = bar.right() - 8.;
	for (i, (label, action)) in std::iter::once(main).chain(other).enumerate() {
		let w = ui.text_w(label, 15., true) + 44.;
		x -= w;
		ui.key_button(area(x, bar.y + 8., w, 44.), label, action, i == 0);
		x -= 10.;
	}
	ui.text(bar.x + 18., bar.y, x - bar.x - 24., 60., 13.5, false, ui.p.text, note);
	area(b.x, b.y, b.w, b.h - 72.)
}

// ───────── アバター ─────────

pub(super) fn avatars(ui: &mut Painter<'_>, fw: f32, fh: f32) -> f32 {
	let s = ui.state;
	if let Some(dressing) = &s.dressing {
		return dress::page(ui, dressing, fw, fh);
	}
	let (title, sub) = s.avatars_heading();
	let page = open(ui, fw, fh, &title, &sub);
	let mut rows: Vec<Item<'_>> = s
		.profiles
		.iter()
		.enumerate()
		.map(|(i, p)| {
			let (dot, note) = s.avatar_state(i);
			Item::Row {
				action: Action::SelectAvatar(i),
				on: i == s.selected_profile,
				dot: Some(dot),
				title: p.name(),
				note,
			}
		})
		.collect();
	for (i, lost) in s.broken.iter().enumerate() {
		rows.push(Item::Row {
			action: Action::AskBroken(i),
			on: false,
			dot: Some(Dot::Need),
			title: lost.name.clone(),
			note: s.tr(Msg::AvatarUnread).into(),
		});
	}
	for (i, (msg, action)) in [(Msg::AvatarAdd, Action::AddAvatar), (Msg::AvatarDress, Action::AddPackages)]
		.into_iter()
		.enumerate()
	{
		ui.key_button(
			area(page.list.x + 4., page.list.bottom() - 94. + 50. * i as f32, page.list.w - 12., 42.),
			s.tr(msg),
			action,
			false,
		);
	}
	let (away, gone) = (s.can_put_back(), s.can_revive());
	let archived_title = format!("{} ({})", s.tr(Msg::AvatarsAway), away.len() + gone.len());
	if !away.is_empty() || !gone.is_empty() {
		rows.push(Item::Head(&archived_title));
		for (i, item) in away.iter().enumerate() {
			rows.push(Item::Row {
				action: Action::PutBack(i),
				on: false,
				dot: None,
				title: item.name.clone(),
				note: s.tr(Msg::AvatarPutBack).into(),
			});
		}
		for (i, item) in gone.iter().enumerate() {
			rows.push(Item::Row {
				action: Action::PutBack(away.len() + i),
				on: false,
				dot: None,
				title: item.name.clone(),
				note: s.tr(Msg::AvatarGone).into(),
			});
		}
	}
	list(ui, area(page.list.x, page.list.y, page.list.w, page.list.h - 104.), &rows);
	let index = s.selected_profile;
	let Some(p) = s.current_profile() else {
		return detail(ui, page.detail, |pen| pen.para(s.tr(Msg::StageDropHint)));
	};
	let mut region = page.detail;
	if p.dirty() && !(s.preview_mode && s.section == Section::Basic && p.text(knobs::FX_SIGN).is_empty()) {
		let label = if s.running(index).is_some() || s.section != Section::Basic {
			Msg::ActionSave
		} else {
			Msg::ActionSaveCall
		};
		let action = if label == Msg::ActionSave {
			Action::Save
		} else {
			Action::Launch(index)
		};
		region = save_bar(
			ui,
			region,
			s.tr(Msg::UnsavedNote),
			(s.tr(label), action),
			Some((s.tr(Msg::ActionRevert), Action::Revert)),
		);
	} else if s.wants_recall(index) {
		region = save_bar(
			ui,
			region,
			s.tr(Msg::RecallNote),
			(s.tr(Msg::ActionRecall), Action::Recall(index)),
			None,
		);
	}
	// 舞台に出ていれば、姿を見ながら変えられる。
	if let Some(r) = s.running(index)
		&& region.w > 780.
	{
		// 揺れは細かい所を見るので、大きく映す。
		let (w, h) = if s.section == Section::Sway {
			((region.w * 0.42).clamp(250., 420.), 640.)
		} else {
			(250., 430.)
		};
		let b = area(region.right() - w, page.detail.y, w, region.h.min(h));
		mirror(ui, b, r.id);
		region = area(region.x, region.y, region.w - w - 30., region.h);
	}
	ui.text(region.x, region.y, region.w, 30., 20., true, ui.p.text, &p.name());
	let mut x = region.x;
	let mut y = region.y + 32.;
	for &(section, msg) in SECTIONS.iter() {
		let label = s.tr(msg);
		let selected = s.section == section;
		let action = Action::SelectSection(section);
		let width = (ui.text_w(label, 14., true).max(ui.text_w(label, 14., false)) + 24.).min(region.w);
		if x > region.x && x + width > region.right() {
			x = region.x;
			y += 42.;
		}
		let tab = area(x, y, width, 38.);
		if ui.is_hot(action) {
			ui.rect(tab, 6., ui.p.card_hover, 0.7, 0.);
		}
		ui.text_center(tab, 14., selected, if selected { ui.p.text } else { ui.p.text_secondary }, label);
		if selected {
			ui.rect(area(x + 6., y + 35., width - 12., 3.), 1.5, ui.p.key_primary, 1., 0.);
		}
		ui.hit(action, tab);
		x += width + 4.;
	}
	let top = y + 52.;
	detail(ui, area(region.x, top, region.w, region.bottom() - top), |pen| match s.section {
		Section::Basic => basic(pen, index),
		Section::Motion => motion(pen),
		Section::Sway => sway_page(pen, index),
		Section::Look => look(pen, index),
		Section::Keys => keys_page(pen, index),
		Section::Output => output(pen, index),
	})
}

/// 舞台の姿の写し。
fn mirror(ui: &mut Painter<'_>, b: Bounds, id: u32) {
	let p = ui.p;
	let s = ui.state;
	ui.rect(b, 16., mix_rgb(p.bg, p.key_bright, 0.07), 1., 0.);
	let glow = mix_rgb(p.key_primary, p.key_bright, 0.5);
	let (cx, floor) = (b.x + b.w * 0.5, b.bottom() - 34.);
	ui.with_clip(b, |ui| {
		ui.run_clipped(false, |c| c.radial_gradient(cx, floor, b.w * 0.46, 22., glow, 0.5, glow, 0.));
		if let Some((picture, extent)) = s.stage.actors.get(&id).and_then(|a| a.picture.as_ref().zip(a.extent)) {
			ui.stand(picture, extent, cx, area(b.x + 12., b.y + 14., b.w - 24., b.h - 48.), 255);
		}
	});
	ui.rect(b, 16., p.border, 0.9, 1.);
	let label = s.tr(Msg::MirrorLabel);
	ui.text_center(area(b.x, b.bottom() - 28., b.w, 22.), 12.5, false, p.text_secondary, label);
}

fn basic(pen: &mut Pen<'_, '_>, index: usize) {
	let s = pen.ui.state;
	let Some(p) = s.current_profile() else { return };
	let (dot, note) = s.avatar_state(index);
	if dot == Dot::Need && !p.dirty() {
		pen.state(dot, &note);
	}
	pen.fields(&[(s.tr(Msg::FieldName), FieldId::Name)]);
	pen.head(s.tr(Msg::FieldModel));
	let model = std::path::Path::new(p.model());
	let file = model
		.file_name()
		.and_then(|f| f.to_str())
		.unwrap_or_else(|| s.tr(Msg::AvatarNoModel));
	pen.lines(file, 14., pen.ui.p.text, 1);
	if let Some(dir) = model.parent().and_then(|d| d.to_str()).filter(|d| !d.is_empty()) {
		pen.hint(dir);
	}
	let mut files = vec![(s.tr(Msg::ActionPickFile), Action::PickModel, false)];
	if s.can_dress_again() {
		files.insert(0, (s.tr(Msg::ActionDressAgain), Action::DressAgain, false));
	}
	pen.buttons(&files);
	pen.head(s.tr(Msg::FxTitle));
	let style = knobs::wardrobe_style(p);
	let effects: Vec<_> = knobs::FX_CHOICES
		.iter()
		.enumerate()
		.map(|(i, (id, label))| (s.tr(*label), Action::PickWardrobeFx(i), *id == style))
		.collect();
	pen.choices(&effects);
	let sign = p.text(knobs::FX_SIGN);
	let mut actions = vec![(s.tr(Msg::FxPick), Action::PickSign, false)];
	if sign.is_empty() {
		pen.hint(s.tr(Msg::FxDefault));
	} else {
		pen.lines(
			std::path::Path::new(sign).file_name().and_then(|n| n.to_str()).unwrap_or(sign),
			14.,
			pen.ui.p.text,
			1,
		);
		actions.push((s.tr(Msg::FxReset), Action::ResetSign, false));
	}
	pen.buttons(&actions);
	if !sign.is_empty() && p.flag(knobs::FX_ANIM) == Some(true) {
		pen.switch(
			s.tr(Msg::FxWait),
			s.tr(Msg::FxOnce),
			p.flag(knobs::FX_WAIT).unwrap_or(false),
			Action::WaitSign,
		);
		if p.flag(knobs::FX_AUDIO) == Some(true) {
			pen.small_head(s.tr(Msg::FxAudio));
			let volume = p.number(knobs::FX_VOLUME).unwrap_or(100.) as u8;
			pen.choices(&[
				("0%", Action::SignVolume(0), volume == 0),
				("25%", Action::SignVolume(25), volume == 25),
				("50%", Action::SignVolume(50), volume == 50),
				("75%", Action::SignVolume(75), volume == 75),
				("100%", Action::SignVolume(100), volume == 100),
			]);
		}
	}
	pen.hint(s.tr(Msg::FxNote));
	if p.takes_outfits() {
		outfit_files(pen, p);
	}
	pen.fields(&[(s.tr(Msg::FieldNotes), FieldId::Notes)]);
	pen.gap(6.);
	let mut items = Vec::new();
	if s.running(index).is_none() {
		// 保存の帯が出ている間は、そちらが次の一手。
		items.push((s.tr(Msg::StageCallShort), Action::Launch(index), !p.dirty() && dot != Dot::Need));
	}
	items.push((s.tr(Msg::ActionDuplicate), Action::Duplicate, false));
	items.push((s.tr(Msg::ActionPutAway), Action::AskPutAway, false));
	pen.buttons(&items);
	if !s.past.is_empty() {
		pen.head(s.tr(Msg::PastTitle));
		pen.hint(s.tr(Msg::PastNote));
		let times: Vec<_> = s.past.iter().map(|past| when(s, past)).collect();
		let items: Vec<_> = s
			.past
			.iter()
			.zip(&times)
			.enumerate()
			.map(|(i, (past, time))| (time.as_str(), Action::OpenPast(i), p.shows(past)))
			.collect();
		pen.choices(&items);
	}
	let about = s.about.get(&p.id);
	if let Some(found) = about.and_then(|a| a.fidelity.as_ref()) {
		fidelity(pen, found);
	}
	if let Some(terms) = about.and_then(|a| a.terms.as_ref()) {
		terms_of_use(pen, terms);
	}
	if let Some(r) = s.running(index) {
		pen.head(s.tr(Msg::NowTitle));
		let number = |v: Option<f32>, digits: usize| v.map_or_else(|| "—".to_string(), |v| format!("{v:.digits$}"));
		pen.fact(s.tr(Msg::RowFps), &s.i18n.format(Msg::RowFpsValue, &[("count", &number(r.fps, 0))]));
		pen.fact(
			s.tr(Msg::NowLoad),
			&s.i18n
				.format(Msg::NowLoadValue, &[("cpu", &number(r.cpu_ms, 1)), ("gpu", &number(r.gpu_ms, 1))]),
		);
		if let Some(mb) = r.ram_mb {
			pen.fact(s.tr(Msg::NowMemory), &format!("{mb} MB"));
		}
		if let Some((w, h)) = r.surface_size {
			pen.fact(s.tr(Msg::NowSize), &format!("{w} × {h}"));
		}
		pen.fact(
			s.tr(Msg::NowTime),
			&s.i18n.format(
				Msg::NowTimeValue,
				&[
					("h", &(r.uptime_secs / 3600).to_string()),
					("m", &(r.uptime_secs / 60 % 60).to_string()),
				],
			),
		);
		pen.gap(10.);
		pen.buttons(&[
			(s.tr(Msg::ActionShowWindow), Action::RendererActivate(r.id), false),
			(s.tr(Msg::ActorBack), Action::RendererStop(r.id), false),
		]);
	}
}

fn when(s: &AppState, past: &Past) -> String {
	let (today, time) = past.kept.when();
	if today {
		s.i18n.format(Msg::PastToday, &[("time", &time)])
	} else {
		time
	}
}

/// 何が元どおりに出て、何がそうでないか。訳は、元どおりでない物にだけ添える。
fn fidelity(pen: &mut Pen<'_, '_>, found: &Fidelity) {
	let s = pen.ui.state;
	pen.head(s.tr(Msg::FidelityTitle));
	pen.para(s.tr(Msg::FidelityNote));
	if found.old_export {
		pen.warn(s.tr(Msg::FidelityOldExport));
	}
	for row in &found.rows {
		let dot = match row.notes.iter().map(|n| n.grade).max() {
			None => Dot::Good,
			Some(Grade::Near) => Dot::Off,
			Some(Grade::Lost) => Dot::Need,
		};
		draw_dot(pen.ui, pen.x + 5., pen.y + 16., dot);
		let w = pen.column() - 170.;
		pen.ui
			.text(pen.x + 20., pen.y, 146., 32., 13., false, pen.ui.p.text_muted, s.tr(part(row.part)));
		pen.ui
			.text(pen.x + 170., pen.y, w, 32., 13.5, false, pen.ui.p.text, &counts(s, row));
		pen.y += 32.;
		for note in &row.notes {
			for line in pen.ui.wrap(&reason(s, note), 12.5, false, w, 3) {
				pen.ui.text(pen.x + 170., pen.y, w, 20., 12.5, false, pen.ui.p.text_muted, &line);
				pen.y += 20.;
			}
			pen.y += 6.;
		}
	}
	pen.gap(8.);
	pen.buttons(&[(s.tr(Msg::FidelityCopy), Action::CopyFidelity, false)]);
}

/// VRM の作者が決めた約束。書かれていない項目は出さない。
fn terms_of_use(pen: &mut Pen<'_, '_>, terms: &Terms) {
	let s = pen.ui.state;
	let may = |yes: bool| if yes { Msg::TermsYes } else { Msg::TermsNo };
	pen.head(s.tr(Msg::TermsTitle));
	pen.para(s.tr(Msg::TermsNote));
	for (label, value) in [
		(Msg::TermsAuthor, &terms.author),
		(Msg::TermsContact, &terms.contact),
		(Msg::TermsLicense, &terms.license),
	] {
		if !value.is_empty() {
			pen.fact(s.tr(label), value);
		}
	}
	let rows = [
		terms.who.map(|who| {
			(
				Msg::TermsWho,
				match who {
					Who::Author => Msg::TermsWhoAuthor,
					Who::Permitted => Msg::TermsWhoPermitted,
					Who::Everyone => Msg::TermsWhoEveryone,
				},
			)
		}),
		terms.business.map(|business| {
			(
				Msg::TermsBusiness,
				match business {
					Business::No => Msg::TermsNo,
					Business::Personal => Msg::TermsBusinessPersonal,
					Business::Yes => Msg::TermsYes,
				},
			)
		}),
		terms
			.credit
			.map(|needed| (Msg::TermsCredit, if needed { Msg::TermsCreditNeeded } else { Msg::TermsCreditFree })),
		terms.change.map(|change| {
			(
				Msg::TermsChange,
				match change {
					Change::No => Msg::TermsNo,
					Change::Keep => Msg::TermsChangeKeep,
					Change::Share => Msg::TermsYes,
				},
			)
		}),
		terms.redistribute.map(|yes| (Msg::TermsShare, may(yes))),
	];
	for (label, value) in rows.into_iter().flatten() {
		pen.fact(s.tr(label), s.tr(value));
	}
	let refused = terms.refused.iter().map(|content| {
		s.tr(match content {
			Content::Violent => Msg::TermsViolent,
			Content::Sexual => Msg::TermsSexual,
			Content::Political => Msg::TermsPolitical,
			Content::Hateful => Msg::TermsHateful,
		})
	});
	let refused = refused.collect::<Vec<_>>().join(s.tr(Msg::TermsListMark));
	if !refused.is_empty() {
		pen.fact(s.tr(Msg::TermsRefused), &refused);
	}
	for link in &terms.links {
		pen.hint(link);
	}
}

/// 衣装ごとに書き出した VRM。名前を付けて並べる。
fn outfit_files(pen: &mut Pen<'_, '_>, p: &AvatarProfile) {
	let s = pen.ui.state;
	pen.head(s.tr(Msg::OutfitFiles));
	pen.para(s.tr(Msg::OutfitFilesNote));
	for (i, outfit) in p.outfits().iter().enumerate() {
		let path = std::path::Path::new(&outfit.path);
		let file = path.file_name().and_then(|f| f.to_str()).unwrap_or_default();
		let drop = s.tr(Msg::OutfitDrop);
		let (button, gap) = (pen.ui.text_w(drop, 13., true) + 36., 10.);
		let (x, y, w) = (pen.x, pen.y, pen.column() - button - gap);
		pen.ui.text(x, y, w, 20., 12.5, true, pen.ui.p.text_secondary, file);
		pen.ui.field(area(x, y + 23., w, 40.), FieldId::OutfitName(i));
		if i > 0 {
			pen.ui
				.key_button(area(x + w + gap, y + 23., button, 40.), drop, Action::DropOutfit(i), false);
		}
		pen.gap(78.);
		if !s.preview_mode && !path.is_file() {
			pen.state(Dot::Need, &s.i18n.format(Msg::OutfitMissing, &[("file", &outfit.path)]));
		}
	}
	pen.buttons(&[(s.tr(Msg::OutfitFilesAdd), Action::AddOutfits, false)]);
}

/// 本物の入力に合わせて、手元に出す仮の機器。
pub(super) fn device_status(paused: Option<bool>, ja: bool) -> &'static str {
	match (paused, ja) {
		(Some(true), true) => "手元の機器 — 一時停止中",
		(Some(false), true) => "手元の機器 — 入力反映オン",
		(None, true) => "手元の機器 — 動作未確認",
		(Some(true), false) => "Devices paused",
		(Some(false), false) => "Device input enabled",
		(None, false) => "Device status unknown",
	}
}
fn devices(pen: &mut Pen<'_, '_>, p: &AvatarProfile) {
	let s = pen.ui.state;
	pen.ui.anchor = Some(pen.y);
	pen.head(s.tr(Msg::DevicesTitle));
	pen.para(s.tr(Msg::DevicesNote));
	pen.knobs(Section::Motion, |path| path[0] == "input_devices");
	if knobs::devices_on(p) {
		if let Some(r) = s.running(s.selected_profile) {
			pen.hint(device_status(r.devices_paused, s.i18n.is_japanese()));
			pen.buttons(&[(s.tr(Msg::DevicesTry), Action::TryDevices(r.id), false)]);
		} else {
			pen.hint(if s.i18n.is_japanese() {
				"舞台に呼ぶと、手元の機器を試せます。"
			} else {
				"Bring this avatar on stage to try the devices."
			});
		}
		pen.hint(s.tr(Msg::DevicesPauseNote));
		pen.buttons(&[(
			if s.i18n.is_japanese() {
				"停止・再開キーを設定"
			} else {
				"Assign pause key"
			},
			Action::JumpPause,
			false,
		)]);
	}
}

/// 足したポーズとダンス。
fn motion_files(pen: &mut Pen<'_, '_>, p: &AvatarProfile) {
	let s = pen.ui.state;
	pen.head(s.tr(Msg::SideMotion));
	pen.para(s.tr(Msg::MotionFilesNote));
	let broken = s
		.running(s.selected_profile)
		.map(|r| r.live.broken_motions.as_slice())
		.unwrap_or_default();
	for (i, motion) in p.motions().iter().enumerate() {
		pen.switch(&motion.name(), s.tr(Msg::MotionRepeat), motion.repeat, Action::RepeatMotion(i));
		let drop = s.tr(Msg::OutfitDrop);
		let w = pen.ui.text_w(drop, 13., true) + 36.;
		pen.ui.key_button(
			area(pen.x + pen.column() - w, pen.y - 51., w, 40.),
			drop,
			Action::DropMotion(i),
			false,
		);
		if !s.preview_mode && !std::path::Path::new(&motion.path).is_file() {
			pen.state(Dot::Need, &s.i18n.format(Msg::OutfitMissing, &[("file", &motion.path)]));
		} else if broken.contains(&motion.id) {
			pen.state(Dot::Need, s.tr(Msg::MotionBroken));
		}
	}
	pen.buttons(&[(s.tr(Msg::MotionFilesAdd), Action::AddMotions, false)]);
}

fn motion(pen: &mut Pen<'_, '_>) {
	let s = pen.ui.state;
	let Some(p) = s.current_profile() else { return };
	pen.buttons(&[(s.tr(Msg::DevicesTitle), Action::JumpDevices, false)]);
	pen.head(s.tr(Msg::MotionFrom));
	if !p.unmotion() && !p.vmc() {
		pen.state(Dot::Need, s.tr(Msg::MotionNone));
	}
	pen.switch("U.N. Motion", s.tr(Msg::MotionUnNote), p.unmotion(), Action::ToggleMotion);
	if p.unmotion() {
		let link = s.link();
		pen.small_head(s.tr(Msg::MotionWhere));
		pen.choices(&[
			(s.tr(Msg::MotionHere), Action::MotionFrom(false), link.is_none()),
			(s.tr(Msg::MotionElsewhere), Action::MotionFrom(true), link.is_some()),
		]);
		if let Some(link) = link {
			other_pc(pen, &link);
		} else {
			match s.running(s.selected_profile).map(|r| s.condition(r)) {
				Some(Condition::Good) => pen.hint(s.tr(Msg::MotionOnStage)),
				Some(Condition::Still) => pen.warn(s.tr(Msg::MotionQuiet)),
				Some(Condition::Waiting) => pen.hint(s.tr(Msg::ActorWaiting)),
				None => pen.hint(s.tr(Msg::MotionTry)),
				_ => {}
			}
		}
		pen.fields(&[(s.tr(Msg::FieldMotionKey), FieldId::MotionKey)]);
	}
	pen.switch(s.tr(Msg::MotionVmc), s.tr(Msg::MotionVmcNote), p.vmc(), Action::ToggleVmc);
	if p.vmc() {
		pen.fields(&[(s.tr(Msg::FieldVmcAddress), FieldId::VmcAddress)]);
	}
	pen.knobs(Section::Motion, |path| path[1] == "apply_vmc_root_translation" && p.vmc());
	pen.knobs(Section::Motion, |path| {
		path[0] != "input_devices" && path[1] != "apply_vmc_root_translation"
	});
	devices(pen, p);
	motion_files(pen, p);
	pen.head(s.tr(Msg::VoiceTitle));
	let voice = p.flag(&["lip_sync", "enabled"]).unwrap_or(false);
	pen.switch(s.tr(Msg::VoiceSwitch), s.tr(Msg::VoiceNote), voice, Action::ToggleVoice);
	if voice {
		let device = p.text(&["lip_sync", "device"]);
		let mut items = vec![(s.tr(Msg::VoiceDefault), Action::PickMic(0), device.is_empty())];
		items.extend(
			s.mics
				.iter()
				.enumerate()
				.map(|(i, mic)| (mic.as_str(), Action::PickMic(i + 1), device == mic)),
		);
		pen.choices(&items);
		if !device.is_empty() && s.mics.iter().all(|mic| mic != device) {
			pen.state(Dot::Need, &s.i18n.format(Msg::VoiceMissing, &[("name", device)]));
		}
	}
}

/// 別の PC を探し、名前で選び、合言葉を入れてつなぐ。
fn other_pc(pen: &mut Pen<'_, '_>, link: &Link) {
	let s = pen.ui.state;
	let Some(p) = s.current_profile() else { return };
	let host = p.motion_host();
	if host.is_empty() {
		pen.state(Dot::Off, s.tr(Msg::LinkNotYet));
	} else if s.peers.at(&host).is_none() {
		pen.warn(s.tr(Msg::LinkPairAgain));
	} else {
		let name = s
			.peers
			.at(&host)
			.map(|p| p.name.clone())
			.filter(|n| !n.is_empty())
			.unwrap_or(host.clone());
		let say = |msg| s.i18n.format(msg, &[("name", &name)]);
		match s.running(s.selected_profile).map(|r| s.condition(r)) {
			Some(Condition::Good) => pen.state(Dot::Off, &say(Msg::LinkGood)),
			Some(Condition::Still) => pen.warn(&say(Msg::LinkLost)),
			_ => pen.state(Dot::Off, &say(Msg::LinkReady)),
		}
	}
	// 金は、次の一手だけに。相手が決まるまでは探す、決まったらつなぐ。
	let (fresh, chosen) = (host.is_empty() && link.found.is_none(), !link.senders.is_empty());
	if link.step == Step::Looking {
		pen.para(s.tr(Msg::LinkLooking));
	} else {
		pen.buttons(&[(
			s.tr(if fresh { Msg::LinkFind } else { Msg::LinkFindAgain }),
			Action::FindPcs,
			fresh && !chosen,
		)]);
		if link.found.as_ref().is_none_or(Vec::is_empty) {
			pen.hint(s.tr(Msg::LinkFindNote));
		}
	}
	if link.step == Step::NoSearch {
		pen.warn(s.tr(Msg::LinkNoSearch));
	}
	if let Some(found) = &link.found {
		let pcs: Vec<_> = found
			.iter()
			.enumerate()
			.filter_map(|(i, pc)| Some((i, pc.label()?, &pc.senders)))
			.collect();
		if !pcs.is_empty() {
			pen.small_head(s.tr(Msg::LinkPick));
			let items: Vec<_> = pcs
				.iter()
				.map(|(i, label, at)| (label.as_str(), Action::PickPc(*i), **at == link.senders))
				.collect();
			pen.choices(&items);
		} else if found.is_empty() {
			pen.warn(s.tr(Msg::LinkNobody));
		}
		if pcs.len() < found.len() {
			pen.warn(s.tr(Msg::LinkOldPc));
		}
	}
	pen.fields(&[
		(s.tr(Msg::FieldMotionHost), FieldId::MotionHost),
		(s.tr(Msg::FieldMotionCode), FieldId::MotionCode),
	]);
	let trouble = match link.step {
		Step::Refused => Some(Msg::LinkRefused),
		Step::Moved => Some(Msg::LinkMoved),
		Step::NoAnswer => Some(Msg::LinkNoAnswer),
		_ => None,
	};
	if let Some(trouble) = trouble {
		pen.warn(s.tr(trouble));
	}
	if link.step == Step::Checking {
		pen.para(s.tr(Msg::LinkChecking));
	} else if chosen && s.link.as_ref().is_some_and(|l| l.owner == link.owner) {
		pen.buttons(&[(s.tr(Msg::LinkJoin), Action::JoinPc, true)]);
	}
	pen.hint(s.tr(Msg::LinkCodeNote));
}

fn sway_page(pen: &mut Pen<'_, '_>, index: usize) {
	let s = pen.ui.state;
	let Some(p) = s.current_profile() else { return };
	pen.knobs(Section::Sway, |_| true);
	if !knobs::knob_at(knobs::SWAY).on(p) {
		return;
	}
	let running = s.running(index);
	if running.is_none() {
		pen.para(s.tr(Msg::SwayOff));
		if !p.dirty() {
			pen.buttons(&[(s.tr(Msg::StageCallShort), Action::Launch(index), true)]);
		}
	}
	let parts = running.map(|r| r.live.sway.as_slice()).unwrap_or_default();
	let found = |id: &str| parts.iter().find(|part| part.id == id);
	let part = s.sway_part;
	pen.head(s.tr(Msg::SwayWhere));
	let mut items = vec![(s.tr(Msg::PartAll), Action::PickSwayPart(None), part.is_none())];
	items.extend(
		PARTS
			.iter()
			.enumerate()
			.filter(|(i, (id, _))| parts.is_empty() || found(id).is_some() || part == Some(*i))
			.map(|(i, (_, name))| (s.tr(*name), Action::PickSwayPart(Some(i)), part == Some(i))),
	);
	pen.choices(&items);
	let joints: usize = match part {
		Some(i) => found(PARTS[i].0).map_or(0, |found| found.joints),
		None => parts.iter().map(|found| found.joints).sum(),
	};
	if joints > 0 {
		pen.hint(&s.i18n.format(Msg::SwayCount, &[("count", &joints.to_string())]));
	}
	pen.head(s.tr(Msg::SwayFeel));
	let now = sway::feel(p, part);
	let items: Vec<_> = FEELS
		.iter()
		.enumerate()
		.map(|(i, (name, _))| (s.tr(*name), Action::PickFeel(i), now == Some(i)))
		.collect();
	pen.choices(&items);
	pen.hint(s.tr(if sway::has_retired(p) {
		Msg::SwayRetired
	} else {
		Msg::SwayFeelNote
	}));
	if running.is_some() {
		pen.gap(6.);
		pen.buttons(&[(s.tr(Msg::SwayShake), Action::Shake, false)]);
	}
	pen.head(s.tr(Msg::SwayFine));
	let weighted = match part {
		Some(i) => found(PARTS[i].0).is_none_or(|found| found.weighted),
		None => parts.is_empty() || parts.iter().any(|found| found.weighted),
	};
	for (i, knob) in SWAY_KNOBS.iter().enumerate() {
		if knob.key == "gravity_scale" && !weighted {
			pen.fact(s.tr(knob.label), s.tr(Msg::SwayNoWeight));
			continue;
		}
		let value = sway::value(p, part, i);
		let shown = match value {
			Some(v) => s.i18n.format(Msg::UnitPercent, &[("value", &format!("{:.0}", v * 100.))]),
			None => s.tr(Msg::SwayMixed).to_string(),
		};
		let at = ((value.unwrap_or(1.) - knob.min) / (knob.max - knob.min)) as f32;
		pen.slider(SWAY_SLIDE + i, s.tr(knob.label), at, &shown, value == Some(1.));
		pen.hint(s.tr(knob.note));
	}
	if running.is_some() {
		pen.gap(10.);
		pen.switch(s.tr(Msg::SwayAuto), s.tr(Msg::SwayAutoNote), s.auto_shake, Action::ToggleAutoShake);
	}
}

fn look(pen: &mut Pen<'_, '_>, index: usize) {
	let s = pen.ui.state;
	let Some(p) = s.current_profile() else { return };
	let running = s.running(index);
	if running.is_none() {
		pen.para(s.tr(Msg::LookOffStage));
		if !p.dirty() {
			pen.buttons(&[(s.tr(Msg::StageCallShort), Action::Launch(index), true)]);
		}
	}
	pen.head(s.tr(Msg::LookColor));
	pen.knobs(Section::Look, |path| path[..2] == ["environment", "color"]);
	pen.head(s.tr(Msg::LookLight));
	pen.knobs(Section::Look, |path| path[..2] == ["environment", "lighting"]);
	pen.head(s.tr(Msg::LookEffects));
	pen.knobs(Section::Look, |path| path[0] == "effects");
	pen.head(s.tr(Msg::LookFraming));
	let kept = p.get(&["camera", "radius"]).is_some();
	pen.hint(s.tr(if kept { Msg::FramingKept } else { Msg::FramingAuto }));
	let mut items = Vec::new();
	if running.is_some_and(|r| r.live.camera.is_some()) {
		items.push((s.tr(Msg::FramingKeep), Action::KeepCamera, false));
	}
	if kept {
		items.push((s.tr(Msg::FramingForget), Action::ForgetCamera, false));
	}
	if let Some(r) = running {
		items.push((s.tr(Msg::FramingReset), Action::RendererResetCam(r.id), false));
	}
	if !items.is_empty() {
		pen.buttons(&items);
	}
	if let Some(r) = running {
		pen.switch(
			s.tr(Msg::FramingLock),
			s.tr(Msg::FramingLockNote),
			r.camera_locked,
			Action::RendererToggleLock(r.id),
		);
	}
}

fn keys_page(pen: &mut Pen<'_, '_>, index: usize) {
	let s = pen.ui.state;
	let Some(p) = s.current_profile() else { return };
	pen.para(s.tr(Msg::KeysNote));
	if s.running(index).is_none() {
		pen.para(s.tr(Msg::KeysOffStage));
		if !p.dirty() {
			pen.buttons(&[(s.tr(Msg::StageCallShort), Action::Launch(index), true)]);
		}
	}
	let given = keys::all(p);
	if s.running(index).is_some_and(|r| !r.live.motion_signs) && given.iter().any(|(_, by)| matches!(by, keys::Trigger::Sign(_))) {
		pen.state(Dot::Need, s.tr(Msg::KeysSignsQuiet));
		pen.hint(s.tr(Msg::KeysSignsQuietNote));
	}
	let troubles = s.key_troubles();
	if !troubles.is_empty() {
		pen.state(Dot::Need, s.tr(Msg::KeysCheck));
		for trouble in &troubles {
			pen.hint(trouble);
		}
	}
	let mut last = None;
	for (i, (target, name)) in s.key_targets().iter().enumerate() {
		let kind = match target {
			Target::Outfit(_) => Msg::SideOutfit,
			Target::Burst(_) => Msg::SideBurst,
			Target::Motion(_) => Msg::SideMotion,
			Target::Face(_) => Msg::SideFace,
			Target::Pause => Msg::DevicesTitle,
		};
		if matches!(target, Target::Pause) {
			pen.ui.anchor = Some(pen.y);
			pen.buttons(&[(s.tr(Msg::DevicesTitle), Action::JumpDevices, false)]);
		}
		if last != Some(kind) {
			pen.head(s.tr(kind));
			last = Some(kind);
		}
		let mine: Vec<_> = given
			.iter()
			.enumerate()
			.filter(|(_, (to, _))| to == target)
			.map(|(at, (_, by))| (at, by.shown(&s.i18n)))
			.collect();
		let listening = s.listening.as_ref() == Some(target);
		pen.key_row(i, name, &mine, listening);
		if listening {
			pen.hint(s.tr(Msg::KeysPickSign));
			let signs: Vec<_> = keys::SIGNS
				.iter()
				.enumerate()
				.map(|(at, (id, msg))| {
					(
						s.tr(*msg),
						Action::GiveSign(at),
						given
							.iter()
							.any(|(to, by)| to == target && *by == keys::Trigger::Sign((*id).into())),
					)
				})
				.collect();
			pen.choices(&signs);
		}
	}
	let others = keys::others(p);
	if others > 0 {
		pen.gap(10.);
		pen.hint(&s.i18n.format(Msg::KeysOthers, &[("count", &others.to_string())]));
	}
}

fn output(pen: &mut Pen<'_, '_>, index: usize) {
	let s = pen.ui.state;
	let Some(p) = s.current_profile() else { return };
	pen.head(s.tr(Msg::WindowTitle));
	pen.knobs(Section::Output, |path| path[0] == "window");
	pen.head("OBS");
	if s.running(index).is_some_and(|r| r.spout_failing) {
		pen.state(Dot::Need, s.tr(Msg::VideoFailing));
	}
	pen.switch(
		s.tr(Msg::VideoSwitch),
		s.tr(Msg::VideoNote),
		knobs::video_on(p),
		Action::ToggleVideo,
	);
	if knobs::video_on(p) {
		pen.fields(&[(s.tr(Msg::FieldVideoName), FieldId::VideoName)]);
	}
	pen.head(s.tr(Msg::SizeTitle));
	let now = knobs::video_size(p);
	let names = SIZES.map(|(w, h)| format!("{w} × {h}"));
	let items: Vec<_> = names
		.iter()
		.enumerate()
		.map(|(i, name)| (name.as_str(), Action::PickSize(i), SIZES[i] == now))
		.collect();
	let own = s.i18n.format(Msg::SizeOwn, &[("size", &format!("{} × {}", now.0, now.1))]);
	if !SIZES.contains(&now) {
		pen.hint(&own);
	}
	pen.choices(&items);
	pen.knobs(Section::Output, |path| path[0] != "window");
}

// ───────── 設定 ─────────

pub(super) fn preferences(ui: &mut Painter<'_>, fw: f32, fh: f32) -> f32 {
	let s = ui.state;
	let errors = s.logs.iter().filter(|l| l.level == LogLevel::Error).count();
	let page = open(ui, fw, fh, s.tr(Msg::NavSettings), s.tr(Msg::PrefSub));
	let theme = match s.settings.theme_mode {
		ThemePreference::AnnularEclipse => Msg::ThemeAnnular,
		ThemePreference::MidnightSun => Msg::ThemeMidnight,
		ThemePreference::LunarEclipse => Msg::ThemeLunar,
		_ => Msg::ThemeSystem,
	};
	let error_note = if errors > 0 {
		s.i18n.format(Msg::PrefErrors, &[("count", &errors.to_string())])
	} else {
		String::new()
	};
	let rows: Vec<Item<'_>> = [
		(Pref::Look, Msg::PrefLook, s.tr(theme).to_string()),
		(Pref::Start, Msg::PrefStart, String::new()),
		(Pref::Records, Msg::PrefRecords, error_note),
		(Pref::About, Msg::PrefAbout, format!("U.N. Avatar {}", s.version)),
	]
	.into_iter()
	.map(|(pref, title, note)| Item::Row {
		action: Action::SelectPref(pref),
		on: s.pref == pref,
		dot: None,
		title: s.tr(title).to_string(),
		note,
	})
	.collect();
	list(ui, page.list, &rows);
	match s.pref {
		Pref::Look => detail(ui, page.detail, themes),
		Pref::Start => detail(ui, page.detail, start),
		Pref::Records => records(ui, page.detail),
		Pref::About => detail(ui, page.detail, about),
	}
}

fn themes(pen: &mut Pen<'_, '_>) {
	let s = pen.ui.state;
	pen.title(s.tr(Msg::PrefLook));
	pen.head(s.tr(Msg::SettingsThemeLabel));
	let options = [
		(ThemeOption::System, Msg::ThemeSystem, Msg::ThemeSystemSub, None),
		(
			ThemeOption::Annular,
			Msg::ThemeAnnular,
			Msg::ThemeAnnularSub,
			Some(ThemeId::AnnularEclipse),
		),
		(
			ThemeOption::Midnight,
			Msg::ThemeMidnight,
			Msg::ThemeMidnightSub,
			Some(ThemeId::MidnightSun),
		),
		(ThemeOption::Lunar, Msg::ThemeLunar, Msg::ThemeLunarSub, Some(ThemeId::LunarEclipse)),
	];
	let gap = 12.;
	let columns = if pen.w >= 860. { 4 } else { 2 };
	let w = ((pen.w - gap * (columns - 1) as f32) / columns as f32).min(230.);
	for (i, (option, title, sub, id)) in options.into_iter().enumerate() {
		let b = area(
			pen.x + (i % columns) as f32 * (w + gap),
			pen.y + (i / columns) as f32 * 132.,
			w,
			120.,
		);
		let on = s.settings.theme_mode == option.to_pref();
		let p = pen.ui.p;
		pen.ui.rect(b, 14., if on { p.card_selected } else { p.card }, 0.95, 0.);
		// 見本は、そのテーマの本物の色で描く。
		let ids: &[ThemeId] = match &id {
			Some(id) => std::slice::from_ref(id),
			None => &[ThemeId::MidnightSun, ThemeId::AnnularEclipse],
		};
		let part = (b.w - 20.) / ids.len() as f32;
		for (k, id) in ids.iter().enumerate() {
			let q = ResolvedPalette::build(*id, AppKeyColor::UN_AVATAR, p.richness);
			let r = area(b.x + 10. + part * k as f32, b.y + 10., part, 44.);
			pen.ui.rect(r, 8., q.bg, 1., 0.);
			pen.ui.rect(area(r.x + 12., r.y + 13., part * 0.42, 4.), 2., q.text, 0.95, 0.);
			pen.ui.rect(area(r.x + 12., r.y + 25., part * 0.30, 4.), 2., q.text_muted, 0.95, 0.);
			pen.ui
				.rect(area(r.right() - 42., r.y + 15., 30., 14.), 7., q.gold_key.face_bottom, 1., 0.);
		}
		pen.ui
			.rect(b, 14., if on { p.text } else { p.border }, 0.95, if on { 2. } else { 1. });
		pen.ui.text(b.x + 14., b.y + 62., b.w - 28., 24., 14., true, p.text, s.tr(title));
		pen.ui
			.text(b.x + 14., b.y + 86., b.w - 28., 22., 12., false, p.text_secondary, s.tr(sub));
		pen.ui.hit(Action::PickTheme(option), b);
	}
	pen.gap((4 / columns) as f32 * 132.);
	pen.head(s.tr(Msg::LangTitle));
	let now = &s.settings.locale;
	let mut items = vec![(s.tr(Msg::ThemeSystem), Action::SetLocale(0), now == "system" || now.is_empty())];
	for (i, locale) in s.i18n.available().iter().enumerate() {
		let label = match locale.as_str() {
			"ja-JP" => "日本語",
			"en-US" => "English",
			other => other,
		};
		items.push((label, Action::SetLocale(i + 1), now.eq_ignore_ascii_case(locale)));
	}
	pen.choices(&items);
}

fn start(pen: &mut Pen<'_, '_>) {
	let s = pen.ui.state;
	let v = &s.settings;
	pen.title(s.tr(Msg::PrefStart));
	pen.gap(6.);
	let who = s.current_profile().map(|p| p.name()).unwrap_or_default();
	let auto = s.i18n.format(Msg::StartAutoNote, &[("name", &who)]);
	pen.switch(
		s.tr(Msg::StartAuto),
		&auto,
		v.auto_launch_selected_on_startup,
		Action::ToggleSetting(SettingToggle::AutoLaunch),
	);
	pen.switch(
		s.tr(Msg::StartStopAll),
		s.tr(Msg::StartStopAllNote),
		v.stop_all_on_console_exit,
		Action::ToggleSetting(SettingToggle::StopOnExit),
	);
	pen.head(s.tr(Msg::TrayTitle));
	pen.switch(
		s.tr(Msg::TrayUse),
		s.tr(Msg::TrayUseNote),
		v.system_tray_enabled,
		Action::ToggleSetting(SettingToggle::SystemTray),
	);
	if v.system_tray_enabled {
		pen.switch(
			s.tr(Msg::TrayClose),
			"",
			v.close_to_tray_while_running,
			Action::ToggleSetting(SettingToggle::CloseToTray),
		);
		pen.switch(
			s.tr(Msg::TrayMinimize),
			"",
			v.minimize_to_tray,
			Action::ToggleSetting(SettingToggle::MinimizeToTray),
		);
		pen.switch(
			s.tr(Msg::TrayStart),
			"",
			v.start_minimized_to_tray,
			Action::ToggleSetting(SettingToggle::StartMinimized),
		);
	}
	pen.head(s.tr(Msg::HotkeyTitle));
	pen.hint(s.tr(Msg::HotkeyNote));
	pen.fields(&[(s.tr(Msg::HotkeyLabel), FieldId::CloseHotkey)]);
	if !keys::can_close(&v.renderer_close_hotkey) {
		pen.state(Dot::Need, s.tr(Msg::HotkeyBad));
	}
}

fn log_kind(level: LogLevel, ja: bool) -> &'static str {
	match (level, ja) {
		(LogLevel::Info, true) => "情報",
		(LogLevel::Warn, true) => "注意",
		(LogLevel::Error, true) => "失敗",
		(LogLevel::Info, false) => "Info",
		(LogLevel::Warn, false) => "Warning",
		(LogLevel::Error, false) => "Error",
	}
}
fn records(ui: &mut Painter<'_>, b: Bounds) -> f32 {
	let s = ui.state;
	let mut pen = Pen {
		ui,
		x: b.x,
		y: b.y + 2.,
		w: b.w,
	};
	let ja = s.i18n.is_japanese();
	if let Some((entry, _)) = &s.log_detail {
		pen.title(&format!(
			"{}  {}  {}",
			s.tr(Msg::PrefRecords),
			entry.time,
			log_kind(entry.level, ja)
		));
		pen.buttons(&[
			(if ja { "一覧へ" } else { "Back to logs" }, Action::CloseLog, false),
			(if ja { "全文をコピー" } else { "Copy message" }, Action::CopyLog, false),
		]);
		let top = pen.y + 6.;
		return detail(ui, area(b.x, top, b.w, b.bottom() - top), |pen| {
			for line in entry.text.lines() {
				let mut part = String::new();
				for c in line.chars() {
					part.push(c);
					if pen.ui.text_w(&part, 14., false) > pen.w && part.len() > c.len_utf8() {
						part.pop();
						pen.ui.text(pen.x, pen.y, pen.w, 24., 14., false, pen.ui.p.text, &part);
						pen.y += 24.;
						part.clear();
						part.push(c);
					}
				}
				pen.ui.text(pen.x, pen.y, pen.w, 24., 14., false, pen.ui.p.text, &part);
				pen.y += 24.;
			}
		});
	}
	pen.title(s.tr(Msg::PrefRecords));
	let on = |f| s.log_filter == f;
	pen.choices(&[
		(s.tr(Msg::LogsFilterAll), Action::SetLogFilter(LogFilter::All), on(LogFilter::All)),
		(
			s.tr(Msg::LogsFilterWarn),
			Action::SetLogFilter(LogFilter::Warn),
			on(LogFilter::Warn),
		),
		(
			s.tr(Msg::LogsFilterError),
			Action::SetLogFilter(LogFilter::Error),
			on(LogFilter::Error),
		),
	]);
	let mut x = b.right();
	for (label, action) in [(Msg::ActionExportLogs, Action::ExportLogs), (Msg::ActionClear, Action::ClearLogs)] {
		let w = pen.ui.text_w(s.tr(label), 13., true) + 34.;
		x -= w;
		pen.ui.key_button(area(x, b.y + 42., w, 38.), s.tr(label), action, false);
		x -= 10.;
	}
	let room = area(b.x, pen.y + 4., b.w, b.bottom() - pen.y - 4.);
	ui.region = Some(Region { bounds: room });
	let p = ui.p;
	let shown: Vec<_> = s
		.logs
		.iter()
		.rev()
		.filter(|l| match s.log_filter {
			LogFilter::All => true,
			LogFilter::Warn => l.level != LogLevel::Info,
			LogFilter::Error => l.level == LogLevel::Error,
		})
		.collect();
	if shown.is_empty() {
		ui.text(room.x, room.y + 8., room.w, 24., 13.5, false, p.text_muted, s.tr(Msg::LogsEmpty));
		return 0.;
	}
	let row = 26.;
	let scroll = s.current_scroll();
	ui.with_clip(room, |ui| {
		for (i, entry) in shown.iter().enumerate() {
			let y = room.y + i as f32 * row - scroll;
			let action = Action::OpenLog(entry.id);
			let rect = area(room.x, y, room.w, row);
			ui.hit(action, rect);
			if y + row < room.y || y > room.bottom() {
				continue;
			}
			if ui.is_hot(action) {
				ui.rect(rect, 4., p.card_hover, 0.8, 0.);
			}
			ui.text(room.x, y, 70., row, 12.5, false, p.text_muted, &entry.time);
			let color = match entry.level {
				LogLevel::Info => p.text_secondary,
				LogLevel::Warn => p.warning,
				LogLevel::Error => p.danger,
			};
			if entry.level != LogLevel::Info {
				draw_dot(ui, room.x + 80., y + 13., Dot::Need);
			}
			ui.text(room.x + 94., y, 68., row, 12.5, true, color, log_kind(entry.level, ja));
			ui.text(room.x + 164., y, room.w - 188., row, 12.5, false, color, &entry.text);
			ui.text(room.right() - 18., y, 18., row, 14., true, p.text_muted, "›");
		}
	});
	(shown.len() as f32 * row - room.h).max(0.)
}

fn about(pen: &mut Pen<'_, '_>) {
	let s = pen.ui.state;
	pen.title("U.N. Avatar");
	pen.fact(s.tr(Msg::AboutVersion), &s.version);
	pen.fact(s.tr(Msg::AboutFolder), &s.profiles_dir.display().to_string());
	pen.gap(8.);
	pen.buttons(&[(s.tr(Msg::ActionOpenFolder), Action::OpenProfilesFolder, false)]);
	pen.head(s.tr(Msg::AboutUpdate));
	pen.hint(s.tr(Msg::AboutUpdateNote));
	if let Some(text) = &s.unpm_status {
		pen.lines(text, 13., pen.ui.p.text_secondary, 3);
	}
	pen.buttons(&[(s.tr(Msg::SettingsUnpmCheck), Action::CheckUpdates, false)]);
}

// ───────── たずねる ─────────

/// 進む前に、一つだけたずねる。
/// たずねる文。題、本文、選べる答え。
pub(crate) fn question(s: &AppState, ask: Ask) -> Option<(Msg, String, &'static [Msg])> {
	let name = |i: usize| s.profiles.get(i).map(|p| p.name()).unwrap_or_default();
	let mut time = String::new();
	let (title, body, who, choices): (_, _, _, &'static [Msg]) = match ask {
		Ask::Exit => {
			let names: Vec<_> = s.profiles.iter().filter(|p| p.dirty()).map(|p| p.name()).collect();
			(
				Msg::AskExitTitle,
				Msg::AskExitBody,
				names.join(s.tr(Msg::ListAnd)),
				&[Msg::ActionSave, Msg::AskDrop, Msg::AskCancel],
			)
		}
		Ask::Unshuffle => (
			Msg::AskPlainTitle,
			Msg::AskPlainBody,
			String::new(),
			&[Msg::AskPlainYes, Msg::AskCancel],
		),
		Ask::PutAway(i) => (Msg::AskAwayTitle, Msg::AskAwayBody, name(i), &[Msg::ActionPutAway, Msg::AskCancel]),
		Ask::Changed(i) => (
			Msg::AskChangedTitle,
			Msg::AskChangedBody,
			name(i),
			&[Msg::AskChangedOpen, Msg::AskChangedOver, Msg::AskCancel],
		),
		Ask::Broken(i) => {
			let lost = s.broken.get(i)?;
			match &lost.past {
				Some(past) => {
					time = when(s, past);
					(
						Msg::AskBrokenTitle,
						Msg::AskBrokenBody,
						lost.name.clone(),
						&[Msg::AskBrokenBack, Msg::AskLater],
					)
				}
				None => (
					Msg::AskBrokenTitle,
					Msg::AskNoCopyBody,
					lost.name.clone(),
					&[Msg::ActionOpenFolder, Msg::AskLater],
				),
			}
		}
	};
	// 文に無い引数まで渡すと、差し込めない。
	let args = [("name", who.as_str()), ("time", time.as_str())];
	let given = usize::from(!matches!(ask, Ask::Unshuffle)) + usize::from(!time.is_empty());
	Some((title, s.i18n.format(body, &args[..given]), choices))
}

pub(super) fn ask(ui: &mut Painter<'_>, fw: f32, fh: f32) {
	let s = ui.state;
	let Some(ask) = s.ask else { return };
	let Some((title, body, choices)) = question(s, ask) else { return };
	let p = ui.p;
	ui.rect(
		area(0., 0., fw, fh),
		0.,
		p.dialog.backdrop,
		f32::from(p.dialog.backdrop_alpha) / 255.,
		0.,
	);
	// 外側を押しても、答えたことにはしない。後ろの画面にも届かせない。
	ui.hits.clear();
	ui.focus.clear();
	let w = 520f32.min(fw - 48.);
	let lines = ui.wrap(&body, 14., false, w - 56., 4);
	let h = 142. + lines.len() as f32 * 24.;
	let b = area((fw - w) * 0.5, (fh - h) * 0.42, w, h);
	ui.glow(b, 18., 24., 0x000000, 0.4);
	ui.rect(b, 18., p.dialog.panel, 1., 0.);
	ui.rect(b, 18., p.dialog.border, 0.9, 1.);
	ui.heading(area(b.x + 28., b.y + 20., w - 56., 32.), 22., p.text, s.tr(title));
	let mut y = b.y + 62.;
	for line in &lines {
		ui.text(b.x + 28., y, w - 56., 24., 14., false, p.text_secondary, line);
		y += 24.;
	}
	let mut right = b.right() - 28.;
	for (i, msg) in choices.iter().enumerate() {
		let label = s.tr(*msg);
		// 「戻る」はいつも 2 番。
		let answer = if matches!(*msg, Msg::AskCancel | Msg::AskLater) { 2 } else { i };
		let bw = ui.text_w(label, 15., true) + 40.;
		right -= bw;
		ui.key_button(
			area(right, b.bottom() - 60., bw, 40.),
			label,
			Action::Answer(answer),
			i == 0 && matches!(ask, Ask::Exit | Ask::Broken(_)),
		);
		right -= 10.;
	}
}

impl Painter<'_> {
	fn field(&mut self, b: Bounds, id: FieldId) {
		let s = self.state;
		let p = self.p;
		let editing = s.active_field.as_ref().filter(|(active, _)| *active == id).map(|(_, field)| field);
		self.rect(b, 10., p.input_bg, 1., 0.);
		self.rect(
			b,
			10.,
			if self.is_hot(Action::FocusField(id)) {
				p.text_secondary
			} else {
				p.border
			},
			1.,
			1.,
		);
		if editing.is_some() {
			self.rect(area(b.x - 3., b.y - 3., b.w + 6., b.h + 6.), 13., p.border_focus, 0.96, 2.);
		}
		let value = s.field_value(id);
		let inner = area(b.x + 12., b.y, b.w - 24., b.h);
		let clip = self.clip.map_or(inner, |c| {
			let (x, y) = (c.x.max(inner.x), c.y.max(inner.y));
			area(
				x,
				y,
				(c.right().min(inner.right()) - x).max(0.),
				(c.bottom().min(inner.bottom()) - y).max(0.),
			)
		});
		let Some(field) = editing else {
			// 配信に映っても読まれないよう、直している間だけ文字を見せる。
			let value = if id == FieldId::MotionCode && !value.is_empty() {
				"••••-••••-••••".into()
			} else {
				value
			};
			self.with_clip(clip, |ui| ui.text(inner.x, inner.y, inner.w, inner.h, 14., false, p.text, &value));
			self.hit(Action::FocusField(id), b);
			return;
		};
		self.edit_text(b, inner, clip, Action::FocusField(id), field);
	}
	pub(super) fn edit_text(&mut self, b: Bounds, inner: Bounds, clip: Bounds, action: Action, field: &unuit_ui::Field) {
		let p = self.p;
		let shown = field.display();
		let before = self.fonts.edit.take().filter(|e| e.action == action).map_or(0., |e| e.scroll);
		let run = self.canvas(false).prepare(&shown.text, 14., inner.h, Mode::Natural);
		// 線の太さの分だけ、右端を空けておく。
		let Some((run, at)) = run
			.ok()
			.and_then(|run| Some((run.clone(), field.geometry(run.plan(), inner.w - 2., before).ok()?)))
		else {
			return;
		};
		self.with_clip(clip, |ui| {
			if let Some(r) = &at.selection {
				ui.rect(area(inner.x + r.start, b.y + 9., r.end - r.start, 22.), 3., p.key_primary, 0.35, 0.);
			}
			let text = area(inner.x - at.scroll, inner.y, inner.w + at.scroll, inner.h);
			ui.run_clipped(false, |c| c.text(text, &run, p.text, 0.));
			if let Some(r) = &at.underline {
				ui.line(
					inner.x + r.start,
					b.bottom() - 9.,
					inner.x + r.end,
					b.bottom() - 9.,
					1.4,
					p.key_primary,
					0.9,
				);
			}
			if let Some(x) = at.caret {
				ui.rect(area(inner.x + x, b.y + 10., 1.5, 20.), 0., p.text, 1., 0.);
			}
		});
		self.fonts.edit = Some(EditView {
			action,
			run,
			inner,
			scroll: at.scroll,
			anchor: at.anchor,
		});
		self.hit(action, b);
	}
}
