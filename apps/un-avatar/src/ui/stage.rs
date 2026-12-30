//! 「舞台」。動いているアバター本人を並べ、選んだ1人をその場で変える。

use super::{HEADER_H, Painter, Region};
use crate::i18n::Msg;
use crate::picture::{Extent, Picture};
use crate::stage::{Actor, Condition, Dial, Prop, Shot, face_name};
use crate::state::{Action, AppState, DIAL_SLIDE};
use std::time::Instant;
use unuit::{Bounds, area};
use unuit_ui::software::{Canvas, mix_rgb};
use unuit_ui::standard::Surface;

const MARGIN: f32 = 32.;

/// 舞台の割り付け。背景の光と人物で同じ物を使う。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
	pub floor: f32,
	pub top: f32,
	pub left: f32,
	pub width: f32,
	pub side: Bounds,
	pub wing: f32,
	pub count: usize,
}

impl Layout {
	pub fn new(fw: f32, fh: f32, count: usize) -> Self {
		let side_w = (fw * 0.247).clamp(290., 336.);
		let side = area(fw - MARGIN - side_w, HEADER_H + 28., side_w, fh - HEADER_H - 56.);
		let wing = fh - 84.;
		let width = if count == 0 { fw - MARGIN * 2. } else { side.x - MARGIN - 40. };
		Self {
			floor: wing - 118.,
			top: HEADER_H + 92.,
			left: MARGIN,
			width,
			side,
			wing,
			count,
		}
	}

	pub fn center(&self, index: usize) -> f32 {
		self.left + self.slot() * (index as f32 + 0.5)
	}

	pub fn slot(&self) -> f32 {
		self.width / self.count.max(1) as f32
	}
}

fn jewel(ui: &mut Painter<'_>, x: f32, y: f32, r: f32) {
	let c = ui.p.key_bright;
	ui.run_clipped(false, |g| {
		g.polygon_alpha(
			&[
				[x, y - r],
				[x + r * 0.27, y - r * 0.25],
				[x + r * 0.8, y],
				[x + r * 0.27, y + r * 0.25],
				[x, y + r],
				[x - r * 0.27, y + r * 0.25],
				[x - r * 0.8, y],
				[x - r * 0.27, y - r * 0.25],
			],
			c,
			1.,
		)
	});
}

// 幕は背景だけに描き、手や髪には重ねない。
fn curtains(ui: &mut Painter<'_>, stage: &Layout) {
	let p = ui.p;
	let y = stage.top + 6.;
	let h = stage.floor - y + 28.;
	if h < 160. {
		return;
	}
	let w = (stage.width * 0.22).min(210.);
	for (x, d) in [(0., 1.), (stage.left + stage.width + 20., -1.)] {
		let point = |u: f32, v: f32| [x + d * w * u, y + h * v];
		for i in 0..48 {
			let edge = |i: i32| {
				let t = i as f32 / 48.;
				[
					point(t, 0.08 * (std::f32::consts::PI * t).sin()),
					point(t * 0.30, 0.56 + 0.05 * (t * std::f32::consts::PI).sin()),
					point(t * 0.45, 1. - 0.05 * t),
				]
			};
			let a = edge(i);
			let b = edge(i + 1);
			let color = mix_rgb(
				if p.is_dark { 0x34182e } else { 0xb66e80 },
				if p.is_dark { 0x954257 } else { 0xf9cfbc },
				(i as f32 * 0.65).cos() * 0.39 + 0.45,
			);
			ui.run_clipped(false, |c| c.polygon_alpha(&[a[0], b[0], b[1], b[2], a[2], a[1]], color, 0.94));
			for k in 0..2 {
				ui.line(a[k][0], a[k][1], b[k][0], b[k][1], 1.6, p.key_bright, 0.9);
			}
			if i == 47 {
				for k in 0..2 {
					ui.line(b[k][0], b[k][1], b[k + 1][0], b[k + 1][1], 1.4, p.key_bright, 0.85);
				}
			}
		}
		jewel(ui, x + d * w * 0.30, y + h * 0.56, 10.);
		jewel(ui, x + d * w, y + 32., 6.);
	}
}

/// 照明。人物が立つ場所にだけ落とす。並びか選び先が変わるまで描き直さない。
pub(super) fn draw_lights(ui: &mut Painter<'_>, stage: &Layout, selected: usize) {
	let p = ui.p;
	let warm = mix_rgb(p.key_primary, p.key_bright, 0.5);
	let (cx, wide) = (stage.left + stage.width * 0.5, stage.width * 0.72);
	let wash = if p.is_dark { 0.30 } else { 0.22 };
	ui.run_clipped(false, |c| {
		c.radial_gradient(
			cx,
			stage.floor + 30.,
			wide,
			330.,
			mix_rgb(p.key_bright, 0xc0407a, 0.45),
			wash,
			p.bg,
			0.,
		);
		c.radial_gradient(cx, 60., wide, 380., mix_rgb(p.lilac, 0x8a4ad0, 0.6), wash * 0.55, p.bg, 0.);
	});
	if stage.count > 0 {
		curtains(ui, stage);
	}
	for i in 0..stage.count.max(1) {
		let x = stage.center(i);
		let on = stage.count < 2 || i == selected;
		let strength = if on { 1.0 } else { 0.42 } * if p.is_dark { 1.0 } else { 0.8 };
		let half = (stage.slot() * 0.44).min(178.);
		let mut last = (x + half, stage.floor + 8.);
		for step in 1..=72 {
			let angle = std::f32::consts::TAU * step as f32 / 72.;
			let next = (x + half * angle.cos(), stage.floor + 8. + 18. * angle.sin());
			ui.line(last.0, last.1, next.0, next.1, 1.4, warm, strength);
			last = next;
		}
		if on {
			jewel(ui, x + half, stage.floor + 8., 7.);
		}
		// 重ねた細い台形で、縁のやわらかい光の筋にする。
		for step in 0..9 {
			let k = 1. - step as f32 * 0.085;
			let points = [
				[x - 30. * k, 0.],
				[x + 30. * k, 0.],
				[x + half * k, stage.floor + 6.],
				[x - half * k, stage.floor + 6.],
			];
			ui.run_clipped(false, |c| c.polygon_alpha(&points, mix_rgb(warm, 0xffffff, 0.45), 0.017 * strength));
		}
		ui.run_clipped(false, |c| {
			c.radial_gradient(x, stage.floor + 8., half * 1.05, 34., warm, 0.42 * strength, warm, 0.);
			c.radial_gradient(
				x,
				stage.floor + 8.,
				half * 0.5,
				13.,
				mix_rgb(warm, 0xffffff, 0.6),
				0.36 * strength,
				warm,
				0.,
			);
		});
	}
	if stage.count > 0 {
		draw_frame(ui, stage.side);
	}
}

pub(super) fn draw(ui: &mut Painter<'_>, fw: f32, fh: f32) -> f32 {
	let s = ui.state;
	let stage = Layout::new(fw, fh, s.renderers.len());
	let (title, sub) = s.stage_heading();
	ui.heading(area(MARGIN, HEADER_H + 14., fw - MARGIN * 2., 44.), 32., ui.p.text, &title);
	ui.text(MARGIN + 1., HEADER_H + 60., stage.width, 24., 15., false, ui.p.text_secondary, &sub);
	if s.renderers.is_empty() {
		draw_empty(ui, &stage);
		return 0.;
	}
	for i in 0..stage.count {
		draw_actor(ui, &stage, i);
	}
	draw_wing(ui, &stage);
	draw_side(ui, stage.side)
}

fn draw_actor(ui: &mut Painter<'_>, stage: &Layout, index: usize) {
	let s = ui.state;
	let r = &s.renderers[index];
	let selected = s.stage_selected() == Some(r.id);
	let action = Action::SelectActor(r.id);
	let slot = stage.slot();
	let x = stage.center(index);
	let room = area(x - slot * 0.48, stage.top, slot * 0.96, stage.floor - stage.top);
	let actor = s.stage.actors.get(&r.id);
	let condition = s.condition(r);
	let dressing = actor.is_some_and(|a| a.dressing(Instant::now()).is_some());
	match actor.and_then(|a| a.picture.as_ref().zip(a.extent)) {
		Some((picture, extent)) => {
			let lit = match dressing {
				true => 96,
				false if selected || s.hovered == Some(action) || stage.count == 1 => 255,
				false => 226,
			};
			ui.stand(picture, extent, x, room, lit);
		}
		None => match s.look_of(&r.profile_id) {
			Some(look) if condition != Condition::Failed => ui.stand(&look.picture, Extent::of(&look.picture), x, room, 84),
			_ => draw_shadow(ui, x, room, condition),
		},
	}
	ui.hit(action, room);

	let p = ui.p;
	let name_w = ui.text_w(&r.profile_name, 17., true).min(slot - 16.);
	let y = stage.floor + 28.;
	let width = (name_w + 48.).max(126.).min(slot - 8.).max(1.);
	let badge = area(x - width / 2., y - 3., width, 34.);
	ui.grad(
		badge,
		10.,
		if selected {
			mix_rgb(p.card_selected, 0xb54557, 0.44)
		} else {
			p.card_elevated
		},
		p.card_selected,
		90.,
		0.95,
	);
	ui.rect(badge, 10., p.key_primary, if selected { 1. } else { 0.45 }, 1.2);
	ui.text_center(badge, 17., true, p.text, &r.profile_name);
	ui.hit(action, badge);
	let (text, bad) = if r.spout_enabled && r.spout_failing {
		(s.tr(Msg::RowVideoFailing).to_owned(), true)
	} else if dressing {
		(s.i18n.tr(Msg::ActorDressing).to_string(), false)
	} else {
		condition_text(s, condition)
	};
	let tw = ui.text_w(&text, 13.5, false).min(slot - 40.);
	let color = if bad { p.danger } else { p.text_secondary };
	if bad {
		ui.circle(x - tw * 0.5 - 8., y + 44., 4., p.danger, 1., 1.6);
	} else {
		ui.circle(
			x - tw * 0.5 - 8.,
			y + 44.,
			4.,
			if condition == Condition::Good { p.live } else { p.text_muted },
			1.,
			0.,
		);
	}
	ui.text(x - tw * 0.5 + 4., y + 33., tw + 6., 22., 13.5, false, color, &text);
}

fn condition_text(s: &AppState, condition: Condition) -> (String, bool) {
	let msg = match condition {
		Condition::Preparing => Msg::ActorPreparing,
		Condition::Failed => Msg::ActorFailed,
		Condition::NoSource => Msg::ActorNoSource,
		Condition::Waiting => Msg::ActorWaiting,
		Condition::Still => Msg::ActorStill,
		Condition::Good => Msg::ActorGood,
	};
	(s.i18n.tr(msg).to_string(), condition.needs_help())
}

/// まだ姿が届いていない人の影。
fn draw_shadow(ui: &mut Painter<'_>, x: f32, room: Bounds, condition: Condition) {
	let p = ui.p;
	let ink = if p.is_dark {
		mix_rgb(p.card_elevated, p.key_primary, 0.10)
	} else {
		mix_rgb(p.bg, p.text, 0.22)
	};
	let h = room.h.min(360.);
	let foot = room.bottom();
	let alpha = if condition == Condition::Failed { 0.30 } else { 0.62 };
	let body = [
		[x - h * 0.10, foot - h * 0.56],
		[x + h * 0.10, foot - h * 0.56],
		[x + h * 0.19, foot],
		[x - h * 0.19, foot],
	];
	ui.run_clipped(false, |c| {
		c.polygon_alpha(&body, ink, alpha);
		c.circle(x, foot - h * 0.72, h * 0.17, ink, alpha, 0.);
	});
}

/// 誰もいない舞台。呼べる人がいれば、その人を呼ぶのが次の一手。
fn draw_empty(ui: &mut Painter<'_>, stage: &Layout) {
	let s = ui.state;
	let cx = stage.center(0);
	let (label, action) = match s.current_profile() {
		Some(p) => (
			s.i18n.format(Msg::StageCall, &[("name", &p.name())]),
			Action::Launch(s.selected_profile),
		),
		None => (s.i18n.tr(Msg::StagePick).to_string(), Action::AddAvatar),
	};
	let w = ui.text_w(&label, 15., true) + 56.;
	let waiting = s.current_profile().and_then(|p| s.look_of(&p.id));
	if let Some(look) = waiting {
		let room = area(cx - 300., stage.top, 600., stage.floor - stage.top);
		ui.stand(&look.picture, Extent::of(&look.picture), cx, room, 120);
	}
	let y = if waiting.is_some() {
		stage.floor + 22.
	} else {
		stage.top + (stage.floor - stage.top) * 0.52
	};
	ui.key_button(area(cx - w * 0.5, y, w, 48.), &label, action, true);
	let hint = s.i18n.tr(Msg::StageDropHint).to_string();
	ui.text_center(area(MARGIN, y + 56., stage.width, 24.), 14., false, ui.p.text_secondary, &hint);
	if !s.profiles.is_empty() {
		draw_wing(ui, stage);
	}
}

/// 楽屋。舞台に出ていない人が待つ。
fn draw_wing(ui: &mut Painter<'_>, stage: &Layout) {
	let s = ui.state;
	let p = ui.p;
	let title = s.i18n.tr(Msg::StageWing).to_string();
	let y = stage.wing;
	ui.text(MARGIN, y, 60., 56., 14., false, p.text_muted, &title);
	let mut x = MARGIN + ui.text_w(&title, 14., false) + 16.;
	let limit = if stage.count == 0 {
		stage.left + stage.width
	} else {
		stage.side.x - 40.
	} - 66.;
	let call = s.i18n.tr(Msg::StageCallShort).to_string();
	let mut hidden = 0;
	for (i, profile) in s.profiles.iter().enumerate() {
		let name = profile.name();
		if s.renderers.iter().any(|r| r.profile_id == profile.id) || (stage.count == 0 && i == s.selected_profile) {
			continue;
		}
		let name_w = ui.text_w(&name, 14., true).max(ui.text_w(&call, 12.5, false)).min(170.);
		let w = name_w + 76.;
		if x + w > limit || hidden > 0 {
			hidden += 1;
			continue;
		}
		let b = area(x, y, w, 56.);
		let action = Action::Launch(i);
		ui.plate(b, action, true);
		let face = area(b.x + 7., b.y + 7., 42., 42.);
		ui.rect(face, 10., mix_rgb(p.card_selected, p.key_primary, 0.16), 1., 0.);
		match (s.stage.portraits.get(&profile.id), s.look_of(&profile.id)) {
			(Some(picture), _) => portrait(ui, picture, face),
			(None, Some(look)) => bust(ui, &look.picture, face, 0.34),
			(None, None) => {
				let initial: String = name.chars().take(1).collect();
				ui.text_center(face, 18., true, p.text_secondary, &initial);
			}
		}
		ui.text(b.x + 60., b.y + 7., name_w + 8., 22., 14., true, p.text, &name);
		ui.text(b.x + 60., b.y + 29., name_w + 8., 18., 12.5, false, p.text_muted, &call);
		ui.hit(action, b);
		x += w + 10.;
	}
	if hidden > 0 {
		let more = s.i18n.format(Msg::StageMore, &[("count", &hidden.to_string())]);
		let w = ui.text_w(&more, 13., false) + 24.;
		let b = area(x, y, w.min((limit - x).max(56.)), 56.);
		ui.text_center(b, 13., false, p.text_secondary, &more);
		ui.hit(Action::Nav(crate::state::Tab::Avatars), b);
		x += b.w + 6.;
	}
	let add = area(x, y, 56., 56.);
	ui.plate(add, Action::AddAvatar, false);
	let (cx, cy) = add.center();
	ui.line(cx - 7., cy, cx + 7., cy, 1.6, p.text_secondary, 1.);
	ui.line(cx, cy - 7., cx, cy + 7., 1.6, p.text_secondary, 1.);
	ui.hit(Action::AddAvatar, add);
}

/// 最後に見た姿の、頭のあたり。
fn portrait(ui: &mut Painter<'_>, picture: &Picture, b: Bounds) {
	let zoom = b.w / (picture.size.0 as f32 * 0.62).max(picture.size.1 as f32 * 0.30);
	let (w, h) = (picture.size.0 as f32 * zoom, picture.size.1 as f32 * zoom);
	ui.with_clip(b, |ui| ui.picture(picture, area(b.x + (b.w - w) * 0.5, b.y + 3., w, h), 255));
}

/// 縦の `share` だけを、上から枠いっぱいに見せる。広げた腕は枠の外に出す。
fn bust(ui: &mut Painter<'_>, picture: &Picture, b: Bounds, share: f32) {
	let zoom = b.h / (picture.size.1 as f32 * share);
	let (w, h) = (picture.size.0 as f32 * zoom, picture.size.1 as f32 * zoom);
	ui.with_clip(b, |ui| ui.picture(picture, area(b.x + (b.w - w) * 0.5, b.y, w, h), 255));
}

/// 衣装の棚。絵のある衣装は、着た姿で選ぶ。
fn outfits(ui: &mut Painter<'_>, b: Bounds, y: f32, profile: &str, outfits: &[(String, String)], now: &str) -> f32 {
	let s = ui.state;
	let p = ui.p;
	let label = |i: usize| s.outfit_name(profile, &outfits[i]);
	if outfits.iter().all(|(id, _)| s.stage.look(profile, id).is_none()) {
		let items: Vec<_> = (0..outfits.len())
			.map(|i| (label(i), outfits[i].0 == now, Action::PickOutfit(i)))
			.collect();
		return choices(ui, b, y, Msg::SideOutfit, &items, 3);
	}
	let title = s.i18n.tr(Msg::SideOutfit).to_string();
	ui.text(b.x, y, b.w, 22., 14., true, p.text, &title);
	let (gap, columns) = (10., 3);
	let w = (b.w - gap * (columns - 1) as f32) / columns as f32;
	let (tall, step) = (w * 1.24, w * 1.24 + 36.);
	let y = y + 30.;
	for (i, (id, _)) in outfits.iter().enumerate() {
		let cell = area(b.x + (i % columns) as f32 * (w + gap), y + (i / columns) as f32 * step, w, tall);
		let (action, on) = (Action::PickOutfit(i), *id == now);
		let hot = ui.is_hot(action);
		ui.rect(
			cell,
			14.,
			if on {
				mix_rgb(p.card_selected, p.key_bright, 0.30)
			} else if hot {
				p.card_hover
			} else {
				p.card_elevated
			},
			1.,
			0.,
		);
		if let Some(look) = s.stage.look(profile, id) {
			bust(ui, &look.picture, area(cell.x + 3., cell.y + 5., cell.w - 6., cell.h - 8.), 0.66);
		}
		ui.rect(
			cell,
			14.,
			if on {
				p.key_primary
			} else if hot {
				p.text_secondary
			} else {
				p.border
			},
			1.,
			if on { 2. } else { 1. },
		);
		ui.text_center(
			area(cell.x, cell.bottom() + 4., cell.w, 24.),
			13.,
			on,
			if on { p.text } else { p.text_secondary },
			&label(i),
		);
		ui.hit(action, area(cell.x, cell.y, cell.w, cell.h + 28.));
	}
	y + outfits.len().div_ceil(columns) as f32 * step + 12.
}

/// 小物の棚。1つずつ付け外しする。置き場が分かれていれば、見出しで分ける。
fn props(ui: &mut Painter<'_>, b: Bounds, y: f32, actor: Option<&Actor>, list: &[Prop]) -> f32 {
	let p = ui.p;
	let title = ui.state.i18n.tr(Msg::SideProps).to_string();
	ui.text(b.x, y, b.w, 22., 14., true, p.text, &title);
	let mut y = y + 30.;
	let mut folders: Vec<&str> = Vec::new();
	for prop in list {
		if !folders.contains(&prop.folder.as_str()) {
			folders.push(&prop.folder);
		}
	}
	// メニューに無い部品は、最後にまとめる。
	folders.sort_by_key(|folder| folder.is_empty());
	let named = folders.len() > 1;
	let other = ui.state.i18n.tr(Msg::PropsOther).to_string();
	let (gap, now) = (8., Instant::now());
	let w = (b.w - gap) * 0.5;
	for folder in folders {
		if named {
			ui.text(
				b.x,
				y - 4.,
				b.w,
				20.,
				12.5,
				false,
				p.text_muted,
				if folder.is_empty() { &other } else { folder },
			);
			y += 20.;
		}
		let mine: Vec<_> = list.iter().enumerate().filter(|(_, prop)| prop.folder == folder).collect();
		for (at, (i, prop)) in mine.iter().enumerate() {
			let cell = area(b.x + (at % 2) as f32 * (w + gap), y + (at / 2) as f32 * 48., w, 40.);
			ui.tick(
				cell,
				&prop.label,
				Action::ToggleProp(*i),
				actor.map_or(prop.on, |a| a.wears(prop, now)),
			);
		}
		y += mine.len().div_ceil(2) as f32 * 48. + 4.;
	}
	y + 12.
}

/// 長さや大きさを変えるダイヤル。名前と値の下に、溝を置く。
fn dials(ui: &mut Painter<'_>, b: Bounds, y: f32, actor: Option<&Actor>, list: &[Dial]) -> f32 {
	let p = ui.p;
	let title = ui.state.i18n.tr(Msg::SideDials).to_string();
	ui.text(b.x, y, b.w, 22., 14., true, p.text, &title);
	let (mut y, now) = (y + 30., Instant::now());
	for (i, dial) in list.iter().enumerate() {
		let value = actor.map_or(dial.value, |a| a.dial(dial, now));
		let shown = ui
			.state
			.i18n
			.format(Msg::UnitPercent, &[("value", &format!("{:.0}", value * 100.))]);
		let shown_w = ui.text_w(&shown, 13., true);
		ui.text(b.right() - shown_w - 2., y, shown_w + 4., 22., 13., true, p.text, &shown);
		let mut right = b.right() - shown_w - 14.;
		if (value - dial.natural).abs() > 0.004 {
			let reset = ui.state.i18n.tr(Msg::KnobReset).to_string();
			let w = ui.text_w(&reset, 12.5, false) + 16.;
			let cell = area(right - w, y - 3., w, 28.);
			let action = Action::DialReset(i);
			ui.text_center(cell, 12.5, false, if ui.is_hot(action) { p.text } else { p.text_muted }, &reset);
			ui.hit(action, cell);
			right -= w + 4.;
		}
		ui.text(b.x, y, right - b.x, 22., 13.5, false, p.text_secondary, &dial.label);
		// 溝の両端で、つまみが欄からはみ出さないようにする。
		let rail = area(b.x + 9., y + 24., b.w - 18., 28.);
		ui.track(rail, Action::Slide(DIAL_SLIDE + i), value);
		let (x, cy) = (rail.x + rail.w * value, rail.center().1);
		ui.circle(x, cy, 11., p.key_bright, 0.7, 1.);
		ui.circle(x, cy, 6., mix_rgb(p.key_primary, 0xd44d6a, 0.45), 1., 0.);
		ui.circle(x - 1.5, cy - 2., 2.5, 0xffeedc, 1., 0.);
		y += 62.;
	}
	y + 10.
}

const FOOT: f32 = 60.;

/// The frame depends on the stage layout and palette only. Keep the controls live.
fn draw_frame(ui: &mut Painter<'_>, b: Bounds) {
	let p = ui.p;
	let frame = area(b.x - 16., b.y - 12., b.w + 32., b.h - FOOT + 16.);
	ui.grad(frame, 23., mix_rgb(p.bg, 0xab405c, 0.27), p.bg, 90., 0.95);
	ui.rect(frame, 23., p.key_primary, 0.78, 1.3);
	ui.rect(
		area(frame.x + 5., frame.y + 5., frame.w - 10., frame.h - 10.),
		19.,
		p.key_bright,
		0.42,
		1.,
	);
	jewel(ui, frame.center().0, frame.y, 7.);
}

fn draw_side(ui: &mut Painter<'_>, b: Bounds) -> f32 {
	let s = ui.state;
	let p = ui.p;
	let Some(r) = s.stage_selected().and_then(|id| s.renderers.iter().find(|r| r.id == id)) else {
		return 0.;
	};
	let condition = s.condition(r);
	let ja = s.i18n.is_japanese();
	let foot = FOOT;
	let (mut status, mut warn) = condition_text(s, condition);
	if r.spout_enabled && r.spout_failing {
		status = s.tr(Msg::RowVideoFailing).into();
		warn = true;
	}
	ui.text(b.x, b.y, b.w, 28., 19., true, p.text, &r.profile_name);
	ui.text(
		b.x,
		b.y + 28.,
		b.w,
		21.,
		13.,
		true,
		if warn { p.warning } else { p.text_secondary },
		&status,
	);
	let top = b.y + 56.;
	let inner = area(b.x - 6., top, b.w + 12., b.h - foot - 56.);
	ui.region = Some(Region { bounds: inner });
	let scroll = s.current_scroll();
	let actor = s.stage.actors.get(&r.id);
	let overflow = ui.with_clip(inner, |ui| {
		let mut y = top - scroll;
		let sub = match condition {
			Condition::Good => Msg::SideGood,
			Condition::Preparing | Condition::Waiting => Msg::SideWaiting,
			Condition::Still => Msg::SideStill,
			Condition::NoSource => Msg::SideNoSource,
			Condition::Failed => Msg::SideFailed,
		};
		for line in ui.wrap(s.i18n.tr(sub), 14., false, b.w, 3) {
			ui.text(b.x, y, b.w, 22., 14., false, p.text_secondary, &line);
			y += 22.;
		}
		y += 16.;
		// 次の一手がある時だけ、金のボタンを1つ出す。
		let help = match condition {
			Condition::Still => Some((Msg::HelpOpenMotion, Action::OpenMotion)),
			Condition::NoSource => Some((Msg::HelpSetSource, Action::EditSource(r.id))),
			Condition::Failed => Some((Msg::HelpSeeLog, Action::SeeRecords)),
			_ => None,
		};
		if let Some((label, action)) = help {
			ui.key_button(area(b.x, y, b.w, 48.), s.i18n.tr(label), action, true);
			y += 72.;
		}
		let ready = !matches!(condition, Condition::Preparing | Condition::Failed);
		if ready && !r.live.outfits.is_empty() {
			let asked = actor.and_then(|a| a.dressing(Instant::now()));
			let now = asked.or(r.live.outfit.as_deref()).unwrap_or_default();
			if s.fit_target().is_some() {
				ui.key_button(
					area(b.x, y, b.w, 38.),
					if s.i18n.is_japanese() {
						"この衣装のフィット感を調整"
					} else {
						"Adjust outfit fit"
					},
					Action::OpenFit,
					false,
				);
				y += 46.;
			}
			y = outfits(ui, b, y, &r.profile_id, &r.live.outfits, now);
		}
		if ready && !r.live.props.is_empty() {
			y = props(ui, b, y, actor, &r.live.props);
			if r.live.props_left_out > 0 {
				let text = s.i18n.format(Msg::PropsLeftOut, &[("count", &r.live.props_left_out.to_string())]);
				ui.text(b.x, y - 8., b.w, 20., 12.5, false, p.text_muted, &text);
				y += 24.;
			}
		}
		if ready && !r.live.dials.is_empty() {
			y = dials(ui, b, y, actor, &r.live.dials);
		}
		if ready && r.live.dials_outdated > 0 {
			let text = s.i18n.format(Msg::DialsOutdated, &[("count", &r.live.dials_outdated.to_string())]);
			for line in ui.wrap(&text, 12.5, false, b.w, 3) {
				ui.text(b.x, y - 8., b.w, 20., 12.5, false, p.text_muted, &line);
				y += 20.;
			}
			y += 6.;
		}
		if ready && actor.is_none_or(|a| a.dressing(Instant::now()).is_none()) && s.costume_changed(r) {
			let label = s.i18n.tr(Msg::CostumeKeep).to_string();
			let w = ui.text_w(&label, 13., true) + 36.;
			ui.key_button(area(b.x, y, w.min(b.w), 40.), &label, Action::KeepCostume, false);
			y += 62.;
		}
		if let (true, Some(hands)) = (ready, r.live.signs) {
			const SIGNS: [Msg; 8] = [
				Msg::SignNone,
				Msg::SignFist,
				Msg::SignOpen,
				Msg::SignPoint,
				Msg::SignPeace,
				Msg::SignRock,
				Msg::SignGun,
				Msg::SignThumb,
			];
			let [left, right] = hands.map(|sign| s.i18n.tr(SIGNS.get(usize::from(sign)).copied().unwrap_or(Msg::SignNone)));
			let shown = if r.live.signs_on {
				s.i18n.format(Msg::RowSignsBoth, &[("left", left), ("right", right)])
			} else {
				s.i18n.tr(Msg::RowSignsOff).to_string()
			};
			y = row(ui, b, y, Msg::RowSigns, &shown, None, None) + 14.;
		}
		if ready && !r.live.faces.is_empty() {
			let chosen = actor.and_then(|a| a.face.as_deref());
			let mut items = vec![(s.i18n.tr(Msg::FaceFree).to_string(), chosen.is_none(), Action::PickFace(None))];
			for (i, face) in r.live.faces.iter().enumerate() {
				items.push((face_name(face, ja), chosen == Some(face.as_str()), Action::PickFace(Some(i))));
			}
			y = choices(ui, b, y, Msg::SideFace, &items, 4);
		}
		if ready {
			let motions = s.stage_motions(&r.profile_id);
			let known = motions
				.iter()
				.enumerate()
				.filter(|(_, (id, _))| !r.live.broken_motions.contains(id));
			let items: Vec<_> = known
				.map(|(i, (id, name))| (name.clone(), r.live.playing.as_ref() == Some(id), Action::PlayMotion(i)))
				.collect();
			y = choices(ui, b, y, Msg::SideMotion, &items, 3);
		}
		if ready {
			let shot = actor.and_then(|a| a.shot());
			let items = [
				(Shot::Face, Msg::ShotFace),
				(Shot::Bust, Msg::ShotBust),
				(Shot::Full, Msg::ShotFull),
			]
			.map(|(kind, msg)| (s.i18n.tr(msg).to_string(), shot == Some(kind), Action::PickShot(kind)));
			y = choices(ui, b, y, Msg::SideShot, &items, 3);
		}
		let motion = match condition {
			Condition::Good => (Msg::RowMotionGood, true),
			Condition::NoSource => (Msg::RowMotionOff, false),
			Condition::Still | Condition::Failed => (Msg::RowMotionNone, false),
			_ => (Msg::RowMotionWait, true),
		};
		let reset = ready.then_some((Msg::RowMotionReset, Action::ResetPose(r.id)));
		y = row(ui, b, y, Msg::RowMotion, s.i18n.tr(motion.0), Some(motion.1), reset);
		if condition == Condition::Good {
			let sources = s.motion_sources(r);
			for line in &sources {
				for line in ui.wrap(line, 12.5, false, b.w - 96., 2) {
					ui.text(b.x + 96., y - 6., b.w - 96., 20., 12.5, false, p.text_secondary, &line);
					y += 20.;
				}
			}
			if !sources.is_empty() {
				y += 4.;
			}
		}
		if r.devices_paused.is_some() {
			ui.text(
				b.x,
				y,
				b.w,
				26.,
				13.,
				true,
				p.text,
				super::pages::device_status(r.devices_paused, ja),
			);
			y += 32.;
		}
		let video = match (r.spout_enabled, r.spout_failing) {
			(true, true) => Msg::RowVideoFailing,
			(true, false) => Msg::RowVideoOn,
			_ => Msg::RowVideoOff,
		};
		let switch = if r.spout_enabled { Msg::RowVideoStop } else { Msg::RowVideoStart };
		y = row(
			ui,
			b,
			y,
			Msg::RowVideo,
			if r.spout_enabled && !r.spout_failing && r.spout_sent {
				if ja { "Spout2 送信中" } else { "Spout2 sending" }
			} else {
				s.i18n.tr(video)
			},
			(r.spout_enabled && (r.spout_failing || r.spout_sent)).then_some(!r.spout_failing),
			Some((switch, Action::RendererToggleSpout(r.id))),
		);
		let fps = r.fps.map_or_else(
			|| "—".to_string(),
			|f| s.i18n.format(Msg::RowFpsValue, &[("count", &format!("{f:.0}"))]),
		);
		y = row(ui, b, y, Msg::RowFps, &fps, None, None);
		(y + scroll - inner.bottom() + 8.).max(0.)
	});
	let y = b.bottom() - 46.;
	let edit = s.i18n.tr(Msg::ActorEdit).to_string();
	let back = s.i18n.tr(Msg::ActorBack).to_string();
	let w = ui.text_w(&edit, 13., true) + 36.;
	ui.key_button(area(b.x, y, w, 46.), &edit, Action::EditActor(r.id), false);
	let w2 = ui.text_w(&back, 13., true) + 36.;
	ui.key_button(area(b.x + w + 10., y, w2, 46.), &back, Action::RendererStop(r.id), false);
	overflow
}

/// 名前の付いた選択肢の並び。1つだけが選ばれている。
fn choices(ui: &mut Painter<'_>, b: Bounds, y: f32, title: Msg, items: &[(String, bool, Action)], columns: usize) -> f32 {
	let p = ui.p;
	let title = ui.state.i18n.tr(title).to_string();
	ui.text(b.x, y, b.w, 22., 14., true, p.key_primary, &title);
	let gap = 8.;
	let columns = if columns == 4 && (b.w < 308. || items.iter().any(|(label, _, _)| ui.text_w(label, 11.5, true) > (b.w - 24.) / 4.)) {
		3
	} else {
		columns
	};
	let w = (b.w - gap * (columns - 1) as f32) / columns as f32;
	let y = y + 30.;
	let outfit = matches!(items.first(), Some((_, _, Action::PickOutfit(_))));
	let face = matches!(items.first(), Some((_, _, Action::PickFace(_))));
	let tall = if outfit {
		96.
	} else if face {
		76.
	} else {
		42.
	};
	let step = tall + 8.;
	for (i, (label, on, action)) in items.iter().enumerate() {
		let cell = area(b.x + (i % columns) as f32 * (w + gap), y + (i / columns) as f32 * step, w, tall);
		if !outfit && !face {
			ui.choice(cell, label, *action, *on);
			continue;
		}
		let hot = ui.is_hot(*action);
		let color = if *on || hot { p.key_bright } else { p.text_secondary };
		let radius = if outfit { w.min(76.) * 0.44 } else { 22. };
		let (x, cy) = (cell.center().0, cell.y + (tall - 25.) * 0.5);
		let body = if face { area(x - 22., cy - 22., 44., 44.) } else { cell };
		ui.grad(
			body,
			radius,
			if *on {
				mix_rgb(p.card_selected, 0xc95160, 0.5)
			} else if hot {
				p.card_hover
			} else {
				p.card_elevated
			},
			p.card_selected,
			90.,
			1.,
		);
		ui.rect(body, radius, color, if *on || hot { 1. } else { 0.56 }, if *on { 2. } else { 1. });
		if *on {
			jewel(ui, x, body.y, 5.);
		}
		if outfit {
			let mut last = (x - 8., cy - 12.);
			for (dx, dy) in [
				(-4., -7.),
				(4., -7.),
				(8., -12.),
				(18., -5.),
				(15., 3.),
				(10., 1.),
				(10., 14.),
				(-10., 14.),
				(-10., 1.),
				(-15., 3.),
				(-18., -5.),
				(-8., -12.),
			] {
				ui.line(last.0, last.1, x + dx, cy + dy, 1.5, color, 1.);
				last = (x + dx, cy + dy);
			}
		} else {
			let preset = match action {
				Action::PickFace(Some(i)) => ui
					.state
					.stage_selected()
					.and_then(|id| ui.state.renderers.iter().find(|r| r.id == id))
					.and_then(|r| r.live.faces.get(*i))
					.map(|s| s.to_ascii_lowercase()),
				_ => None,
			};
			let mood = preset.as_deref().unwrap_or("");
			ui.circle(x, cy + 4., 11., color, 1., 1.4);
			for d in [-1., 1.] {
				ui.line(x + d * 6., cy - 5., x + d * 9., cy - 14., 4., color, 1.);
				let eye = x + d * 4.;
				match mood {
					"happy" | "joy" | "fun" => {
						ui.line(eye - 2., cy + 4., eye, cy + 2., 1.5, color, 1.);
						ui.line(eye, cy + 2., eye + 2., cy + 4., 1.5, color, 1.);
					}
					"angry" => ui.line(eye - d * 2., cy + 4., eye + d * 2., cy, 1.8, color, 1.),
					"sad" | "sorrow" => ui.line(eye - d * 2., cy + 1., eye + d * 2., cy + 4., 1.8, color, 1.),
					_ => ui.circle(eye, cy + 3., 1.6, color, 1., 0.),
				}
				let slope = match mood {
					"happy" | "joy" | "fun" => 2.,
					"angry" | "sad" | "sorrow" => -2.,
					_ => 0.,
				};
				ui.line(x, cy + 8. + slope, x + d * 3., cy + 8., 1.5, color, 1.);
			}
		}
		let size = if ui.text_w(label, 13., *on) > cell.w { 11.5 } else { 13. };
		ui.text_center(area(cell.x, cell.bottom() - 26., cell.w, 22.), size, *on, p.text, label);
		ui.hit(*action, cell);
	}
	y + items.len().div_ceil(columns) as f32 * step + 14.
}

fn row(ui: &mut Painter<'_>, b: Bounds, y: f32, name: Msg, value: &str, good: Option<bool>, button: Option<(Msg, Action)>) -> f32 {
	let p = ui.p;
	ui.line(b.x, y, b.right(), y, 1., p.divider, 0.7);
	let name = ui.state.i18n.tr(name).to_string();
	ui.text(b.x, y, 96., 42., 14., false, p.text_secondary, &name);
	let mut x = b.x + 96.;
	if let Some(good) = good {
		ui.circle(
			x + 4.,
			y + 21.,
			4.,
			if good { p.live } else { p.danger },
			1.,
			if good { 0. } else { 1.6 },
		);
		x += 17.;
	}
	let mut right = b.right();
	if let Some((label, action)) = button {
		let label = ui.state.i18n.tr(label).to_string();
		let w = ui.text_w(&label, 13., true) + 26.;
		right -= w;
		ui.key_button(area(right, y + 5., w, 32.), &label, action, false);
		right -= 8.;
	}
	ui.text(
		x,
		y,
		right - x,
		42.,
		14.,
		true,
		if good == Some(false) { p.danger } else { p.text },
		value,
	);
	y + 42.
}

impl Painter<'_> {
	/// 床の高さをそろえて立たせる。絵全体に対する位置から逆算し、足もとを `room` の下端に合わせる。
	pub(super) fn stand(&mut self, picture: &Picture, extent: Extent, x: f32, room: Bounds, opacity: u8) {
		let (cw, ch) = (picture.canvas.0 as f32, picture.canvas.1 as f32);
		let (w, h) = ((extent.x1 - extent.x0) * cw, (extent.y1 - extent.y0) * ch);
		let zoom = (room.w / w.max(1.)).min(room.h / h.max(1.));
		let left = x - (extent.x0 + extent.x1) * 0.5 * cw * zoom;
		let top = room.bottom() - extent.y1 * ch * zoom;
		let at = |v: u32, from: f32| from + v as f32 * zoom;
		let dst = area(
			at(picture.origin.0, left),
			at(picture.origin.1, top),
			picture.size.0 as f32 * zoom,
			picture.size.1 as f32 * zoom,
		);
		self.picture(picture, dst, opacity);
	}

	pub(super) fn picture(&mut self, picture: &Picture, dst: Bounds, opacity: u8) {
		let clip = self.clip;
		let mut c = Canvas::new(self.pixels, self.stride, self.scale, &mut self.fonts.regular).expect("valid frame buffer");
		let (w, h) = (picture.size.0 as usize, picture.size.1 as usize);
		let _ = match clip {
			Some(clip) => c.clipped(clip, |c| c.blit_rgba(&picture.rgba, w, h, dst, opacity)).and_then(|r| r),
			None => c.blit_rgba(&picture.rgba, w, h, dst, opacity),
		};
	}

	/// 付いているかどうかを、印と枠の両方で示す。
	fn tick(&mut self, b: Bounds, label: &str, action: Action, on: bool) {
		let p = self.p;
		let hot = self.is_hot(action);
		self.rect(
			b,
			12.,
			if on {
				mix_rgb(p.card_selected, p.key_bright, 0.18)
			} else if hot {
				p.card_hover
			} else {
				p.card_elevated
			},
			if on || hot { 1. } else { 0.55 },
			0.,
		);
		self.rect(
			b,
			12.,
			if on {
				p.key_primary
			} else if hot {
				p.text_secondary
			} else {
				p.border
			},
			0.9,
			if on { 1.5 } else { 1. },
		);
		let (x, y) = (b.x + 19., b.y + b.h * 0.5);
		if on {
			self.line(x - 5., y, x - 1.5, y + 4., 1.8, p.text, 1.);
			self.line(x - 1.5, y + 4., x + 5.5, y - 4., 1.8, p.text, 1.);
		} else {
			self.circle(x, y, 4., p.text_muted, 1., 1.3);
		}
		self.text(
			b.x + 34.,
			b.y,
			b.w - 42.,
			b.h,
			13.5,
			on,
			if on { p.text } else { p.text_secondary },
			label,
		);
		self.hit(action, b);
	}

	fn choice(&mut self, b: Bounds, label: &str, action: Action, on: bool) {
		let p = self.p;
		let hot = self.is_hot(action);
		if on {
			self.rect(b, 12., mix_rgb(p.card_selected, p.key_bright, 0.30), 1., 0.);
			self.rect(b, 12., p.key_primary, 1., 1.5);
		} else {
			self.rect(
				b,
				12.,
				if hot { p.card_hover } else { p.card_elevated },
				if hot { 0.9 } else { 0.55 },
				0.,
			);
			self.rect(b, 12., if hot { p.text_secondary } else { p.border }, 0.9, 1.);
		}
		self.text_center(area(b.x + 6., b.y, b.w - 12., b.h), 14., on, p.text, label);
		self.hit(action, b);
	}
}

#[test]
fn stage_controls_select_real_actions() {
	use crate::{
		state::{AppState, Tab},
		theme::ThemePreference,
	};
	let mut fonts = crate::load_font_set().unwrap();
	for (w, h, theme, locale) in [
		(1360, 820, ThemePreference::AnnularEclipse, "ja-JP"),
		(1100, 760, ThemePreference::MidnightSun, "en-US"),
	] {
		let mut s = AppState::preview_sample(Tab::Home, theme, locale);
		let mut pixels = vec![0; w * h];
		let out = crate::ui::render(&mut pixels, w, h, 1., &mut fonts, &s);
		for a in [
			Action::PickFace(Some(0)),
			Action::PickFace(None),
			Action::Slide(DIAL_SLIDE),
			Action::PickOutfit(1),
			Action::SelectActor(s.renderers[1].id),
		] {
			let b = out.hits.iter().rev().find(|(k, _)| *k == a).unwrap().1;
			let (x, y) = b.center();
			assert_eq!(out.hits.iter().filter(|(_, r)| r.contains(x, y)).count(), 1);
			if let Action::Slide(i) = a {
				s.slide(i, 0.65);
			} else {
				s.apply(a);
			}
		}
		assert_eq!(s.stage_selected(), Some(s.renderers[1].id));
		// 人物がいなくなったときに舞台袖の枠を残さない。
		s.renderers.clear();
		let empty = crate::ui::render(&mut pixels, w, h, 1., &mut fonts, &s);
		assert!(!empty.hits.iter().any(|(a, _)| matches!(a, Action::SelectActor(_))));
		let warm = pixels.clone();
		fonts.backdrop = Default::default();
		crate::ui::render(&mut pixels, w, h, 1., &mut fonts, &s);
		assert!(warm == pixels);
	}
}
