use super::*;
use crate::fitting::{Kind, Op, Room, Status};
use Action::Fit;

pub(super) fn draw(ui: &mut Painter<'_>, room: &Room, w: f32, h: f32) {
	let ja = ui.state.i18n.is_japanese();
	let tr = |a: &'static str, b: &'static str| if ja { a } else { b };
	let p = ui.p;
	let side = (w * 0.35).clamp(380., 460.);
	let right = w - side;
	let x = right + 18.;
	let bw = side - 36.;
	ui.rect(area(0., 0., w, 64.), 0., p.card, 1., 0.);
	ui.key_button(area(18., 12., 138., 40.), tr("舞台へ戻る", "Back to stage"), Fit(Op::Back), false);
	ui.text(178., 14., w - 440., 36., 18., true, p.text, &room.title);
	ui.rect(area(right, 64., side, h - 64.), 0., p.card, 0.98, 0.);
	ui.text(x, 75., bw, 35., 22., true, p.text, tr("着こなしを調整", "Adjust outfit"));
	let proof = room.proof.picture();
	let label = if proof.is_some() {
		tr("高精細  ·  確認専用カメラ", "High detail  ·  Inspection camera")
	} else if room.live {
		tr("舞台の映像", "Live stage")
	} else {
		tr("形を調整  ·  簡易表示", "Fit  ·  Simplified view")
	};
	let note = if proof.is_some() {
		tr(
			"この画面だけで回転・移動できます。配信中の姿勢や照明とは異なります。",
			"Saved outfit from a separate camera. Pose and light may differ.",
		)
	} else if room.live && room.proof.busy() {
		tr(
			"別のカメラで描画中です。舞台の映像はそのまま確認できます。",
			"Rendering separately. The stage stays live.",
		)
	} else if room.live && room.proof.failed {
		tr(
			"高精細の静止画を作れませんでした。舞台の映像を表示しています。",
			"Could not render a still. Showing the live stage.",
		)
	} else if room.live {
		tr(
			"拡大はこの画面だけです。配信の画角は変わりません。",
			"Zoom is local to this view. Your stream stays unchanged.",
		)
	} else {
		tr(
			"質感と影は簡易表示です。保存すると舞台や配信にも反映されます。",
			"Simplified shading. Saving updates the live stage and stream.",
		)
	};
	ui.rect(area(20., 80., right - 40., 62.), 16., p.card, 0.94, 0.);
	ui.text(38., 84., right - 76., 24., 15., true, p.key_primary, label);
	ui.text(38., 109., right - 76., 24., 13., false, p.text_secondary, note);
	if let Some(err) = &room.error {
		ui.text(30., h - 106., right - 60., 32., 14., true, p.text, err);
	}
	let Some(ed) = &room.editor else {
		ui.text_center(
			area(0., h * 0.45, right, 60.),
			18.,
			true,
			p.text,
			if room.error.is_none() {
				tr("試着の準備中…", "Preparing preview…")
			} else {
				tr("試着画面を開けませんでした", "Could not load preview")
			},
		);
		return;
	};
	let scale = ((right - 20.) / 760.).min((h - 208.) / 660.);
	let view = area((right - scale * 760.) * 0.5, 146., 760. * scale, 660. * scale);
	if room.live {
		ui.key_button(area(x, 151., bw, 46.), tr("調整に戻る", "Return to editing"), Fit(Op::Live), true);
		let active = ui.state.renderers.iter().any(|r| r.id == room.actor);
		let pic = proof.or_else(|| ui.state.stage.actors.get(&room.actor).and_then(|a| a.picture.as_ref()));
		if active
			&& room.status == Status::Applied
			&& let Some(pic) = pic
		{
			let button = if room.proof.busy() {
				tr("描画を中止", "Cancel render")
			} else if proof.is_some() {
				tr("舞台の映像に戻す", "Show live stage")
			} else {
				tr("高精細で確認する", "Inspect in detail")
			};
			ui.key_button(
				area(view.x + view.w * 0.5 - 130., h - 52., 260., 40.),
				button,
				Fit(Op::Proof),
				proof.is_none() && !room.proof.busy(),
			);
			let aspect = pic.size.0 as f32 / pic.size.1 as f32;
			let (start, size) = room.lens.crop(aspect, view.w / view.h);
			let dh = view.h.min(view.w / aspect) * room.lens.level as f32;
			let dw = dh * aspect;
			let dst = area(
				view.x + (view.w - dw * size.x) * 0.5 - dw * start.x,
				view.y + (view.h - dh * size.y) * 0.5 - dh * start.y,
				dw,
				dh,
			);
			let old = ui.clip.replace(view);
			if let Some(tile) = room.proof.tile.as_ref().filter(|_| proof.is_some()) {
				let sx = view.w / tile.canvas.0 as f32;
				let sy = view.h / tile.canvas.1 as f32;
				ui.picture(
					tile,
					area(
						view.x + tile.origin.0 as f32 * sx,
						view.y + tile.origin.1 as f32 * sy,
						tile.size.0 as f32 * sx,
						tile.size.1 as f32 * sy,
					),
					255,
				);
			} else {
				ui.picture(pic, dst, 255);
			}
			ui.clip = old;

			let cell = (bw - 24.) / 4.;
			for (i, level) in [1, 2, 4, 6].into_iter().enumerate() {
				let title = if level == 1 {
					tr("全体", "Fit").to_owned()
				} else {
					format!("{level}×")
				};
				ui.key_button(
					area(x + i as f32 * (cell + 8.), 214., cell, 40.),
					&title,
					Fit(Op::Magnify(level)),
					room.lens.level == level,
				);
			}
			ui.text(
				x,
				265.,
				bw,
				30.,
				14.,
				true,
				p.text,
				tr(
					"下の映像をクリックして移動 · 矢印キーで微調整",
					"Click below to move · Fine-tune with arrows",
				),
			);
			let extra = if proof.is_some() {
				for (i, (angle, name)) in [
					(-30, tr("左へ", "Left")),
					(0, tr("正面", "Front")),
					(30, tr("右へ", "Right")),
					(180, tr("反転", "Flip")),
				]
				.into_iter()
				.enumerate()
				{
					ui.key_button(
						area(x + i as f32 * (cell + 8.), 302., cell, 38.),
						name,
						Fit(Op::Orbit(angle)),
						angle == 0 && room.proof.angle == 0,
					);
				}
				ui.text(
					x,
					345.,
					bw,
					24.,
					14.,
					true,
					p.key_primary,
					&format!(
						"{}  ·  {}°",
						if room.proof.busy() {
							tr("更新中…", "Updating…")
						} else {
							tr("確認角度", "View angle")
						},
						room.proof.angle
					),
				);
				76.
			} else {
				0.
			};
			let panel = area(x, 300. + extra, bw, (h - 385. - extra).max(40.));
			ui.rect(panel, 16., p.card_elevated, 0.72, 0.);
			let mh = (panel.h - 16.).min((panel.w - 16.) / aspect);
			let mw = mh * aspect;
			let map = area(x + (bw - mw) * 0.5, panel.y + (panel.h - mh) * 0.5, mw, mh);
			ui.picture(pic, map, 255);
			ui.hit(Fit(Op::Overview), map);
			let frame = area(map.x + start.x * mw, map.y + start.y * mh, size.x * mw, size.y * mh);
			ui.rect(frame, 4., p.card, 0.92, 4.);
			ui.rect(frame, 4., p.key_primary, 1., 2.);
			if ed.point.is_some() {
				ui.key_button(
					area(x, h - 70., bw, 42.),
					tr("調整した位置に戻す", "Back to selected area"),
					Fit(Op::Locate),
					false,
				);
			}
			ui.text(
				x,
				110.,
				bw,
				32.,
				15.,
				true,
				p.key_primary,
				tr("保存して舞台に反映しました", "Saved and applied to the stage"),
			);
		} else {
			ui.text_center(
				view,
				17.,
				true,
				p.text,
				if active {
					tr("舞台の映像を待っています…", "Waiting for the stage…")
				} else {
					tr("舞台を離れました", "Actor is off stage")
				},
			);
		}
		return;
	}
	ui.picture(&ed.picture, view, 255);
	ui.hit(Fit(Op::Pick), view);
	let show = |kind| match kind {
		Kind::Body => tr("素体", "Body"),
		Kind::Cloth => tr("衣装", "Outfit"),
		Kind::Other => tr("その他", "Other"),
	};
	let hint = if let Some((i, v)) = ed.trial {
		format!(
			"{}   /   {}    {} → {}%   ·   {}",
			tr("試着中", "Preview"),
			show(ed.key(i).kind),
			ed.values[i],
			v,
			tr("離すと戻ります", "Move away to revert")
		)
	} else if ed.light.is_some() {
		tr("変形する範囲", "Affected area").to_string()
	} else if ed.comparing {
		tr("調整前の姿を表示中", "Showing original").to_string()
	} else {
		String::new()
	};
	if !hint.is_empty() {
		let b = area(0.5 * right - 184., 153., 368., 34.);
		ui.rect(b, 17., p.card, 0.96, 0.);
		ui.text_center(b, 14., true, p.key_primary, &hint)
	}
	let cols = [
		(Op::Front, tr("正面", "Front")),
		(Op::Turn, tr("45° 回転", "Turn 45°")),
		(Op::Zoom, tr("拡大 / 全身", "Zoom / Full")),
		(
			Op::Compare,
			if ed.comparing {
				tr("編集に戻る", "Edit")
			} else {
				tr("調整前と比較", "Compare")
			},
		),
	];
	let sw = ((right - 42.) / 4.).min(135.);
	for (i, (op, text)) in cols.into_iter().enumerate() {
		ui.key_button(
			area(right / 2. - 2. * sw + i as f32 * sw, h - 54., sw - 6., 38.),
			text,
			Fit(op),
			op == Op::Compare && ed.comparing,
		)
	}
	let (undo, redo) = ed.history();
	for (i, (op, text, enabled)) in [(Op::Undo, tr("戻す", "Undo"), undo), (Op::Redo, tr("やり直す", "Redo"), redo)]
		.into_iter()
		.enumerate()
	{
		let b = area(w - 223. + 104. * i as f32, 12., 98., 40.);
		if enabled {
			ui.key_button(b, text, Fit(op), false)
		} else {
			ui.text_center(b, 14., false, p.text_muted, text)
		}
	}
	ui.text(
		x,
		111.,
		bw,
		24.,
		13.,
		false,
		p.text_secondary,
		tr(
			"気になる場所をクリック。候補に重ねて試着できます。",
			"Click a spot, then hover over a match to try it.",
		),
	);
	let search = area(x, 142., bw, 34.);
	if ed.typing {
		ui.rect(search, 8., p.input_bg, 1., 0.);
		ui.rect(search, 8., p.border_focus, 1., 1.5);
		let inner = area(x + 10., search.y, search.w - 20., search.h);
		ui.edit_text(search, inner, inner, Fit(Op::Search), &ed.search);
	} else {
		let q = ed.search.value();
		ui.key_button(
			search,
			if q.is_empty() {
				tr("キー名・パーツ名で検索", "Find shape or part")
			} else {
				q
			},
			Fit(Op::Search),
			false,
		);
	}
	let count = ed.list.len();
	let title = format!("{}–{} / {}", (ed.page + 1).min(count), (ed.page + 3).min(count), count);
	ui.text(x, 181., bw - 150., 32., 14., true, p.key_primary, &title);
	if ed.page > 0 {
		ui.key_button(area(x + bw - 148., 181., 70., 30.), tr("前へ", "Prev"), Fit(Op::Previous), false);
	}
	if ed.page + 3 < count {
		ui.key_button(area(x + bw - 74., 181., 74., 30.), tr("次へ", "Next"), Fit(Op::More), false);
	}
	let step = ((h - 324.) / 3.).clamp(95., 134.);
	for (row, &i) in ed.list.iter().skip(ed.page).take(3).enumerate() {
		let y = 218. + row as f32 * step;
		let b = area(x, y, bw, step - 6.);
		let k = ed.key(i);
		let v = ed.values[i];
		let preview = ed.trial.filter(|t| t.0 == i);
		let active = preview.is_some() || ed.light.is_some_and(|t| t.0 == i);
		ui.rect(b, 15., if active { p.card_selected } else { p.card_elevated }, 1., 0.);
		ui.rect(b, 15., if active { p.key_primary } else { p.border }, 1., 1.);
		ui.hit(Fit(Op::Test(i)), b);
		let color = match k.kind {
			Kind::Body => {
				if p.is_dark {
					0xffb398
				} else {
					0x88342b
				}
			}
			Kind::Cloth => {
				if p.is_dark {
					0x91e4dc
				} else {
					0x14675c
				}
			}
			Kind::Other => p.text_secondary,
		};
		let tag = area(x + 10., y + 7., 55., 24.);
		ui.rect(tag, 8., color, 0.13, 0.);
		ui.text_center(tag, 13., true, color, show(k.kind));
		let name = k.label.split("_____").last().unwrap_or(&k.label).replace('_', " ");
		ui.text(x + 73., y + 5., bw - 172., 26., 14., true, p.text, &name);
		let value = preview.map_or_else(|| format!("{v}%"), |(_, n)| format!("{v} → {n}%"));
		ui.text_center(area(x + bw - 94., y + 5., 90., 26.), 14., true, p.key_primary, &value);
		if step >= 113. {
			ui.text(x + 13., y + 30., bw - 28., 19., 12., false, p.text_secondary, &k.name)
		}
		ui.track(area(x + 20., y + step - 71., bw - 40., 24.), Fit(Op::Slide(i)), v as f32 / 100.);
		let labels = if k.direction == 0 {
			["0%", "100%"]
		} else {
			let open = match k.kind {
				Kind::Body => tr("身体を戻す", "Restore"),
				Kind::Cloth => tr("衣装を広げる", "Expand"),
				_ => tr("広げる", "Expand"),
			};
			let shrink = tr("縮める", "Shrink");
			if k.direction < 0 { [open, shrink] } else { [shrink, open] }
		};
		for (j, label) in labels.into_iter().enumerate() {
			let to = 100 * j as u8;
			let btn = area(x + 9. + (bw - 18.) / 3. * j as f32, y + step - 43., (bw - 18.) / 3. - 4., 30.);
			ui.key_button(btn, label, Fit(Op::Set(i, to)), v == to);
			if preview.is_some_and(|(_, v)| v == to) {
				ui.rect(btn, 10., p.key_primary, 1., 2.)
			}
		}
		let auto = format!("{} {}%", tr("元", "Base"), k.auto);
		ui.key_button(
			area(x + bw - (bw - 18.) / 3. - 9., y + step - 43., (bw - 18.) / 3. - 4., 30.),
			&auto,
			Fit(Op::Set(i, k.auto)),
			false,
		);
	}
	let note = if room.confirm {
		tr("保存せず舞台へ戻りますか？", "Discard changes?")
	} else if ed.dirty() {
		tr("未保存の変更があります", "Unsaved changes")
	} else if room.status == Status::Failed {
		tr("保存済み。舞台への反映を確認できません。", "Saved. Stage update unconfirmed.")
	} else if matches!(room.status, Status::Pending(_) | Status::Waiting) {
		tr("保存済み。舞台に反映中…", "Saved. Updating the stage…")
	} else if room.status == Status::Applied {
		tr("保存して舞台に反映しました。", "Saved and applied.")
	} else {
		tr("このアバターの、この衣装だけに保存します。", "Saved separately for each outfit.")
	};
	ui.text(x, h - 89., bw, 25., 14., true, p.text_secondary, note);
	if room.confirm {
		ui.key_button(
			area(x, h - 56., bw * 0.49, 40.),
			tr("破棄して戻る", "Discard"),
			Fit(Op::Discard),
			false,
		);
		ui.key_button(
			area(x + bw * 0.51, h - 56., bw * 0.49, 40.),
			tr("編集を続ける", "Keep editing"),
			Fit(Op::Back),
			true,
		);
	} else {
		ui.key_button(
			area(x, h - 56., bw * 0.46, 40.),
			tr("元の値に戻す", "Reset all"),
			Fit(Op::Reset),
			false,
		);
		if ed.dirty() {
			ui.key_button(
				area(x + bw * 0.49, h - 56., bw * 0.51, 40.),
				tr("保存して舞台に反映", "Save & apply"),
				Fit(Op::Save),
				true,
			)
		} else if room.status == Status::Applied {
			ui.key_button(
				area(x + bw * 0.49, h - 56., bw * 0.51, 40.),
				tr("舞台の映像を見る", "View stage"),
				Fit(Op::Live),
				true,
			);
		} else if room.status == Status::Failed {
			ui.key_button(
				area(x + bw * 0.49, h - 56., bw * 0.51, 40.),
				tr("再度反映する", "Retry"),
				Fit(Op::Save),
				true,
			);
		}
	}
}
