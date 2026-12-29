//! 「舞台」の中身。誰が立っていて、いま何が足りないか。描き方は `ui/stage.rs`。

use crate::picture::{Extent, Picture};
use crate::wardrobe::{Look, shrink};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SwayPart {
	pub id: String,
	/// 揺れる骨の数。
	pub joints: usize,
	/// 作者が重さを付けているか。0 には、何を掛けても 0 のまま。
	pub weighted: bool,
}

/// 付け外しできる小物1つ。
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Prop {
	pub id: String,
	pub label: String,
	pub folder: String,
	pub on: bool,
}

/// 長さや大きさを決めるダイヤル1つ。
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Dial {
	pub id: String,
	pub label: String,
	pub folder: String,
	pub value: f32,
	pub natural: f32,
}

/// 衣装の ID ごとの、小物の選び方。中身はレンダラーが決める。
pub type PropChoices = BTreeMap<String, BTreeMap<String, f32>>;

/// レンダラーが知らせてくる、舞台で使う値。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
	pub faces: Vec<String>,
	/// 衣装の ID と名前。
	pub outfits: Vec<(String, String)>,
	pub outfit: Option<String>,
	/// 着せ替えをしていない時の衣装の ID。
	pub outfit_base: String,
	/// 衣装のファイルを読めずに、着替えをやめた回数。
	pub outfit_failures: u32,
	pub props: Vec<Prop>,
	pub dials: Vec<Dial>,
	/// 書き出し直せば使えるダイヤルの数。
	pub dials_outdated: usize,
	/// 動きに任せず、選んでいる表情。
	pub face: Option<String>,
	pub prop_choices: PropChoices,
	/// まだ同じ見た目にできない小物の数。
	pub props_left_out: usize,
	/// 揺れる部位のうち、いま見えている物。
	pub sway: Vec<SwayPart>,
	/// 左右の手の合図。VRChat の番号と同じ。この仕組みを持たないアバターでは `None`。
	pub signs: Option<[u8; 2]>,
	pub signs_on: bool,
	/// 再生しているポーズや動き。
	pub playing: Option<String>,
	/// 読めなかった動きのファイル。
	pub broken_motions: Vec<String>,
	/// 両手の合図を見分ける U.N. Motion から届いているか。
	pub motion_signs: bool,
	/// 部位ごとの、動きの届き先。
	pub sources: Vec<Source>,
	/// ほかのアバターやアプリが先に使っていて、効いていないキー。
	pub taken_keys: Vec<String>,
	/// 受け取って体に当てた動きの、これまでの数。
	pub motion_frames: u64,
	/// 注視点・向き・距離・画角。人が動かしたかを見分けるために持つ。
	pub camera: Option<[f32; 7]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
	Body,
	Face,
	Eyes,
	Hands,
	Mouth,
	#[serde(other)]
	Other,
}

/// 1つの部位の動きが、どこから届いているか。
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Source {
	pub part: Part,
	/// `vmc`、または送り手が名乗った名前。
	pub from: String,
}

/// 届き先ごとに、部位をまとめる。
pub fn by_source(sources: &[Source]) -> Vec<(&str, Vec<Part>)> {
	let mut out: Vec<(&str, Vec<Part>)> = Vec::new();
	for source in sources.iter().filter(|s| s.part != Part::Other) {
		match out.iter_mut().find(|(from, _)| *from == source.from) {
			Some((_, parts)) => parts.push(source.part),
			None => out.push((&source.from, vec![source.part])),
		}
	}
	out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shot {
	Face,
	Bust,
	Full,
}

/// 準備ができてから、動きが届くのを待つ長さ。
const MOTION_GRACE: Duration = Duration::from_secs(6);
/// これだけ途絶えたら、届いていないとみなす。
const MOTION_QUIET: Duration = Duration::from_secs(4);
/// 着替えの知らせが来なくても、これだけ過ぎたら待つのをやめる。
const DRESSING_LIMIT: Duration = Duration::from_secs(60);
/// 小物の返事を待つ長さ。
const PROP_LIMIT: Duration = Duration::from_secs(3);
/// 姿を覚えるのは、着てからこれだけ落ち着いた後。
const LOOK_SETTLE: Duration = Duration::from_millis(1_500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
	/// モデルを読み込んでいる。
	Preparing,
	Failed,
	/// 動きを受け取る設定がない。
	NoSource,
	/// 準備できたばかりで、まだ判断しない。
	Waiting,
	/// 動きが届いていない。
	Still,
	Good,
}

impl Condition {
	pub fn needs_help(self) -> bool {
		matches!(self, Self::Failed | Self::NoSource | Self::Still)
	}
}

/// 舞台に立つ1人。
#[derive(Clone, Debug, Default)]
pub struct Actor {
	pub picture: Option<Picture>,
	pub extent: Option<Extent>,
	pub face: Option<String>,
	shot: Option<(Shot, Option<[f32; 7]>, Instant)>,
	ready: Option<Instant>,
	frames: u64,
	moved: Option<Instant>,
	/// 頼んだ衣装と、頼んだ時刻。
	dressing: Option<(String, Instant)>,
	outfit_failures: u32,
	/// 着替えの途中で選ばれた、次の衣装。
	next: Option<String>,
	/// いま着ている衣装と、着た時刻。
	wearing: Option<(String, Instant)>,
	/// 覚え終えた衣装。
	remembered: Vec<String>,
	/// 頼んだばかりの小物。返事が来るまで、押した通りに見せる。
	asked: HashMap<String, (bool, Instant)>,
	/// 頼んだばかりのダイヤルの値。
	turned: HashMap<String, (f32, Instant)>,
	/// 頼んだばかりの表情。
	face_asked: Option<Instant>,
}

impl Actor {
	pub fn show(&mut self, picture: Picture) {
		let next = Extent::of(&picture);
		self.extent = Some(self.extent.map_or(next, |old| old.follow(next)));
		self.picture = Some(picture);
		// 着替えの間は絵が止まる。着てから届いた1枚が、終わった印になる。
		if let (Some((want, _)), Some((now, _))) = (&self.dressing, &self.wearing)
			&& want == now
		{
			self.dressing = None;
		}
	}

	/// 着替え始めてよければ、その衣装を返す。途中なら、終わるまで待たせる。
	pub fn dress(&mut self, id: String, now: Instant) -> Option<String> {
		if self.dressing(now).is_some() {
			self.next = Some(id);
			return None;
		}
		self.next = None;
		self.dressing = Some((id.clone(), now));
		Some(id)
	}

	/// 着替え終わった人が、続けて着る衣装。
	pub fn dress_next(&mut self, now: Instant) -> Option<String> {
		if self.dressing(now).is_some() {
			return None;
		}
		let id = self.next.take()?;
		let already = self.wearing.as_ref().is_some_and(|(worn, _)| *worn == id);
		if already { None } else { self.dress(id, now) }
	}

	/// 着替えている間の、頼んだ衣装。
	pub fn dressing(&self, now: Instant) -> Option<&str> {
		let (id, at) = self.dressing.as_ref()?;
		(now.saturating_duration_since(*at) < DRESSING_LIMIT).then_some(self.next.as_ref().unwrap_or(id))
	}

	/// いまの衣装の全身が見えていて、まだ覚えていなければ、その姿。
	pub fn new_look(&mut self, now: Instant) -> Option<Look> {
		let (id, since) = self.wearing.as_ref()?;
		let picture = self.picture.as_ref()?;
		let whole = picture.origin.1 > 0 && picture.origin.1 + picture.size.1 < picture.canvas.1;
		if !whole || self.dressing.is_some() || self.remembered.contains(id) || now.saturating_duration_since(*since) < LOOK_SETTLE {
			return None;
		}
		self.remembered.push(id.clone());
		Some(Look {
			id: id.clone(),
			picture: shrink(picture),
			worn: true,
		})
	}

	/// 着替えられなかったと知らされたら `true`。待つのをやめて、いまの衣装に戻す。
	pub fn outfit_failed(&mut self, live: &Live) -> bool {
		let failed = live.outfit_failures > self.outfit_failures;
		self.outfit_failures = live.outfit_failures;
		if failed {
			(self.dressing, self.next) = (None, None);
		}
		failed
	}

	pub fn observe(&mut self, scene: &str, live: &Live, now: Instant) {
		if scene == READY {
			self.ready.get_or_insert(now);
		}
		if let Some(id) = &live.outfit
			&& scene == READY
			&& self.wearing.as_ref().is_none_or(|(old, _)| old != id)
		{
			self.wearing = Some((id.clone(), now));
		}
		// 択一の小物は、選んだ物とは別の物も外れる。返事が合ったら、知らせの方を見せる。
		self.asked
			.retain(|id, (on, _)| live.props.iter().any(|p| p.id == *id && p.on != *on));
		self.turned
			.retain(|id, (value, _)| live.dials.iter().any(|d| d.id == *id && (d.value - *value).abs() > 0.004));
		// キーや MIDI で変えた表情も、舞台の印に映す。
		if self.face == live.face || self.face_asked.is_none_or(|at| now.saturating_duration_since(at) > PROP_LIMIT) {
			(self.face, self.face_asked) = (live.face.clone(), None);
		}
		if live.motion_frames != self.frames {
			// 起動した時の 0 からの変化も、届いた印になる。
			if live.motion_frames > self.frames {
				self.moved = Some(now);
			}
			self.frames = live.motion_frames;
		}
		// 選んだ構図は、カメラを手で動かすと当てはまらなくなる。
		if let (Some((shot, seen, at)), Some(camera)) = (self.shot, live.camera) {
			let settled = now.saturating_duration_since(at) > Duration::from_millis(1_500);
			self.shot = match seen {
				None if settled => Some((shot, Some(camera), at)),
				Some(old) if old.iter().zip(camera).any(|(a, b)| (a - b).abs() > 0.02 * a.abs().max(0.2)) => None,
				_ => self.shot,
			};
		}
	}

	pub fn ask_prop(&mut self, id: &str, on: bool, now: Instant) {
		self.asked.insert(id.to_string(), (on, now));
	}

	pub fn wears(&self, prop: &Prop, now: Instant) -> bool {
		match self.asked.get(&prop.id) {
			Some((on, at)) if now.saturating_duration_since(*at) < PROP_LIMIT => *on,
			_ => prop.on,
		}
	}

	pub fn turn(&mut self, id: &str, value: f32, now: Instant) {
		self.turned.insert(id.to_string(), (value, now));
	}

	pub fn dial(&self, dial: &Dial, now: Instant) -> f32 {
		match self.turned.get(&dial.id) {
			Some((value, at)) if now.saturating_duration_since(*at) < PROP_LIMIT => *value,
			_ => dial.value,
		}
	}

	pub fn choose_face(&mut self, name: Option<String>, now: Instant) {
		(self.face, self.face_asked) = (name, Some(now));
	}

	pub fn choose_shot(&mut self, shot: Shot, now: Instant) {
		self.shot = Some((shot, None, now));
	}

	pub fn shot(&self) -> Option<Shot> {
		self.shot.map(|(shot, _, _)| shot)
	}

	pub fn condition(&self, scene: &str, has_source: bool, now: Instant) -> Condition {
		match (scene, self.ready) {
			("failed", _) => Condition::Failed,
			(READY, Some(ready)) => {
				let quiet = self.moved.is_none_or(|at| now.saturating_duration_since(at) > MOTION_QUIET);
				match (has_source, quiet) {
					(false, _) => Condition::NoSource,
					(true, false) => Condition::Good,
					(true, true) if now.saturating_duration_since(ready) < MOTION_GRACE => Condition::Waiting,
					(true, true) => Condition::Still,
				}
			}
			_ => Condition::Preparing,
		}
	}
}

const READY: &str = "avatar_scene";

#[derive(Clone, Debug, Default)]
pub struct Stage {
	pub selected: Option<u32>,
	pub actors: HashMap<u32, Actor>,
	/// 楽屋の絵。最後に舞台で見た姿を、起動している間だけ覚えておく。
	pub portraits: HashMap<String, Picture>,
	/// 衣装の絵。アバターの ID ごと。
	pub looks: HashMap<String, Vec<Look>>,
}

impl Stage {
	pub fn look(&self, profile: &str, outfit: &str) -> Option<&Look> {
		self.looks.get(profile)?.iter().find(|look| look.id == outfit)
	}

	/// その人を表す1枚。最後に選んだ衣装、なければ最初の衣装。
	pub fn face_of(&self, profile: &str, outfit: &str) -> Option<&Look> {
		self.look(profile, outfit).or_else(|| self.looks.get(profile)?.first())
	}
}

/// 顔の部品の形に付く言葉。それだけでは表情にならない。
const PARTS: &[&str] = &[
	"eyelid",
	"eyelash",
	"eyebrow",
	"pupil",
	"iris",
	"teeth",
	"tooth",
	"瞼",
	"まぶた",
	"睫",
	"まつげ",
	"眉",
	"瞳",
	"歯",
];

/// 表情として選ばせる物だけを、よく使う順に並べる。口の形・まばたき・視線は、動きの側が使う。
pub fn choosable_faces(presets: &[String]) -> Vec<String> {
	let mut faces: Vec<(usize, &String)> = presets
		.iter()
		.filter_map(|name| {
			let key = name.to_ascii_lowercase();
			let plain = key.strip_prefix("vrc.").or_else(|| key.strip_prefix("vrc_")).unwrap_or(&key);
			let automatic = matches!(
				plain,
				"a" | "i" | "u" | "e" | "o" | "aa" | "ih" | "ou" | "ee" | "oh" | "neutral" | "unknown"
			) || PARTS.iter().any(|p| plain.contains(p))
				|| !plain.chars().any(char::is_alphanumeric)
				|| ["--", "==", "__", "■", "▼"].iter().any(|p| plain.starts_with(p))
				|| [
					"blink", "look", "v_", "viseme", "eyeblink", "jaw", "mouth", "tongue", "cheek", "brow", "nose", "eye",
				]
				.iter()
				.any(|p| plain.starts_with(p));
			(!automatic).then(|| (FACES.iter().position(|(id, _, _)| *id == plain).unwrap_or(FACES.len()), name))
		})
		.collect();
	faces.sort_by_key(|(rank, _)| *rank);
	faces.into_iter().map(|(_, name)| name.clone()).collect()
}

/// VRM が決めている表情の名前。旧い版の名前も同じ言葉で見せる。
const FACES: &[(&str, &str, &str)] = &[
	("happy", "にっこり", "Happy"),
	("joy", "にっこり", "Happy"),
	("relaxed", "ほっとする", "Relaxed"),
	("fun", "たのしい", "Fun"),
	("surprised", "びっくり", "Surprised"),
	("sad", "しょんぼり", "Sad"),
	("sorrow", "しょんぼり", "Sad"),
	("angry", "むっとする", "Angry"),
];

pub fn face_name(preset: &str, japanese: bool) -> String {
	let key = preset.to_ascii_lowercase();
	match FACES.iter().find(|(id, _, _)| *id == key) {
		Some((_, ja, en)) => if japanese { ja } else { en }.to_string(),
		None => readable(&key, japanese).unwrap_or_else(|| preset.to_string()),
	}
}

/// VRC アバターでよく使われる、ローマ字の名前。
const ROMAJI: &[(&str, &str, &str)] = &[
	("tere", "照れ", "Shy"),
	("jito", "ジト目", "Deadpan"),
	("jitome", "ジト目", "Deadpan"),
	("zito", "ジト目", "Deadpan"),
	("mogumogu", "もぐもぐ", "Munching"),
	("ehehe", "えへへ", "Giggle"),
	("awawawa", "あわわ", "Panicked"),
	("aseri", "焦り", "Flustered"),
	("pien", "ぴえん", "Teary"),
	("sleeping", "眠り", "Asleep"),
	("kirakira", "キラキラ", "Sparkling"),
	("guruguru", "ぐるぐる目", "Dizzy"),
	("confusion", "混乱", "Dizzy"),
	("nagomi", "なごみ", "Content"),
	("sleep", "眠り", "Asleep"),
	("blink", "目を閉じる", "Eyes closed"),
	("cry", "泣き", "Crying"),
	("shiitake", "しいたけ目", "Starry eyes"),
	("pero", "ぺろっ", "Tongue out"),
	("frown", "しかめ面", "Frown"),
	("oko", "怒り", "Angry"),
	("niyaniya", "にやにや", "Grinning"),
	("niya", "にやり", "Smirk"),
	("doya", "どや顔", "Smug"),
	("naki", "泣き", "Crying"),
	("namida", "涙", "Tears"),
	("ikari", "怒り", "Angry"),
	("okori", "怒り", "Angry"),
	("warai", "笑顔", "Smile"),
	("egao", "笑顔", "Smile"),
	("smile", "笑顔", "Smile"),
	("odoroki", "びっくり", "Surprised"),
	("bikkuri", "びっくり", "Surprised"),
	("komari", "困り顔", "Troubled"),
	("nemu", "ねむい", "Sleepy"),
	("wink", "ウインク", "Wink"),
	("sad", "しょんぼり", "Sad"),
	("angry", "むっとする", "Angry"),
	("joy", "にっこり", "Happy"),
	("happy", "にっこり", "Happy"),
	("fun", "たのしい", "Fun"),
	("sorrow", "しょんぼり", "Sad"),
	("surprised", "びっくり", "Surprised"),
];

/// `extra_tere1` を「照れ 1」、`kirakiraLoop` を「動くキラキラ」のように読む。分からない名前は、そのまま見せる。
fn readable(key: &str, japanese: bool) -> Option<String> {
	let still = key.strip_suffix("loop").unwrap_or(key);
	let (before, after) = if still.len() == key.len() {
		("", "")
	} else if japanese {
		("動く", "")
	} else {
		("", " (loop)")
	};
	let key = still.trim_end_matches(['_', '-', '~', '～']);
	let word = key.trim_end_matches(|c: char| c.is_ascii_digit());
	let number = &key[word.len()..];
	let last = word.trim_end_matches('_').rsplit('_').next()?;
	let (_, ja, en) = ROMAJI.iter().find(|(id, _, _)| *id == last)?;
	let name = if japanese { ja } else { en };
	Some(if number.is_empty() {
		format!("{before}{name}{after}")
	} else {
		format!("{before}{name} {number}{after}")
	})
}

/// 選んだアバターの受け入れられるファイルか。
pub fn is_avatar_file(path: &std::path::Path) -> bool {
	path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
		["vrm", "unavatar", "unaa", "glb", "gltf"]
			.iter()
			.any(|known| e.eq_ignore_ascii_case(known))
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn live(frames: u64) -> Live {
		Live {
			motion_frames: frames,
			..Live::default()
		}
	}

	fn seen() -> Picture {
		Picture {
			canvas: (8, 8),
			origin: (2, 1),
			size: (2, 4),
			rgba: vec![255; 32],
		}
	}

	#[test]
	fn an_outfit_that_cannot_be_loaded_is_given_up_once() {
		let (mut actor, now) = (Actor::default(), Instant::now());
		actor.dress("vrm:b".into(), now);
		let live = Live {
			outfit_failures: 1,
			..Default::default()
		};
		assert!(actor.outfit_failed(&live) && actor.dressing(now).is_none());
		actor.dress("vrm:c".into(), now);
		assert!(!actor.outfit_failed(&live) && actor.dressing(now).is_some());
	}

	#[test]
	fn the_last_outfit_chosen_during_a_change_comes_next() {
		let start = Instant::now();
		let at = |s: u64| start + Duration::from_secs(s);
		let wearing = |id: &str| Live {
			outfit: Some(id.into()),
			..Live::default()
		};
		let mut actor = Actor::default();
		actor.observe(READY, &wearing("base"), at(0));
		assert_eq!(actor.dress("coat".into(), at(1)).as_deref(), Some("coat"));
		assert_eq!(actor.dress("hat".into(), at(2)), None);
		assert_eq!(actor.dress("cape".into(), at(3)), None);
		assert_eq!(actor.dressing(at(3)), Some("cape"));
		// 着ている途中に届いた、前の衣装の絵では終わらない。
		actor.show(seen());
		assert_eq!((actor.dress_next(at(4)), actor.new_look(at(9))), (None, None));
		actor.observe(READY, &wearing("coat"), at(10));
		actor.show(seen());
		assert_eq!(actor.dress_next(at(10)).as_deref(), Some("cape"));
		actor.observe(READY, &wearing("cape"), at(14));
		actor.show(seen());
		assert_eq!((actor.dress_next(at(14)), actor.dressing(at(14))), (None, None));
		assert!(actor.new_look(at(15)).is_none());
		assert_eq!(actor.new_look(at(16)).unwrap().id, "cape");
		assert!(actor.new_look(at(17)).is_none());
	}

	#[test]
	fn romaji_expressions_become_readable() {
		assert_eq!(face_name("extra_tere1", true), "照れ 1");
		assert_eq!(face_name("jito3", false), "Deadpan 3");
		assert_eq!(face_name("Happy", true), "にっこり");
		assert_eq!(face_name("MyFace", true), "MyFace");
	}

	#[test]
	fn motion_is_called_missing_only_after_a_fair_wait() {
		let start = Instant::now();
		let at = |s: u64| start + Duration::from_secs(s);
		let mut actor = Actor::default();
		actor.observe("startup_progress", &live(0), at(0));
		assert_eq!(actor.condition("startup_progress", true, at(0)), Condition::Preparing);
		actor.observe(READY, &live(0), at(2));
		assert_eq!(actor.condition(READY, true, at(3)), Condition::Waiting);
		assert_eq!(actor.condition(READY, true, at(9)), Condition::Still);
		assert_eq!(actor.condition(READY, false, at(3)), Condition::NoSource);
		actor.observe(READY, &live(30), at(10));
		assert_eq!(actor.condition(READY, true, at(12)), Condition::Good);
		// 途中で途絶えた時も気づく。
		actor.observe(READY, &live(30), at(20));
		assert_eq!(actor.condition(READY, true, at(20)), Condition::Still);
		assert_eq!(actor.condition("failed", true, at(20)), Condition::Failed);
	}

	#[test]
	fn a_shot_is_forgotten_when_the_camera_is_moved_by_hand() {
		let start = Instant::now();
		let at = |ms: u64| start + Duration::from_millis(ms);
		let seen = |radius: f32| Live {
			camera: Some([0.0, 1.0, 0.0, 180.0, 3.0, radius, 63.0]),
			..Live::default()
		};
		let mut actor = Actor::default();
		actor.choose_shot(Shot::Bust, at(0));
		actor.observe(READY, &seen(3.0), at(200));
		actor.observe(READY, &seen(1.2), at(1_800));
		actor.observe(READY, &seen(1.2), at(2_600));
		assert_eq!(actor.shot(), Some(Shot::Bust));
		actor.observe(READY, &seen(1.5), at(3_400));
		assert_eq!(actor.shot(), None);
	}

	#[test]
	fn only_real_faces_are_offered() {
		let presets = [
			"aa",
			"Blink",
			"Angry",
			"lookUp",
			"happy",
			"ニコ",
			"neutral",
			"JawOpen",
			"mouthSmileLeft",
			"vrc_v_CH",
			"vrc_blink",
			"-----Eye-----",
			"=====",
			"LowerEyelid_Up",
			"下睫毛_丸",
			"extra_tere1",
		]
		.map(String::from);
		assert_eq!(choosable_faces(&presets), ["happy", "Angry", "ニコ", "extra_tere1"]);
		assert_eq!(face_name("Joy", true), "にっこり");
		assert_eq!(face_name("ニコ", false), "ニコ");
		assert_eq!(face_name("Fcl_ALL_Surprised", true), "びっくり");
		assert_eq!(face_name("smile_1", true), "笑顔 1");
		assert_eq!(
			(face_name("zito~", true), face_name("zito-Loop", true)),
			("ジト目".into(), "動くジト目".into())
		);
		assert_eq!(face_name("loop", true), "loop");
	}

	#[test]
	fn a_pressed_accessory_shows_at_once_and_then_follows_the_stage() {
		let start = Instant::now();
		let at = |s: u64| start + Duration::from_secs(s);
		let hat = |on| Prop {
			id: "Head=1".into(),
			on,
			..Prop::default()
		};
		let live = |on| Live {
			props: vec![hat(on)],
			..Live::default()
		};
		let mut actor = Actor::default();
		actor.ask_prop("Head=1", true, start);
		assert!(actor.wears(&hat(false), at(1)));
		actor.observe(READY, &live(false), at(1));
		assert!(actor.wears(&hat(false), at(2)), "返事の前の知らせでは戻さない");
		actor.observe(READY, &live(true), at(2));
		assert!(!actor.wears(&hat(false), at(2)), "ほかの物を選んで外れたら、すぐに従う");
		actor.ask_prop("Head=1", true, at(3));
		assert!(!actor.wears(&hat(false), at(7)), "返事がなければ、本当の姿に戻す");
	}
}
