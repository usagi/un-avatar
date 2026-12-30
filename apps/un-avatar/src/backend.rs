//! Pure-Rust background worker managing `un-avatar-renderer.exe` processes,
//! UNLink runtime status/control bus (`zenoh-json-v1`), CPAL microphone enumeration,
//! log export, folder reveal, and bundled UNPackageManager launching (zero `unsafe`).

use crate::knobs::Group;
use crate::picture::Picture;
use crate::stage::{Dial, Live, Prop, PropChoices, Shot, Source, SwayPart, choosable_faces};
use crate::wardrobe::{self, Look};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, Ordering},
	mpsc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use un_avatar_zenoh::{
	lan::{self, Code, Trouble},
	peers,
};
use winit::event_loop::EventLoopProxy;

use crate::link::{Pc, Step};

#[derive(Debug)]
pub enum AppEvent {
	Backend(BackendEvent),
	TrayShow,
	TrayStopAll,
	TrayQuit,
	/// UNPM が、更新のために終わるよう頼んできた。
	UpdateQuit,
}

#[derive(Clone, Debug)]
pub enum BackendEvent {
	FitApplied {
		id: u32,
		ticket: u64,
		ok: bool,
	},
	RendererUpdate(RendererSnapshot),
	RendererExited {
		id: u32,
		code: Option<i32>,
	},
	Log {
		level: String,
		text: String,
	},
	Toast(String),
	Notice(Notice),
	MicList(Vec<String>),
	UnpmResult(String),
	/// `owner` のモデルを替える。無ければ、新しいアバター。
	ModelFilePicked {
		path: String,
		owner: Option<String>,
	},
	PackagesPicked(Vec<PathBuf>),
	/// 衣装のファイル。選んだ時のアバターの ID と一緒に返す。
	OutfitsPicked(String, Vec<PathBuf>),
	/// ポーズやダンスのファイル。選んだ時のアバターの ID と一緒に返す。
	MotionsPicked(String, Vec<PathBuf>),
	SignPicked(String, Option<(String, bool, bool)>),
	MissingDecoder(String),
	DecoderReady,
	/// 着付け係の返事。何番目の頼みの分か。
	Dress {
		turn: u64,
		done: crate::dresser::Done,
	},
	/// 舞台に立つ1人の、いまの姿が届いた。
	Picture {
		id: u32,
		slot: PictureSlot,
	},
	Looks {
		profile_id: String,
		looks: Vec<Look>,
	},
	About {
		profile_id: String,
		about: Box<wardrobe::About>,
	},
	/// LAN で待っている相手。探せなければ `None`。
	PcsFound(Option<Vec<Pc>>),
	/// つなごうとした送り手と、使う住所か、つながらない理由。
	LinkChecked {
		asked: Vec<Vec<String>>,
		answer: Result<Vec<String>, Step>,
	},
	/// 割り当てを待つ間に、MIDI の音が届いた。チャンネル（1〜16）と、音の番号。
	MidiNote(u8, u8),
}

/// 届いた絵の置き場。窓が忙しい間は、新しい1枚で上書きする。
pub type PictureSlot = Arc<Mutex<Option<Picture>>>;

/// 窓の言葉で伝える知らせ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
	RendererMissing,
	ProfileMissing,
	LaunchFailed,
	ControlFailed,
	MidiFailed,
	MotionMissing,
	MotionOpened,
	LogsSaved,
}

#[derive(Clone, Debug, Default)]
pub struct RendererSnapshot {
	pub id: u32,
	pub profile_id: String,
	pub profile_name: String,
	pub fps: Option<f32>,
	pub cpu_ms: Option<f32>,
	pub gpu_ms: Option<f32>,
	pub ram_mb: Option<u64>,
	pub scene_state: String,
	pub spout_enabled: bool,
	/// OBS へ出す設定なのに、送れていない。
	pub spout_failing: bool,
	pub devices_paused: Option<bool>,
	pub tray_failures: u64,
	pub spout_sent: bool,
	pub camera_locked: bool,
	pub surface_size: Option<(u32, u32)>,
	pub uptime_secs: u64,
	pub live: Live,
}

#[derive(Debug)]
pub enum BackendCmd {
	/// 舞台を見ている間だけ、いまの姿を送ってもらう。値は絵の最大の幅と高さ。
	/// 絵の大きさの上限と、間隔（ミリ秒）。
	WatchStage(Option<(u32, u32, u32)>),
	OpenMotion,
	LaunchRenderer {
		profile_id: String,
		profile_name: String,
		manifest_path: PathBuf,
		close_hotkey: String,
	},
	StopRenderer(u32),
	StopAll,
	SendControl {
		id: u32,
		command: RendererCommand,
	},
	/// 設定の変更をすぐ伝える。同じ `group` の古い分がまだ送られていなければ、置き換える。
	Apply {
		id: u32,
		group: Group,
		command: serde_json::Value,
	},
	/// MIDI の音を窓で受け取る。割り当てる間だけ使う。
	ListenMidi(bool),
	RefreshMics,
	/// LAN で待っている相手を探す。Windows が通信の許可を求めることがある。
	FindPcs,
	CheckLink {
		senders: Vec<Vec<String>>,
		code: Code,
	},
	/// 衣装の絵を読む。アバターの ID と、モデルの場所。
	ReadLooks(Vec<(String, wardrobe::Source)>),
	/// 利用条件と通知簿を読む。アバターの ID と、モデルの場所。
	ReadAbout(Vec<(String, PathBuf)>),
	/// 舞台で見た衣装の姿を残す。
	KeepLook {
		model: PathBuf,
		look: Look,
	},
	OpenUnpm {
		check_only: bool,
	},
	OpenPath(PathBuf),
	ExportLogs {
		lines: Vec<String>,
	},
	BrowseModelFile {
		initial_dir: Option<PathBuf>,
		owner: Option<String>,
	},
	/// `.unitypackage` を選んでもらう。
	BrowsePackages,
	/// 衣装ごとに書き出した VRM を選んでもらう。
	BrowseOutfits {
		profile_id: String,
		initial_dir: Option<PathBuf>,
	},
	/// ポーズやダンスの `.vrma` を選んでもらう。
	BrowseSign {
		owner: String,
		prompt: String,
		progress: String,
	},
	BrowseMotions {
		profile_id: String,
		initial_dir: Option<PathBuf>,
	},
	Dress(u64, crate::dresser::Job, Arc<un_avatar_io_unity::pace::Pace>),
	Shutdown {
		stop_renderers: bool,
	},
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum RendererCommand {
	Shutdown,
	ResetCamera,
	ShakeDynamics,
	ResetPose,
	Activate,
	SetPreview {
		max_width: u32,
		max_height: u32,
		interval_ms: u32,
	},
	SetCameraShot {
		shot: Shot,
	},
	RefreshFit {
		set_id: String,
		model: String,
		ticket: u64,
	},
	SetWardrobe {
		set_id: String,
	},
	SetProp {
		id: String,
		on: bool,
	},
	SetDial {
		id: String,
		value: f32,
	},
	SetExpressionOverride {
		name: String,
		weight: f32,
	},
	ClearExpressionOverrides,
	/// ポーズや短い動き。`None` なら止める。
	PlayMotion {
		id: Option<String>,
	},
	ReloadLipSync,
	/// 本物の入力には触らず、手元の機器を使う様子を見せる。
	TryInputDevices,
	SetCameraLock {
		locked: bool,
	},
}

impl RendererCommand {
	pub fn json(&self) -> serde_json::Value {
		serde_json::to_value(self).expect("commands are plain data")
	}
}

/// 1人のレンダラーへの送り口。頼んだ順に送り、間に合わない分は新しい値だけにする。
struct ControlQueue(mpsc::Sender<(Option<Group>, serde_json::Value)>);

impl ControlQueue {
	fn start(session: un_link_session::Session, bus_key: String, id: u32, proxy: EventLoopProxy<AppEvent>) -> Self {
		let (tx, rx) = mpsc::channel::<(Option<Group>, serde_json::Value)>();
		let _ = std::thread::Builder::new().name("un-avatar-control".into()).spawn(move || {
			while let Ok(first) = rx.recv() {
				let mut waiting = vec![first];
				while let Ok(next) = rx.try_recv() {
					keep_latest(&mut waiting, next);
				}
				for (group, command) in waiting {
					let name = command["command"].as_str().unwrap_or_default().to_string();
					let ticket = command["ticket"].as_u64().filter(|_| name == "refresh_fit");
					let result = send_control_bus(&session, &bus_key, command);
					if let Some(ticket) = ticket {
						emit(
							&proxy,
							BackendEvent::FitApplied {
								id,
								ticket,
								ok: result.is_ok(),
							},
						);
					}
					match result {
						Ok(()) if group.is_some() => {}
						Ok(()) => emit(
							&proxy,
							BackendEvent::Log {
								level: "INFO".into(),
								text: format!("[R#{id}] {name}"),
							},
						),
						Err(error) => {
							emit(
								&proxy,
								BackendEvent::Log {
									level: "WARN".into(),
									text: format!("[R#{id}] {name}: {error}"),
								},
							);
							emit(&proxy, BackendEvent::Notice(Notice::ControlFailed));
						}
					}
				}
			}
		});
		Self(tx)
	}

	fn send(&self, group: Option<Group>, command: serde_json::Value) {
		let _ = self.0.send((group, command));
	}
}

/// つまみを動かす間に溜まった分は、最後の値だけ送ればよい。
fn keep_latest(waiting: &mut Vec<(Option<Group>, serde_json::Value)>, next: (Option<Group>, serde_json::Value)) {
	if next.0.is_some() {
		// ダイヤルは1つずつ送る。別のダイヤルの値は残す。
		waiting.retain(|(group, command)| *group != next.0 || command["id"] != next.1["id"]);
	}
	waiting.push(next);
}

#[derive(Serialize)]
struct BusControlRequest {
	request_id: String,
	command: serde_json::Value,
}

#[derive(Deserialize)]
struct BusControlResponse {
	request_id: String,
	ok: bool,
	#[serde(default)]
	error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawTelemetry {
	#[serde(default)]
	outfit_failures: u32,
	#[serde(default)]
	scene_state: String,
	#[serde(default)]
	uptime_secs: u64,
	#[serde(default)]
	fps: Option<f32>,
	#[serde(default)]
	cpu_ms: Option<f32>,
	#[serde(default)]
	gpu_ms: Option<f32>,
	#[serde(default)]
	ram_mb: Option<u64>,
	#[serde(default)]
	surface_width: Option<u32>,
	#[serde(default)]
	surface_height: Option<u32>,
	#[serde(default)]
	spout_enabled: bool,
	#[serde(default)]
	camera_locked: bool,
	#[serde(default)]
	spout_available: bool,
	#[serde(default)]
	spout_consecutive_failures: u32,
	#[serde(default)]
	spout_frames_sent: u64,
	#[serde(default)]
	devices_paused: Option<bool>,
	#[serde(default)]
	tray_failures: u64,
	#[serde(default)]
	expression_presets: Vec<String>,
	#[serde(default)]
	made_faces: Vec<String>,
	#[serde(default)]
	playing_motion: Option<String>,
	#[serde(default)]
	failed_motions: Vec<String>,
	#[serde(default)]
	active_wardrobe_set: Option<String>,
	#[serde(default)]
	base_wardrobe_set: Option<String>,
	#[serde(default)]
	wardrobe_actions: Vec<RawOutfit>,
	#[serde(default)]
	props: RawProps,
	#[serde(default)]
	prop_choices: PropChoices,
	#[serde(default)]
	chosen_face: Option<String>,
	#[serde(default)]
	hand_signs: RawSigns,
	#[serde(default)]
	motion_signs_arriving: bool,
	#[serde(default)]
	motion_sources: Vec<Source>,
	#[serde(default)]
	hotkeys_taken: Vec<String>,
	#[serde(default)]
	motion_arrived_frames: u64,
	#[serde(default)]
	camera: Option<RawCamera>,
	#[serde(default)]
	dynamics_response_categories: Vec<RawSway>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawSigns {
	available: bool,
	enabled: bool,
	hands: [u8; 2],
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawSway {
	category: String,
	visual_target_group_count: usize,
	joint_count: usize,
	max_gravity_power: f32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawProps {
	items: Vec<Prop>,
	dials: Vec<Dial>,
	outdated_dials: Vec<String>,
	unsupported: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawOutfit {
	#[serde(default)]
	label: String,
	#[serde(default)]
	set_id: String,
}

#[derive(Clone, Debug, Deserialize)]
struct RawCamera {
	target: [f32; 3],
	longitude_deg: f32,
	latitude_deg: f32,
	radius: f32,
	diagonal_fov_deg: f32,
}

impl RawTelemetry {
	fn live(&self) -> Live {
		let mut outfits: Vec<(String, String)> = Vec::new();
		for outfit in &self.wardrobe_actions {
			if outfits.iter().all(|(id, _)| *id != outfit.set_id) {
				let name = if outfit.label.is_empty() { &outfit.set_id } else { &outfit.label };
				outfits.push((outfit.set_id.clone(), name.clone()));
			}
		}
		// 着せ替えがあるなら、元の姿へ戻る道も要る。
		let base = self.base_wardrobe_set.clone().unwrap_or_default();
		if !outfits.is_empty() && outfits.iter().all(|(id, _)| *id != base) {
			outfits.insert(0, (base, String::new()));
		}
		Live {
			// 作者が仕上げた顔があれば、それを選ばせる。形の名前には、顔の部品が混ざる。
			faces: if self.made_faces.is_empty() {
				choosable_faces(&self.expression_presets)
			} else {
				self.made_faces.clone()
			},
			outfits,
			outfit: self.active_wardrobe_set.clone(),
			outfit_base: self.base_wardrobe_set.clone().unwrap_or_default(),
			outfit_failures: self.outfit_failures,
			props: self.props.items.clone(),
			dials: self.props.dials.clone(),
			dials_outdated: self.props.outdated_dials.len(),
			face: self.chosen_face.clone(),
			prop_choices: self.prop_choices.clone(),
			props_left_out: self.props.unsupported.len(),
			signs: self.hand_signs.available.then_some(self.hand_signs.hands),
			signs_on: self.hand_signs.enabled,
			playing: self.playing_motion.clone(),
			broken_motions: self.failed_motions.clone(),
			motion_signs: self.motion_signs_arriving,
			sources: self.motion_sources.clone(),
			taken_keys: self.hotkeys_taken.clone(),
			motion_frames: self.motion_arrived_frames,
			sway: self
				.dynamics_response_categories
				.iter()
				.filter(|c| c.visual_target_group_count > 0)
				.map(|c| SwayPart {
					id: c.category.clone(),
					joints: c.joint_count,
					weighted: c.max_gravity_power > 0.,
				})
				.collect(),
			camera: self.camera.as_ref().map(|c| {
				let [x, y, z] = c.target;
				[x, y, z, c.longitude_deg, c.latitude_deg, c.radius, c.diagonal_fov_deg]
			}),
		}
	}
}

struct ManagedChild {
	id: u32,
	profile_id: String,
	profile_name: String,
	bus_key: String,
	child: Child,
	control: Option<ControlQueue>,
	stop: Arc<AtomicBool>,
	telemetry: Arc<Mutex<Option<RawTelemetry>>>,
	spout_enabled: bool,
	camera_locked: bool,
	started_at: Instant,
}

/// 返す取っ手は、終える時に待つために使う。待たずに終えると、アバターが動いたまま残る。
pub fn spawn_backend(proxy: EventLoopProxy<AppEvent>) -> (mpsc::Sender<BackendCmd>, std::thread::JoinHandle<()>) {
	let (tx, rx) = mpsc::channel::<BackendCmd>();
	let worker = std::thread::Builder::new()
		.name("un-avatar-backend".into())
		.spawn(move || run_backend(rx, proxy))
		.expect("spawn backend thread");
	(tx, worker)
}

pub(crate) fn find_renderer_exe() -> Option<PathBuf> {
	let exe_name = if cfg!(windows) {
		"un-avatar-renderer.exe"
	} else {
		"un-avatar-renderer"
	};
	if let Ok(cur) = std::env::current_exe() {
		if let Some(dir) = cur.parent() {
			for p in [dir.join(exe_name), dir.join("runtimes").join(exe_name)] {
				if p.is_file() {
					return Some(p);
				}
			}
		}
	}
	let cwd = std::env::current_dir().unwrap_or_default();
	let candidates = [
		cwd.join("target/review/release").join(exe_name),
		cwd.join("target/review/debug").join(exe_name),
		cwd.join("target/release").join(exe_name),
		cwd.join("target/debug").join(exe_name),
	];
	candidates.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
fn valid_sign(path: &Path) -> bool {
	un_avatar_sign::load(path, false, 100).is_ok()
}

#[test]
fn wardrobe_sign_rejects_invalid_or_fully_transparent_images() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("sign.png");
	std::fs::write(&path, b"not a PNG").unwrap();
	assert!(!valid_sign(&path));
	let mut img = image::RgbaImage::new(20, 10);
	img.save(&path).unwrap();
	assert!(!valid_sign(&path));
	img.put_pixel(2, 3, image::Rgba([255, 180, 60, 255]));
	img.save(&path).unwrap();
	assert!(valid_sign(&path));
}

fn find_spout_dir(renderer_exe: &Path) -> Option<PathBuf> {
	if let Some(dir) = renderer_exe.parent() {
		if dir.join("Spout.dll").is_file() {
			return Some(dir.to_path_buf());
		}
	}
	let cwd = std::env::current_dir().unwrap_or_default();
	[
		cwd.join("target/review/release"),
		cwd.join("target/review/debug"),
		cwd.join("target/spout2"),
		cwd.join("target/release"),
		cwd.join("target/debug"),
	]
	.into_iter()
	.find(|d| d.join("Spout.dll").is_file())
}

fn session_id() -> String {
	let pid = std::process::id();
	let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
	format!("{pid}-{ms}")
}

/// レンダラーと話す口。この PC の外からは届かない。返すのは、口と、レンダラーに教える場所。
fn open_zenoh_session(slot: &mut Option<(un_link_session::Session, String)>) -> Result<(un_link_session::Session, String), String> {
	if let Some(open) = slot.as_ref() {
		return Ok(open.clone());
	}
	let place = format!("USAGI.NETWORK.un-avatar.{}", session_id());
	let session = un_avatar_zenoh::open_window(&place).map_err(|e| format!("open zenoh bus: {e}"))?;
	*slot = Some((session.clone(), place.clone()));
	Ok((session, place))
}

fn send_control_bus(session: &un_link_session::Session, base_key: &str, command: serde_json::Value) -> Result<(), String> {
	use un_link_session::Wait as _;
	let req_id = format!(
		"{}-{}",
		std::process::id(),
		SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
	);
	let request = BusControlRequest {
		request_id: req_id.clone(),
		command,
	};
	let response_key = format!("{base_key}/control/response/{req_id}");
	let control_key = format!("{base_key}/control");
	let is_fit = request.command["command"] == "refresh_fit";
	let is_shutdown = request.command["command"] == "shutdown";

	let resp_sub = if !is_shutdown {
		Some(
			session
				.declare_subscriber(&response_key)
				.wait()
				.map_err(|e| format!("subscribe response: {e}"))?,
		)
	} else {
		None
	};

	let publisher = session
		.declare_publisher(&control_key)
		.wait()
		.map_err(|e| format!("declare control publisher: {e}"))?;
	let deadline = Instant::now() + Duration::from_secs(6);
	while Instant::now() < deadline {
		if publisher
			.matching_status()
			.wait()
			.map_err(|e| format!("matching status: {e}"))?
			.matching()
		{
			break;
		}
		std::thread::sleep(Duration::from_millis(25));
	}
	let payload = serde_json::to_string(&request).map_err(|e| format!("encode request: {e}"))?;
	publisher.put(payload).wait().map_err(|e| format!("publish control: {e}"))?;

	if let Some(sub) = resp_sub {
		if let Some(sample) = sub
			.recv_timeout(Duration::from_secs(5))
			.map_err(|e| format!("recv response: {e}"))?
		{
			let resp: BusControlResponse =
				serde_json::from_slice(&sample.payload().to_bytes()).map_err(|e| format!("parse response: {e}"))?;
			if is_fit && resp.request_id != req_id {
				return Err("wrong fitting response".into());
			}
			if resp.request_id == req_id && !resp.ok {
				return Err(resp.error.unwrap_or_else(|| "renderer rejected command".into()));
			}
		} else if is_fit {
			return Err("fitting acknowledgement timed out".into());
		}
	}
	Ok(())
}

fn spawn_status_subscriber(
	session: un_link_session::Session,
	base_key: String,
	stop: Arc<AtomicBool>,
	slot: Arc<Mutex<Option<RawTelemetry>>>,
) {
	use un_link_session::Wait as _;
	let _ = std::thread::Builder::new().name("un-avatar-status-sub".into()).spawn(move || {
		let status_key = format!("{base_key}/status");
		let Ok(sub) = session.declare_subscriber(&status_key).wait() else {
			return;
		};
		while !stop.load(Ordering::Acquire) {
			match sub.recv_timeout(Duration::from_millis(250)) {
				Ok(Some(sample)) => {
					if let Ok(t) = serde_json::from_slice::<RawTelemetry>(&sample.payload().to_bytes()) {
						if let Ok(mut guard) = slot.lock() {
							*guard = Some(t);
						}
					}
				}
				Ok(None) => {}
				Err(_) => return,
			}
		}
	});
}

/// 見るのをやめると、数秒でレンダラーの側が止まる。それより短い間隔で頼み直す。
const PREVIEW_RENEW: Duration = Duration::from_millis(1_500);

fn spawn_picture_subscriber(
	session: un_link_session::Session,
	base_key: String,
	id: u32,
	stop: Arc<AtomicBool>,
	proxy: EventLoopProxy<AppEvent>,
) {
	use un_link_session::Wait as _;
	let _ = std::thread::Builder::new().name("un-avatar-picture-sub".into()).spawn(move || {
		let Ok(sub) = session.declare_subscriber(format!("{base_key}/preview")).wait() else {
			return;
		};
		let slot = PictureSlot::default();
		while !stop.load(Ordering::Acquire) {
			match sub.recv_timeout(Duration::from_millis(250)) {
				Ok(Some(sample)) => {
					let Some(picture) = Picture::decode(&sample.payload().to_bytes()) else {
						continue;
					};
					// 前の1枚がまだ取られていなければ、知らせは出したままになっている。
					let waiting = slot.lock().is_ok_and(|mut slot| slot.replace(picture).is_some());
					if !waiting {
						emit(
							&proxy,
							BackendEvent::Picture {
								id,
								slot: Arc::clone(&slot),
							},
						);
					}
				}
				Ok(None) => {}
				Err(_) => return,
			}
		}
	});
}

fn find_motion_exe() -> Option<PathBuf> {
	let name = if cfg!(windows) { "un-motion.exe" } else { "un-motion" };
	let mut places = Vec::new();
	if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
		places.push(dir);
	}
	if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
		places.extend(
			std::fs::read_dir(local.join("UNPM"))
				.into_iter()
				.flatten()
				.flatten()
				.map(|entry| entry.path()),
		);
	}
	if let Some(home) = std::env::var_os("USERPROFILE")
		.or_else(|| std::env::var_os("HOME"))
		.map(PathBuf::from)
	{
		for sub in ["target/review/release", "target/release"] {
			places.push(home.join("projects/un-motion").join(sub));
		}
	}
	places.into_iter().map(|dir| dir.join(name)).find(|path| path.is_file())
}

/// 端末の窓を開かずに、別のプログラムを始める。
fn quiet_command(path: &Path) -> Command {
	#[allow(unused_mut)]
	let mut command = Command::new(path);
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
	}
	command
}

fn emit(proxy: &EventLoopProxy<AppEvent>, ev: BackendEvent) {
	let _ = proxy.send_event(AppEvent::Backend(ev));
}

fn run_backend(rx: mpsc::Receiver<BackendCmd>, proxy: EventLoopProxy<AppEvent>) {
	let sess_id = session_id();
	let mut next_id = 1u32;
	let mut children: HashMap<u32, ManagedChild> = HashMap::new();
	let mut zenoh_slot: Option<(un_link_session::Session, String)> = None;
	let mut last_tick = Instant::now();
	let mut shown_signs = HashMap::new();
	let mut dresser = None;
	let mut watching: Option<(u32, u32, u32)> = None;
	let mut last_renew: HashMap<u32, Instant> = HashMap::new();
	// 持っている間だけ、MIDI を受け取る。
	let mut _midi = None;
	let mut stopping: Vec<std::thread::JoinHandle<()>> = Vec::new();

	loop {
		match rx.recv_timeout(Duration::from_millis(250)) {
			Ok(BackendCmd::ListenMidi(on)) => {
				_midi = on.then(|| crate::midi::listen(proxy.clone()));
			}
			Ok(BackendCmd::LaunchRenderer {
				profile_id,
				profile_name,
				manifest_path,
				close_hotkey,
			}) => {
				// 舞台に出る前に、もう一度呼ばれた。
				if children.values().any(|c| c.profile_id == profile_id) {
					continue;
				}
				let Some(exe) = find_renderer_exe() else {
					emit(&proxy, BackendEvent::Notice(Notice::RendererMissing));
					emit(
						&proxy,
						BackendEvent::Log {
							level: "ERROR".into(),
							text: "Cannot locate un-avatar-renderer.exe".into(),
						},
					);
					continue;
				};
				if !manifest_path.is_file() {
					emit(&proxy, BackendEvent::Notice(Notice::ProfileMissing));
					continue;
				}
				let id = next_id;
				next_id += 1;
				let bus_key = format!("un-avatar/runtime/{sess_id}/renderer/{id}");
				let mut cmd = Command::new(&exe);
				cmd.arg("--manifest")
					.arg(&manifest_path)
					.arg("--runtime-bus-key")
					.arg(&bus_key)
					.arg("--close-hotkey")
					.arg(&close_hotkey)
					.stdout(Stdio::piped())
					.stderr(Stdio::piped());
				if let Some(dir) = find_spout_dir(&exe) {
					cmd.current_dir(&dir);
					let old_path = std::env::var_os("PATH").unwrap_or_default();
					let mut paths = vec![dir];
					paths.extend(std::env::split_paths(&old_path));
					if let Ok(joined) = std::env::join_paths(paths) {
						cmd.env("PATH", joined);
					}
				} else if let Some(parent) = exe.parent() {
					cmd.current_dir(parent);
				}
				#[cfg(windows)]
				{
					use std::os::windows::process::CommandExt;
					cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
				}

				let bus = open_zenoh_session(&mut zenoh_slot);
				if let Ok((_, place)) = &bus {
					cmd.env(un_avatar_zenoh::WINDOW_BUS_ENV, place);
				}
				match cmd.spawn() {
					Ok(mut child) => {
						let pid = child.id();
						emit(
							&proxy,
							BackendEvent::Log {
								level: "INFO".into(),
								text: format!("Spawned renderer #{id} ({profile_name}) pid={pid} key={bus_key}"),
							},
						);
						if let Some(stderr) = child.stderr.take() {
							let p_err = proxy.clone();
							let _ = std::thread::spawn(move || {
								for line in BufReader::new(stderr).lines().map_while(Result::ok) {
									let level = if line.contains("ERROR") || line.contains("panic") || line.contains("failed") {
										"ERROR"
									} else if line.contains("WARN") || line.contains("warn") {
										"WARN"
									} else {
										"INFO"
									};
									emit(
										&p_err,
										BackendEvent::Log {
											level: level.into(),
											text: format!("[R#{id}] {line}"),
										},
									);
								}
							});
						}
						if let Some(stdout) = child.stdout.take() {
							let p_out = proxy.clone();
							let _ = std::thread::spawn(move || {
								for line in BufReader::new(stdout).lines().map_while(Result::ok) {
									emit(
										&p_out,
										BackendEvent::Log {
											level: "INFO".into(),
											text: format!("[R#{id}] {line}"),
										},
									);
								}
							});
						}
						let stop = Arc::new(AtomicBool::new(false));
						let telemetry = Arc::new(Mutex::new(None));
						let mut control = None;
						match bus {
							Ok((session, _)) => {
								control = Some(ControlQueue::start(session.clone(), bus_key.clone(), id, proxy.clone()));
								spawn_picture_subscriber(session.clone(), bus_key.clone(), id, Arc::clone(&stop), proxy.clone());
								spawn_status_subscriber(session, bus_key.clone(), Arc::clone(&stop), Arc::clone(&telemetry));
							}
							Err(err) => {
								emit(
									&proxy,
									BackendEvent::Log {
										level: "WARN".into(),
										text: format!("UNLink session unavailable: {err}"),
									},
								);
							}
						}
						let snap = RendererSnapshot {
							id,
							profile_id: profile_id.clone(),
							profile_name: profile_name.clone(),
							fps: None,
							cpu_ms: None,
							gpu_ms: None,
							ram_mb: None,
							scene_state: "starting".into(),
							spout_enabled: false,
							spout_failing: false,
							devices_paused: None,
							tray_failures: 0,
							spout_sent: false,
							camera_locked: false,
							surface_size: None,
							uptime_secs: 0,
							live: Live::default(),
						};
						emit(&proxy, BackendEvent::RendererUpdate(snap));
						children.insert(
							id,
							ManagedChild {
								id,
								profile_id,
								profile_name,
								bus_key,
								child,
								control,
								stop,
								telemetry,
								spout_enabled: false,
								camera_locked: false,
								started_at: Instant::now(),
							},
						);
					}
					Err(err) => {
						emit(&proxy, BackendEvent::Notice(Notice::LaunchFailed));
						emit(
							&proxy,
							BackendEvent::Log {
								level: "ERROR".into(),
								text: format!("Spawn renderer failed: {err}"),
							},
						);
					}
				}
			}
			Ok(BackendCmd::StopRenderer(id)) => {
				if let Some(mc) = children.remove(&id) {
					stopping.push(stop_aside(
						id,
						mc,
						zenoh_slot.as_ref().map(|(session, _)| session.clone()),
						proxy.clone(),
					));
				}
			}
			Ok(BackendCmd::StopAll) => {
				for (id, mc) in children.drain() {
					stopping.push(stop_aside(
						id,
						mc,
						zenoh_slot.as_ref().map(|(session, _)| session.clone()),
						proxy.clone(),
					));
				}
			}
			Ok(BackendCmd::SendControl { id, command }) => {
				if let Some(control) = children.get(&id).and_then(|mc| mc.control.as_ref()) {
					control.send(None, command.json());
				} else if let RendererCommand::RefreshFit { ticket, .. } = command {
					emit(&proxy, BackendEvent::FitApplied { id, ticket, ok: false });
				}
			}
			Ok(BackendCmd::Apply { id, group, command }) => {
				if let Some(control) = children.get(&id).and_then(|mc| mc.control.as_ref()) {
					control.send(Some(group), command);
				}
			}
			Ok(BackendCmd::WatchStage(size)) => {
				watching = size;
				last_renew.clear();
			}
			Ok(BackendCmd::OpenMotion) => {
				let notice = match find_motion_exe().map(|exe| quiet_command(&exe).spawn()) {
					Some(Ok(_)) => Notice::MotionOpened,
					Some(Err(_)) => Notice::LaunchFailed,
					None => Notice::MotionMissing,
				};
				emit(&proxy, BackendEvent::Notice(notice));
			}
			Ok(BackendCmd::FindPcs) => {
				let p_find = proxy.clone();
				std::thread::spawn(move || {
					let found = lan::find(Duration::from_secs(3));
					if let Err(error) = &found {
						emit(
							&p_find,
							BackendEvent::Log {
								level: "WARN".into(),
								text: format!("Looking for PCs: {error}"),
							},
						);
					}
					emit(&p_find, BackendEvent::PcsFound(found.ok().map(crate::link::gather)));
				});
			}
			Ok(BackendCmd::CheckLink { senders, code }) => {
				let p_link = proxy.clone();
				std::thread::spawn(move || {
					let answer = peers::check(&senders, &code, Duration::from_secs(2)).map_err(|trouble| match trouble {
						Trouble::Refused => Step::Refused,
						Trouble::Moved => Step::Moved,
						Trouble::NoAnswer => Step::NoAnswer,
						Trouble::Other(error) => {
							emit(
								&p_link,
								BackendEvent::Log {
									level: "WARN".into(),
									text: format!("Joining {senders:?}: {error}"),
								},
							);
							Step::NoAnswer
						}
					});
					emit(&p_link, BackendEvent::LinkChecked { asked: senders, answer });
				});
			}
			Ok(BackendCmd::RefreshMics) => {
				let p_mic = proxy.clone();
				std::thread::spawn(move || {
					let mics = enumerate_microphones();
					emit(&p_mic, BackendEvent::MicList(mics));
				});
			}
			Ok(BackendCmd::ReadLooks(models)) => {
				let p_looks = proxy.clone();
				std::thread::spawn(move || {
					let home = wardrobe::home();
					for (profile_id, source) in models {
						match wardrobe::read_all(&source, home.as_deref()) {
							Ok(looks) => emit(&p_looks, BackendEvent::Looks { profile_id, looks }),
							Err(text) => emit(
								&p_looks,
								BackendEvent::Log {
									level: "WARN".into(),
									text: format!("Outfit pictures: {text}"),
								},
							),
						}
					}
				});
			}
			Ok(BackendCmd::ReadAbout(models)) => {
				let p_about = proxy.clone();
				std::thread::spawn(move || {
					for (profile_id, model) in models {
						let about = wardrobe::read_about(&model).unwrap_or_else(|text| {
							emit(
								&p_about,
								BackendEvent::Log {
									level: "WARN".into(),
									text: format!("About the model: {text}"),
								},
							);
							Default::default()
						});
						emit(
							&p_about,
							BackendEvent::About {
								profile_id,
								about: Box::new(about),
							},
						);
					}
				});
			}
			Ok(BackendCmd::KeepLook { model, look }) => {
				let p_look = proxy.clone();
				std::thread::spawn(move || {
					if let Some(Err(text)) = wardrobe::home().map(|home| wardrobe::keep(&model, &home, &look)) {
						emit(
							&p_look,
							BackendEvent::Log {
								level: "WARN".into(),
								text,
							},
						);
					}
				});
			}
			Ok(BackendCmd::OpenUnpm { check_only }) => {
				let p_unpm = proxy.clone();
				std::thread::spawn(move || {
					let result = launch_unpm(check_only);
					emit(&p_unpm, BackendEvent::UnpmResult(result));
				});
			}
			Ok(BackendCmd::OpenPath(path)) => {
				open_in_shell(&path);
			}
			Ok(BackendCmd::ExportLogs { lines }) => {
				let p_pick = proxy.clone();
				std::thread::spawn(move || {
					let picked = rfd::FileDialog::new()
						.set_file_name("un-avatar-logs.txt")
						.add_filter("Text", &["txt", "log"])
						.save_file();
					let Some(path) = picked else { return };
					match std::fs::write(&path, lines.join("\n")) {
						Ok(()) => emit(&p_pick, BackendEvent::Notice(Notice::LogsSaved)),
						Err(err) => emit(&p_pick, BackendEvent::Toast(format!("Export failed: {err}"))),
					}
				});
			}
			Ok(BackendCmd::BrowseModelFile { initial_dir, owner }) => {
				let p_pick = proxy.clone();
				std::thread::spawn(move || {
					let mut dlg = rfd::FileDialog::new().add_filter(
						"VRM / U.N. Avatar",
						&["vrm", "unavatar", "unaa", "glb", "gltf", "unitypackage", "zip"],
					);
					if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
						dlg = dlg.set_directory(dir);
					}
					if let Some(path) = dlg.pick_file() {
						emit(
							&p_pick,
							BackendEvent::ModelFilePicked {
								path: path.to_string_lossy().into_owned(),
								owner,
							},
						);
					}
				});
			}
			Ok(BackendCmd::BrowsePackages) => {
				let p_pick = proxy.clone();
				std::thread::spawn(move || {
					let picked = rfd::FileDialog::new()
						.add_filter("Unity package", &["unitypackage", "zip"])
						.pick_files();
					if let Some(files) = picked {
						emit(&p_pick, BackendEvent::PackagesPicked(files));
					}
				});
			}
			Ok(BackendCmd::BrowseOutfits { profile_id, initial_dir }) => {
				let p_pick = proxy.clone();
				std::thread::spawn(move || {
					let mut dlg = rfd::FileDialog::new().add_filter("VRM", &["vrm", "glb"]);
					if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
						dlg = dlg.set_directory(dir);
					}
					if let Some(files) = dlg.pick_files() {
						emit(&p_pick, BackendEvent::OutfitsPicked(profile_id, files));
					}
				});
			}
			Ok(BackendCmd::BrowseSign { owner, prompt, progress }) => {
				let reply = proxy.clone();
				std::thread::spawn(move || {
					if let Some(path) = rfd::FileDialog::new()
						.add_filter(
							"PNG / APNG / GIF / WebP / MP4 / WebM",
							&["png", "apng", "gif", "webp", "mp4", "webm"],
						)
						.pick_file()
					{
						if path
							.extension()
							.is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("webm"))
							&& !un_avatar_sign::available()
						{
							#[cfg(all(windows, target_arch = "x86_64"))]
							{
								let answer = rfd::MessageDialog::new()
									.set_title("U.N. Avatar · FFmpeg")
									.set_description(prompt)
									.set_buttons(rfd::MessageButtons::OkCancel)
									.show();
								if answer != rfd::MessageDialogResult::Ok {
									return;
								}
								emit(&reply, BackendEvent::Toast(progress));
								if let Err(e) = un_avatar_sign::decoder::install() {
									eprintln!("FFmpeg setup: {e}");
									emit(&reply, BackendEvent::MissingDecoder(owner));
									return;
								}
								emit(&reply, BackendEvent::DecoderReady);
							}
							#[cfg(not(all(windows, target_arch = "x86_64")))]
							{
								let _ = (prompt, progress);
								emit(&reply, BackendEvent::MissingDecoder(owner));
								return;
							}
						}
						let valid = un_avatar_sign::load(&path, false, 100)
							.ok()
							.map(|clip| (path.to_string_lossy().into_owned(), clip.animated(), !clip.audio.is_empty()));
						emit(&reply, BackendEvent::SignPicked(owner, valid));
					}
				});
			}
			Ok(BackendCmd::BrowseMotions { profile_id, initial_dir }) => {
				let p_pick = proxy.clone();
				std::thread::spawn(move || {
					let mut dlg = rfd::FileDialog::new().add_filter("VRM Animation", &["vrma"]);
					if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
						dlg = dlg.set_directory(dir);
					}
					if let Some(files) = dlg.pick_files() {
						emit(&p_pick, BackendEvent::MotionsPicked(profile_id, files));
					}
				});
			}
			Ok(BackendCmd::Dress(turn, job, pace)) => {
				let dresser = dresser.get_or_insert_with(|| crate::dresser::start(proxy.clone()));
				let _ = dresser.send((turn, job, pace));
			}
			Ok(BackendCmd::Shutdown { stop_renderers }) => {
				if stop_renderers {
					// 全員へ一度に頼み、まとめて待つ。
					std::thread::scope(|scope| {
						for mut mc in children.drain().map(|(_, mc)| mc) {
							let session = zenoh_slot.as_ref().map(|(session, _)| session);
							scope.spawn(move || stop_managed_child(&mut mc, session));
						}
					});
				}
				// 退場の途中の子を、残したまま終わらない。
				for stop in stopping.drain(..) {
					let _ = stop.join();
				}
				break;
			}
			Err(mpsc::RecvTimeoutError::Timeout) => {}
			Err(mpsc::RecvTimeoutError::Disconnected) => break,
		}

		stopping.retain(|stop| !stop.is_finished());

		// Reap exited renderers & push telemetry snapshots at ~1 Hz.
		let mut exited = Vec::new();
		for (&id, mc) in children.iter_mut() {
			if let Ok(Some(status)) = mc.child.try_wait() {
				exited.push((id, status.code()));
			}
		}
		for (id, code) in exited {
			if let Some(mc) = children.remove(&id) {
				mc.stop.store(true, Ordering::Release);
				emit(&proxy, BackendEvent::RendererExited { id, code });
				emit(
					&proxy,
					BackendEvent::Log {
						level: if code == Some(0) { "INFO".into() } else { "WARN".into() },
						text: format!("Renderer #{id} ({}) exited code={code:?}", mc.profile_name),
					},
				);
			}
		}

		if let (Some((max_width, max_height, interval_ms)), Some((session, _))) = (watching, zenoh_slot.as_ref()) {
			last_renew.retain(|id, _| children.contains_key(id));
			for (id, mc) in &children {
				let ready = mc.telemetry.lock().is_ok_and(|t| t.is_some());
				if !ready || last_renew.get(id).is_some_and(|at| at.elapsed() < PREVIEW_RENEW) {
					continue;
				}
				last_renew.insert(*id, Instant::now());
				let (session, key) = (session.clone(), mc.bus_key.clone());
				// 届かなくても、次の頼み直しで続く。
				std::thread::spawn(move || {
					let _ = send_control_bus(
						&session,
						&key,
						RendererCommand::SetPreview {
							max_width,
							max_height,
							interval_ms,
						}
						.json(),
					);
				});
			}
		}

		// 手の合図は、形を作っている本人が見て確かめる。次の知らせまで待たせない。
		let signs = children
			.iter()
			.map(|(id, mc)| (*id, mc.telemetry.lock().ok().and_then(|t| Some(t.as_ref()?.hand_signs.hands))))
			.collect::<HashMap<_, _>>();
		if last_tick.elapsed() >= Duration::from_millis(850) || signs != shown_signs {
			last_tick = Instant::now();
			shown_signs = signs;
			for mc in children.values_mut() {
				if let Ok(guard) = mc.telemetry.lock() {
					let t = guard.clone().unwrap_or_default();
					if guard.is_some() {
						mc.spout_enabled = t.spout_enabled;
						mc.camera_locked = t.camera_locked;
					}
					let surface_size = t.surface_width.zip(t.surface_height);
					emit(
						&proxy,
						BackendEvent::RendererUpdate(RendererSnapshot {
							id: mc.id,
							profile_id: mc.profile_id.clone(),
							profile_name: mc.profile_name.clone(),
							fps: t.fps,
							cpu_ms: t.cpu_ms,
							gpu_ms: t.gpu_ms,
							ram_mb: t.ram_mb,
							scene_state: if t.scene_state.is_empty() {
								"starting".into()
							} else {
								t.scene_state.clone()
							},
							spout_enabled: mc.spout_enabled,
							devices_paused: t.devices_paused,
							tray_failures: t.tray_failures,
							spout_sent: t.spout_frames_sent > 0 && t.spout_consecutive_failures == 0,
							spout_failing: t.spout_enabled && (!t.spout_available || t.spout_consecutive_failures > 30),
							camera_locked: mc.camera_locked,
							surface_size,
							live: t.live(),
							uptime_secs: if t.uptime_secs > 0 {
								t.uptime_secs
							} else {
								mc.started_at.elapsed().as_secs()
							},
						}),
					);
				}
			}
		}
	}
}

/// 止まった人や準備中の人は、答えるまで時間がかかる。その間も、ほかの人は動かせるように待つ。
fn stop_aside(
	id: u32,
	mut mc: ManagedChild,
	session: Option<un_link_session::Session>,
	proxy: EventLoopProxy<AppEvent>,
) -> std::thread::JoinHandle<()> {
	std::thread::spawn(move || {
		stop_managed_child(&mut mc, session.as_ref());
		emit(&proxy, BackendEvent::RendererExited { id, code: Some(0) });
		emit(
			&proxy,
			BackendEvent::Log {
				level: "INFO".into(),
				text: format!("Stopped renderer #{id} ({})", mc.profile_name),
			},
		);
	})
}

fn stop_managed_child(mc: &mut ManagedChild, session: Option<&un_link_session::Session>) {
	mc.stop.store(true, Ordering::Release);
	if let Some(s) = session {
		let _ = send_control_bus(s, &mc.bus_key, RendererCommand::Shutdown.json());
		let deadline = Instant::now() + Duration::from_millis(900);
		while Instant::now() < deadline {
			if let Ok(Some(_)) = mc.child.try_wait() {
				return;
			}
			std::thread::sleep(Duration::from_millis(40));
		}
	}
	let _ = mc.child.kill();
	let _ = mc.child.wait();
}

fn enumerate_microphones() -> Vec<String> {
	use cpal::traits::{DeviceTrait, HostTrait};
	let host = cpal::default_host();
	let Ok(devices) = host.input_devices() else {
		return Vec::new();
	};
	devices.filter_map(|d| d.name().ok()).collect()
}

fn launch_unpm(check_only: bool) -> String {
	match un_packagemanager::bundled("un-avatar", check_only) {
		Ok(status) => format!("UNPM launched ({status:?})"),
		Err(err) => format!("UNPM not available next to exe: {err}"),
	}
}

fn open_in_shell(path: &Path) {
	#[cfg(windows)]
	{
		let _ = Command::new("explorer.exe").arg(path).spawn();
	}
	#[cfg(not(windows))]
	{
		let _ = Command::new("xdg-open").arg(path).spawn();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn only_the_last_position_of_a_dragged_slider_is_sent() {
		let mut waiting = Vec::new();
		for (group, value) in [
			(Some(Group::Color), 1),
			(None, 2),
			(Some(Group::Light), 3),
			(Some(Group::Color), 4),
			(None, 5),
		] {
			keep_latest(&mut waiting, (group, json!(value)));
		}
		let sent: Vec<_> = waiting.iter().map(|(_, v)| v.as_i64().unwrap()).collect();
		assert_eq!(sent, [2, 3, 4, 5]);
	}
}

#[test]
#[ignore = "requires an isolated window bus and a local Renderer process"]
fn fitting_bus_loopback() {
	use un_link_session::Wait as _;
	let dir = PathBuf::from(std::env::var_os("UNA_FIT_TEST").unwrap());
	assert!(un_avatar_core::fitting::root().unwrap().starts_with(&dir));
	let place = format!("USAGI.NETWORK.un-avatar.fit-test.{}", std::process::id());
	let key = format!("un-avatar/runtime/{place}/renderer/1");
	let session = un_avatar_zenoh::open_window(&place).unwrap();
	let sub = session.declare_subscriber(format!("{key}/preview")).wait().unwrap();
	std::fs::write(dir.join("bus.txt"), &place).unwrap();
	let start = Instant::now();
	while !dir.join("ready").exists() {
		assert!(start.elapsed() < Duration::from_secs(180));
		std::thread::sleep(Duration::from_millis(100));
	}
	let command = serde_json::from_slice(&std::fs::read(dir.join("request.json")).unwrap()).unwrap();
	let start = Instant::now();
	send_control_bus(&session, &key, command).unwrap();
	println!("refresh_fit acknowledgement {:?}", start.elapsed());
	send_control_bus(
		&session,
		&key,
		RendererCommand::SetPreview {
			max_width: 800,
			max_height: 900,
			interval_ms: 150,
		}
		.json(),
	)
	.unwrap();
	for i in 0..3 {
		let sample = sub.recv_timeout(Duration::from_secs(5)).unwrap().expect("stage frame");
		let pic = Picture::decode(&sample.payload().to_bytes()).unwrap();
		println!("stage frame {i} {:?} {:?}", pic.canvas, pic.size);
		image::save_buffer(
			dir.join(format!("frame{i}.png")),
			&pic.rgba,
			pic.size.0,
			pic.size.1,
			image::ColorType::Rgba8,
		)
		.unwrap();
	}
}
