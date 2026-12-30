//! 窓の状態と、操作の受け付け。

use crate::archive::{self, Archived};
use crate::backend::{BackendCmd, BackendEvent, Notice, RendererCommand, RendererSnapshot};
use crate::dresser::Done;
use crate::dressing::{Busy, Dressing, PLACES, Recipes, View, load_recipes};
use crate::history;
use crate::i18n::{I18n, Msg};
use crate::icons::BrandArt;
use crate::keys::{self, Refused, Target, Trigger};
use crate::knobs::{self, GROUPS, Group, KNOBS, SIZES, Section, live_command};
use crate::link::{Link, Secret, Step};
use crate::profiles::{
	AvatarProfile, Lost, Past, SaveError, atomic_write, config_dir, load_all_profiles, missing, parse_host, profiles_dir,
};
use crate::stage::{Condition, Dial, Live, Part, Shot, Source, Stage, SwayPart, by_source, face_name, is_avatar_file};
use crate::sway::{self, SWAY_KNOBS};
use crate::theme::{AppKeyColor, ResolvedPalette, Richness, ThemePreference};
use crate::wardrobe::Source as LookSource;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use un_avatar_zenoh::lan::Code;
use un_avatar_zenoh::peers::{Peer, Peers};
use unuit_ui::{Editor, Field, Motion};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
	Home,
	Avatars,
	Settings,
}

/// 「設定」の中の行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pref {
	Look,
	Start,
	Records,
	About,
}

/// 進む前にたずねること。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
	/// 保存していない変更があるまま、窓を閉じようとした。
	Exit,
	/// アバターを片付ける。
	PutAway(usize),
	/// 開いた後に、ほかで変えられていた。
	Changed(usize),
	/// 打ったキーを、そのまま映そうとした。
	Unshuffle,
	/// 設定ファイルが読めない。`broken` の中の順番。
	Broken(usize),
}

/// 状態の印。色だけに頼らず、形でも見分ける。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
	Good,
	Off,
	Need,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeOption {
	System,
	Annular,
	Midnight,
	Lunar,
}

impl ThemeOption {
	pub fn to_pref(self) -> ThemePreference {
		match self {
			Self::System => ThemePreference::System,
			Self::Annular => ThemePreference::AnnularEclipse,
			Self::Midnight => ThemePreference::MidnightSun,
			Self::Lunar => ThemePreference::LunarEclipse,
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
	Info,
	Warn,
	Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFilter {
	All,
	Warn,
	Error,
}

#[derive(Clone, Debug)]
pub struct LogEntry {
	pub id: u64,
	pub time: String,
	pub level: LogLevel,
	pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
	Name,
	Notes,
	VmcAddress,
	MotionKey,
	MotionHost,
	MotionCode,
	VideoName,
	CloseHotkey,
	/// 見ている混ぜ着の名前。
	MixName,
	/// ファイルごとの衣装の名前。
	OutfitName(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingToggle {
	SystemTray,
	MinimizeToTray,
	CloseToTray,
	StartMinimized,
	StopOnExit,
	AutoLaunch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
	Nav(Tab),
	SelectPref(Pref),
	SelectAvatar(usize),
	SelectSection(Section),
	JumpDevices,
	JumpPause,
	/// 舞台に呼ぶ。保存していない変更があれば、保存してから。
	Launch(usize),
	/// いったん楽屋へ戻し、新しい設定で呼び直す。
	Recall(usize),
	PickModel,
	Duplicate,
	AskPutAway,
	PutBack(usize),
	/// 読めないアバターのことをたずねる。
	AskBroken(usize),
	/// 前の状態を開く。`past` の中の順番。
	OpenPast(usize),
	Save,
	Revert,
	Answer(usize),
	ToggleVmc,
	ToggleMotion,
	/// 動きを、この PC から（`false`）か、別の PC から（`true`）受け取る。
	MotionFrom(bool),
	FindPcs,
	/// 見つけた相手を選ぶ。値は、見つけた順番。
	PickPc(usize),
	JoinPc,
	ToggleVideo,
	ToggleVoice,
	PickMic(usize),
	PickSize(usize),
	PickWardrobeFx(usize),
	PickSign,
	ResetSign,
	WaitSign,
	SignVolume(u8),
	Knob(usize),
	KnobChoice(usize, usize),
	Slide(usize),
	/// 揺れを調整する部位。`None` は全部。
	PickSwayPart(Option<usize>),
	PickFeel(usize),
	/// 舞台の人に風を当てる。
	Shake,
	ToggleAutoShake,
	KnobReset(usize),
	/// いまの構図を、次に呼ぶ時にも使う。
	KeepCamera,
	ForgetCamera,
	RendererStop(u32),
	RendererResetCam(u32),
	RendererToggleLock(u32),
	RendererActivate(u32),
	RendererToggleSpout(u32),
	ResetPose(u32),
	/// 手元の機器を使う様子を見せる。
	TryDevices(u32),
	SetLogFilter(LogFilter),
	ExportLogs,
	ClearLogs,
	OpenLog(u64),
	CloseLog,
	CopyLog,
	/// 開いている通知簿を写し取る。
	CopyFidelity,
	OpenProfilesFolder,
	PickTheme(ThemeOption),
	SetLocale(usize),
	ToggleSetting(SettingToggle),
	CheckUpdates,
	FocusField(FieldId),
	SelectActor(u32),
	/// 表情。値は、選べる表情の並びでの順番。
	PickFace(Option<usize>),
	PickOutfit(usize),
	OpenFit,
	Fit(crate::fitting::Op),
	/// 小物を付け外しする。値は、小物の並びでの順番。
	ToggleProp(usize),
	/// ダイヤルを、着ただけの姿の値に戻す。
	DialReset(usize),
	/// 押したキーや MIDI を割り当て始める。値は `key_targets` の並びでの順番。
	Listen(usize),
	StopListening,
	/// 割り当てを待っている物に、合図を割り当てる。
	GiveSign(usize),
	/// 割り当てを外す。値は、書かれている順番。
	DropKey(usize),
	/// いまの衣装と小物を、次に呼ぶ時の姿にする。
	KeepCostume,
	PickShot(Shot),
	OpenMotion,
	EditActor(u32),
	EditSource(u32),
	SeeRecords,
	/// ファイルを選んで、新しいアバターとして舞台に呼ぶ。
	AddAvatar,
	/// もらった `.unitypackage` を選んで、着せる画面を開く。
	AddPackages,
	/// 読んだファイルを1つ外す。
	DropPackage(usize),
	DressAvatar(usize),
	/// 衣装を着せる、または外す。値は、読んだ衣装の順番。
	DressWear(usize),
	DressMaterials,
	DressOthers,
	DressView(View),
	/// 前に着せて作ったアバターの、衣装を足したり外したりする。
	DressAgain,
	/// 衣装ごとに書き出した VRM を足す。
	AddOutfits,
	AddMotions,
	DropMotion(usize),
	RepeatMotion(usize),
	/// [`AppState::stage_motions`] の番号。
	PlayMotion(usize),
	DropOutfit(usize),
	DressMix,
	/// 混ぜ着に使う衣装。値は、選んだ衣装の順番。
	DressMixWear(usize),
	/// 体の場所を、どの衣装の物にするか。値は、場所と衣装の順番。
	DressMixPlace(usize, usize),
	/// 衣装と、その部品の順番。
	DressMixPiece(usize, usize),
	DressMixDrop,
	DressMixRestore,
	DressAlways,
	/// 脱がせる、または残す。値は、画面に並ぶ順番。
	DressHide(usize),
	DressReset(usize),
	DressMake,
	DressHand,
	DressLeave,
	DismissNote,
}

#[derive(Clone, Debug)]
pub struct AppSettings {
	pub theme_mode: ThemePreference,
	pub ui_richness: Richness,
	pub locale: String,
	pub system_tray_enabled: bool,
	pub minimize_to_tray: bool,
	pub close_to_tray_while_running: bool,
	pub start_minimized_to_tray: bool,
	pub stop_all_on_console_exit: bool,
	pub auto_launch_selected_on_startup: bool,
	pub renderer_close_hotkey: String,
	pub last_selected_setting_id: String,
	pub window_x: Option<i32>,
	pub window_y: Option<i32>,
	pub window_w: Option<u32>,
	pub window_h: Option<u32>,
	/// 読めなかったファイルの控え。控えも取れなければ、その理由。
	unreadable: Option<Result<PathBuf, String>>,
	/// 読めなかったので、控えから戻した。
	brought_back: bool,
	/// 読んだ場所。ここにだけ書く。見本や試験の設定は場所を持たず、どこにも書かれない。
	file: Option<PathBuf>,
	pub raw: toml::Table,
}

impl Default for AppSettings {
	fn default() -> Self {
		Self {
			theme_mode: ThemePreference::System,
			ui_richness: Richness::UnRich,
			locale: "system".into(),
			system_tray_enabled: false,
			minimize_to_tray: true,
			close_to_tray_while_running: true,
			start_minimized_to_tray: false,
			stop_all_on_console_exit: true,
			auto_launch_selected_on_startup: false,
			renderer_close_hotkey: "Escape".into(),
			last_selected_setting_id: String::new(),
			window_x: None,
			window_y: None,
			window_w: None,
			window_h: None,
			unreadable: None,
			brought_back: false,
			file: None,
			raw: toml::Table::new(),
		}
	}
}

pub fn settings_path() -> PathBuf {
	config_dir().join("settings.toml")
}

impl AppSettings {
	pub fn load() -> Self {
		Self::load_from(&settings_path())
	}

	fn load_from(path: &Path) -> Self {
		let blank = Self {
			file: Some(path.to_path_buf()),
			..Self::default()
		};
		let read = |text: &str| {
			text.trim_start_matches('\u{feff}')
				.parse::<toml::Table>()
				.ok()
				.filter(|t| !t.is_empty())
		};
		let text = match std::fs::read(path) {
			Ok(bytes) => String::from_utf8(bytes).ok(),
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => return blank,
			Err(_) => None,
		};
		if let Some(raw) = text.and_then(|text| read(&text)) {
			let _ = history::keep(path);
			return Self::from_table(raw, blank);
		}
		// 読めないまま初めの値で上書きすると、直せたはずの設定まで消える。
		let unreadable = Some(history::set_aside(path).map_err(|e| e.to_string()));
		match history::list(path).iter().find_map(|k| read(&k.text().ok()?)) {
			Some(raw) => Self {
				unreadable,
				brought_back: true,
				..Self::from_table(raw, blank)
			},
			None => Self { unreadable, ..blank },
		}
	}

	fn from_table(raw: toml::Table, blank: Self) -> Self {
		let b = |k: &str, def: bool| raw.get(k).and_then(toml::Value::as_bool).unwrap_or(def);
		let s = |k: &str, def: &str| {
			raw.get(k)
				.and_then(toml::Value::as_str)
				.map(ToString::to_string)
				.unwrap_or_else(|| def.to_string())
		};
		Self {
			theme_mode: ThemePreference::from_stored(raw.get("theme_mode").and_then(toml::Value::as_str)),
			ui_richness: raw
				.get("ui_richness")
				.and_then(toml::Value::as_str)
				.and_then(Richness::from_key)
				.unwrap_or(Richness::UnRich),
			locale: s("locale", "system"),
			system_tray_enabled: b("system_tray_enabled", false),
			minimize_to_tray: b("minimize_to_tray", true),
			close_to_tray_while_running: b("close_to_tray_while_running", true),
			start_minimized_to_tray: b("start_minimized_to_tray", false),
			stop_all_on_console_exit: b("stop_all_on_console_exit", true),
			auto_launch_selected_on_startup: b("auto_launch_selected_on_startup", false),
			renderer_close_hotkey: s("renderer_close_hotkey", "Escape"),
			last_selected_setting_id: s("last_selected_setting_id", ""),
			window_x: raw.get("window_x").and_then(toml::Value::as_integer).map(|v| v as i32),
			window_y: raw.get("window_y").and_then(toml::Value::as_integer).map(|v| v as i32),
			window_w: raw
				.get("window_w")
				.and_then(toml::Value::as_integer)
				.and_then(|v| u32::try_from(v).ok()),
			window_h: raw
				.get("window_h")
				.and_then(toml::Value::as_integer)
				.and_then(|v| u32::try_from(v).ok()),
			raw,
			..blank
		}
	}

	pub fn save(&mut self) {
		let Some(file) = self.file.clone() else { return };
		// 控えも取れなかったファイルには、触らない。
		if matches!(self.unreadable, Some(Err(_))) {
			return;
		}
		self.raw
			.insert("theme_mode".into(), toml::Value::String(self.theme_mode.as_key().to_string()));
		self.raw
			.insert("ui_richness".into(), toml::Value::String(self.ui_richness.key().to_string()));
		self.raw.insert("locale".into(), toml::Value::String(self.locale.clone()));
		self.raw
			.insert("system_tray_enabled".into(), toml::Value::Boolean(self.system_tray_enabled));
		self.raw
			.insert("minimize_to_tray".into(), toml::Value::Boolean(self.minimize_to_tray));
		self.raw.insert(
			"close_to_tray_while_running".into(),
			toml::Value::Boolean(self.close_to_tray_while_running),
		);
		self.raw
			.insert("start_minimized_to_tray".into(), toml::Value::Boolean(self.start_minimized_to_tray));
		self.raw.insert(
			"stop_all_on_console_exit".into(),
			toml::Value::Boolean(self.stop_all_on_console_exit),
		);
		self.raw.insert(
			"auto_launch_selected_on_startup".into(),
			toml::Value::Boolean(self.auto_launch_selected_on_startup),
		);
		self.raw.insert(
			"renderer_close_hotkey".into(),
			toml::Value::String(self.renderer_close_hotkey.clone()),
		);
		if !self.last_selected_setting_id.is_empty() {
			self.raw.insert(
				"last_selected_setting_id".into(),
				toml::Value::String(self.last_selected_setting_id.clone()),
			);
		}
		if let Some(w) = self.window_w {
			self.raw.insert("window_w".into(), toml::Value::Integer(w as i64));
		}
		if let Some(h) = self.window_h {
			self.raw.insert("window_h".into(), toml::Value::Integer(h as i64));
		}
		if let Some(x) = self.window_x {
			self.raw.insert("window_x".into(), toml::Value::Integer(x as i64));
		}
		if let Some(y) = self.window_y {
			self.raw.insert("window_y".into(), toml::Value::Integer(y as i64));
		}
		if let Ok(text) = toml::to_string_pretty(&self.raw) {
			let _ = atomic_write(&file, &text);
		}
	}
}

pub struct AppState {
	pub fitting: Option<crate::fitting::Room>,
	pub version: String,
	pub tab: Tab,
	pub pref: Pref,
	pub settings: AppSettings,
	pub os_dark: Option<bool>,
	pub has_ja_font: bool,
	pub i18n: I18n,
	pub brand: Option<BrandArt>,
	pub profiles_dir: PathBuf,
	pub profiles: Vec<AvatarProfile>,
	pub archived: Vec<Archived>,
	pub selected_profile: usize,
	pub section: Section,
	pub sway_part: Option<usize>,
	/// 揺れの設定を変えるたびに、風を当てて見せる。
	pub auto_shake: bool,
	pub renderers: Vec<RendererSnapshot>,
	pub stage: Stage,
	/// 舞台に出ている人ごとの、呼んだ時の設定。違いがあれば、呼び直しを勧める。
	called_with: HashMap<u32, String>,
	/// 楽屋へ戻し終えたら、もう一度呼ぶ。
	pub recall: std::collections::BTreeSet<String>,
	/// 起動時に、別の PC の控えを読めなかった。
	peers_unread: bool,
	pub ask: Option<Ask>,
	/// 窓を閉じてよい。
	pub exit_now: bool,
	/// 更新のために終わるところ。
	pub for_update: bool,
	/// キーボードで選んでいる操作。
	pub focused: Option<Action>,
	pub logs: Vec<LogEntry>,
	pub log_detail: Option<(LogEntry, f32)>,
	next_log_id: u64,
	pub log_filter: LogFilter,
	pub mics: Vec<String>,
	pub hovered: Option<Action>,
	pub pressed: Option<Action>,
	pub active_field: Option<(FieldId, Field)>,
	/// 押されるのを待っている割り当て先。
	pub listening: Option<Target>,
	/// `.unitypackage` から着せる物を選んでいる。
	pub dressing: Option<Dressing>,
	/// 着せて作ったファイルごとの、着せ方の控え。
	pub recipes: Recipes,
	pub jump_pending: bool,
	pub tab_scroll: [f32; 3],
	profile_scroll: HashMap<String, [f32; 6]>,
	pref_scroll: [f32; 4],
	pub list_scroll: [f32; 3],
	pub status_banner: Option<String>,
	/// 設定ファイルが読めなかったアバター。
	pub broken: Vec<Lost>,
	/// 控えだけが残っているアバター。
	missing: Vec<Lost>,
	/// 選んでいるアバターの、前の状態。
	pub past: Vec<Past>,
	/// 出したお知らせと、その時刻。読み終える頃に自分で消える。
	banner_seen: Option<(String, Instant)>,
	pub unpm_status: Option<String>,
	pub pending_cmds: Vec<BackendCmd>,
	pub preview_mode: bool,
	/// モデルのファイルに書いてあること。アバターの ID ごと。
	pub about: HashMap<String, crate::wardrobe::About>,
	/// 別の PC の合言葉。人に渡すこともあるアバターの設定とは、別のファイルに置く。
	pub peers: Peers,
	peers_file: PathBuf,
	/// 別の PC とのつなぎ方を、直しているところ。
	pub link: Option<Link>,
	/// これからクリップボードに入れる文。
	pub to_copy: Option<String>,
}

/// 揺れのつまみに使う番号の始まり。表にある項目のつまみと、同じ道具で動かすため。
pub const SWAY_SLIDE: usize = 1_000;
/// 舞台のダイヤルに使う番号の始まり。
pub const DIAL_SLIDE: usize = 2_000;
const DIAL_STEP: f32 = 0.05;
/// これだけ続いた後の思わぬ終了は、呼び直せば直る見込みがある。すぐ落ちる物を、繰り返し呼ばない。
const STEADY_SECS: u64 = 60;

/// 衣装の絵を持てるアバターの、ID とファイル。
/// 並べている名前。並んでいない物は、書かれているまま。
fn name_of(names: &[(Target, String)], target: &Target) -> String {
	names
		.iter()
		.find(|(known, _)| known == target)
		.map_or_else(|| format!("{target:?}"), |(_, name)| name.clone())
}

fn look_source(p: &AvatarProfile) -> Option<(String, LookSource)> {
	let outfits = p.outfits();
	if !outfits.is_empty() {
		return Some((
			p.id.clone(),
			LookSource::Each(outfits.into_iter().map(|o| (o.id, o.path.into())).collect()),
		));
	}
	let model = PathBuf::from(p.model());
	let dressed = model
		.extension()
		.is_some_and(|e| e.eq_ignore_ascii_case("unavatar") || e.eq_ignore_ascii_case("unaa"));
	let model = p.path.parent().map_or_else(|| model.clone(), |dir| dir.join(&model));
	(dressed && model.is_file()).then(|| (p.id.clone(), LookSource::One(model)))
}

fn about_source(p: &AvatarProfile) -> Option<(String, PathBuf)> {
	let model = PathBuf::from(p.model());
	let model = p.path.parent().map_or_else(|| model.clone(), |dir| dir.join(&model));
	model.is_file().then(|| (p.id.clone(), model))
}

fn clock() -> String {
	jiff::Zoned::now().strftime("%H:%M:%S").to_string()
}

impl AppState {
	pub fn new(has_ja_font: bool, os_dark: Option<bool>) -> Self {
		let settings = AppSettings::load();
		let dir = profiles_dir();
		let (profiles, broken) = load_all_profiles(&dir);
		let mut state = Self::build(settings, os_dark, has_ja_font, dir, profiles);
		match Peers::load(&state.peers_file) {
			Ok(peers) => state.peers = peers,
			Err(error) => {
				state.peers_unread = true;
				state.log(LogLevel::Warn, format!("Codes of other PCs: {error}"));
			}
		}
		if state.settings.unreadable.is_some() {
			state.say(if state.settings.brought_back {
				Msg::NoteSettingsBack
			} else {
				Msg::NoteSettingsLost
			});
		}
		match state.settings.unreadable.clone() {
			None => {}
			Some(Ok(kept)) => state.log(
				LogLevel::Error,
				format!("settings.toml could not be read. A copy is kept at {}", kept.display()),
			),
			Some(Err(error)) => state.log(
				LogLevel::Error,
				format!("settings.toml could not be read, so changes are not saved: {error}"),
			),
		}
		state.selected_profile = state
			.profiles
			.iter()
			.position(|p| p.id == state.settings.last_selected_setting_id)
			.unwrap_or(0);
		state.archived = archive::list(&state.archive_dir());
		match load_recipes(&state.recipes_file()) {
			Ok(recipes) => state.recipes = recipes,
			Err(error) => state.log(LogLevel::Error, error),
		}
		state.log(
			LogLevel::Info,
			format!("Loaded {} avatars from {}", state.profiles.len(), state.profiles_dir.display()),
		);
		let reasons: Vec<_> = broken.iter().map(|b| format!("{}: {}", b.path.display(), b.reason)).collect();
		for error in reasons.into_iter().chain(state.i18n.user_dir_errors.clone()) {
			state.log(LogLevel::Error, error);
		}
		let not_kept: Vec<_> = state
			.profiles
			.iter_mut()
			.filter_map(|p| Some(format!("{}: no copy was kept: {}", p.path.display(), p.not_kept.take()?)))
			.collect();
		for error in not_kept {
			state.log(LogLevel::Warn, error);
		}
		state.broken = broken;
		state.missing = missing(&state.profiles_dir);
		state.ask_broken();
		state.look_back();
		state.pending_cmds.push(BackendCmd::RefreshMics);
		let models = state.profiles.iter().filter_map(look_source).collect();
		state.pending_cmds.push(BackendCmd::ReadLooks(models));
		let models = state.profiles.iter().filter_map(about_source).collect();
		state.pending_cmds.push(BackendCmd::ReadAbout(models));
		state
	}

	fn build(settings: AppSettings, os_dark: Option<bool>, has_ja_font: bool, profiles_dir: PathBuf, profiles: Vec<AvatarProfile>) -> Self {
		let i18n = I18n::new(settings.locale.clone(), has_ja_font);
		let peers_file = profiles_dir.with_file_name(un_avatar_zenoh::peers::FILE);
		Self {
			version: env!("CARGO_PKG_VERSION").to_string(),
			tab: Tab::Home,
			pref: Pref::Look,
			settings,
			os_dark,
			has_ja_font,
			i18n,
			brand: BrandArt::load(),
			profiles_dir,
			profiles,
			archived: Vec::new(),
			broken: Vec::new(),
			missing: Vec::new(),
			past: Vec::new(),
			selected_profile: 0,
			section: Section::Basic,
			sway_part: None,
			auto_shake: true,
			renderers: Vec::new(),
			stage: Stage::default(),
			called_with: HashMap::new(),
			recall: Default::default(),
			peers_unread: false,
			ask: None,
			exit_now: false,
			for_update: false,
			focused: None,
			logs: Vec::new(),
			log_detail: None,
			next_log_id: 0,
			log_filter: LogFilter::All,
			mics: Vec::new(),
			hovered: None,
			pressed: None,
			active_field: None,
			listening: None,
			dressing: None,
			recipes: Recipes::new(),
			jump_pending: false,
			tab_scroll: [0.; 3],
			profile_scroll: HashMap::new(),
			pref_scroll: [0.; 4],
			list_scroll: [0.; 3],
			status_banner: None,
			banner_seen: None,
			unpm_status: None,
			pending_cmds: Vec::new(),
			fitting: None,
			preview_mode: false,
			about: HashMap::new(),
			to_copy: None,
			peers: Peers::default(),
			peers_file,
			link: None,
		}
	}

	/// 画面の見本。ファイルもレンダラーも使わない。
	pub fn preview_sample(tab: Tab, theme: ThemePreference, locale: &str) -> Self {
		let settings = AppSettings {
			theme_mode: theme,
			locale: locale.into(),
			..AppSettings::default()
		};
		let sample = |id: &str, name: &str, video: bool| {
			let text = format!(
				"title = \"{name}\"\navatar_path = \"models/{id}.vrm\"\n[profile]\nid = \"{id}\"\n[window]\nwidth = 1280\nheight = 720\ntransparent = true\ndecorations = false\n[render_quality]\naa = \"msaa\"\nrender_backend = \"dx12\"\n[motion.unmotion_zenoh]\nenabled = true\n[output.spout2]\nenabled = {video}\nname = \"UN Avatar {name}\"\n[effects.post.bloom]\nenabled = true\n[environment.color]\nlook = \"warm\"\nintensity = 0.6\n[[wardrobe.bindings]]\nkind = \"keyboard\"\nbinding = \"F22\"\nset_id = \"dress\"\n[[wardrobe.bindings]]\nkind = \"midi_note\"\nchannel = 1\nnote = 36\nset_id = \"dress\"\n[[animator.bindings]]\nkind = \"keyboard\"\nbinding = \"Ctrl+Alt+1\"\naction_id = \"face:happy\"\n"
			);
			AvatarProfile::parse(PathBuf::from(format!("{id}.toml")), &text).expect("sample profile")
		};
		let profiles = vec![
			sample("rin", "リン", true),
			sample("mochi", "モチ", true),
			sample("yoru", "ヨル", false),
		];
		let mut state = Self::build(settings, Some(true), true, PathBuf::from("profiles"), profiles);
		let running = |id: u32, profile: &str, name: &str| RendererSnapshot {
			id,
			profile_id: profile.into(),
			profile_name: name.into(),
			fps: Some(60.),
			cpu_ms: Some(2.4),
			gpu_ms: Some(4.8),
			ram_mb: Some(412),
			scene_state: "avatar_scene".into(),
			spout_enabled: true,
			spout_failing: false,
			devices_paused: None,
			tray_failures: 0,
			spout_sent: true,
			camera_locked: false,
			surface_size: Some((1280, 720)),
			uptime_secs: 1842,
			live: Live {
				sway: [
					("hair", 314, true),
					("ears", 34, false),
					("cloth", 112, true),
					("accessory", 186, true),
				]
				.map(|(id, joints, weighted)| SwayPart {
					id: id.into(),
					joints,
					weighted,
				})
				.into(),
				outfits: vec![
					("base".into(), String::new()),
					("dress".into(), "夜のドレス".into()),
					("casual".into(), "普段着".into()),
				],
				outfit: Some("base".into()),
				outfit_base: "base".into(),
				faces: vec!["happy".into(), "sad".into(), "angry".into()],
				signs: Some([4, 0]),
				signs_on: true,
				motion_signs: true,
				sources: [
					(Part::Body, "un-motion-core"),
					(Part::Face, "un-motion-input-ifacialmocap"),
					(Part::Hands, "un-motion-core"),
				]
				.map(|(part, from)| Source { part, from: from.into() })
				.into(),
				dials: [("前髪の長さ", 0.5, 0.5), ("後ろ髪の長さ", 0.8, 0.5)]
					.map(|(label, value, natural)| Dial {
						id: label.into(),
						label: label.into(),
						folder: String::new(),
						value,
						natural,
					})
					.into(),
				..Default::default()
			},
		};
		state.renderers = vec![running(1, "rin", "リン"), running(2, "mochi", "モチ")];
		state.mics = vec!["マイク (USB Audio)".into(), "Line In".into()];
		state.archived = vec![Archived {
			file: PathBuf::new(),
			id: "old".into(),
			name: "去年のリン".into(),
		}];
		state.log(LogLevel::Info, "[R#1] DX12 adapter ready".into());
		state.log(LogLevel::Warn, "[R#2] Texture fallback applied for 1 cubemap layer".into());
		state.tab = tab;
		state.preview_mode = true;
		state
	}

	pub fn palette(&self) -> ResolvedPalette {
		ResolvedPalette::build(
			self.settings.theme_mode.resolve(self.os_dark),
			AppKeyColor::UN_AVATAR,
			self.settings.ui_richness,
		)
	}

	fn archive_dir(&self) -> PathBuf {
		// 以前の画面と同じ置き場所。
		self.profiles_dir
			.parent()
			.map_or_else(|| PathBuf::from("deleted_profiles"), |dir| dir.join("deleted_profiles"))
	}

	pub fn tr(&self, msg: Msg) -> &str {
		self.i18n.tr(msg)
	}

	/// お知らせを片付ける時刻。過ぎていれば消して `None`。
	pub fn age_banner(&mut self, now: Instant) -> Option<Instant> {
		let Some(text) = &self.status_banner else {
			self.banner_seen = None;
			return None;
		};
		if self.banner_seen.as_ref().is_none_or(|(seen, _)| seen != text) {
			self.banner_seen = Some((text.clone(), now));
		}
		// 長い文ほど、読む時間を取る。
		let stay = Duration::from_millis(3_500 + text.chars().count() as u64 * 90);
		let until = self.banner_seen.as_ref().map(|(_, at)| *at + stay)?;
		if now >= until {
			(self.status_banner, self.banner_seen) = (None, None);
			return None;
		}
		Some(until)
	}

	/// クリップボードに入れた後の知らせ。
	pub fn copied(&mut self, done: Result<(), String>) {
		self.say(if done.is_ok() { Msg::NoteCopied } else { Msg::NoteCopyFailed });
		if let Err(error) = done {
			self.log(LogLevel::Warn, format!("Clipboard: {error}"));
		}
	}

	fn say(&mut self, msg: Msg) {
		self.status_banner = Some(self.tr(msg).to_string());
	}

	pub fn log(&mut self, level: LogLevel, text: String) {
		if self.logs.len() >= 2000 {
			self.logs.drain(..200);
		}
		self.next_log_id += 1;
		self.logs.push(LogEntry {
			id: self.next_log_id,
			time: clock(),
			level,
			text,
		});
	}

	pub fn current_profile(&self) -> Option<&AvatarProfile> {
		self.profiles.get(self.selected_profile)
	}

	/// そのアバターが舞台に出ていれば、その人。
	pub fn running(&self, index: usize) -> Option<&RendererSnapshot> {
		let id = &self.profiles.get(index)?.id;
		self.renderers.iter().find(|r| r.profile_id == *id)
	}

	/// 保存した内容に、呼び直すまで効かない変更があるか。
	pub fn wants_recall(&self, index: usize) -> bool {
		let (Some(r), Some(p)) = (self.running(index), self.profiles.get(index)) else {
			return false;
		};
		!p.dirty() && self.called_with.get(&r.id).is_some_and(|key| *key != p.needs_recall_key())
	}

	pub fn avatar_state(&self, index: usize) -> (Dot, String) {
		let say = |dot, msg| (dot, self.tr(msg).to_string());
		let Some(p) = self.profiles.get(index) else {
			return say(Dot::Off, Msg::AvatarWaiting);
		};
		if p.dirty() {
			return say(Dot::Need, Msg::AvatarUnsaved);
		}
		if let Some(r) = self.running(index) {
			let condition = self.condition(r);
			return match condition {
				c if c.needs_help() => say(Dot::Need, Msg::AvatarNeedsHelp),
				_ => say(Dot::Good, Msg::AvatarOnStage),
			};
		}
		match (p.model().is_empty(), self.preview_mode || p.model_exists()) {
			(true, _) => say(Dot::Need, Msg::AvatarNoModel),
			(_, false) => say(Dot::Need, Msg::AvatarModelMissing),
			_ => say(Dot::Off, Msg::AvatarWaiting),
		}
	}

	pub fn field_value(&self, id: FieldId) -> String {
		if let Some((active, field)) = &self.active_field
			&& *active == id
		{
			return field.display().text.into_owned();
		}
		if id == FieldId::CloseHotkey {
			return self.settings.renderer_close_hotkey.clone();
		}
		if id == FieldId::MixName {
			return self
				.dressing
				.as_ref()
				.and_then(Dressing::mix)
				.map(|m| m.name.clone())
				.unwrap_or_default();
		}
		let Some(p) = self.current_profile() else { return String::new() };
		match id {
			FieldId::Name => p.name(),
			FieldId::Notes => p.text(&["profile", "notes"]).to_string(),
			FieldId::VmcAddress => p.vmc_address(),
			FieldId::MotionKey => p.unmotion_key(),
			FieldId::MotionHost => self.link().map(|l| l.address().to_string()).unwrap_or_default(),
			FieldId::MotionCode => self.link().map(|l| l.code.0).unwrap_or_default(),
			// 書かれていない時に、レンダラーが使う名前。
			FieldId::VideoName => Some(p.text(&["output", "spout2", "name"]))
				.filter(|n| !n.is_empty())
				.unwrap_or("UN Avatar")
				.to_string(),
			FieldId::OutfitName(i) => p.outfits().get(i).map(|o| o.name.clone()).unwrap_or_default(),
			FieldId::CloseHotkey | FieldId::MixName => String::new(),
		}
	}

	pub fn commit_active_field(&mut self) {
		let Some((id, field)) = self.active_field.take() else { return };
		let text = field.display().text.trim().to_string();
		if text == self.field_value(id) {
			return;
		}
		match id {
			// 読めないまま保存すると、押しても閉じず、理由も分からない。
			FieldId::CloseHotkey if !keys::can_close(&text) => self.say(Msg::NoteBadKey),
			FieldId::CloseHotkey => {
				self.settings.renderer_close_hotkey = text;
				self.save_settings();
			}
			FieldId::Name | FieldId::MixName if text.is_empty() => {}
			FieldId::OutfitName(i) => self.edit(None, |p| p.name_outfit(i, &text)),
			FieldId::MixName => {
				if let Some(mix) = self.dressing.as_mut().and_then(Dressing::mix_mut) {
					mix.name = text;
				}
			}
			// 読めない書き方のまま保存すると、レンダラーが起動できなくなる。
			FieldId::VmcAddress if text.parse::<std::net::SocketAddr>().is_err() => self.say(Msg::NoteBadAddress),
			FieldId::Name => self.edit(None, |p| p.set_name(&text)),
			FieldId::Notes => self.edit(None, |p| p.set(&["profile", "notes"], text.as_str())),
			FieldId::VmcAddress => self.edit(Some(Group::Receive), |p| p.set(&["motion", "vmc_udp", "address"], text.as_str())),
			FieldId::MotionHost => match parse_host(&text) {
				Some((host, port)) => {
					let address = format!("{host}:{port}");
					let known = self.peers.at(&address).cloned();
					self.edit_link(|link| {
						(link.name, link.senders) = (String::new(), vec![vec![address]]);
						if let Some(known) = known {
							link.name = known.name.clone();
							link.senders.extend(known.more.into_iter().map(|a| vec![a]));
							link.code = Secret(known.code.reveal());
						}
					});
				}
				None if text.is_empty() => self.edit_link(|link| link.senders.clear()),
				None => self.say(Msg::NoteBadHost),
			},
			FieldId::MotionCode => {
				// 読めた合言葉は、相手の画面と同じ書き方にそろえる。
				let code = Code::parse(&text).map_or(text, |code| code.reveal());
				self.edit_link(|link| link.code = Secret(code));
			}
			FieldId::MotionKey => self.edit(Some(Group::Receive), |p| p.set_unmotion_key(&text)),
			FieldId::VideoName => self.edit(Some(Group::Video), |p| p.set(&["output", "spout2", "name"], text.as_str())),
		}
	}

	/// 選んでいるアバターの、別の PC とのつなぎ方。この PC から受け取るなら `None`。
	pub fn link(&self) -> Option<Link> {
		let p = self.current_profile()?;
		if let Some(link) = self.link.as_ref().filter(|l| l.owner == p.id) {
			return Some(link.clone());
		}
		let address = p.motion_host();
		if address.is_empty() {
			return None;
		}
		let peer = self.peers.at(&address);
		Some(Link {
			owner: p.id.clone(),
			name: peer.map(|p| p.name.clone()).unwrap_or_default(),
			code: Secret(peer.map(|p| p.code.reveal()).unwrap_or_default()),
			senders: std::iter::once(address.clone())
				.chain(peer.map(|p| p.more.clone()).unwrap_or_default())
				.map(|a| vec![a])
				.collect(),
			..Default::default()
		})
	}

	/// 欄を直したら、前の返事はもう使わない。
	fn edit_link(&mut self, change: impl FnOnce(&mut Link)) {
		let Some(owner) = self.current_profile().map(|p| p.id.clone()) else {
			return;
		};
		let mut link = self.link().unwrap_or_else(|| Link {
			owner,
			..Default::default()
		});
		if link.step != Step::Looking {
			link.step = Step::Idle;
		}
		change(&mut link);
		self.link = Some(link);
	}

	fn join_pc(&mut self) {
		let Some(link) = self.link().filter(|l| !l.busy()) else { return };
		if link.senders.is_empty() {
			return self.say(Msg::NoteBadHost);
		}

		let Some(code) = Code::parse(&link.code.0) else {
			return self.say(Msg::NoteBadCode);
		};
		let senders = link.senders.clone();
		self.edit_link(|link| link.step = Step::Checking);
		self.pending_cmds.push(BackendCmd::CheckLink { senders, code });
	}

	/// 控えを残してから、設定を変える。レンダラーは、伝えられた時に控えを読む。
	fn follow_pc(&mut self, address: String) {
		if let Err(error) = self.peers.save(&self.peers_file) {
			self.log(LogLevel::Error, format!("Codes of other PCs: {error}"));
			return self.say(Msg::NoteCodeNotKept);
		}
		let Some((host, port)) = parse_host(&address) else {
			return self.say(Msg::NoteBadHost);
		};
		self.link = None;
		self.edit(None, |p| p.set_motion_host(Some((&host, port))));
		// 同じ相手から受け取っている人は、みな開き直す。
		for index in 0..self.profiles.len() {
			if self.profiles[index].motion_host() == address {
				self.send_live(index, &[Group::Receive]);
			}
		}
		self.say(Msg::NoteLinked);
	}

	fn link_checked(&mut self, asked: &[Vec<String>], answer: Result<Vec<String>, Step>) {
		// 待つ間に直した分や、ほかのアバターの分は、当てはめない。
		let Some(link) = self.link.as_mut().filter(|l| l.step == Step::Checking && l.senders == asked) else {
			return;
		};
		let mut addresses = match answer {
			Ok(addresses) if !addresses.is_empty() => addresses,
			Ok(_) => return,
			Err(step) => {
				link.step = step;
				return;
			}
		};
		let Some(code) = Code::parse(&link.code.0) else { return };
		let (name, owner) = (link.name.clone(), link.owner.clone());
		if self.current_profile().is_none_or(|p| p.id != owner) {
			self.link = None;
			return;
		}
		let address = addresses.remove(0);
		// 起動時に読めなかった控えを、今の1件だけで上書きしない。
		if std::mem::take(&mut self.peers_unread)
			&& let Ok(saved) = Peers::load(&self.peers_file)
		{
			self.peers = saved;
		}
		self.peers.keep(Peer {
			name,
			address: address.clone(),
			more: addresses,
			code,
		});
		self.follow_pc(address);
	}

	pub fn focus_field(&mut self, id: FieldId) {
		if self.active_field.as_ref().is_some_and(|(current, _)| *current == id) {
			return;
		}
		self.commit_active_field();
		if let Ok(mut editor) = Editor::new(self.field_value(id)) {
			editor.key(unuit_ui::Key::Move(Motion::End), false);
			self.active_field = Some((id, Field::new(editor, 1024)));
		}
	}

	/// 選んでいるアバターを変える。舞台に出ていて、その場で効く項目なら、すぐ伝える。
	fn edit(&mut self, group: Option<Group>, change: impl FnOnce(&mut AvatarProfile)) {
		let index = self.selected_profile;
		let Some(p) = self.profiles.get_mut(index) else { return };
		change(p);
		if let Some(group) = group {
			self.send_live(index, &[group]);
		}
	}

	fn send_live(&mut self, index: usize, groups: &[Group]) {
		let Some(id) = self.running(index).map(|r| r.id) else { return };
		let commands: Vec<_> = groups
			.iter()
			.map(|g| BackendCmd::Apply {
				id,
				group: *g,
				command: live_command(*g, &self.profiles[index]),
			})
			.collect();
		self.pending_cmds.extend(commands);
	}

	/// スライダーのつまみを、欄の中の割合の位置へ動かす。
	pub fn slide(&mut self, knob: usize, at: f32) {
		if let Some(dial) = knob.checked_sub(DIAL_SLIDE) {
			return self.turn(dial, |_, _| (at.clamp(0., 1.) * 100.).round() / 100.);
		}
		if let Some(knob) = knob.checked_sub(SWAY_SLIDE) {
			let (part, k) = (self.sway_part, &SWAY_KNOBS[knob]);
			let value = k.min + (k.max - k.min) * f64::from(at.clamp(0., 1.));
			return self.edit(Some(Group::Sway), |p| sway::put(p, part, knob, value));
		}
		self.edit(KNOBS[knob].live, |p| KNOBS[knob].slide_to(p, f64::from(at)));
	}

	/// つまみを放した。
	pub fn slide_ended(&mut self, knob: usize) {
		if (SWAY_SLIDE..DIAL_SLIDE).contains(&knob) {
			self.shake_to_show();
		}
	}

	/// 変えた揺れが、じっとしていても分かるように風を当てる。
	fn shake_to_show(&mut self) {
		if self.auto_shake {
			self.shake();
		}
	}

	fn shake(&mut self) {
		if let Some(id) = self.running(self.selected_profile).map(|r| r.id) {
			self.control(id, RendererCommand::ShakeDynamics);
		}
	}

	/// 舞台の姿を送ってもらう間隔。
	pub fn picture_every(&self) -> Duration {
		let watching_sway = self.tab == Tab::Avatars && self.section == Section::Sway && self.running(self.selected_profile).is_some();
		Duration::from_millis(if watching_sway { 66 } else { 160 })
	}

	/// 舞台の人のダイヤルを回す。
	fn turn(&mut self, index: usize, next: impl Fn(&Dial, f32) -> f32) {
		let Some((id, dial)) = self.on_stage().and_then(|r| Some((r.id, r.live.dials.get(index)?.clone()))) else {
			return;
		};
		let (actor, now) = (self.stage.actors.entry(id).or_default(), Instant::now());
		// 着替えの途中は、どちらの衣装の物か決まらない。
		if actor.dressing(now).is_some() {
			return;
		}
		let value = next(&dial, actor.dial(&dial, now)).clamp(0., 1.);
		actor.turn(&dial.id, value, now);
		let command = RendererCommand::SetDial { id: dial.id, value };
		self.pending_cmds.push(BackendCmd::Apply {
			id,
			group: Group::Dial,
			command: command.json(),
		});
	}

	/// 割り当てられる物。舞台にいれば全部、いなければ、もう割り当てのある物だけ。
	pub fn key_targets(&self) -> Vec<(Target, String)> {
		let Some(p) = self.current_profile() else { return Vec::new() };
		let mut out: Vec<(Target, String)> = Vec::new();
		if let Some(r) = self.running(self.selected_profile) {
			for outfit in &r.live.outfits {
				let id = if outfit.0 == r.live.outfit_base {
					String::new()
				} else {
					outfit.0.clone()
				};
				out.push((Target::Outfit(id), self.outfit_name(&p.id, outfit)));
			}
			out.extend(
				r.live
					.faces
					.iter()
					.map(|face| (Target::Face(face.clone()), face_name(face, self.i18n.is_japanese()))),
			);
		}
		// ファイルごとの衣装は、舞台に出ていなくても分かっている。
		for (i, outfit) in p.outfits().into_iter().enumerate() {
			let target = Target::Outfit(if i == 0 { String::new() } else { outfit.id });
			if out.iter().all(|(known, _)| *known != target) {
				out.push((target, outfit.name));
			}
		}
		out.extend(
			keys::BURSTS
				.iter()
				.map(|(name, msg)| (Target::Burst((*name).into()), self.tr(*msg).to_string())),
		);
		if knobs::devices_on(p) {
			out.push((Target::Pause, self.tr(Msg::DevicesPause).to_string()));
		}
		out.extend(self.stage_motions(&p.id).into_iter().map(|(id, name)| (Target::Motion(id), name)));
		for (target, _) in keys::all(p) {
			if out.iter().all(|(known, _)| *known != target) {
				let name = match &target {
					Target::Outfit(id) if id.is_empty() => self.tr(Msg::OutfitBase).to_string(),
					Target::Outfit(id) => id.clone(),
					Target::Face(face) => face_name(face, self.i18n.is_japanese()),
					Target::Burst(name) | Target::Motion(name) => name.clone(),
					Target::Pause => self.tr(Msg::DevicesPause).to_string(),
				};
				out.push((target, name));
			}
		}
		// 表情は数が多いので、最後にまとめる。
		out.sort_by_key(|(target, _)| match target {
			Target::Outfit(_) => 0,
			Target::Motion(_) => 1,
			Target::Burst(_) => 2,
			Target::Pause => 3,
			Target::Face(_) => 4,
		});
		out
	}

	/// 衣装の呼び名。ファイルごとの衣装は、この窓で付けた名前を使う。
	pub fn outfit_name(&self, profile: &str, (id, told): &(String, String)) -> String {
		let outfits = self
			.profiles
			.iter()
			.find(|p| p.id == profile)
			.map(AvatarProfile::outfits)
			.unwrap_or_default();
		if let Some(outfit) = outfits.into_iter().find(|o| o.id == *id) {
			return outfit.name;
		}
		if told.is_empty() {
			self.tr(Msg::OutfitBase).to_string()
		} else {
			told.clone()
		}
	}

	/// 待つ間は、舞台の全員の割り当てを休ませる。休ませないと、押したキーが窓に届かない。
	fn listen(&mut self, target: Option<Target>) {
		let on = target.is_some();
		if self.listening.is_some() != on {
			let commands: Vec<_> = self
				.renderers
				.iter()
				.filter_map(|r| Some((r.id, self.profiles.iter().find(|p| p.id == r.profile_id)?)))
				.map(|(id, p)| BackendCmd::Apply {
					id,
					group: Group::Keys,
					command: keys::command(p, on),
				})
				.collect();
			// 機器を取り合わないよう、先に手放した方が次に開く。
			let midi = BackendCmd::ListenMidi(on);
			if on {
				self.pending_cmds.extend(commands);
				self.pending_cmds.push(midi);
			} else {
				self.pending_cmds.push(midi);
				self.pending_cmds.extend(commands);
			}
		}
		self.listening = target;
	}

	pub fn stop_listening(&mut self) {
		self.listen(None);
	}

	/// 待っている間に押されたキー。
	pub fn heard_key(&mut self, code: winit::keyboard::KeyCode, mods: winit::keyboard::ModifiersState) {
		if code == winit::keyboard::KeyCode::Escape {
			return self.stop_listening();
		}
		match keys::name(code, mods) {
			Ok(name) => self.heard(&Trigger::Key(name)),
			Err(Refused::Wait) => {}
			Err(Refused::Alone) => self.say(Msg::KeysAlone),
			Err(Refused::Unknown) => self.say(Msg::KeysUnknown),
		}
	}

	fn heard(&mut self, by: &Trigger) {
		let Some(target) = self.listening.clone() else { return };
		// 合図は幾つかの物を一緒に受け持てるので、移したとは限らない。
		let names = self.key_targets();
		let from: Vec<String> = self
			.current_profile()
			.filter(|_| !matches!(by, Trigger::Sign(_)))
			.map(|p| {
				keys::all(p)
					.into_iter()
					.filter(|(to, known)| *to != target && keys::same(known, by))
					.map(|(to, _)| name_of(&names, &to))
					.collect()
			})
			.unwrap_or_default();
		if let Some(p) = self.profiles.get_mut(self.selected_profile) {
			keys::assign(p, &target, by);
		}
		self.stop_listening();
		let key = by.shown(&self.i18n);
		self.status_banner = Some(if from.is_empty() {
			self.i18n.format(Msg::KeysSaved, &[("key", &key)])
		} else {
			self.i18n
				.format(Msg::KeysMoved, &[("key", &key), ("from", &from.join(self.tr(Msg::MovesJoin)))])
		});
	}

	/// 選んでいるアバターの、効かないキーや、ほかと重なっているキー。
	pub fn key_troubles(&self) -> Vec<String> {
		let Some(p) = self.current_profile() else { return Vec::new() };
		let (t, names, mut out) = (&self.i18n, self.key_targets(), Vec::new());
		// 押すのを待つ間は、全員の割り当てを休ませているので、誰に効くかは決まらない。
		let mine = self.running(self.selected_profile).filter(|_| self.listening.is_none());
		let lost = |r: &RendererSnapshot, key: &str| r.live.taken_keys.iter().any(|taken| keys::same_key(taken, key));
		for (key, targets) in keys::by_key(p) {
			let shown = Trigger::Key(key.clone()).shown(t);
			if !keys::readable(&key) {
				out.push(t.format(Msg::KeysBroken, &[("key", &shown)]));
				continue;
			}
			if let Some(me) = mine {
				let has = |r: &&RendererSnapshot| {
					let other = self.profiles.iter().find(|other| other.id == r.profile_id && other.id != p.id);
					other.is_some_and(|other| keys::by_key(other).iter().any(|(known, _)| keys::same_key(known, &key)))
				};
				let others: Vec<_> = self.renderers.iter().filter(has).collect();
				let winner = std::iter::once(me).chain(others.iter().copied()).find(|r| !lost(r, &key));
				match winner {
					Some(_) if others.is_empty() => {}
					Some(winner) => {
						let others = others
							.iter()
							.map(|r| r.profile_name.as_str())
							.collect::<Vec<_>>()
							.join(t.tr(Msg::MovesJoin));
						out.push(t.format(
							Msg::KeysShared,
							&[("key", &shown), ("names", &others), ("winner", &winner.profile_name)],
						));
					}
					None => {
						out.push(t.format(Msg::KeysTaken, &[("key", &shown)]));
						continue;
					}
				}
			}
			if targets.len() > 1 {
				let all: Vec<_> = targets.iter().map(|to| name_of(&names, to)).collect();
				out.push(t.format(
					Msg::KeysTwice,
					&[("key", &shown), ("names", &all.join(t.tr(Msg::MovesJoin))), ("first", &all[0])],
				));
			}
			if keys::same_key(&key, &self.settings.renderer_close_hotkey) {
				out.push(t.format(Msg::KeysCloses, &[("key", &shown)]));
			}
		}
		out
	}

	pub fn nudge(&mut self, knob: usize, steps: f64) {
		if let Some(dial) = knob.checked_sub(DIAL_SLIDE) {
			return self.turn(dial, |_, value| value + DIAL_STEP * steps as f32);
		}
		if let Some(knob) = knob.checked_sub(SWAY_SLIDE) {
			let part = self.sway_part;
			self.edit(Some(Group::Sway), |p| sway::nudge(p, part, knob, steps));
			return self.shake_to_show();
		}
		self.edit(KNOBS[knob].live, |p| KNOBS[knob].nudge(p, steps));
	}

	fn save_profile(&mut self, index: usize, overwrite: bool) -> bool {
		if self.preview_mode {
			return true;
		}
		let Some(p) = self.profiles.get_mut(index) else { return false };
		let done = p.save(overwrite);
		if let Some(reason) = p.not_kept.take() {
			self.log(LogLevel::Warn, format!("No copy of the earlier settings was kept: {reason}"));
		}
		self.look_back();
		let Some(p) = self.profiles.get_mut(index) else { return false };
		match done {
			Ok(()) => {
				let (id, name) = (p.id.clone(), p.name());
				if let Some(r) = self.renderers.iter_mut().find(|r| r.profile_id == id) {
					r.profile_name = name;
					// 声の設定は、保存したファイルからレンダラーが読む。
					self.pending_cmds.push(BackendCmd::SendControl {
						id: r.id,
						command: RendererCommand::ReloadLipSync,
					});
				}
				true
			}
			Err(SaveError::Changed) => {
				self.ask = Some(Ask::Changed(index));
				false
			}
			Err(SaveError::Io(reason)) => {
				self.log(LogLevel::Error, format!("Save failed: {reason}"));
				self.say(Msg::NoteSaveFailed);
				false
			}
		}
	}

	/// 選んでいるアバターの、前の状態を読み直す。
	fn look_back(&mut self) {
		self.past = if self.preview_mode {
			Vec::new()
		} else {
			self.current_profile().map(AvatarProfile::past).unwrap_or_default()
		};
	}

	fn open_past(&mut self, index: usize) {
		let (Some(past), Some(p)) = (self.past.get(index), self.profiles.get_mut(self.selected_profile)) else {
			return;
		};
		// 保存していない編集は、控えのどこにも残らない。
		if p.dirty() && !self.past.iter().any(|past| p.shows(past)) {
			return self.say(Msg::NotePastUnsaved);
		}
		if let Err(reason) = p.open_past(past) {
			self.log(LogLevel::Error, reason);
			return self.say(Msg::NoteReadFailed);
		}
		self.about.remove(&p.id);
		self.pending_cmds
			.extend(about_source(p).map(|source| BackendCmd::ReadAbout(vec![source])));
		self.pending_cmds
			.extend(look_source(p).map(|source| BackendCmd::ReadLooks(vec![source])));
		self.send_live(self.selected_profile, &GROUPS);
	}

	/// 控えから戻せる物があれば、1つずつたずねる。
	fn ask_broken(&mut self) {
		self.ask = self.broken.iter().position(|b| b.past.is_some()).map(Ask::Broken);
	}

	fn revive(&mut self, lost: &Lost) -> bool {
		if self.preview_mode {
			return false;
		}
		match lost.bring_back() {
			Ok(mut profile) => {
				if profile.id.is_empty() || self.profiles.iter().any(|p| p.id == profile.id) {
					profile.id = crate::profiles::free_id(&profile.id, &self.profiles);
				}
				self.pending_cmds
					.extend(about_source(&profile).map(|source| BackendCmd::ReadAbout(vec![source])));
				self.pending_cmds
					.extend(look_source(&profile).map(|source| BackendCmd::ReadLooks(vec![source])));
				self.profiles.push(profile);
				self.select(self.profiles.len() - 1);
				true
			}
			Err(reason) => {
				self.log(LogLevel::Error, format!("Bring back failed: {}: {reason}", lost.path.display()));
				self.say(Msg::NotePutBackFailed);
				false
			}
		}
	}

	pub fn unsaved(&self) -> bool {
		!self.preview_mode && self.profiles.iter().any(AvatarProfile::dirty)
	}

	/// 窓を閉じる。保存していない変更があれば、先にたずねる。
	pub fn leave(&mut self) {
		self.for_update = false;
		if let Some(room) = &mut self.fitting
			&& room.editor.as_ref().is_some_and(|ed| ed.dirty())
		{
			room.confirm = true;
			return;
		}
		self.fitting = None;
		self.commit_active_field();
		if self.unsaved() {
			self.ask = Some(Ask::Exit)
		} else {
			self.exit_now = true
		}
	}

	/// 更新のために閉じる。たずねるのは、いつもと同じ。
	pub fn leave_for_update(&mut self) {
		self.leave();
		self.for_update = true;
	}

	fn answer(&mut self, choice: usize) {
		let Some(ask) = self.ask.take() else { return };
		match (ask, choice) {
			(Ask::Exit, 0) => {
				let dirty: Vec<usize> = (0..self.profiles.len()).filter(|i| self.profiles[*i].dirty()).collect();
				// 1つでも保存できなければ、閉じずに理由を見せる。
				self.exit_now = dirty.into_iter().all(|i| self.save_profile(i, false));
			}
			(Ask::Exit, 1) => self.exit_now = true,
			(Ask::Unshuffle, 0) => self.edit(Some(Group::Devices), |p| p.set(knobs::SHUFFLE, false)),
			(Ask::PutAway(index), 0) => self.put_away(index),
			(Ask::Changed(index), 0) => {
				match self.profiles[index].reload() {
					Ok(()) => self.send_live(index, &GROUPS),
					Err(reason) => {
						self.log(LogLevel::Error, reason);
						self.say(Msg::NoteReadFailed);
					}
				}
				self.look_back();
			}
			(Ask::Broken(index), 0) => {
				let Some(lost) = self.broken.get(index).cloned() else { return };
				if lost.past.is_none() {
					self.pending_cmds.push(BackendCmd::OpenPath(self.profiles_dir.clone()));
				} else if self.revive(&lost) {
					self.broken.remove(index);
					self.tab = Tab::Avatars;
					self.say(Msg::NoteBroughtBack);
					self.ask_broken();
				}
			}
			(Ask::Changed(index), 1) => {
				if self.save_profile(index, true) {
					self.say(Msg::NoteSaved);
				}
			}
			_ => {}
		}
	}

	fn put_away(&mut self, index: usize) {
		if self.preview_mode || index >= self.profiles.len() {
			return;
		}
		if self.running(index).is_some() {
			self.say(Msg::NotePutAwayRunning);
			return;
		}
		// 控えはファイルから作る。保存していない変更も、戻した時に残るようにする。
		if self.profiles[index].dirty() && !self.save_profile(index, false) {
			return;
		}
		let p = &self.profiles[index];
		let done = archive::put_away(&self.archive_dir(), &p.id, &p.name(), &p.path, p.saved_bytes());
		match done {
			Ok(()) => {
				self.profiles.remove(index);
				self.selected_profile = self.selected_profile.min(self.profiles.len().saturating_sub(1));
				self.archived = archive::list(&self.archive_dir());
				self.look_back();
				self.say(Msg::NotePutAway);
			}
			Err(reason) => {
				self.log(LogLevel::Error, format!("Put away failed: {reason}"));
				self.say(Msg::NotePutAwayFailed);
			}
		}
	}

	/// 片付けた物のうち、いま一覧にいない物。
	pub fn can_put_back(&self) -> Vec<&Archived> {
		self.archived
			.iter()
			.filter(|a| self.profiles.iter().all(|p| p.id != a.id))
			.collect()
	}

	/// 控えだけが残っていて、一覧にも片付けた物にもいないアバター。
	pub fn can_revive(&self) -> Vec<&Lost> {
		let known = |id: &str| self.profiles.iter().any(|p| p.id == id) || self.archived.iter().any(|a| a.id == id);
		self.missing.iter().filter(|m| !known(&m.id)).collect()
	}

	fn put_back(&mut self, index: usize) {
		if let Some(at) = index.checked_sub(self.can_put_back().len()) {
			let Some(lost) = self.can_revive().get(at).map(|m| (*m).clone()) else {
				return;
			};
			if self.revive(&lost) {
				self.missing.retain(|m| m.path != lost.path);
			}
			return;
		}
		let Some(item) = self.can_put_back().get(index).map(|a| (*a).clone()) else {
			return;
		};
		if self.preview_mode {
			return;
		}
		let restored = archive::restore(&item, &self.profiles_dir).and_then(|path| {
			std::fs::read_to_string(&path)
				.map_err(|e| e.to_string())
				.and_then(|text| AvatarProfile::parse(path, &text))
		});
		match restored {
			Ok(mut profile) => {
				profile.id = item.id;
				self.profiles.push(profile);
				self.select(self.profiles.len() - 1);
			}
			Err(reason) => {
				self.log(LogLevel::Error, format!("Put back failed: {reason}"));
				self.say(Msg::NotePutBackFailed);
			}
		}
	}

	/// Show the page another start of this app asked for.
	pub fn answer_request(&mut self) {
		if let Some(path) = crate::single::take_request(&un_avatar_core::config_dir()) {
			self.open_avatar_file(&path);
		}
	}

	/// Show the page of the avatar stored in `path`.
	pub fn open_avatar_file(&mut self, path: &std::path::Path) {
		if let Some(index) = self.profiles.iter().position(|p| p.path == path) {
			self.select(index);
			self.tab = Tab::Avatars;
		}
	}

	fn select(&mut self, index: usize) {
		if index >= self.profiles.len() {
			return;
		}
		if index != self.selected_profile {
			// 書きかけの欄は、前のアバターの物。
			self.commit_active_field();
			self.tab_scroll[Self::tab_index(Tab::Avatars)] = 0.;
		}
		self.selected_profile = index;
		self.settings.last_selected_setting_id = self.profiles[index].id.clone();
		self.look_back();
		self.save_settings();
	}

	fn save_settings(&mut self) {
		if !self.preview_mode {
			self.settings.save();
		}
	}

	pub fn apply(&mut self, action: Action) {
		if self.fitting.is_some() && !matches!(action, Action::Fit(_)) {
			return;
		}
		if !matches!(action, Action::FocusField(_)) {
			self.commit_active_field();
		}
		// ほかの操作をしたら、割り当てを待つのはやめる。
		if self.listening.is_some() && !matches!(action, Action::Listen(_) | Action::GiveSign(_)) {
			self.stop_listening();
		}
		match action {
			Action::Listen(index) => {
				let target = self.key_targets().into_iter().nth(index).map(|(target, _)| target);
				self.listen(target);
			}
			Action::StopListening => {}
			Action::GiveSign(index) => {
				if let Some((name, _)) = keys::SIGNS.get(index) {
					self.heard(&Trigger::Sign((*name).into()));
				}
			}
			Action::DropKey(index) => {
				let Some((target, by)) = self.current_profile().and_then(|p| keys::all(p).into_iter().nth(index)) else {
					return;
				};
				self.edit(Some(Group::Keys), |p| keys::release(p, &target, &by));
			}
			Action::DialReset(index) => self.turn(index, |dial, _| dial.natural),
			Action::Nav(tab) => self.tab = tab,
			Action::SelectPref(pref) => {
				self.pref = pref;
			}
			Action::SeeRecords => {
				self.log_detail = None;
				(self.tab, self.pref, self.log_filter) = (Tab::Settings, Pref::Records, LogFilter::Error);
				self.set_current_scroll(0.);
			}
			Action::SelectAvatar(index) => self.select(index),
			Action::JumpDevices | Action::JumpPause => {
				self.section = if action == Action::JumpDevices {
					Section::Motion
				} else {
					Section::Keys
				};
				self.jump_pending = true;
				self.focused = None;
			}
			Action::SelectSection(section) => {
				self.section = section;
			}
			Action::Launch(index) => self.launch(index),
			Action::Recall(index) => {
				if let Some((id, profile)) = self.running(index).map(|r| (r.id, r.profile_id.clone())) {
					self.recall.insert(profile);
					self.pending_cmds.push(BackendCmd::StopRenderer(id));
				}
			}
			Action::PickModel => self.browse(false),
			Action::AddAvatar => self.browse(true),
			Action::Duplicate => {
				let Some(source) = self.current_profile() else { return };
				let name = self.i18n.format(Msg::CopyName, &[("name", &source.name())]);
				let copy = source.duplicate(&self.profiles_dir, &name, &self.profiles);
				self.profiles.push(copy);
				self.select(self.profiles.len() - 1);
				self.section = Section::Basic;
			}
			Action::AskPutAway => self.ask = Some(Ask::PutAway(self.selected_profile)),
			Action::PutBack(index) => self.put_back(index),
			Action::AskBroken(index) => self.ask = Some(Ask::Broken(index)),
			Action::OpenPast(index) => self.open_past(index),
			Action::Save => {
				if self.save_profile(self.selected_profile, false) && !self.wants_recall(self.selected_profile) {
					self.say(Msg::NoteSaved);
				}
			}
			Action::Revert => {
				let index = self.selected_profile;
				let Some(p) = self.profiles.get_mut(index) else { return };
				if p.saved_bytes().is_empty() {
					self.profiles.remove(index);
					self.selected_profile = index.saturating_sub(1);
					self.look_back();
				} else if let Err(reason) = p.reload() {
					self.log(LogLevel::Error, reason);
					self.say(Msg::NoteReadFailed);
				} else {
					self.send_live(index, &GROUPS);
				}
			}
			Action::Answer(choice) => self.answer(choice),
			Action::ToggleVmc => self.edit(Some(Group::Receive), |p| {
				let (next, address) = (!p.vmc(), p.vmc_address());
				p.set(&["motion", "vmc_udp", "address"], address);
				p.set(&["motion", "vmc_udp", "enabled"], next);
			}),
			Action::ToggleMotion => self.edit(Some(Group::Receive), |p| {
				let next = !p.unmotion();
				p.set(&["motion", "unmotion_zenoh", "enabled"], next);
			}),
			Action::MotionFrom(true) => self.edit_link(|_| {}),
			Action::MotionFrom(false) => {
				self.link = None;
				if self.current_profile().is_some_and(|p| !p.motion_host().is_empty()) {
					self.edit(Some(Group::Receive), |p| p.set_motion_host(None));
				}
			}
			Action::FindPcs => {
				if self.link().is_some_and(|l| !l.busy()) {
					self.edit_link(|link| (link.step, link.found) = (Step::Looking, None));
					self.pending_cmds.push(BackendCmd::FindPcs);
				}
			}
			Action::PickPc(index) => {
				let Some(link) = self.link().filter(|l| !l.busy()) else { return };
				let Some(pc) = link.found.as_ref().and_then(|f| f.get(index)) else {
					return;
				};
				let (name, senders) = (pc.name.clone(), pc.senders.clone());
				let known = self.peers.known(&name, &senders.concat()).map(|p| Secret(p.code.reveal()));
				let ready = known.is_some();
				self.edit_link(|link| (link.name, link.senders, link.code) = (name, senders, known.unwrap_or_default()));
				// 前に合言葉を入れた相手なら、そのままつなぐ。
				if ready {
					self.join_pc();
				}
			}
			Action::JoinPc => self.join_pc(),
			Action::ToggleVideo => self.edit(Some(Group::Video), |p| {
				let next = !knobs::video_on(p);
				p.set(&["output", "spout2", "enabled"], next);
			}),
			Action::ToggleVoice => self.edit(None, |p| {
				let next = !p.flag(&["lip_sync", "enabled"]).unwrap_or(false);
				p.set(&["lip_sync", "enabled"], next);
			}),
			Action::PickMic(index) => {
				let name = index.checked_sub(1).and_then(|i| self.mics.get(i).cloned());
				self.edit(None, |p| match &name {
					Some(name) => p.set(&["lip_sync", "device"], name.as_str()),
					None => p.remove(&["lip_sync", "device"]),
				});
			}
			Action::PickWardrobeFx(i) => {
				if let Some(&(style, _)) = knobs::FX_CHOICES.get(i) {
					self.edit(Some(Group::WardrobeFx), |p| p.set(knobs::FX_STYLE, style));
				}
			}
			Action::PickSign => {
				if let Some(p) = self.current_profile() {
					self.pending_cmds.push(BackendCmd::BrowseSign {
						owner: p.id.clone(),
						prompt: self.tr(Msg::FxInstall).into(),
						progress: self.tr(Msg::FxDownload).into(),
					});
				}
			}
			Action::WaitSign => self.edit(Some(Group::WardrobeFx), |p| {
				p.set(knobs::FX_WAIT, !p.flag(knobs::FX_WAIT).unwrap_or(false))
			}),
			Action::SignVolume(v) => self.edit(Some(Group::WardrobeFx), |p| p.set(knobs::FX_VOLUME, i64::from(v))),
			Action::ResetSign => self.edit(Some(Group::WardrobeFx), |p| p.set(knobs::FX_SIGN, "")),
			Action::PickSize(index) => {
				let (w, h) = SIZES[index];
				self.edit(None, |p| {
					for path in [["window", "width"], ["window", "height"]] {
						p.set(&path, i64::from(if path[1] == "width" { w } else { h }));
					}
					// OBS へも同じ大きさで送る。
					for (key, side) in [("width", w), ("height", h)] {
						p.set(&["output", "spout2", key], i64::from(side));
					}
				});
			}
			Action::Knob(i) if KNOBS[i].path == knobs::SHUFFLE && self.current_profile().is_some_and(|p| KNOBS[i].on(p)) => {
				self.ask = Some(Ask::Unshuffle)
			}
			Action::Knob(i) => self.edit(KNOBS[i].live, |p| KNOBS[i].toggle(p)),
			Action::KnobChoice(i, choice) => self.edit(KNOBS[i].live, |p| KNOBS[i].choose(p, choice)),
			Action::KnobReset(i) if i >= SWAY_SLIDE => {
				let part = self.sway_part;
				self.edit(Some(Group::Sway), |p| sway::put(p, part, i - SWAY_SLIDE, 1.));
				self.shake_to_show();
			}
			Action::KnobReset(i) => self.edit(KNOBS[i].live, |p| KNOBS[i].reset(p)),
			Action::PickSwayPart(part) => self.sway_part = part,
			Action::PickFeel(index) => {
				let part = self.sway_part;
				self.edit(Some(Group::Sway), |p| sway::choose_feel(p, part, index));
				self.shake_to_show();
			}
			Action::Shake => self.shake(),
			Action::ToggleAutoShake => self.auto_shake = !self.auto_shake,
			// つまみは、押した場所と一緒に `slide` で動かす。
			Action::Slide(_) => {}
			Action::KeepCamera => {
				let Some(camera) = self.running(self.selected_profile).and_then(|r| r.live.camera) else {
					return;
				};
				let round = |v: f32| (f64::from(v) * 1000.).round() / 1000.;
				self.edit(None, |p| {
					let target: toml_edit::Array = camera[..3].iter().map(|v| round(*v)).collect();
					p.set(&["camera", "target"], target);
					for (key, value) in ["longitude_deg", "latitude_deg", "radius", "diagonal_fov_deg"]
						.into_iter()
						.zip(&camera[3..])
					{
						p.set(&["camera", key], round(*value));
					}
				});
			}
			Action::ForgetCamera => self.edit(None, |p| {
				for key in ["target", "longitude_deg", "latitude_deg", "radius", "diagonal_fov_deg"] {
					p.remove(&["camera", key]);
				}
			}),
			Action::RendererStop(id) => self.pending_cmds.push(BackendCmd::StopRenderer(id)),
			Action::RendererResetCam(id) => self.control(id, RendererCommand::ResetCamera),
			Action::RendererActivate(id) => self.control(id, RendererCommand::Activate),
			Action::RendererToggleLock(id) => {
				let locked = self.renderers.iter().find(|r| r.id == id).is_some_and(|r| !r.camera_locked);
				self.control(id, RendererCommand::SetCameraLock { locked });
			}
			Action::TryDevices(id) => self.control(id, RendererCommand::TryInputDevices),
			Action::ResetPose(id) => self.control(id, RendererCommand::ResetPose),
			Action::RendererToggleSpout(id) => {
				let Some((enabled, profile)) = self
					.renderers
					.iter()
					.find(|r| r.id == id)
					.map(|r| (!r.spout_enabled, r.profile_id.clone()))
				else {
					return;
				};
				let Some(p) = self.profiles.iter().find(|p| p.id == profile) else {
					return;
				};
				let mut command = live_command(Group::Video, p);
				command["enabled"] = enabled.into();
				self.pending_cmds.push(BackendCmd::Apply {
					id,
					group: Group::Video,
					command,
				});
			}
			Action::SetLogFilter(filter) => {
				self.log_filter = filter;
				self.set_current_scroll(0.);
			}
			Action::ExportLogs => {
				let lines = self.logs.iter().map(|l| format!("[{}] {:?} {}", l.time, l.level, l.text)).collect();
				self.pending_cmds.push(BackendCmd::ExportLogs { lines });
			}
			Action::ClearLogs => {
				self.logs.clear();
				self.log_detail = None;
			}
			Action::OpenLog(id) => {
				if let Some(row) = self.logs.iter().find(|l| l.id == id) {
					self.log_detail = Some((row.clone(), self.current_scroll()));
					self.set_current_scroll(0.);
				}
			}
			Action::CopyLog => {
				if let Some((row, _)) = &self.log_detail {
					self.to_copy = Some(row.text.clone());
				}
			}
			Action::CloseLog => {
				if let Some((_, y)) = self.log_detail.take() {
					self.set_current_scroll(y);
				}
			}
			Action::CopyFidelity => {
				let found = self
					.current_profile()
					.and_then(|p| self.about.get(&p.id))
					.and_then(|a| a.fidelity.as_ref());
				self.to_copy = found.map(|f| crate::fidelity::plain(self, f));
			}
			Action::OpenProfilesFolder => self.pending_cmds.push(BackendCmd::OpenPath(self.profiles_dir.clone())),
			Action::PickTheme(option) => {
				self.settings.theme_mode = option.to_pref();
				self.save_settings();
			}
			Action::SetLocale(index) => {
				let next = index
					.checked_sub(1)
					.and_then(|i| self.i18n.available().get(i).cloned())
					.unwrap_or_else(|| "system".into());
				self.settings.locale = next.clone();
				self.i18n.set_preference(next, self.has_ja_font);
				self.save_settings();
			}
			Action::ToggleSetting(toggle) => {
				let s = &mut self.settings;
				let value = match toggle {
					SettingToggle::SystemTray => &mut s.system_tray_enabled,
					SettingToggle::MinimizeToTray => &mut s.minimize_to_tray,
					SettingToggle::CloseToTray => &mut s.close_to_tray_while_running,
					SettingToggle::StartMinimized => &mut s.start_minimized_to_tray,
					SettingToggle::StopOnExit => &mut s.stop_all_on_console_exit,
					SettingToggle::AutoLaunch => &mut s.auto_launch_selected_on_startup,
				};
				*value = !*value;
				self.save_settings();
			}
			Action::CheckUpdates => self.pending_cmds.push(BackendCmd::OpenUnpm { check_only: true }),
			Action::FocusField(id) => self.focus_field(id),
			Action::SelectActor(id) => {
				if self.stage_selected() != Some(id) {
					self.set_current_scroll(0.);
				}
				self.stage.selected = Some(id);
			}
			Action::PickFace(choice) => {
				let Some((id, faces)) = self.on_stage().map(|r| (r.id, r.live.faces.clone())) else {
					return;
				};
				let name = choice.and_then(|i| faces.get(i).cloned());
				self.stage.actors.entry(id).or_default().choose_face(name.clone(), Instant::now());
				self.control(id, RendererCommand::ClearExpressionOverrides);
				if let Some(name) = name {
					self.control(id, RendererCommand::SetExpressionOverride { name, weight: 1. });
				}
			}
			Action::OpenFit => {
				let Some((path, id, title)) = self.fit_target() else { return };
				let Some(actor) = self.stage_selected() else { return };
				self.fitting = Some(crate::fitting::Room::open(actor, path, id, title));
				self.hovered = None;
				self.focused = None;
			}
			Action::Fit(op) => {
				let Some(room) = &mut self.fitting else { return };
				if op == crate::fitting::Op::Live {
					self.hovered = None;
					self.focused = None;
				}
				if room.run(op) {
					self.fitting = None;
					self.hovered = None;
					self.focused = None;
				} else if op == crate::fitting::Op::Save
					&& room.status == crate::fitting::Status::Idle
					&& room.error.is_none()
					&& let Some(command) = room.request()
				{
					let id = room.actor;
					self.control(id, command);
				}
			}
			Action::PickOutfit(i) => {
				let Some((id, set_id)) = self.on_stage().and_then(|r| Some((r.id, r.live.outfits.get(i)?.0.clone()))) else {
					return;
				};
				if let Some(set_id) = self.stage.actors.entry(id).or_default().dress(set_id, Instant::now()) {
					self.control(id, RendererCommand::SetWardrobe { set_id });
				}
			}
			Action::ToggleProp(i) => {
				let Some((id, prop)) = self.on_stage().and_then(|r| Some((r.id, r.live.props.get(i)?.clone()))) else {
					return;
				};
				let actor = self.stage.actors.entry(id).or_default();
				// 着替えの途中は、どちらの衣装の小物か決まらない。
				if actor.dressing(Instant::now()).is_some() {
					return;
				}
				let on = !actor.wears(&prop, Instant::now());
				actor.ask_prop(&prop.id, on, Instant::now());
				self.control(id, RendererCommand::SetProp { id: prop.id, on });
			}
			Action::KeepCostume => self.keep_costume(),
			Action::PickShot(shot) => {
				let Some(id) = self.on_stage().map(|r| r.id) else { return };
				self.stage.actors.entry(id).or_default().choose_shot(shot, Instant::now());
				self.control(id, RendererCommand::SetCameraShot { shot });
			}
			Action::AddPackages => self.pending_cmds.push(BackendCmd::BrowsePackages),
			Action::DressAgain => self.dress_again(),
			Action::AddOutfits => {
				let Some(p) = self.current_profile() else { return };
				let initial_dir = Path::new(p.model()).parent().map(Path::to_path_buf);
				self.pending_cmds.push(BackendCmd::BrowseOutfits {
					profile_id: p.id.clone(),
					initial_dir,
				});
			}
			Action::AddMotions => {
				let Some(p) = self.current_profile() else { return };
				let near = p.motions().last().map_or_else(|| p.model().to_string(), |m| m.path.clone());
				let initial_dir = Path::new(&near).parent().map(Path::to_path_buf);
				self.pending_cmds.push(BackendCmd::BrowseMotions {
					profile_id: p.id.clone(),
					initial_dir,
				});
			}
			Action::DropMotion(i) => {
				self.edit(Some(Group::Clips), |p| p.drop_motion(i));
				// 割り当てたキーも一緒に外れる。
				self.send_live(self.selected_profile, &[Group::Keys]);
			}
			Action::RepeatMotion(i) => self.edit(Some(Group::Clips), |p| p.repeat_motion(i)),
			Action::PlayMotion(i) => {
				let Some((id, motion)) = self
					.on_stage()
					.and_then(|r| Some((r.id, self.stage_motions(&r.profile_id).get(i)?.0.clone())))
				else {
					return;
				};
				self.control(id, RendererCommand::PlayMotion { id: Some(motion) });
			}
			Action::DropOutfit(i) => {
				self.active_field = None;
				self.edit(None, |p| p.drop_outfit(i));
			}
			Action::DropPackage(_)
			| Action::DressAvatar(_)
			| Action::DressWear(_)
			| Action::DressMaterials
			| Action::DressOthers
			| Action::DressView(_)
			| Action::DressMix
			| Action::DressMixWear(_)
			| Action::DressMixPlace(..)
			| Action::DressMixPiece(..)
			| Action::DressMixDrop
			| Action::DressMixRestore
			| Action::DressAlways
			| Action::DressHide(_)
			| Action::DressReset(_)
			| Action::DressMake
			| Action::DressHand
			| Action::DressLeave => self.dress_action(action),
			Action::DismissNote => self.status_banner = None,
			Action::OpenMotion => self.pending_cmds.push(BackendCmd::OpenMotion),
			Action::EditActor(id) => self.edit_profile_of(id, Section::Look),
			Action::EditSource(id) => self.edit_profile_of(id, Section::Motion),
		}
	}

	/// 舞台の姿が、次に呼んだ時の姿と違うか。
	pub fn costume_changed(&self, r: &RendererSnapshot) -> bool {
		let Some(p) = self.profiles.iter().find(|p| p.id == r.profile_id) else {
			return false;
		};
		let Some(now) = &r.live.outfit else { return false };
		let (outfit, props) = p.costume();
		let kept = if outfit.trim().is_empty() {
			r.live.outfit_base.as_str()
		} else {
			outfit
		};
		kept != now || props != r.live.prop_choices
	}

	fn keep_costume(&mut self) {
		let Some(r) = self.on_stage() else { return };
		let (id, owner, props) = (r.id, r.profile_id.clone(), r.live.prop_choices.clone());
		let outfit = r.live.outfit.clone().filter(|now| *now != r.live.outfit_base).unwrap_or_default();
		if self.preview_mode {
			return;
		}
		let Some(p) = self.profiles.iter_mut().find(|p| p.id == owner) else {
			return;
		};
		let as_called = self.called_with.get(&id).is_none_or(|key| *key == p.needs_recall_key());
		let result = p.save_only(|p| p.set_costume(&outfit, &props));
		let key = p.needs_recall_key();
		match result {
			Ok(()) => {
				// もうこの姿で舞台にいるので、着替えの分の呼び直しは要らない。
				if as_called {
					self.called_with.insert(id, key);
				}
				self.say(Msg::NoteCostumeKept);
			}
			Err(error) => {
				self.log(LogLevel::Warn, format!("Costume of {owner}: {error:?}"));
				self.say(Msg::NoteCostumeFailed);
			}
		}
	}

	fn control(&mut self, id: u32, command: RendererCommand) {
		self.pending_cmds.push(BackendCmd::SendControl { id, command });
	}

	fn browse(&mut self, as_new: bool) {
		let initial_dir = self
			.current_profile()
			.and_then(|p| Path::new(p.model()).parent().map(Path::to_path_buf));
		let owner = self.current_profile().filter(|_| !as_new).map(|p| p.id.clone());
		self.pending_cmds.push(BackendCmd::BrowseModelFile { initial_dir, owner });
	}

	/// 舞台で選んでいる人。選んだ人がいなくなれば、先頭の人。
	pub fn stage_selected(&self) -> Option<u32> {
		let kept = self.stage.selected.filter(|id| self.renderers.iter().any(|r| r.id == *id));
		kept.or_else(|| self.renderers.first().map(|r| r.id))
	}

	/// その人を表す1枚の絵。
	pub fn look_of(&self, profile: &str) -> Option<&crate::wardrobe::Look> {
		let p = self.profiles.iter().find(|p| p.id == profile);
		let outfit = p.map(|p| p.text(&["wardrobe_set"])).unwrap_or_default();
		// VRM の見本は背景ごと四角い写真なので、舞台には着た姿だけを立たせる。
		let photos = p.is_some_and(AvatarProfile::takes_outfits);
		let outfit = if photos && outfit.is_empty() { "base" } else { outfit };
		self.stage.face_of(profile, outfit).filter(|look| look.worn || !photos)
	}

	/// 動きの届き先ごとに1行。「体・手: U.N. Motion」。
	pub fn motion_sources(&self, r: &RendererSnapshot) -> Vec<String> {
		let t = &self.i18n;
		let pc = self
			.profiles
			.iter()
			.find(|p| p.id == r.profile_id)
			.map(AvatarProfile::motion_host)
			.filter(|host| !host.is_empty());
		let line = |(from, parts): (&str, Vec<Part>)| {
			let part = |part| match part {
				Part::Body => Msg::MovesBody,
				Part::Face => Msg::MovesFace,
				Part::Eyes => Msg::MovesEyes,
				Part::Hands => Msg::MovesHands,
				Part::Mouth | Part::Other => Msg::MovesMouth,
			};
			let parts = parts
				.into_iter()
				.map(|p| t.tr(part(p)))
				.collect::<Vec<_>>()
				.join(t.tr(Msg::MovesJoin));
			let mut name = match from {
				"vmc" => t.tr(Msg::MotionVmc),
				"un-motion-core" => "U.N. Motion",
				"un-motion-input-ifacialmocap" => t.tr(Msg::SourcePhone),
				"" => t.tr(Msg::SourceUnnamed),
				other => other,
			}
			.to_string();
			// 別の PC の動きは、この PC の物と取り違えないよう、相手の名前を添える。
			if let Some(host) = pc.as_ref().filter(|_| from != "vmc") {
				let known = self.peers.at(host).map(|p| p.name.clone()).filter(|n| !n.is_empty());
				name = format!("{name} — {}", known.unwrap_or_else(|| host.clone()));
			}
			t.format(Msg::SourceFrom, &[("parts", &parts), ("name", &name)])
		};
		by_source(&r.live.sources).into_iter().map(line).collect()
	}

	pub fn fit_target(&self) -> Option<(PathBuf, String, String)> {
		let r = self.on_stage()?;
		if self.stage.actors.get(&r.id).and_then(|a| a.dressing(Instant::now())).is_some() {
			return None;
		}
		let p = self.profiles.iter().find(|p| p.id == r.profile_id)?;
		let path = Path::new(p.model());
		if !path.extension()?.eq_ignore_ascii_case("unavatar") {
			return None;
		}
		let path = if path.is_absolute() {
			path.to_owned()
		} else {
			p.path.parent()?.join(path)
		};
		let id = r.live.outfit.as_deref().filter(|id| !id.is_empty()).unwrap_or(&r.live.outfit_base);
		let entry = r.live.outfits.iter().find(|o| o.0 == id)?;
		Some((
			path,
			id.to_string(),
			format!("{}  /  {}", r.profile_name, self.outfit_name(&r.profile_id, entry)),
		))
	}
	fn on_stage(&self) -> Option<&RendererSnapshot> {
		let id = self.stage_selected()?;
		self.renderers.iter().find(|r| r.id == id)
	}

	pub fn condition(&self, r: &RendererSnapshot) -> Condition {
		if self.preview_mode {
			return Condition::Good;
		}
		let has_source = self
			.profiles
			.iter()
			.find(|p| p.id == r.profile_id)
			.is_none_or(|p| p.vmc() || p.unmotion());
		match self.stage.actors.get(&r.id) {
			Some(actor) => actor.condition(&r.scene_state, has_source, Instant::now()),
			None => Condition::Preparing,
		}
	}

	/// 見出し。助けが要る人がいれば、その人のことを先に言う。
	pub fn stage_heading(&self) -> (String, String) {
		let t = &self.i18n;
		let say = |msg| t.tr(msg).to_string();
		let Some(first) = self.renderers.first() else {
			return (say(Msg::StageTitleEmpty), say(Msg::StageSubEmpty));
		};
		let states: Vec<_> = self.renderers.iter().map(|r| (r, self.condition(r))).collect();
		let mut failures = self.renderers.iter().filter(|r| r.spout_enabled && r.spout_failing);
		if let Some(r) = failures.next() {
			let count = 1 + failures.count();
			let heading = if t.is_japanese() {
				format!("Spout2 送信エラー（{count}人）")
			} else {
				format!("Spout2 output failed ({count})")
			};
			return (heading, format!("{} — {}", r.profile_name, t.tr(Msg::VideoFailing)));
		}
		let still = states.iter().filter(|(_, c)| *c == Condition::Still).count();
		if still > 1 {
			return (
				t.format(Msg::StageTitleStillMany, &[("count", &still.to_string())]),
				say(Msg::StageSubAlone),
			);
		}
		// 選んでいる人のことなら、右の欄の「次の一手」と話が合う。
		let selected = self.stage_selected();
		let trouble = |own: bool| states.iter().find(|(r, c)| c.needs_help() && (!own || selected == Some(r.id)));
		if let Some((r, condition)) = trouble(true).or_else(|| trouble(false)) {
			let title = match condition {
				Condition::Failed => Msg::StageTitleFailed,
				Condition::NoSource => Msg::StageTitleNoSource,
				_ => Msg::StageTitleStill,
			};
			let sub = if selected != Some(r.id) {
				t.format(Msg::StageSubSelect, &[("name", &r.profile_name)])
			} else if states.iter().any(|(_, c)| *c == Condition::Good) {
				say(Msg::StageSubOthers)
			} else {
				say(Msg::StageSubAlone)
			};
			return (t.format(title, &[("name", &r.profile_name)]), sub);
		}
		let title = match states.len() {
			1 => {
				let dressing = self
					.stage
					.actors
					.get(&first.id)
					.is_some_and(|a| a.dressing(Instant::now()).is_some());
				let title = match states[0].1 {
					Condition::Preparing => Msg::StageTitlePreparing,
					_ if dressing => Msg::StageTitleDressing,
					_ => Msg::StageTitleOne,
				};
				t.format(title, &[("name", &first.profile_name)])
			}
			n => t.format(Msg::StageTitleMany, &[("count", &n.to_string())]),
		};
		let sub = if states.iter().any(|(_, c)| *c != Condition::Good) {
			Msg::StageSubWait
		} else if self.renderers.iter().all(|r| r.spout_enabled) {
			Msg::StageSubVideo
		} else {
			Msg::StageSubGood
		};
		(title, say(sub))
	}

	/// 「アバター」の見出し。
	pub fn avatars_heading(&self) -> (String, String) {
		let t = &self.i18n;
		let unsaved = self.profiles.iter().filter(|p| p.dirty()).count();
		if self.profiles.is_empty() {
			return (t.tr(Msg::AvatarsNone).into(), t.tr(Msg::AvatarsNoneSub).into());
		}
		if unsaved > 0 && !self.preview_mode {
			return (
				t.format(Msg::AvatarsUnsaved, &[("count", &unsaved.to_string())]),
				t.tr(Msg::AvatarsUnsavedSub).into(),
			);
		}
		let title = t.format(Msg::AvatarsTitle, &[("count", &self.profiles.len().to_string())]);
		let sub = match self.renderers.len() {
			0 => t.tr(Msg::AvatarsSub).to_string(),
			n => t.format(Msg::AvatarsSubStage, &[("count", &n.to_string())]),
		};
		(title, sub)
	}

	fn edit_profile_of(&mut self, id: u32, section: Section) {
		let profile = self.renderers.iter().find(|r| r.id == id).map(|r| r.profile_id.clone());
		if let Some(index) = self.profiles.iter().position(|p| Some(&p.id) == profile.as_ref()) {
			self.select(index);
			(self.tab, self.section) = (Tab::Avatars, section);
			self.set_current_scroll(0.);
		}
	}

	/// 落とされたファイルやフォルダーを受け取る。
	pub fn receive(&mut self, path: &Path) {
		if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vrma")) {
			let Some(owner) = self.current_profile().map(|p| p.id.clone()) else {
				return;
			};
			self.take_motions(&owner, &[path.to_path_buf()]);
			// 衣装を着せている途中なら、その画面を閉じない。
			(self.tab, self.section) = (Tab::Avatars, Section::Motion);
			return;
		}
		if un_avatar_io_unity::package::is_source(path) {
			self.add_packages(vec![path.to_path_buf()]);
		} else {
			self.add_avatar(path);
		}
	}

	fn take_motions(&mut self, owner: &str, files: &[PathBuf]) {
		let Some(index) = self.profiles.iter().position(|p| p.id == owner) else {
			return;
		};
		self.profiles[index].add_motions(files);
		self.send_live(index, &[Group::Clips]);
	}

	/// 舞台で選べるポーズと動き。初めからある物と、足したファイル。
	pub fn stage_motions(&self, profile: &str) -> Vec<(String, String)> {
		let files = self
			.profiles
			.iter()
			.find(|p| p.id == profile)
			.map(AvatarProfile::motions)
			.unwrap_or_default();
		let made = keys::MOTIONS.iter().map(|(id, msg)| ((*id).to_string(), self.tr(*msg).to_string()));
		made.chain(files.into_iter().map(|m| (m.id.clone(), m.name()))).collect()
	}

	fn add_packages(&mut self, files: Vec<PathBuf>) {
		let dressing = self.dressing.get_or_insert_default();
		self.tab = Tab::Avatars;
		if matches!(dressing.busy, Some(Busy::Asking | Busy::Making)) {
			return;
		}
		for file in files {
			if !dressing.files.contains(&file) {
				dressing.files.push(file);
			}
		}
		let job = dressing.read();
		self.dress(Some(job));
		self.set_current_scroll(0.);
	}

	fn dress(&mut self, job: Option<(u64, crate::dresser::Job)>) {
		let pace = self.dressing.as_ref().map(Dressing::pace).unwrap_or_default();
		self.pending_cmds.extend(job.map(|(turn, job)| BackendCmd::Dress(turn, job, pace)));
	}

	/// 着せる画面での操作。作っている間は受け付けない。
	fn dress_action(&mut self, action: Action) {
		let Some(d) = &mut self.dressing else { return };
		let taken = match d.busy {
			Some(Busy::Asking) => false,
			Some(Busy::Making) => action == Action::DressLeave,
			// 読み終えると選べる物が変わるので、着せ方はまだ決めさせない。
			Some(Busy::Reading) => matches!(
				action,
				Action::DropPackage(_) | Action::DressLeave | Action::DressView(_) | Action::DressOthers
			),
			_ => true,
		};
		if !taken {
			return;
		}
		let job = match action {
			Action::DropPackage(i) if i < d.files.len() => {
				d.files.remove(i);
				if d.files.is_empty() {
					return self.stop_dressing();
				}
				Some(d.read())
			}
			Action::DressAvatar(i) => d.choose_avatar(i),
			Action::DressWear(i) => d.wear(i),
			Action::DressMaterials => {
				d.fbx_materials = !d.fbx_materials;
				None
			}
			Action::DressOthers => {
				d.others = !d.others;
				None
			}
			Action::DressView(view) => {
				d.view = match view {
					View::Outfit(i) if i >= d.worn.len() => View::Choose,
					View::Mix(i) if i >= d.mixes.len() => View::Choose,
					view => view,
				};
				self.set_current_scroll(0.);
				None
			}
			Action::DressMix => {
				let job = d.new_mix(|n| self.i18n.format(Msg::MixName, &[("n", &n.to_string())]));
				self.set_current_scroll(0.);
				job
			}
			Action::DressMixWear(i) => d.mix_wear(i),
			Action::DressMixPlace(place, i) => PLACES.get(place).and_then(|p| d.mix_place(*p, i)),
			Action::DressMixPiece(outfit, piece) => d.mix_piece(outfit, piece),
			Action::DressMixRestore => {
				let job = d.restore_mix();
				self.set_current_scroll(0.);
				job
			}
			Action::DressMixDrop => {
				let job = d.drop_mix();
				self.set_current_scroll(0.);
				job
			}
			Action::DressAlways => {
				if let Some(pick) = d.pick_mut() {
					pick.always = !pick.always;
				}
				None
			}
			Action::DressHide(i) => {
				let path = d.parts().get(i).map(|p| p.path.clone());
				path.into_iter().for_each(|p| d.turn_hide(p));
				None
			}
			Action::DressReset(i) => {
				let shape = d.shrinks().get(i).map(|s| (s.path.clone(), s.name.clone()));
				shape.into_iter().for_each(|s| d.turn_reset(s));
				None
			}
			Action::DressMake => d.make(),
			Action::DressHand => d.hand(),
			Action::DressLeave if d.stop() => None,
			Action::DressLeave => return self.stop_dressing(),
			_ => None,
		};
		self.dress(job);
	}

	fn recipes_file(&self) -> PathBuf {
		self.profiles_dir.with_file_name("dressing.json")
	}

	/// 選んでいるアバターが、ここで着せて作った物か。
	pub fn can_dress_again(&self) -> bool {
		self.current_profile()
			.is_some_and(|p| self.recipes.contains_key(Path::new(p.model())))
	}

	fn dress_again(&mut self) {
		let Some(model) = self.current_profile().map(|p| PathBuf::from(p.model())) else {
			return;
		};
		let Some(recipe) = self.recipes.get(&model) else { return };
		let mut dressing = Dressing::reopen(recipe, &model);
		let job = dressing.read();
		self.dressing = Some(dressing);
		self.dress(Some(job));
		self.set_current_scroll(0.);
	}

	fn stop_dressing(&mut self) {
		self.dressing = None;
		self.pending_cmds
			.push(BackendCmd::Dress(0, crate::dresser::Job::Forget, std::sync::Arc::default()));
	}

	fn dress_heard(&mut self, turn: u64, done: Done) {
		let Some(d) = self.dressing.as_mut().filter(|d| d.expects(turn)) else {
			return;
		};
		match done {
			Done::Opened(contents) => {
				let job = d.opened(contents);
				self.dress(job);
			}
			Done::Planned(plan) => d.planned(*plan),
			Done::Making => d.busy = Some(Busy::Making),
			Done::Cancelled => {
				let job = d.stopped();
				self.dress(job);
			}
			Done::Failed(reason) => {
				// 置き場所を選んだ後の失敗なら、選んだ物はそのままで、もう一度試せる。
				let again = d.busy.take() == Some(Busy::Making);
				if !again {
					(d.failed, d.plan) = (true, None);
				}
				self.log(LogLevel::Error, format!("Dressing: {reason}"));
				if again {
					self.say(Msg::DressFailed);
				}
			}
			Done::Handed { path, notes } => {
				d.busy = None;
				self.log(LogLevel::Info, format!("Dressing: {}", path.display()));
				for note in notes {
					self.log(LogLevel::Info, format!("Dressing: {note}"));
				}
				self.say(Msg::DressHanded);
			}
			Done::Made { path, notes } => {
				let now = self
					.profiles
					.iter()
					.find(|p| Path::new(p.model()) == path)
					.map(|p| p.costume().0.to_string());
				let outfit = d.first_look(&now.unwrap_or_default());
				self.recipes.insert(path.clone(), d.recipe());
				let kept = serde_json::to_string_pretty(&self.recipes).map_err(|e| e.to_string());
				let file = self.recipes_file();
				if let Err(error) = kept.and_then(|text| {
					history::keep(&file)
						.map_err(|e| e.to_string())
						.and_then(|()| atomic_write(&file, &text))
				}) {
					self.log(LogLevel::Warn, format!("Dressing: {error}"));
				}
				for note in notes {
					self.log(LogLevel::Info, format!("Dressing: {note}"));
				}
				self.stop_dressing();
				self.welcome(&path, outfit);
			}
		}
	}

	/// できたファイルを舞台に呼ぶ。同じ場所のファイルを使うアバターがいれば、その人を呼び直す。
	/// 着せた衣装があれば、それを着て現れる。
	fn welcome(&mut self, path: &Path, outfit: Option<String>) {
		let outfit = outfit.unwrap_or_default();
		let Some(index) = self.profiles.iter().position(|p| Path::new(p.model()) == path) else {
			let mut profile = AvatarProfile::create(&self.profiles_dir, path, &self.profiles);
			profile.set_costume(&outfit, &Default::default());
			return self.join(profile);
		};
		let p = &mut self.profiles[index];
		let props = p.costume().1;
		if let Err(error) = p.save_only(|p| p.set_costume(&outfit, &props)) {
			self.log(LogLevel::Warn, format!("First outfit: {error:?}"));
		}
		self.select(index);
		self.apply(if self.running(index).is_some() {
			Action::Recall(index)
		} else {
			Action::Launch(index)
		});
		self.tab = Tab::Home;
	}

	/// 選ばれたファイルから設定を作り、すぐ舞台に呼ぶ。
	pub fn add_avatar(&mut self, path: &Path) {
		if !is_avatar_file(path) {
			self.say(Msg::NoteNotAvatar);
			return;
		}
		self.join(AvatarProfile::create(&self.profiles_dir, path, &self.profiles));
	}

	fn join(&mut self, profile: AvatarProfile) {
		self.commit_active_field();
		self.profiles.push(profile);
		self.launch(self.profiles.len() - 1);
		self.tab = Tab::Home;
	}

	fn launch(&mut self, index: usize) {
		// 保存していない変更と、起動できない書き方の直しは、呼んだ姿に反映されるよう先に保存する。
		if !self.save_profile(index, false) {
			return;
		}
		self.select(index);
		self.call(index);
	}

	/// 保存してある姿のまま呼ぶ。
	fn call(&mut self, index: usize) {
		let p = &self.profiles[index];
		self.pending_cmds
			.extend(look_source(p).map(|source| BackendCmd::ReadLooks(vec![source])));
		self.pending_cmds
			.extend(about_source(p).map(|source| BackendCmd::ReadAbout(vec![source])));
		self.pending_cmds.push(BackendCmd::LaunchRenderer {
			profile_id: p.id.clone(),
			profile_name: p.name(),
			manifest_path: p.path.clone(),
			close_hotkey: self.settings.renderer_close_hotkey.clone(),
		});
	}

	pub fn handle_backend_event(&mut self, event: BackendEvent) {
		match event {
			BackendEvent::FitApplied { id, ticket, ok } => {
				use crate::fitting::Status;
				if let Some(room) = &mut self.fitting
					&& room.actor == id
					&& room.status == Status::Pending(ticket)
				{
					room.applied(ticket, ok, self.pressed.is_some());
					if room.live {
						self.focused = None;
						self.hovered = None;
					}
				}
			}
			BackendEvent::RendererUpdate(snap) => {
				let actor = self.stage.actors.entry(snap.id).or_default();
				let failed = actor.outfit_failed(&snap.live);
				actor.observe(&snap.scene_state, &snap.live, Instant::now());
				if failed {
					self.say(Msg::NoteOutfitFailed);
				}
				if snap.tray_failures > self.renderers.iter().find(|r| r.id == snap.id).map_or(0, |r| r.tray_failures) {
					let text = format!(
						"{} — {}",
						snap.profile_name,
						if self.i18n.is_japanese() {
							"トレイから設定を保存・復元できませんでした。設定ファイルを確認してください。"
						} else {
							"Tray save or restore failed. Check the profile file."
						}
					);
					self.log(LogLevel::Error, text.clone());
					self.status_banner = Some(text);
				}
				if let Some(existing) = self.renderers.iter_mut().find(|r| r.id == snap.id) {
					// 名前は、この窓で変えた物を優先する。
					let name = std::mem::take(&mut existing.profile_name);
					*existing = RendererSnapshot {
						profile_name: name,
						..snap
					};
				} else {
					// 呼んだ人を、そのまま選んだ状態にする。
					self.stage.selected = Some(snap.id);
					if let Some(p) = self.profiles.iter().find(|p| p.id == snap.profile_id) {
						self.called_with.insert(snap.id, p.needs_recall_key());
					}
					self.renderers.push(snap);
				}
			}
			BackendEvent::Picture { id, slot } => {
				let picture = slot.lock().ok().and_then(|mut slot| slot.take());
				// 楽屋へ戻った後に届いた分は使わない。
				let Some(owner) = self.renderers.iter().find(|r| r.id == id).map(|r| r.profile_id.clone()) else {
					return;
				};
				let Some(picture) = picture else { return };
				let actor = self.stage.actors.entry(id).or_default();
				actor.show(picture);
				if let Some(room) = &mut self.fitting
					&& room.actor == id
					&& room.status == crate::fitting::Status::Waiting
				{
					room.received();
				}
				let next = actor.dress_next(Instant::now());
				let source = self.profiles.iter().find(|p| p.id == owner).and_then(look_source);
				if let Some((_, source)) = source
					&& let Some(look) = actor.new_look(Instant::now())
					&& let Some(model) = source.file(&look.id).map(Path::to_path_buf)
				{
					let looks = self.stage.looks.entry(owner).or_default();
					match looks.iter_mut().find(|old| old.id == look.id) {
						Some(old) => *old = look.clone(),
						None => looks.push(look.clone()),
					}
					self.pending_cmds.push(BackendCmd::KeepLook { model, look });
				}
				if let Some(set_id) = next {
					self.control(id, RendererCommand::SetWardrobe { set_id });
				}
			}
			BackendEvent::Looks { profile_id, looks } => {
				self.stage.looks.insert(profile_id, looks);
			}
			BackendEvent::About { profile_id, about } => {
				self.about.insert(profile_id, *about);
			}
			BackendEvent::Notice(notice) => self.say(match notice {
				Notice::RendererMissing => Msg::NoteRendererMissing,
				Notice::ProfileMissing => Msg::NoteProfileMissing,
				Notice::LaunchFailed => Msg::NoteLaunchFailed,
				Notice::ControlFailed => Msg::NoteControlFailed,
				Notice::MidiFailed => Msg::KeysNoMidi,
				Notice::MotionMissing => Msg::NoteMotionMissing,
				Notice::MotionOpened => Msg::NoteMotionOpened,
				Notice::LogsSaved => Msg::NoteLogsSaved,
			}),
			BackendEvent::RendererExited { id, code } => {
				let Some(at) = self.renderers.iter().position(|r| r.id == id) else {
					return;
				};
				let gone = self.renderers.remove(at);
				self.called_with.remove(&id);
				// 自分から降りたのでなければ、黙って消さずに知らせる。しばらく元気だったなら、配信が止まらないよう呼び直す。
				if code != Some(0) {
					let steady = gone.uptime_secs >= STEADY_SECS && !self.recall.contains(&gone.profile_id);
					let back = self.profiles.iter().position(|p| p.id == gone.profile_id).filter(|_| steady);
					let note = if back.is_some() { Msg::NoteActorBack } else { Msg::NoteActorLeft };
					self.status_banner = Some(self.i18n.format(note, &[("name", &gone.profile_name)]));
					if let Some(index) = back {
						self.call(index);
					}
				}
				if let Some(picture) = self.stage.actors.remove(&id).and_then(|a| a.picture) {
					self.stage.portraits.insert(gone.profile_id.clone(), picture);
				}
				if self.recall.remove(&gone.profile_id)
					&& let Some(index) = self.profiles.iter().position(|p| p.id == gone.profile_id)
				{
					self.launch(index);
				}
			}
			BackendEvent::Log { level, text } => {
				let level = match level.as_str() {
					"ERROR" => LogLevel::Error,
					"WARN" => LogLevel::Warn,
					_ => LogLevel::Info,
				};
				self.log(level, text);
			}
			BackendEvent::Toast(text) => self.status_banner = Some(text),
			BackendEvent::MidiNote(channel, note) => self.heard(&Trigger::Midi(channel, note)),
			BackendEvent::MicList(mics) => self.mics = mics,
			BackendEvent::PcsFound(found) => {
				if let Some(link) = self.link.as_mut().filter(|l| l.step == Step::Looking) {
					link.step = if found.is_some() { Step::Idle } else { Step::NoSearch };
					link.found = found;
				}
			}
			BackendEvent::LinkChecked { asked, answer } => self.link_checked(&asked, answer),
			BackendEvent::UnpmResult(text) => self.unpm_status = Some(text),
			BackendEvent::ModelFilePicked { path, owner: None } => self.receive(Path::new(&path)),
			BackendEvent::PackagesPicked(files) => self.add_packages(files),
			BackendEvent::OutfitsPicked(owner, files) => {
				if let Some(p) = self.profiles.iter_mut().find(|p| p.id == owner) {
					p.add_outfits(&files);
				}
			}
			BackendEvent::DecoderReady => {
				if self.status_banner.as_deref() == Some(self.tr(Msg::FxDownload)) {
					self.status_banner = None;
				}
			}
			BackendEvent::MissingDecoder(owner) => {
				if self.status_banner.as_deref() == Some(self.tr(Msg::FxDownload)) {
					self.status_banner = None;
				}
				if self.current_profile().is_some_and(|p| p.id == owner) {
					self.say(Msg::FxDecoder);
				}
			}
			BackendEvent::SignPicked(owner, path) => {
				if self.current_profile().is_some_and(|p| p.id == owner) {
					if let Some((path, animated, audio)) = path {
						self.edit(Some(Group::WardrobeFx), |p| {
							p.set(knobs::FX_SIGN, path);
							p.set(knobs::FX_ANIM, animated);
							p.set(knobs::FX_AUDIO, audio);
						});
					} else {
						self.say(Msg::FxError);
					}
				}
			}
			BackendEvent::MotionsPicked(owner, files) => self.take_motions(&owner, &files),
			BackendEvent::Dress { turn, done } => self.dress_heard(turn, done),
			BackendEvent::ModelFilePicked { path, owner: Some(owner) } => {
				let Some(p) = self.profiles.iter_mut().find(|p| p.id == owner) else {
					return;
				};
				p.set_model(&path);
				let (id, source) = (p.id.clone(), about_source(p));
				self.about.remove(&id);
				self.pending_cmds.extend(source.map(|source| BackendCmd::ReadAbout(vec![source])));
			}
		}
	}

	pub fn tab_index(tab: Tab) -> usize {
		match tab {
			Tab::Home => 0,
			Tab::Avatars => 1,
			Tab::Settings => 2,
		}
	}

	pub fn current_scroll(&self) -> f32 {
		match self.tab {
			Tab::Avatars if self.dressing.is_none() => self
				.current_profile()
				.and_then(|p| self.profile_scroll.get(&p.id))
				.map_or(0., |a| a[self.section as usize]),
			Tab::Settings => self.pref_scroll[self.pref as usize],
			_ => self.tab_scroll[Self::tab_index(self.tab)],
		}
	}

	pub fn set_current_scroll(&mut self, value: f32) {
		match self.tab {
			Tab::Avatars if self.dressing.is_none() => {
				if let Some(p) = self.profiles.get(self.selected_profile) {
					self.profile_scroll.entry(p.id.clone()).or_default()[self.section as usize] = value;
				}
			}
			Tab::Settings => self.pref_scroll[self.pref as usize] = value,
			_ => self.tab_scroll[Self::tab_index(self.tab)] = value,
		}
	}

	pub fn persist_window_placement(&mut self, pos: Option<(i32, i32)>, size: (u32, u32)) {
		if self.preview_mode || size.0 < 960 || size.1 < 620 {
			return;
		}
		(self.settings.window_w, self.settings.window_h) = (Some(size.0), Some(size.1));
		if let Some((x, y)) = pos.filter(|(x, y)| (-10000..20000).contains(x) && (-10000..20000).contains(y)) {
			(self.settings.window_x, self.settings.window_y) = (Some(x), Some(y));
		}
		self.settings.save();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 本物のフォルダーを使う状態。ドクターの設定には触れない。
	fn on_disk(dir: &Path) -> AppState {
		std::fs::write(dir.join("a.toml"), "title = \"リン\"\navatar_path = \"a.vrm\"\n").unwrap();
		std::fs::write(dir.join("b.toml"), "title = \"モチ\"\navatar_path = \"b.vrm\"\n").unwrap();
		let mut state = AppState::preview_sample(Tab::Avatars, ThemePreference::LunarEclipse, "ja-JP");
		state.profiles_dir = dir.to_path_buf();
		state.profiles = load_all_profiles(dir).0;
		state.renderers.clear();
		state
	}

	#[test]
	fn wardrobe_effect_is_per_avatar_and_survives_save_reset_and_revert() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		let owner = s.profiles[0].id.clone();
		assert_eq!(live_command(Group::WardrobeFx, &s.profiles[0])["effect"], "dissolve");
		assert!(!s.profiles[0].dirty());
		s.apply(Action::PickWardrobeFx(1));
		s.handle_backend_event(BackendEvent::SignPicked(
			owner.clone(),
			Some(("C:/stage/うさぎ.png".into(), false, false)),
		));
		s.profiles[0].save(false).unwrap();
		let saved = load_all_profiles(dir.path()).0;
		assert_eq!(saved[0].text(knobs::FX_SIGN), "C:/stage/うさぎ.png");
		assert_eq!(knobs::wardrobe_style(&saved[0]), "wipe");
		s.apply(Action::ResetSign);
		assert_eq!(live_command(Group::WardrobeFx, &s.profiles[0])["sign_png"], "");
		s.apply(Action::Revert);
		assert_eq!(s.profiles[0].text(knobs::FX_SIGN), "C:/stage/うさぎ.png");
		s.apply(Action::SelectAvatar(1));
		s.handle_backend_event(BackendEvent::SignPicked(owner, Some(("C:/other.png".into(), false, false))));
		assert!(!s.profiles[1].dirty());
	}

	#[test]
	fn sign_media_settings_round_trip() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		let owner = s.profiles[0].id.clone();
		s.handle_backend_event(BackendEvent::SignPicked(owner, Some(("C:/studio/intro.webm".into(), true, true))));
		s.apply(Action::WaitSign);
		s.apply(Action::SignVolume(25));
		s.profiles[0].save(false).unwrap();
		let saved = load_all_profiles(dir.path()).0;
		let cmd = live_command(Group::WardrobeFx, &saved[0]);
		assert_eq!(cmd["wait_for_sign"], true);
		assert_eq!(cmd["sign_volume"], 25);
		assert_eq!(saved[0].flag(knobs::FX_AUDIO), Some(true));
	}

	#[test]
	fn unsaved_edits_survive_looking_at_another_avatar() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		let sway = KNOBS.iter().position(|k| k.path == ["physics", "dynamics", "enabled"]).unwrap();
		s.apply(Action::Knob(sway));
		s.apply(Action::SelectAvatar(1));
		assert!(!s.profiles[1].dirty() && s.profiles[0].dirty());
		assert_eq!(s.avatar_state(0).0, Dot::Need);
		s.apply(Action::SelectAvatar(0));
		s.apply(Action::Revert);
		assert!(!s.profiles[0].dirty());
	}

	#[test]
	fn putting_away_keeps_unsaved_edits_and_settings_survive_a_broken_file() {
		let dir = tempfile::tempdir().unwrap();
		let profiles = dir.path().join("profiles");
		std::fs::create_dir(&profiles).unwrap();
		let mut s = on_disk(&profiles);
		s.preview_mode = false;
		s.profiles[0].set_name("新しい名前");
		let id = s.profiles[0].id.clone();
		s.put_away(0);
		assert!(s.profiles.iter().all(|p| p.id != id));
		s.put_back(0);
		assert_eq!((s.profiles[1].id.clone(), s.profiles[1].name()), (id, "新しい名前".to_string()));

		let file = dir.path().join("settings.toml");
		std::fs::write(&file, "locale = \"ja-JP\nbroken").unwrap();
		let settings = AppSettings::load_from(&file);
		assert_eq!((settings.locale.as_str(), settings.brought_back), ("system", false));
		assert!(matches!(settings.unreadable, Some(Ok(kept)) if std::fs::read_to_string(&kept).unwrap().contains("broken")));
	}

	#[test]
	fn app_settings_come_back_from_the_last_copy_and_samples_are_never_written() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("settings.toml");
		std::fs::write(&file, "locale = \"ja-JP\"\nwindow_w = 900\n").unwrap();
		AppSettings::load_from(&file);
		for broken in ["", "locale = \"ja", "\0\0\0"] {
			std::fs::write(&file, broken).unwrap();
			let mut settings = AppSettings::load_from(&file);
			assert_eq!(
				(settings.locale.as_str(), settings.window_w, settings.brought_back),
				("ja-JP", Some(900), true)
			);
			settings.save();
			assert!(!AppSettings::load_from(&file).brought_back);
		}
		// 本物の設定に書いてしまわないよう、読んでいない設定は保存先を持たない。
		assert!(
			AppState::preview_sample(Tab::Home, ThemePreference::System, "ja-JP")
				.settings
				.file
				.is_none()
		);
	}

	#[test]
	fn an_avatar_can_go_back_to_an_earlier_version_and_forward_again() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.preview_mode = false;
		s.apply(Action::SelectAvatar(0));
		assert!(s.past.is_empty());
		let first = s.profiles[0].name();
		s.profiles[0].set_name("次");
		assert!(s.save_profile(0, false));
		assert_eq!(s.past.len(), 1);
		s.apply(Action::OpenPast(0));
		assert!(s.profiles[0].dirty() && s.profiles[0].shows(&s.past[0]));
		assert_eq!(s.profiles[0].name(), first);
		s.apply(Action::Revert);
		assert_eq!(s.profiles[0].name(), "次");
		s.apply(Action::OpenPast(0));
		assert!(s.save_profile(0, false));
		s.apply(Action::OpenPast(0));
		assert_eq!(s.profiles[0].name(), "次");
		// 保存していない編集は、開いて消してしまわない。
		s.profiles[0].set_name("書きかけ");
		s.apply(Action::OpenPast(0));
		assert_eq!(s.profiles[0].name(), "書きかけ");
	}

	#[test]
	fn broken_and_missing_avatars_come_back_from_their_copies() {
		let dir = tempfile::tempdir().unwrap();
		let profiles = dir.path().join("profiles");
		std::fs::create_dir(&profiles).unwrap();
		on_disk(&profiles);
		std::fs::write(profiles.join("a.toml"), "").unwrap();
		std::fs::remove_file(profiles.join("b.toml")).unwrap();
		std::fs::write(profiles.join("c.toml"), "title = ").unwrap();
		let mut s = AppState::preview_sample(Tab::Home, ThemePreference::System, "ja-JP");
		s.preview_mode = false;
		(s.profiles, s.broken) = load_all_profiles(&profiles);
		s.missing = missing(&profiles);
		(s.profiles_dir, s.archived) = (profiles.clone(), Vec::new());
		s.renderers.clear();
		assert_eq!((s.profiles.len(), s.broken.len(), s.can_revive().len()), (0, 2, 1));
		// どの確認の文にも、名前や日時がきちんと入る。
		s.profiles = vec![AvatarProfile::parse("x.toml".into(), "title = \"リン\"").unwrap()];
		s.profiles[0].set_name("モチ");
		for ask in [
			Ask::Exit,
			Ask::PutAway(0),
			Ask::Changed(0),
			Ask::Unshuffle,
			Ask::Broken(0),
			Ask::Broken(1),
		] {
			let (_, text, _) = crate::ui::pages::question(&s, ask).unwrap();
			assert!(!text.contains("%{"), "{ask:?}: {text}");
		}
		s.profiles.clear();
		s.ask_broken();
		s.apply(Action::Answer(0));
		assert_eq!((s.profiles[0].name().as_str(), s.broken.len(), s.ask), ("リン", 1, None));
		s.apply(Action::PutBack(0));
		assert_eq!((s.profiles[1].name().as_str(), s.can_revive().len()), ("モチ", 0));
		// 控えのない物は、触らずにフォルダーを見せる。
		s.apply(Action::AskBroken(0));
		s.apply(Action::Answer(0));
		assert!(matches!(s.pending_cmds.last(), Some(BackendCmd::OpenPath(_))) && s.broken.len() == 1);
		assert_eq!(std::fs::read_to_string(profiles.join("c.toml")).unwrap(), "title = ");
		// 片付けた物は、なくなった物に数えない。
		s.put_away(0);
		s.missing = missing(&profiles);
		assert!(s.can_revive().is_empty() && s.can_put_back().len() == 1);
	}

	#[test]
	fn a_half_typed_name_stays_with_its_avatar() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.focus_field(FieldId::Name);
		s.active_field = Some((FieldId::Name, Field::new(Editor::new("途中".to_string()).unwrap(), 1024)));
		s.add_avatar(Path::new("c.vrm"));
		assert_eq!((s.profiles[0].name().as_str(), s.profiles[2].name().as_str()), ("途中", "c"));
		// 選んでいる間に別の人へ移っても、頼んだ人のモデルが替わる。
		let (first, before) = (s.profiles[0].id.clone(), s.profiles[2].model().to_string());
		s.handle_backend_event(BackendEvent::ModelFilePicked {
			path: "d.vrm".into(),
			owner: Some(first),
		});
		assert_eq!((s.profiles[0].model(), s.profiles[2].model()), ("d.vrm", before.as_str()));
	}

	#[test]
	fn copied_files_do_not_share_an_id() {
		let dir = tempfile::tempdir().unwrap();
		for (file, id) in [("a.toml", "x"), ("b.toml", "x"), ("いち.toml", ""), ("に.toml", "")] {
			std::fs::write(
				dir.path().join(file),
				format!("avatar_path = \"a.vrm\"\n[profile]\nid = \"{id}\"\n"),
			)
			.unwrap();
		}
		let found = load_all_profiles(dir.path()).0;
		let ids: std::collections::BTreeSet<_> = found.iter().map(|p| p.id.as_str()).collect();
		assert_eq!(ids.len(), 4);
		assert!(ids.contains("x") && !ids.contains("") && found.iter().all(|p| !p.dirty()));
	}

	#[test]
	fn closing_asks_only_when_something_would_be_lost() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.preview_mode = false;
		s.leave();
		assert!(s.exit_now);
		s.exit_now = false;
		s.profiles[0].set_name("新しい名前");
		s.leave();
		assert_eq!((s.exit_now, s.ask), (false, Some(Ask::Exit)));
		s.apply(Action::Answer(2));
		assert!(!s.exit_now && s.profiles[0].dirty());
		// 更新のために閉じる時も、同じようにたずねる。やめたら、次に閉じる時へ持ち越さない。
		s.leave_for_update();
		assert_eq!((s.exit_now, s.for_update, s.ask), (false, true, Some(Ask::Exit)));
		s.apply(Action::Answer(2));
		s.leave();
		assert!(!s.for_update);
		s.leave_for_update();
		s.apply(Action::Answer(0));
		assert!(s.exit_now && s.for_update && !s.profiles[0].dirty());
	}

	#[test]
	fn a_running_avatar_hears_only_live_changes() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.preview_mode = false;
		let mut on = AppState::preview_sample(Tab::Home, ThemePreference::System, "ja-JP")
			.renderers
			.remove(0);
		on.profile_id = s.profiles[0].id.clone();
		s.handle_backend_event(BackendEvent::RendererUpdate(on));
		let at = |path: &[&str]| KNOBS.iter().position(|k| k.path == path).unwrap();
		s.apply(Action::Knob(at(&["effects", "post", "bloom", "enabled"])));
		assert!(matches!(s.pending_cmds.last(), Some(BackendCmd::Apply { group: Group::Bloom, .. })));
		assert!(!s.wants_recall(0));
		s.pending_cmds.clear();
		s.apply(Action::KnobChoice(at(&["render_quality", "aa"]), 3));
		assert!(s.pending_cmds.is_empty());
		assert!(s.save_profile(0, false));
		assert!(s.wants_recall(0));
	}

	#[test]
	fn calling_again_waits_for_the_avatar_to_leave_first() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.preview_mode = false;
		let mut on = AppState::preview_sample(Tab::Home, ThemePreference::System, "ja-JP")
			.renderers
			.remove(0);
		on.profile_id = s.profiles[1].id.clone();
		s.handle_backend_event(BackendEvent::RendererUpdate(on));
		s.pending_cmds.clear();
		s.apply(Action::Recall(1));
		assert!(matches!(s.pending_cmds[..], [BackendCmd::StopRenderer(1)]));
		s.pending_cmds.clear();
		s.handle_backend_event(BackendEvent::RendererExited { id: 1, code: Some(0) });
		assert!(matches!(&s.pending_cmds[..], [BackendCmd::LaunchRenderer { profile_id, .. }] if *profile_id == s.profiles[1].id));
	}

	#[test]
	fn keys_that_clash_or_do_nothing_are_told() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		let (hearts, stars) = (Target::Burst("hearts".into()), Target::Burst("stars".into()));
		let key = |name: &str| Trigger::Key(name.into());
		let on = |s: &AppState, i: usize, taken: &[&str]| RendererSnapshot {
			id: i as u32 + 1,
			profile_id: s.profiles[i].id.clone(),
			profile_name: s.profiles[i].name(),
			live: Live {
				taken_keys: taken.iter().map(|k| (*k).into()).collect(),
				..Default::default()
			},
			..Default::default()
		};
		s.selected_profile = 0;
		keys::assign(&mut s.profiles[0], &hearts, &key("F7"));
		assert!(s.key_troubles().is_empty());
		// 移した時は、どこから外れたかを言う。
		s.listening = Some(stars.clone());
		s.heard(&key("f7"));
		assert_eq!(
			s.status_banner.as_deref(),
			Some("f7 に割り当てました。「ハート」からは外しました。")
		);
		// 舞台に2人いて、同じキー。
		keys::assign(&mut s.profiles[1], &hearts, &key("F7"));
		s.renderers = vec![on(&s, 0, &["f7"]), on(&s, 1, &[])];
		let other = s.profiles[1].name();
		assert_eq!(
			s.key_troubles(),
			[format!(
				"f7 は舞台にいる {other} にも割り当てられています。現在は {other} だけが反応します。"
			)]
		);
		s.renderers = vec![on(&s, 0, &["f7"])];
		assert!(s.key_troubles()[0].contains("Windows またはほかのアプリが使用中です"));
		s.renderers = vec![on(&s, 0, &[])];
		assert!(s.key_troubles().is_empty());
		s.settings.renderer_close_hotkey = "F7".into();
		assert!(s.key_troubles()[0].contains("ウィンドウを閉じるキーです"));
		// 手で書いた設定では、1つのキーが2つの物に付くことがある。
		let text = "title = \"a\"\navatar_path = \"a.vrm\"\n[[animator.bindings]]\naction_id = \"burst:hearts\"\nbinding = \"F7\"\n[[animator.bindings]]\naction_id = \"burst:stars\"\nbinding = \"f7\"\n[[animator.bindings]]\naction_id = \"burst:stars\"\nbinding = \"Hyper+Q\"\n";
		s.renderers.clear();
		s.settings.renderer_close_hotkey = "None".into();
		s.profiles[0] = AvatarProfile::parse(dir.path().join("c.toml"), text).unwrap();
		let told = s.key_troubles();
		assert!(
			told.len() == 2
				&& told[0].contains("（ハート・星）")
				&& told[0].contains("「ハート」だけ")
				&& told[1].contains("Hyper + Q を認識できません"),
			"{told:?}"
		);
	}

	#[test]
	fn a_close_key_with_a_typo_is_not_saved() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		for (typed, kept) in [("Escpae", "Escape"), ("Ctrl+Q", "Ctrl+Q"), ("Ctrl+", "Ctrl+Q")] {
			s.focus_field(FieldId::CloseHotkey);
			s.active_field.as_mut().unwrap().1 = Field::new(Editor::new(typed.to_string()).unwrap(), 1024);
			s.commit_active_field();
			assert_eq!(s.settings.renderer_close_hotkey, kept);
		}
	}

	#[test]
	fn the_stage_tells_which_app_moves_which_part() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.peers_file = dir.path().join("peers.json");
		let of = |part, from: &str| Source { part, from: from.into() };
		let sources = vec![
			of(Part::Body, "un-motion-core"),
			of(Part::Face, "vmc"),
			of(Part::Hands, "un-motion-core"),
			of(Part::Other, "x"),
		];
		let r = RendererSnapshot {
			id: 1,
			profile_id: s.profiles[0].id.clone(),
			live: Live {
				sources,
				..Default::default()
			},
			..Default::default()
		};
		assert_eq!(s.motion_sources(&r), ["体・手: U.N. Motion", "顔: ほかのアプリ（VMC）"]);
		s.apply(Action::TryDevices(1));
		assert!(matches!(
			s.pending_cmds.pop(),
			Some(BackendCmd::SendControl {
				id: 1,
				command: RendererCommand::TryInputDevices
			})
		));
		s.apply(Action::ResetPose(1));
		assert!(matches!(
			s.pending_cmds[..],
			[BackendCmd::SendControl {
				id: 1,
				command: RendererCommand::ResetPose
			}]
		));
	}

	#[test]
	fn a_steady_avatar_that_falls_is_called_back() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		let id = s.profiles[0].id.clone();
		for (uptime_secs, code, called) in [(5, Some(1), false), (600, Some(0), false), (600, Some(1), true), (600, None, true)] {
			s.pending_cmds.clear();
			s.renderers = vec![RendererSnapshot {
				id: 1,
				profile_id: id.clone(),
				uptime_secs,
				..Default::default()
			}];
			s.handle_backend_event(BackendEvent::RendererExited { id: 1, code });
			assert_eq!(
				s.pending_cmds.iter().any(|c| matches!(c, BackendCmd::LaunchRenderer { .. })),
				called,
				"{uptime_secs} {code:?}"
			);
		}
	}

	#[test]
	fn another_pc_is_followed_only_after_its_code_is_accepted() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.peers_file = dir.path().join("peers.json");
		let type_in = |s: &mut AppState, id, text: &str| {
			s.focus_field(id);
			let (_, field) = s.active_field.as_mut().unwrap();
			field.key(unuit_ui::Key::SelectAll, false);
			let _ = field.insert(text);
			s.commit_active_field();
		};
		s.apply(Action::MotionFrom(true));
		type_in(&mut s, FieldId::MotionHost, "192.0.2.10");
		s.apply(Action::JoinPc);
		assert!(s.profiles[0].motion_host().is_empty() && !s.peers_file.exists());
		assert!(!s.pending_cmds.iter().any(|cmd| matches!(cmd, BackendCmd::CheckLink { .. })));
		type_in(&mut s, FieldId::MotionCode, "abcd efgh jkmn");
		assert_eq!(s.field_value(FieldId::MotionCode), "ABCD-EFGH-JKMN");
		s.apply(Action::JoinPc);
		assert!(!s.profiles[0].dirty() && matches!(s.pending_cmds.last(), Some(BackendCmd::CheckLink { .. })));
		assert!(!format!("{:?}{:?}", s.pending_cmds, s.link).contains("ABCD"));

		let asked = vec![vec!["192.0.2.10:47447".to_string()]];
		s.handle_backend_event(BackendEvent::LinkChecked {
			asked: asked.clone(),
			answer: Err(Step::Refused),
		});
		assert_eq!(
			(s.link().unwrap().step, s.profiles[0].motion_host()),
			(Step::Refused, String::new())
		);

		s.apply(Action::JoinPc);
		type_in(&mut s, FieldId::MotionCode, "0000-1111-2222");
		s.handle_backend_event(BackendEvent::LinkChecked {
			asked: asked.clone(),
			answer: Ok(asked[0].clone()),
		});
		assert!(s.profiles[0].motion_host().is_empty(), "an answer for an older code must not count");

		s.apply(Action::JoinPc);
		s.handle_backend_event(BackendEvent::LinkChecked {
			asked: asked.clone(),
			answer: Ok(asked[0].clone()),
		});
		assert_eq!(s.profiles[0].motion_host(), asked[0][0]);
		assert_eq!(Peers::load(&s.peers_file).unwrap(), s.peers);
		assert_eq!(s.field_value(FieldId::MotionCode), "0000-1111-2222");
		assert!(s.save_profile(0, false));
		let saved = std::fs::read_to_string(dir.path().join("a.toml")).unwrap();
		assert!(!saved.contains("0000-1111") && !s.logs.iter().any(|l| l.text.contains("0000-1111")));

		s.apply(Action::MotionFrom(false));
		assert!(s.link().is_none() && s.profiles[0].motion_host().is_empty());
	}

	#[test]
	fn a_pc_that_moved_is_joined_again_with_the_code_kept_for_its_name() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		let code = Code::parse("ABCD-EFGH-JKMN").unwrap();
		s.peers.keep(Peer {
			name: "STUDIO".into(),
			address: "192.0.2.10:47447".into(),
			more: Vec::new(),
			code: code.clone(),
		});
		s.apply(Action::MotionFrom(true));
		s.apply(Action::FindPcs);
		assert!(matches!(s.pending_cmds.last(), Some(BackendCmd::FindPcs)));
		let sender = |name: &str, at: &str| un_avatar_zenoh::lan::Found {
			name: Some(name.into()),
			addresses: vec![at.parse().unwrap()],
		};
		// 入力が2つの U.N. Motion は、同じ名前で2つ見つかる。
		let found = crate::link::gather(vec![
			sender("LAPTOP", "192.0.2.5:47447"),
			sender("STUDIO", "192.0.2.99:47448"),
			sender("STUDIO", "192.0.2.99:47447"),
		]);
		assert_eq!(found.len(), 2);
		s.handle_backend_event(BackendEvent::PcsFound(Some(found)));
		s.pending_cmds.clear();
		s.apply(Action::PickPc(0));
		assert!(s.pending_cmds.is_empty() && s.field_value(FieldId::MotionCode).is_empty());
		s.apply(Action::PickPc(1));
		assert!(
			matches!(&s.pending_cmds[..], [BackendCmd::CheckLink { senders, code: sent }] if senders.concat() == ["192.0.2.99:47447", "192.0.2.99:47448"] && *sent == code)
		);
		s.peers_file = dir.path().join("peers.json");
		let senders = s.link().unwrap().senders;
		s.handle_backend_event(BackendEvent::LinkChecked {
			asked: senders.clone(),
			answer: Ok(senders.concat()),
		});
		let kept = Peers::load(&s.peers_file).unwrap();
		assert_eq!(
			(s.profiles[0].motion_host(), &kept.at("192.0.2.99:47447").unwrap().more),
			(senders[0][0].clone(), &senders[1])
		);
	}

	#[test]
	fn a_wrong_address_is_never_written() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = on_disk(dir.path());
		s.focus_field(FieldId::VmcAddress);
		let (_, field) = s.active_field.as_mut().unwrap();
		field.key(unuit_ui::Key::SelectAll, false);
		let _ = field.insert("ここ");
		s.commit_active_field();
		assert_eq!(s.profiles[0].vmc_address(), "0.0.0.0:39539");
		assert!(!s.profiles[0].dirty() && s.status_banner.is_some());
	}
}
