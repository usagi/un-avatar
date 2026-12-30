//! もらった `.unitypackage` から着せる画面。左に選んだ物、右に選べる物を並べる。

use super::*;
use crate::dressing::{Busy, Dressing, Mix, PLACES, Pick, View};
use un_avatar_io_unity::contents::Item as Prefab;

pub(super) fn page(ui: &mut Painter<'_>, d: &Dressing, fw: f32, fh: f32) -> f32 {
	let s = ui.state;
	let again = d.target.is_some();
	let (title, sub) = if again {
		(Msg::DressAgainTitle, Msg::DressAgainSub)
	} else {
		(Msg::DressTitle, Msg::DressSub)
	};
	let page = open(ui, fw, fh, s.tr(title), s.tr(sub));
	left(ui, d, page.list);
	let saying = match d.busy {
		Some(_) if d.stopping() => Some(Msg::DressStopping),
		Some(Busy::Reading) => Some(Msg::DressReading),
		Some(Busy::Planning) => Some(Msg::DressPlanning),
		Some(Busy::Asking) => Some(Msg::DressAsking),
		Some(Busy::Making) => Some(Msg::DressMaking),
		None if d.failed => Some(Msg::DressFailed),
		None => None,
	};
	let leave = (s.tr(Msg::DressLeaveLabel), Action::DressLeave);
	let make = s.tr(if again { Msg::DressRemakeLabel } else { Msg::DressMakeLabel });
	let region = match saying {
		Some(msg) => {
			let other = if d.failed {
				Some((s.tr(Msg::HelpSeeLog), Action::SeeRecords))
			} else {
				None
			};
			let progress = d.progress().filter(|_| !d.stopping());
			let note = progress.map_or_else(|| s.tr(msg).to_string(), |at| format!("{}  {:.0}%", s.tr(msg), (at * 100.).floor()));
			// 待つ間に「作る」を押しても「やめる」にならないよう、「作る」の出る場所を空けておく。
			let room = if d.busy.is_some() { ui.text_w(make, 15., true) + 54. } else { 0. };
			let region = quiet_bar(ui, page.detail, &note, room, leave, other);
			if let Some(at) = progress {
				let track = area(page.detail.x + 18., page.detail.bottom() - 9., page.detail.w - 36., 3.);
				ui.rect(track, 1.5, ui.p.border, 0.9, 0.);
				ui.rect(
					area(track.x, track.y, (track.w * at).max(3.), track.h),
					1.5,
					ui.p.key_primary,
					1.,
					0.,
				);
			}
			region
		}
		None if d.plan.is_some() => {
			let note = match d.worn.len() {
				0 => s.tr(Msg::DressReadyPlain).to_string(),
				n => s.i18n.format(Msg::DressReady, &[("count", &n.to_string())]),
			};
			let hand = (!d.worn.is_empty()).then_some((s.tr(Msg::DressHandLabel), Action::DressHand));
			save_bar(
				ui,
				page.detail,
				&note,
				(make, Action::DressMake),
				std::iter::once(leave).chain(hand),
			)
		}
		None => quiet_bar(ui, page.detail, "", 0., leave, None),
	};
	detail(ui, region, |pen| match d.view {
		View::Outfit(i) if let Some(item) = d.worn.get(i).and_then(|g| d.outfit(g)) => how(pen, d, item),
		View::Mix(i) if let Some(look) = d.mixes.get(i) => mix(pen, d, i, look),
		_ => choose(pen, d),
	})
}

/// 次の一手がまだない時の帯。待つ間も、やめることはできる。
fn quiet_bar(ui: &mut Painter<'_>, b: Bounds, note: &str, room: f32, leave: (&str, Action), other: Option<(&str, Action)>) -> Bounds {
	let bar = area(b.x, b.bottom() - 60., b.w, 60.);
	ui.rect(bar, 14., ui.p.card_elevated, 0.96, 0.);
	ui.rect(bar, 14., ui.p.border, 0.9, 1.);
	let mut x = bar.right() - 8. - room;
	for (label, action) in std::iter::once(leave).chain(other) {
		let w = ui.text_w(label, 13., true) + 44.;
		x -= w;
		ui.key_button(area(x, bar.y + 8., w, 44.), label, action, false);
		x -= 10.;
	}
	ui.text(bar.x + 18., bar.y, x - bar.x - 24., 60., 13.5, false, ui.p.text, note);
	area(b.x, b.y, b.w, b.h - 72.)
}

fn left(ui: &mut Painter<'_>, d: &Dressing, b: Bounds) {
	let s = ui.state;
	let mut rows = Vec::new();
	if !d.worn.is_empty() {
		rows.push(Item::Head(s.tr(Msg::DressWorn)));
	}
	for (i, guid) in d.worn.iter().enumerate() {
		let Some(item) = d.outfit(guid) else { continue };
		let strange = d.plan.as_ref().is_some_and(|p| p.strangers.contains(&i));
		let always = d.picks.get(guid).is_some_and(|p| p.always);
		let note = s.tr(if always { Msg::DressWornAlways } else { Msg::DressWornNote });
		rows.push(Item::Row {
			action: Action::DressView(View::Outfit(i)),
			on: d.view == View::Outfit(i),
			dot: Some(if strange { Dot::Need } else { Dot::Good }),
			title: item.title(),
			note: note.into(),
		});
	}
	if !d.worn.is_empty() {
		rows.push(Item::Head(s.tr(Msg::MixHead)));
	}
	for (i, mix) in d.mixes.iter().enumerate() {
		let note = s.i18n.format(Msg::MixRowNote, &[("count", &mix.worn.len().to_string())]);
		rows.push(Item::Row {
			action: Action::DressView(View::Mix(i)),
			on: d.view == View::Mix(i),
			dot: Some(Dot::Good),
			title: mix.name.clone(),
			note,
		});
	}
	if d.plan.is_some() && !d.worn.is_empty() {
		rows.push(Item::Button(s.tr(Msg::MixNew), Action::DressMix));
	}
	// 読んだ後は用が少ないので、下に置く。
	rows.push(Item::Head(s.tr(Msg::DressFiles)));
	for (i, file) in d.files.iter().enumerate() {
		let name = file.file_name().unwrap_or(file.as_os_str()).to_string_lossy().into_owned();
		let lost = d.lost().any(|f| f == file);
		let (dot, note) = if lost {
			(Some(Dot::Need), Msg::DressFileLost)
		} else {
			(None, Msg::DressFileDrop)
		};
		rows.push(Item::Row {
			action: Action::DropPackage(i),
			on: false,
			dot,
			title: name,
			note: s.tr(note).into(),
		});
	}
	rows.push(Item::Button(s.tr(Msg::DressAddFile), Action::AddPackages));
	list(ui, b, &rows);
}

/// アバターと衣装を選ぶ。
fn choose(pen: &mut Pen<'_, '_>, d: &Dressing) {
	if let Some((_, m)) = &d.removed_mix {
		pen.small_head(&m.name);
		pen.buttons(&[(
			if pen.ui.state.i18n.is_japanese() {
				"削除を取り消す"
			} else {
				"Undo deletion"
			},
			Action::DressMixRestore,
			false,
		)]);
	}
	let s = pen.ui.state;
	if d.busy == Some(Busy::Reading) && d.contents.avatars.is_empty() {
		return;
	}
	if d.lost().next().is_some() {
		pen.warn(s.tr(Msg::DressLostNote));
	}
	if d.contents.avatars.is_empty() {
		pen.title(s.tr(Msg::DressNoAvatar));
		pen.para(s.tr(Msg::DressNoAvatarNote));
		pen.buttons(&[(s.tr(Msg::DressAddFile), Action::AddPackages, true)]);
		return;
	}
	if let Some(plan) = &d.plan {
		for item in plan.strangers.iter().filter_map(|i| d.outfit(d.worn.get(*i)?)) {
			pen.state(Dot::Need, &s.i18n.format(Msg::DressStranger, &[("name", &item.title())]));
		}
		if plan.missing > 0 {
			pen.warn(&s.i18n.format(Msg::DressMissing, &[("count", &plan.missing.to_string())]));
		}
	}
	pen.title(s.tr(Msg::DressAvatarHead));
	let names: Vec<_> = d.contents.avatars.iter().map(|a| told_apart(a, &d.contents.avatars)).collect();
	let items: Vec<_> = names
		.iter()
		.enumerate()
		.map(|(i, name)| (name.as_str(), Action::DressAvatar(i), i == d.avatar))
		.collect();
	pen.choices(&items);
	pen.gap(10.);
	pen.title(s.tr(Msg::DressOutfitHead));
	let [own, others] = d.groups();
	if own.is_empty() {
		pen.para(s.tr(Msg::DressNoOutfit));
		return;
	}
	pen.para(s.tr(Msg::DressOutfitNote));
	if !d.worn.is_empty() {
		pen.switch(
			s.tr(Msg::DressMaterialsLabel),
			s.tr(Msg::DressMaterialsNote),
			d.fbx_materials,
			Action::DressMaterials,
		);
	}
	groups(pen, d, &own);
	if !others.is_empty() {
		pen.gap(10.);
		let count: usize = others.iter().map(|(_, list)| list.len()).sum();
		let label = if d.others {
			s.tr(Msg::DressOthersHide).to_string()
		} else {
			s.i18n.format(Msg::DressOthersShow, &[("count", &count.to_string())])
		};
		pen.buttons(&[(&label, Action::DressOthers, false)]);
		if d.others {
			groups(pen, d, &others);
		}
	}
}

/// 同じ名前のアバターが並ぶ時は、フォルダーの違うところから先も添える。
fn told_apart(item: &Prefab, all: &[Prefab]) -> String {
	let same: Vec<&str> = all
		.iter()
		.filter(|a| a.name == item.name && a.guid != item.guid)
		.map(|a| a.folder.as_str())
		.collect();
	let parts: Vec<_> = item.folder.split('/').collect();
	let shared = |other: &&str| other.split('/').zip(&parts).take_while(|(a, b)| a == *b).count();
	let Some(from) = same.iter().map(shared).min() else {
		return item.name.clone();
	};
	format!("{} ({})", item.name, parts[from.min(parts.len() - 1)..].join(" / "))
}

#[test]
fn avatars_of_the_same_name_show_where_they_differ() {
	let item = |folder: &str| Prefab {
		guid: folder.into(),
		name: "Rin".into(),
		folder: folder.into(),
		file: Default::default(),
	};
	let all = [item("Shop/Rin/lil/Face"), item("Shop/Rin/poi/Face"), item("Shop/Rin/lil")];
	assert_eq!(told_apart(&all[0], &all), "Rin (lil / Face)");
	assert_eq!(told_apart(&all[1], &all), "Rin (poi / Face)");
	assert_eq!(told_apart(&all[2], &all), "Rin (lil)");
	assert_eq!(told_apart(&all[0], &all[..1]), "Rin");
}

fn groups(pen: &mut Pen<'_, '_>, d: &Dressing, all: &[(String, Vec<usize>)]) {
	for (head, list) in all {
		pen.small_head(head);
		let outfits = &d.contents.outfits;
		let items: Vec<_> = list
			.iter()
			.map(|i| (outfits[*i].name.as_str(), Action::DressWear(*i), d.worn.contains(&outfits[*i].guid)))
			.collect();
		pen.choices(&items);
	}
}

/// 1着の着せ方。
fn how(pen: &mut Pen<'_, '_>, d: &Dressing, item: &Prefab) {
	let s = pen.ui.state;
	pen.title(&item.title());
	pen.buttons(&[(s.tr(Msg::DressBack), Action::DressView(View::Choose), false)]);
	let Some(pick) = d.pick() else { return };
	pen.switch(
		s.tr(Msg::DressAlwaysLabel),
		s.tr(Msg::DressAlwaysNote),
		pick.always,
		Action::DressAlways,
	);
	body(pen, d, pick);
}

/// 混ぜ着の1つ。場所ごとに大まかに選んでから、部品を直す。
fn mix(pen: &mut Pen<'_, '_>, d: &Dressing, index: usize, mix: &Mix) {
	let s = pen.ui.state;
	pen.title(&mix.name);
	pen.buttons(&[(s.tr(Msg::DressBack), Action::DressView(View::Choose), false)]);
	pen.fields(&[(s.tr(Msg::FieldName), FieldId::MixName)]);
	pen.hint(s.tr(Msg::MixSub));
	let titles: Vec<_> = d.worn.iter().map(|g| d.outfit(g).map(Prefab::title).unwrap_or_default()).collect();
	pen.head(s.tr(Msg::MixOutfits));
	let items: Vec<_> = titles
		.iter()
		.enumerate()
		.map(|(i, title)| (title.as_str(), Action::DressMixWear(i), mix.worn.contains(&d.worn[i])))
		.collect();
	pen.choices(&items);
	pen.head(s.tr(Msg::MixPlaces));
	pen.para(s.tr(Msg::MixPlacesNote));
	let names = [Msg::PlaceHead, Msg::PlaceTop, Msg::PlaceBottom, Msg::PlaceHands, Msg::PlaceFeet];
	for (at, (place, name)) in PLACES.into_iter().zip(names).enumerate() {
		let items: Vec<_> = d
			.at_place(mix, place)
			.into_iter()
			.map(|(i, on)| (titles[i].as_str(), Action::DressMixPlace(at, i), on))
			.collect();
		if !items.is_empty() {
			pen.small_head(s.tr(name));
			pen.choices(&items);
		}
	}
	pen.head(s.tr(Msg::MixPieces));
	pen.para(s.tr(Msg::MixPiecesNote));
	for (i, guid) in d.worn.iter().enumerate().filter(|(_, g)| mix.worn.contains(*g)) {
		let pieces = d.pieces(i);
		let on = |path: &String| !mix.off.contains(&(guid.clone(), path.clone()));
		let items: Vec<_> = pieces
			.iter()
			.enumerate()
			.map(|(at, p)| (p.name.as_str(), Action::DressMixPiece(i, at), on(&p.path)))
			.collect();
		if !items.is_empty() {
			pen.small_head(&titles[i]);
			pen.choices(&items);
		}
	}
	if let Some(pick) = d.mix_pick(index) {
		body(pen, d, &pick);
	}
	pen.gap(20.);
	pen.small_head(&mix.name);
	pen.buttons(&[(s.tr(Msg::MixDrop), Action::DressMixDrop, false)]);
}

/// 脱がせる物と、体の形。
fn body(pen: &mut Pen<'_, '_>, d: &Dressing, pick: &Pick) {
	let s = pen.ui.state;
	pen.head(s.tr(Msg::DressHideHead));
	pen.para(s.tr(Msg::DressHideNote));
	let parts = d.parts();
	let items: Vec<_> = parts
		.iter()
		.enumerate()
		.map(|(i, p)| (p.name.as_str(), Action::DressHide(i), pick.hide.contains(&p.path)))
		.collect();
	pen.choices(&items);
	let shrinks = d.shrinks();
	if !shrinks.is_empty() {
		pen.head(s.tr(Msg::DressResetHead));
		pen.para(s.tr(Msg::DressResetNote));
		let on = |path: &str, name: &str| pick.reset.iter().any(|(p, n)| p == path && n == name);
		let items: Vec<_> = shrinks
			.iter()
			.enumerate()
			.map(|(i, s)| (s.name.as_str(), Action::DressReset(i), on(&s.path, &s.name)))
			.collect();
		pen.choices(&items);
	}
}
