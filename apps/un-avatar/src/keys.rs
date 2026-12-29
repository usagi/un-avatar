//! 衣装・表情・粒・動きを、キーボードや MIDI、U.N. Motion が見分ける両手の合図で出すための割り当て。
//!
//! 保存先は `[[wardrobe.bindings]]` と `[[animator.bindings]]`。どちらも以前の窓と同じ形で、効かせるのはレンダラー。

use crate::i18n::{I18n, Msg};
use crate::profiles::AvatarProfile;
use serde_json::{Value as Json, json};
use toml_edit::{Item, Table, TableLike, value};
use winit::keyboard::{KeyCode, ModifiersState};

const OUTFITS: &[&str] = &["wardrobe", "bindings"];
const ACTIONS: &[&str] = &["animator", "bindings"];

const PAUSE: &str = "devices:pause";

/// 切り替える物。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
	/// 衣装の ID。空なら元の姿。
	Outfit(String),
	Face(String),
	/// 1度だけ飛ばす粒。
	Burst(String),
	/// ポーズや短い動き。
	Motion(String),
	/// 手元の機器に、打つのを映すのを止める・また映す。
	Pause,
}

/// どのアバターでも出せる粒。
pub const BURSTS: [(&str, Msg); 4] = [
	("hearts", Msg::BurstHearts),
	("stars", Msg::BurstStars),
	("sparkles", Msg::BurstSparkles),
	("confetti", Msg::BurstConfetti),
];

/// どのアバターでもできる動き。
pub const MOTIONS: [(&str, Msg); 4] = [
	("wave", Msg::MotionWave),
	("bow", Msg::MotionBow),
	("nod", Msg::MotionNod),
	("cheer", Msg::MotionCheer),
];

/// U.N. Motion が見分ける合図。
pub const SIGNS: [(&str, Msg); 5] = [
	("heart", Msg::SignHeart),
	("wave", Msg::SignWave),
	("clap", Msg::SignClap),
	("maru", Msg::SignMaru),
	("batsu", Msg::SignBatsu),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trigger {
	Key(String),
	/// チャンネル（1〜16）と、音の番号。
	Midi(u8, u8),
	Sign(String),
}

impl Trigger {
	pub fn shown(&self, i18n: &I18n) -> String {
		match self {
			Self::Key(key) => key.replace('+', " + "),
			Self::Midi(channel, note) => format!("MIDI {channel}-{note}"),
			Self::Sign(name) => SIGNS
				.iter()
				.find(|(id, _)| id == name)
				.map_or_else(|| name.clone(), |(_, msg)| i18n.tr(*msg).to_string()),
		}
	}
}

fn text<'a>(t: &'a dyn TableLike, key: &str) -> &'a str {
	t.get(key).and_then(Item::as_str).unwrap_or_default().trim()
}

fn trigger(t: &dyn TableLike) -> Option<Trigger> {
	let number = |key: &str| t.get(key).and_then(Item::as_integer).and_then(|n| u8::try_from(n).ok());
	match text(t, "kind") {
		"" | "keyboard" => Some(text(t, "binding"))
			.filter(|key| !key.is_empty())
			.map(|key| Trigger::Key(key.to_string())),
		"sign" => Some(text(t, "binding"))
			.filter(|name| !name.is_empty())
			.map(|name| Trigger::Sign(name.to_string())),
		_ => Some(Trigger::Midi(number("channel")?, number("note")?)),
	}
}

fn target(path: &[&str], t: &dyn TableLike) -> Option<Target> {
	if path == OUTFITS {
		return Some(Target::Outfit(text(t, "set_id").to_string()));
	}
	let id = text(t, "action_id");
	if id == PAUSE {
		return Some(Target::Pause);
	}
	if let Some(burst) = id.strip_prefix("burst:") {
		return Some(Target::Burst(burst.to_string()));
	}
	if let Some(motion) = id.strip_prefix("motion:") {
		return Some(Target::Motion(motion.to_string()));
	}
	// 以前の窓は、表情を `expression:` と書いていた。
	let face = id.strip_prefix("face:").or_else(|| id.strip_prefix("expression:"))?;
	Some(Target::Face(face.to_string()))
}

/// 書かれている順の割り当て。
pub fn all(p: &AvatarProfile) -> Vec<(Target, Trigger)> {
	let read = |path: &'static [&str]| {
		p.tables(path)
			.into_iter()
			.filter_map(move |t| Some((target(path, t)?, trigger(t)?)))
	};
	read(OUTFITS).chain(read(ACTIONS)).collect()
}

/// この窓では名前を出せない割り当ての数。設定には残り、効き続ける。
pub fn others(p: &AvatarProfile) -> usize {
	p.tables(ACTIONS).into_iter().filter(|t| target(ACTIONS, *t).is_none()).count()
}

/// 一緒に押すキー（Ctrl・Alt・Shift・Win）と、最後に押すキー。別名はレンダラーと同じ物を読む。
fn combo(text: &str) -> Option<([bool; 4], String)> {
	let (mut held, mut key) = ([false; 4], None);
	for part in text.split('+') {
		let part = part.to_ascii_lowercase().replace(char::is_whitespace, "");
		let at = match part.as_str() {
			"ctrl" | "control" => 0,
			"alt" | "option" => 1,
			"shift" => 2,
			"super" | "meta" | "cmd" | "command" | "win" | "windows" => 3,
			"" => return None,
			_ => {
				let name = match part.as_str() {
					"esc" => "escape",
					"return" => "enter",
					"spacebar" => "space",
					"del" => "delete",
					"left" => "arrowleft",
					"right" => "arrowright",
					"up" => "arrowup",
					"down" => "arrowdown",
					other => other,
				};
				if key.replace(name.to_string()).is_some() {
					return None;
				}
				continue;
			}
		};
		held[at] = true;
	}
	Some((held, key?))
}

const NAMED: [&str; 14] = [
	"escape",
	"enter",
	"space",
	"tab",
	"delete",
	"insert",
	"home",
	"end",
	"pageup",
	"pagedown",
	"arrowleft",
	"arrowright",
	"arrowup",
	"arrowdown",
];

fn is_named(key: &str) -> bool {
	NAMED.contains(&key)
		|| key
			.strip_prefix('f')
			.is_some_and(|n| !n.starts_with(['0', '+']) && n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)))
}

/// レンダラーが割り当てとして読めるキーか。
pub fn readable(key: &str) -> bool {
	combo(key).is_some_and(|(_, key)| is_named(&key) || (key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric()))
}

/// 「アバターの窓を閉じるキー」として書ける物か。空と `None` は、閉じるキーを使わない。
pub fn can_close(text: &str) -> bool {
	if matches!(text.trim().to_ascii_lowercase().as_str(), "" | "none" | "disabled" | "off") {
		return true;
	}
	combo(text).is_some_and(|(held, key)| {
		let mut letters = key.chars();
		let one = letters.next().filter(|_| letters.next().is_none());
		// 閉じるキーは打たれた文字で見分ける。Shift と一緒の数字や記号は別の文字になり、合わない。
		is_named(&key) || key == "backspace" || one.is_some_and(|c| c.is_ascii_graphic() && (!held[2] || c.is_ascii_alphabetic()))
	})
}

/// キーの書き方の揺れ（`ctrl+shift+a` と `Shift+Ctrl+A`）を、同じ物として扱う。
pub fn same_key(a: &str, b: &str) -> bool {
	match (combo(a), combo(b)) {
		(Some(a), Some(b)) => a == b,
		_ => a.trim().eq_ignore_ascii_case(b.trim()),
	}
}

pub fn same(a: &Trigger, b: &Trigger) -> bool {
	match (a, b) {
		(Trigger::Key(a), Trigger::Key(b)) => same_key(a, b),
		_ => a == b,
	}
}

/// 割り当てたキーと、それで切り替える物。書き方が違っても、同じキーは1つにまとめる。
pub fn by_key(p: &AvatarProfile) -> Vec<(String, Vec<Target>)> {
	let mut out: Vec<(String, Vec<Target>)> = Vec::new();
	for (target, trigger) in all(p) {
		let Trigger::Key(key) = trigger else { continue };
		match out.iter_mut().find(|(known, _)| same_key(known, &key)) {
			Some((_, targets)) if targets.contains(&target) => {}
			Some((_, targets)) => targets.push(target),
			None => out.push((key, vec![target])),
		}
	}
	out
}

/// 1つのキーは1つの物だけを切り替える。ほかに使われていれば、こちらへ移す。
/// 合図は、姿（衣装か表情）と粒と動きを1つずつ受け持てる。
pub fn assign(p: &mut AvatarProfile, to: &Target, by: &Trigger) {
	let kind = |t: &Target| match t {
		Target::Outfit(_) | Target::Face(_) => 0,
		Target::Burst(_) => 1,
		Target::Motion(_) => 2,
		Target::Pause => 3,
	};
	let sign = matches!(by, Trigger::Sign(_));
	remove(p, |target, trigger| same(trigger, by) && (!sign || kind(target) == kind(to)));
	let mut made = Table::new();
	let (path, key, id) = match to {
		Target::Outfit(id) => (OUTFITS, "set_id", id.clone()),
		Target::Face(name) => (ACTIONS, "action_id", format!("face:{name}")),
		Target::Burst(name) => (ACTIONS, "action_id", format!("burst:{name}")),
		Target::Motion(id) => (ACTIONS, "action_id", format!("motion:{id}")),
		Target::Pause => (ACTIONS, "action_id", PAUSE.to_string()),
	};
	made.insert(key, value(id));
	match by {
		Trigger::Key(name) => {
			made.insert("kind", value("keyboard"));
			made.insert("binding", value(name));
		}
		Trigger::Midi(channel, note) => {
			made.insert("kind", value("midi_note"));
			made.insert("channel", value(i64::from(*channel)));
			made.insert("note", value(i64::from(*note)));
		}
		Trigger::Sign(name) => {
			made.insert("kind", value("sign"));
			made.insert("binding", value(name));
		}
	}
	p.edit_tables(path, |list| list.push(made));
}

/// 札を1つ外す。
pub fn release(p: &mut AvatarProfile, from: &Target, by: &Trigger) {
	remove(p, |target, trigger| target == from && same(trigger, by));
}

fn remove(p: &mut AvatarProfile, gone: impl Fn(&Target, &Trigger) -> bool) {
	for path in [OUTFITS, ACTIONS] {
		// この窓で名前を出せない物も、キーが同じなら譲らせる。
		let gone = |t: &dyn TableLike| trigger(t).is_some_and(|by| gone(&target(path, t).unwrap_or(Target::Face(String::new())), &by));
		if p.tables(path).into_iter().any(&gone) {
			p.edit_tables(path, |list| list.retain(|t| !gone(t)));
		}
	}
}

/// なくなった動きの割り当てを消す。
pub fn forget_motion(p: &mut AvatarProfile, id: &str) {
	remove(p, |target, _| matches!(target, Target::Motion(known) if known == id));
}

/// なくなった衣装の割り当てを消す。
pub fn forget_outfit(p: &mut AvatarProfile, id: &str) {
	if p.tables(OUTFITS).into_iter().any(|t| text(t, "set_id") == id) {
		p.edit_tables(OUTFITS, |list| list.retain(|t| text(t, "set_id") != id));
	}
}

/// 動いているレンダラーに伝える命令。`listening` の間は、押したキーを窓で受け取れるよう、すべて休ませる。
pub fn command(p: &AvatarProfile, listening: bool) -> Json {
	let read = |path: &[&str]| {
		let list = p.json(path);
		if listening || !list.is_array() { json!([]) } else { list }
	};
	let (mut outfits, mut actions) = (read(OUTFITS), read(ACTIONS));
	for (list, id) in [(&mut outfits, "set_id"), (&mut actions, "action_id")] {
		for entry in list.as_array_mut().into_iter().flatten().filter_map(Json::as_object_mut) {
			entry.entry("kind").or_insert(json!("keyboard"));
			entry.entry(id).or_insert(json!(""));
		}
	}
	json!({ "command": "set_input_bindings", "wardrobe_bindings": outfits, "animator_bindings": actions })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
	/// 修飾キーだけなので、続きを待つ。
	Wait,
	/// ほかの窓で文字を打てなくなるので、単独では使わせない。
	Alone,
	Unknown,
}

/// 押したキーを、レンダラーの読む書き方にする。
pub fn name(code: KeyCode, mods: ModifiersState) -> Result<String, Refused> {
	use KeyCode as K;
	if matches!(
		code,
		K::ControlLeft | K::ControlRight | K::ShiftLeft | K::ShiftRight | K::AltLeft | K::AltRight | K::SuperLeft | K::SuperRight | K::Fn
	) {
		return Err(Refused::Wait);
	}
	let raw = format!("{code:?}");
	let function = raw
		.strip_prefix('F')
		.and_then(|n| n.parse::<u8>().ok())
		.is_some_and(|n| (1..=24).contains(&n));
	let key = match raw.strip_prefix("Key").or_else(|| raw.strip_prefix("Digit")) {
		Some(key) => key.to_string(),
		None if function => raw,
		None => match code {
			K::Enter | K::Space | K::Tab | K::Delete | K::Insert | K::Home | K::End | K::PageUp | K::PageDown => raw,
			K::ArrowLeft | K::ArrowRight | K::ArrowUp | K::ArrowDown => raw,
			_ => return Err(Refused::Unknown),
		},
	};
	if !function && !mods.control_key() && !mods.alt_key() && !mods.super_key() {
		return Err(Refused::Alone);
	}
	let held = [
		(mods.control_key(), "Ctrl"),
		(mods.alt_key(), "Alt"),
		(mods.shift_key(), "Shift"),
		(mods.super_key(), "Win"),
	];
	Ok(held
		.iter()
		.filter(|(on, _)| *on)
		.map(|(_, name)| *name)
		.chain([key.as_str()])
		.collect::<Vec<_>>()
		.join("+"))
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	const OLD: &str = "title = \"a\"\n[[wardrobe.bindings]]\nbinding = \"F21\"\nkind = \"keyboard\"\nset_id = \"\" # 元\n\n[[wardrobe.bindings]]\nchannel = 1\nkind = \"midi_note\"\nnote = 0\nset_id = \"dress\"\n\n[[animator.bindings]]\naction_id = \"animator:0:0:beam:0\"\nbinding = \"F8\"\nkind = \"keyboard\"\n[[animator.bindings]]\naction_id = \"expression:angry\"\nbinding = \"F7\"\n";

	fn old() -> AvatarProfile {
		AvatarProfile::parse(PathBuf::from("a.toml"), OLD).unwrap()
	}

	fn key(name: &str) -> Trigger {
		Trigger::Key(name.into())
	}

	#[test]
	fn assignments_from_the_older_window_are_read_and_kept() {
		let p = old();
		let expected = [
			(Target::Outfit("".into()), key("F21")),
			(Target::Outfit("dress".into()), Trigger::Midi(1, 0)),
			(Target::Face("angry".into()), key("F7")),
		];
		assert_eq!((all(&p), others(&p)), (expected.to_vec(), 1));
		let sent = command(&p, false);
		assert_eq!(
			(
				sent["wardrobe_bindings"][1]["note"].as_i64(),
				sent["animator_bindings"][1]["kind"].as_str()
			),
			(Some(0), Some("keyboard"))
		);
		let quiet = command(&p, true);
		assert_eq!(
			(quiet["wardrobe_bindings"].clone(), quiet["animator_bindings"].clone()),
			(json!([]), json!([]))
		);
	}

	#[test]
	fn a_pause_key_is_written_and_read() {
		let mut p = old();
		assign(&mut p, &Target::Pause, &key("Ctrl+F12"));
		assert!(all(&p).contains(&(Target::Pause, key("Ctrl+F12"))) && others(&p) == 1);
		assert_eq!(command(&p, false)["animator_bindings"][2]["action_id"], "devices:pause");
	}

	#[test]
	fn a_key_moves_to_what_it_was_last_given_to() {
		let mut p = old();
		assign(&mut p, &Target::Face("joy".into()), &key("F21"));
		assert_eq!(
			all(&p)
				.iter()
				.filter(|(_, t)| *t == key("F21"))
				.map(|(to, _)| to.clone())
				.collect::<Vec<_>>(),
			[Target::Face("joy".into())]
		);
		assign(&mut p, &Target::Outfit("dress".into()), &key("Ctrl+Shift+A"));
		release(&mut p, &Target::Outfit("dress".into()), &key("shift + control + a"));
		release(&mut p, &Target::Outfit("dress".into()), &Trigger::Midi(1, 0));
		assert!(all(&p).iter().all(|(to, _)| matches!(to, Target::Face(_))));
		assert_eq!(others(&p), 1);
	}

	#[test]
	fn a_key_takes_over_from_what_only_the_older_window_could_name() {
		let mut p = old();
		assign(&mut p, &Target::Face("joy".into()), &key("F8"));
		assert_eq!((others(&p), all(&p).len()), (0, 4));
	}

	#[test]
	fn a_sign_can_change_the_look_and_throw_particles_at_once() {
		let mut p = old();
		let heart = Trigger::Sign("heart".into());
		let of = |p: &AvatarProfile| {
			all(p)
				.into_iter()
				.filter(|(_, by)| *by == heart)
				.map(|(to, _)| to)
				.collect::<Vec<_>>()
		};
		let (joy, hearts, stars) = (
			Target::Face("joy".into()),
			Target::Burst("hearts".into()),
			Target::Burst("stars".into()),
		);
		assign(&mut p, &joy, &heart);
		assign(&mut p, &stars, &heart);
		assign(&mut p, &hearts, &heart);
		assert_eq!(of(&p), [joy, hearts.clone()]);
		assign(&mut p, &Target::Outfit("dress".into()), &heart);
		assert_eq!(of(&p), [Target::Outfit("dress".into()), hearts.clone()]);
		let bow = Target::Motion("bow".into());
		assign(&mut p, &Target::Motion("wave".into()), &heart);
		assign(&mut p, &bow, &heart);
		assert_eq!(of(&p), [Target::Outfit("dress".into()), hearts.clone(), bow]);
		forget_motion(&mut p, "bow");
		release(&mut p, &Target::Outfit("dress".into()), &heart);
		assert_eq!(of(&p), [hearts]);
		let sent = command(&p, false);
		let last = sent["animator_bindings"].as_array().unwrap().last().unwrap().clone();
		assert_eq!(
			(last["action_id"].as_str(), last["kind"].as_str(), last["binding"].as_str()),
			(Some("burst:hearts"), Some("sign"), Some("heart"))
		);
	}

	#[test]
	fn a_close_key_that_would_never_work_is_told_apart() {
		for good in [
			"Escape",
			"esc",
			"Ctrl+Q",
			"ctrl + shift + q",
			"Alt+F4",
			"F24",
			"None",
			"",
			"Ctrl+/",
			"Backspace",
		] {
			assert!(can_close(good), "{good}");
		}
		for bad in ["Escpae", "Ctrl", "Ctrl+", "Q+W", "F25", "F0", "Shift+1", "あ", "+"] {
			assert!(!can_close(bad), "{bad}");
		}
		assert!(readable("Shift+F1") && readable("Win+Left") && !readable("Ctrl+/") && !readable("Backspace"));
		assert!(same_key("Esc", "escape") && same_key("Win+Del", "delete + super") && !same_key("Ctrl+A", "Alt+A"));
	}

	#[test]
	fn every_key_this_window_gives_is_readable() {
		let mods = ModifiersState::CONTROL | ModifiersState::SUPER;
		for code in [
			KeyCode::KeyZ,
			KeyCode::Digit0,
			KeyCode::F1,
			KeyCode::F24,
			KeyCode::PageUp,
			KeyCode::ArrowLeft,
			KeyCode::Space,
			KeyCode::Enter,
		] {
			assert!(readable(&name(code, mods).unwrap()), "{code:?}");
		}
	}

	#[test]
	fn letters_need_a_companion_so_typing_still_works() {
		let none = ModifiersState::empty();
		assert_eq!(name(KeyCode::F22, none).as_deref(), Ok("F22"));
		assert_eq!(
			name(KeyCode::KeyA, ModifiersState::CONTROL | ModifiersState::SHIFT).as_deref(),
			Ok("Ctrl+Shift+A")
		);
		assert_eq!(name(KeyCode::Digit1, ModifiersState::ALT).as_deref(), Ok("Alt+1"));
		assert_eq!(name(KeyCode::KeyA, ModifiersState::SHIFT), Err(Refused::Alone));
		assert_eq!(name(KeyCode::ControlLeft, ModifiersState::CONTROL), Err(Refused::Wait));
		assert_eq!(name(KeyCode::CapsLock, none), Err(Refused::Unknown));
	}
}
