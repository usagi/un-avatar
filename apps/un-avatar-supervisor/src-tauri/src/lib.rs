mod log_export;
mod midi_capture;
pub mod profile_archive;
mod shell_integration;
use std::{
	collections::{BTreeMap, BTreeSet},
	env,
	ffi::OsStr,
	fs,
	io::{BufRead, BufReader, Read, Seek, SeekFrom},
	net::{Ipv4Addr, SocketAddr},
	path::{Component, Path, PathBuf},
	process::{Child, ChildStderr, Command, Stdio},
	sync::{
		Arc, Mutex, OnceLock,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use image::ImageEncoder as _;
use serde::{Deserialize, Serialize};
use tauri::{
	Emitter, Manager, Runtime, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
	image::Image,
	menu::{Menu, MenuItem, Submenu},
	plugin::PermissionState,
	tray::{MouseButton, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_notification::NotificationExt;
use un_avatar_skeleton::dynamics_token_filter_matches;

mod close_gate;
mod i18n;
mod process_exit;
mod profile_batch;
mod profile_write;
mod review_environment;

// rust-i18n の compile-time セットアップ。`locales/` を権威ソースに、`backend` は
// `i18n::UN_I18N_STORE` の clone（共有 crate `un-i18n` の `UnI18nStore`）。
// 詳細は `i18n.rs` と <https://github.com/usagi/un-common>。
rust_i18n::i18n!("locales", fallback = "ja-JP", backend = (*crate::i18n::UN_I18N_STORE).clone());

use rust_i18n::t;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const MAIN_WINDOW_LABEL: &str = "main";
const APP_TITLE: &str = "UN Avatar";
const PROFILE_ICON_THUMBNAIL_MAX_DIMENSION: u32 = 256;
/// メインウィンドウのタイトルバー文字列。`CARGO_PKG_VERSION` を取り込んで
/// `Cargo.toml` 更新だけで自動反映 (ハードコード忘れによる事故防止)。表示形式は
/// `U.N. Avatar - 1.0.0` (UN Motion Supervisor と統一)。
fn app_title_with_version() -> String {
	format!("U.N. Avatar - {}", env!("CARGO_PKG_VERSION"))
}
const MAX_RENDERER_LOG_LINES: usize = 120;
const MAX_STOPPED_RENDERER_HISTORY: usize = 20;
const MAX_DIAGNOSTICS_PREVIEW_BYTES: u64 = 1024 * 1024;
const MAX_UNAVATAR_METADATA_JSON_BYTES: u64 = 64 * 1024 * 1024;
const MAX_METADATA_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_UNAVATAR_PREVIEW_IMAGE_BYTES: u64 = MAX_METADATA_IMAGE_BYTES;
const RENDERER_STOP_GRACE_NORMAL: Duration = Duration::from_millis(900);
const SCENE_CACHE_PREWARM_SCHEMA_VERSION: u32 = 2;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

type DynamicsAuthoredParamsByCategory = BTreeMap<String, DynamicsCategoryAuthoredParams>;
type DynamicsAuthoredParamsCache = BTreeMap<String, DynamicsAuthoredParamsByCategory>;

static DYNAMICS_AUTHORED_PARAMS_CACHE: OnceLock<Mutex<DynamicsAuthoredParamsCache>> = OnceLock::new();
type AvatarSettingCache = BTreeMap<String, (u64, u128, AvatarSetting)>;
static AVATAR_SETTING_CACHE: OnceLock<Mutex<AvatarSettingCache>> = OnceLock::new();
static RUNTIME_SESSION_ID: OnceLock<String> = OnceLock::new();
static RUNTIME_CONTROL_SESSION: OnceLock<Mutex<Option<un_link_session::Session>>> = OnceLock::new();
const SUPERVISOR_LAUNCH_RENDERER_MANIFEST_ARG: &str = "--launch-renderer-manifest";
const SUPERVISOR_OPEN_PROFILE_MANIFEST_ARG: &str = "--open-profile-manifest";
#[cfg(not(feature = "isolated-review"))]
const UN_AVATAR_LAUNCHER_APP_ID: &str = "UsagiNetwork.UNAvatar.Launcher";
#[cfg(feature = "isolated-review")]
const UN_AVATAR_LAUNCHER_APP_ID: &str = "UsagiNetwork.UNAvatar.IsolatedReview";

#[derive(Default)]
struct SupervisorState {
	next_id: u32,
	next_notification_id: u32,
	renderers: BTreeMap<u32, ManagedRenderer>,
	notifications: Vec<AppNotification>,
}

struct StartupTimingState {
	started: Instant,
	entries: Vec<StartupTimingEntry>,
}

#[derive(Clone, Serialize)]
struct StartupTimingEntry {
	phase: String,
	elapsed_ms: u64,
}

#[derive(Serialize)]
struct StartupTimingSnapshot {
	entries: Vec<StartupTimingEntry>,
	total_ms: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct AppRuntimeSettings {
	#[serde(skip)]
	startup_read_error: Option<String>,
	system_tray_enabled: bool,
	minimize_to_tray: bool,
	close_to_tray_while_running: bool,
	start_minimized_to_tray: bool,
	crash_notifications: bool,
	stop_all_on_console_exit: bool,
	renderer_close_hotkey: String,
	quit_behavior: QuitBehavior,
	theme_mode: String,
	/// Avatar Settings の Quick Run ボタンで renderer を起動したあと Renderers タブに
	/// 自動で遷移するかどうか。デフォルトは false (元の編集画面のまま) で、
	/// 動作確認のためにすぐ起動後の renderer を見たいユーザーは ON にできる。
	#[serde(default)]
	jump_to_renderers_on_quick_run: bool,
	/// 起動時に Renderers の launch target として選択中の profile/group を自動起動する。
	#[serde(default)]
	auto_launch_selected_on_startup: bool,
	/// Profile editor の開発・診断用 control を表示するか。
	#[serde(default)]
	show_developer_controls: bool,
	/// 直前に選択していたアバター設定 ID。Renderers/Avatar Settings 画面の Launch 対象と編集対象。
	/// 起動時に存在するなら復元し、ユーザーが選び直したら都度書き戻す。
	last_selected_setting_id: Option<String>,
	/// Windows taskbar Jump List に表示する profile ids。削除済み profile は起動時や更新時に prune する。
	#[serde(default)]
	pinned_taskbar_profile_ids: Vec<String>,
	/// Avatar model picker の直近ディレクトリ。未選択ならユーザーの Documents を初期位置にする。
	last_avatar_model_dir: Option<String>,
	/// 終了時の Supervisor Console ウィンドウの outer 位置（px）。None なら OS 既定位置で起動。
	console_window_x: Option<i32>,
	console_window_y: Option<i32>,
	/// 終了時の Supervisor Console ウィンドウの inner サイズ（px）。
	console_window_width: Option<u32>,
	console_window_height: Option<u32>,
	/// UI 表示言語 (BCP-47 完全形, 例: `ja-JP` / `en-US`)。空文字なら `i18n::resolve_default_locale`
	/// (OS locale → サポート言語 → `ja-JP` 最終フォールバック) で起動時に解決する。
	#[serde(default)]
	locale: String,
}

impl Default for AppRuntimeSettings {
	fn default() -> Self {
		Self {
			startup_read_error: None,
			system_tray_enabled: false,
			minimize_to_tray: true,
			close_to_tray_while_running: true,
			start_minimized_to_tray: false,
			crash_notifications: true,
			stop_all_on_console_exit: false,
			renderer_close_hotkey: "Escape".to_string(),
			quit_behavior: QuitBehavior::Ask,
			theme_mode: "system".to_string(),
			jump_to_renderers_on_quick_run: false,
			auto_launch_selected_on_startup: false,
			show_developer_controls: false,
			last_selected_setting_id: None,
			pinned_taskbar_profile_ids: Vec::new(),
			last_avatar_model_dir: None,
			console_window_x: None,
			console_window_y: None,
			console_window_width: None,
			console_window_height: None,
			locale: String::new(),
		}
	}
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum QuitBehavior {
	Ask,
	StopRenderers,
	LeaveRenderers,
}

struct ManagedRenderer {
	info: RendererInstance,
	child: Option<Child>,
	attached_process_exit: Option<process_exit::ProcessExit>,
	started_at: Instant,
	runtime_bus_key: String,
	runtime_status_cache: Arc<Mutex<RendererRuntimeTelemetryCache>>,
	runtime_status_stream_stop: Arc<AtomicBool>,
	stderr_tail: Arc<Mutex<Vec<String>>>,
	crash_notified: bool,
}

#[derive(Default)]
struct RendererRuntimeTelemetryCache {
	telemetry: Option<RendererRuntimeTelemetry>,
	updated_at: Option<Instant>,
	last_error: Option<String>,
}

fn is_false(value: &bool) -> bool {
	!*value
}

#[derive(Clone, Serialize)]
struct AppNotification {
	id: u32,
	level: NotificationLevel,
	title: String,
	body: String,
	created_at_secs: u64,
}

#[derive(Serialize)]
struct NativeNotificationStatus {
	permission_state: String,
}

#[derive(Clone, Serialize)]
struct RendererCacheStatus {
	texture: RendererCacheGroupStatus,
	pipeline: RendererCacheGroupStatus,
	total_bytes: u64,
	total_files: u64,
}

#[derive(Clone, Serialize)]
struct RendererCacheGroupStatus {
	label: String,
	path: String,
	bytes: u64,
	files: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "snake_case")]
enum NotificationLevel {
	#[allow(dead_code)]
	Info,
	#[allow(dead_code)]
	Warning,
	Error,
}

#[derive(Clone, Serialize)]
struct RendererInstance {
	id: u32,
	profile_id: Option<String>,
	name: String,
	state: RendererState,
	pid: Option<u32>,
	uptime_secs: u64,
	avatar_path: Option<String>,
	manifest_path: Option<String>,
	vmc_address: Option<String>,
	vmc_port: Option<u16>,
	motion_vmc_enabled: bool,
	motion_unmotion_enabled: bool,
	unmotion_zenoh_key: Option<String>,
	/// VMC と UNMF/Z の同時受信時にどちらをアバターに反映するか。manifest `[motion] primary_source`
	/// に対応。`"vmc"` または `"unmotion_zenoh"`。
	primary_motion_source: String,
	spout_enabled: bool,
	spout_name: Option<String>,
	spout_width: Option<u32>,
	spout_height: Option<u32>,
	transparent: bool,
	input_passthrough: bool,
	decorations: bool,
	always_on_top: bool,
	window_width: u32,
	window_height: u32,
	last_stderr: Option<String>,
	stderr_tail: Vec<String>,
	exit_code: Option<i32>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct RuntimeCountEntry {
	key: String,
	count: u32,
}

#[derive(Clone, Serialize)]
struct RendererRuntimeStatus {
	id: u32,
	state: RendererState,
	pid: Option<u32>,
	connected: bool,
	protocol: Option<String>,
	control_capabilities: Vec<String>,
	#[serde(default)]
	scene_state: String,
	uptime_secs: u64,
	fps: Option<f32>,
	target_fps: Option<f32>,
	frame_target_ms: Option<f32>,
	cpu_ms: Option<f32>,
	frame_wall_ms: Option<f32>,
	frame_wall_max_recent_ms: Option<f32>,
	frame_wall_spike_count_recent: Option<u32>,
	frame_cpu_total_ms: Option<f32>,
	frame_motion_apply_ms: Option<f32>,
	frame_dynamics_step_ms: Option<f32>,
	frame_globals_ms: Option<f32>,
	frame_surface_acquire_ms: Option<f32>,
	frame_target_prepare_ms: Option<f32>,
	frame_draw_state_refresh_ms: Option<f32>,
	frame_scene_world_ms: Option<f32>,
	frame_draw_skin_palette_ms: Option<f32>,
	frame_draw_skin_palette_write_ms: Option<f32>,
	frame_draw_fur_source_vertices_ms: Option<f32>,
	frame_draw_expression_values_ms: Option<f32>,
	frame_draw_morph_weights_ms: Option<f32>,
	frame_draw_transform_loop_ms: Option<f32>,
	frame_bone_collider_debug_ms: Option<f32>,
	frame_command_encode_ms: Option<f32>,
	frame_submit_present_ms: Option<f32>,
	frame_spout_cpu_ms: Option<f32>,
	frame_contact_eval_ms: Option<f32>,
	frame_runtime_action_eval_ms: Option<f32>,
	gpu_ms: Option<f32>,
	ram_mb: Option<u64>,
	surface_width: Option<u32>,
	surface_height: Option<u32>,
	aa: Option<String>,
	texture_resolution_limit: Option<String>,
	texture_compression: Option<String>,
	mipmap_filter: Option<String>,
	processed_texture_cache: Option<bool>,
	texture_summary: Option<TextureRuntimeSummary>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	wardrobe_asset_upload: Option<serde_json::Value>,
	#[serde(default)]
	active_wardrobe_set: Option<String>,
	spout_available: bool,
	spout_enabled: bool,
	spout_name: Option<String>,
	spout_width: Option<u32>,
	spout_height: Option<u32>,
	spout_frames_attempted: u64,
	spout_frames_sent: u64,
	spout_frame_failures: u64,
	spout_consecutive_failures: u32,
	spout_last_send_ok: Option<bool>,
	spout_last_readback_ms: Option<f32>,
	spout_last_send_ms: Option<f32>,
	spout_last_total_ms: Option<f32>,
	spout_sender_initialized: Option<bool>,
	spout_sender_width: Option<u32>,
	spout_sender_height: Option<u32>,
	#[serde(default)]
	expression_presets: Vec<String>,
	#[serde(default)]
	look_at_enabled: bool,
	#[serde(default)]
	look_at_clamp_deg: Option<f32>,
	/// renderer の `[motion] apply_vmc_root_translation` 現在値。Waidayo 等で意図せず Root.translation が
	/// 非ゼロで送られ、アバターが前後にズレる問題（model1.vrm "Root" を最初の scene root に持つケース）
	/// を回避するため既定 OFF。フルボディトラッカー利用時に Avatar Settings → Motion から ON。
	#[serde(default)]
	apply_vmc_root_translation: bool,
	/// renderer の `[motion.unmotion_zenoh] enabled` の生値（manifest/CLI）と、subscriber thread の
	/// 起動成功状況の双方を AND した値が renderer 側 telemetry の `unmotion_zenoh_enabled`。
	/// ここでは `true` のときに `un-motion-frame-zenoh` 経由で実際に Sub セッションが動いている。
	#[serde(default)]
	unmotion_zenoh_enabled: bool,
	/// renderer の `[motion.unmotion_zenoh] key`。subscribe key は `<key>/v1` に展開される。
	#[serde(default)]
	unmotion_zenoh_key: String,
	#[serde(default)]
	unmotion_zenoh_received_frames: u64,
	#[serde(default)]
	motion_applied_frames: u64,
	#[serde(default)]
	audio_link_texture_needed: bool,
	#[serde(default)]
	lip_sync_status: Option<String>,
	/// `"vmc"` / `"unmotion_zenoh"`。VMC と UNMotion 同時受信時の primary 選択値。
	#[serde(default)]
	primary_motion_source: String,
	#[serde(default)]
	show_axes: bool,
	#[serde(default)]
	show_bone_colliders: bool,
	#[serde(default)]
	bone_collider_count: u32,
	#[serde(default)]
	bone_collider_source: String,
	#[serde(default)]
	dynamics_group_count: u32,
	#[serde(default)]
	dynamics_enabled_group_count: u32,
	#[serde(default)]
	dynamics_source_enabled_group_count: u32,
	#[serde(default)]
	dynamics_enabled_override_count: u32,
	#[serde(default)]
	dynamics_vrm_spring_bone_group_count: u32,
	#[serde(default)]
	dynamics_vrc_physbone_group_count: u32,
	#[serde(default)]
	dynamics_unknown_group_count: u32,
	#[serde(default)]
	dynamics_limit_group_count: u32,
	#[serde(default)]
	dynamics_angle_limit_group_count: u32,
	#[serde(default)]
	dynamics_stretch_limit_group_count: u32,
	#[serde(default)]
	dynamics_rotation_translation_writeback_group_count: u32,
	#[serde(default)]
	dynamics_translation_writeback_candidate_count: u32,
	#[serde(default)]
	dynamics_translation_writeback_target_count: u32,
	#[serde(default)]
	dynamics_stretch_translation_writeback_group_count: u32,
	#[serde(default)]
	dynamics_stretch_translation_writeback_target_group_count: u32,
	#[serde(default)]
	dynamics_grabbing_enabled_group_count: u32,
	#[serde(default)]
	dynamics_posing_enabled_group_count: u32,
	#[serde(default)]
	dynamics_collider_count: u32,
	#[serde(default)]
	dynamics_vrm_spring_bone_collider_count: u32,
	#[serde(default)]
	dynamics_vrc_physbone_collider_count: u32,
	#[serde(default)]
	dynamics_unknown_collider_count: u32,
	#[serde(default)]
	dynamics_surface_constraint_count: u32,
	#[serde(default)]
	dynamics_collision_projection_count: u32,
	#[serde(default)]
	dynamics_collision_projection_source_ids: Vec<String>,
	#[serde(default)]
	dynamics_collision_projection_collider_paths: Vec<String>,
	#[serde(default)]
	dynamics_collision_projection_collider_path_counts: Vec<RuntimeCountEntry>,
	#[serde(default)]
	dynamics_collision_projection_top_collider_path: Option<String>,
	#[serde(default)]
	dynamics_collision_projection_top_collider_count: Option<u32>,
	#[serde(default)]
	dynamics_contact_count: u32,
	#[serde(default)]
	dynamics_vrc_contact_sender_count: u32,
	#[serde(default)]
	dynamics_vrc_contact_receiver_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_declaration_count: u32,
	#[serde(default)]
	dynamics_contact_probe_count: u32,
	#[serde(default)]
	dynamics_contact_probe_would_emit_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_emission_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_emitted_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_reset_to_zero_count: u32,
	#[serde(default)]
	dynamics_constraint_ref_count: u32,
	#[serde(default)]
	dynamics_vrc_constraint_ref_count: u32,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_parameter_definitions: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_parameter_conflicts: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_actions: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_target_write_collisions: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_readiness: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_baseline_candidates: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_baseline_capture_plan: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_apply_plan: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	menu_action_candidates: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	menu_wardrobe_candidates: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	contact_parameter_declarations: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "is_false")]
	contact_parameter_emission_enabled: bool,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	contact_parameter_emissions: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	contact_probes: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_response_categories: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_response_groups: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_groups: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_interaction_hooks: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_colliders: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_constraint_refs: Vec<serde_json::Value>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_warnings: Vec<String>,
	#[serde(default)]
	camera_locked: bool,
	#[serde(default)]
	window_focused: bool,
	#[serde(default)]
	window_activation_seq: u64,
	#[serde(default)]
	minimized: bool,
	#[serde(default)]
	camera: Option<RendererCameraSnapshot>,
	/// 現在の背景クリアカラー（[r, g, b, a]）。`Alpha 0` / `Dark` / `Transparent` ボタンの active 判定に使う。
	#[serde(default)]
	clear_color: [f64; 4],
	/// renderer プロセスが透明ウィンドウ属性で起動したか（profile の `transparent`）。
	/// Windows + winit ではランタイム切替が効かないので、ボタン active 表示の根拠としてこの値を見る。
	#[serde(default)]
	transparent_window: bool,
	#[serde(default)]
	input_passthrough: bool,
	#[serde(default)]
	startup_phase: Option<String>,
	#[serde(default)]
	startup_progress: Option<[u32; 2]>,
	#[serde(default)]
	startup_message: Option<String>,
	note: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct VrmMetadataField {
	label: String,
	value: String,
}

#[derive(Clone, Debug, Serialize)]
struct VrmMetadataInfo {
	path: String,
	file_name: String,
	vrm_format: String,
	spec_version: String,
	title: Option<String>,
	version: Option<String>,
	authors: Vec<String>,
	contact_information: Option<String>,
	references: Vec<String>,
	copyright_information: Option<String>,
	third_party_licenses: Option<String>,
	license_name: Option<String>,
	other_license_url: Option<String>,
	other_permission_url: Option<String>,
	thumbnail_data_url: Option<String>,
	technical_stats: Vec<VrmMetadataField>,
	permissions: Vec<VrmMetadataField>,
}

#[derive(Clone, Debug, Serialize)]
struct UnavatarMetadataInfo {
	path: String,
	file_name: String,
	name: Option<String>,
	spec_version: Option<String>,
	generator: Option<String>,
	source_type: Option<String>,
	export_mode: Option<String>,
	created_utc: Option<String>,
	wardrobe_set_count: u32,
	dynamics_count: u32,
	contact_count: u32,
	modular_avatar_component_count: u32,
	redistribution_allowed: Option<bool>,
	preview_images: Vec<UnavatarPreviewImage>,
	preview_sets: Vec<UnavatarPreviewSet>,
}

#[derive(Clone, Debug, Serialize)]
struct UnavatarPreviewImage {
	view: Option<String>,
	width: Option<u32>,
	height: Option<u32>,
	data_url: String,
}

#[derive(Clone, Debug, Serialize)]
struct UnavatarPreviewSet {
	id: String,
	name: String,
	preview_images: Vec<UnavatarPreviewImage>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct ProfileIconCropRequest {
	zoom: f32,
	offset_x: f32,
	offset_y: f32,
}

#[derive(Clone, Debug)]
enum GltfMetadataSource {
	Glb { path: PathBuf, bin_offset: u64 },
	Json { path: PathBuf, bytes: Vec<u8> },
}

#[derive(Clone, Serialize)]
struct UnavatarWardrobeOptions {
	available: bool,
	base_label: String,
	sets: Vec<UnavatarWardrobeSetOption>,
	#[serde(skip_serializing_if = "Option::is_none")]
	error: Option<String>,
}

#[derive(Clone, Serialize)]
struct UnavatarWardrobeSetOption {
	id: String,
	name: String,
}

#[derive(Clone, Serialize)]
struct MidiNoteCaptureResult {
	device: String,
	channel: u8,
	note: u8,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct RendererCameraSnapshot {
	target: [f32; 3],
	longitude_deg: f32,
	latitude_deg: f32,
	radius: f32,
	diagonal_fov_deg: f32,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct TextureRuntimeSummary {
	#[serde(default)]
	image_count: u32,
	#[serde(default)]
	resized_count: u32,
	#[serde(default)]
	cubemap_count: u32,
	#[serde(default)]
	cubemap_converted_count: u32,
	#[serde(default)]
	cubemap_fallback_count: u32,
	#[serde(default)]
	compression_mode: Option<String>,
	#[serde(default)]
	compression_bc_supported: bool,
	#[serde(default)]
	compression_astc_supported: bool,
	#[serde(default)]
	compression_etc2_supported: bool,
	#[serde(default)]
	compressed_count: u32,
	#[serde(default)]
	compression_fallback_count: u32,
	#[serde(default)]
	compressed_mip_bytes: u64,
	#[serde(default)]
	cache_enabled: bool,
	#[serde(default)]
	cache_hits: u32,
	#[serde(default)]
	cache_misses: u32,
	#[serde(default)]
	cache_writes: u32,
	#[serde(default)]
	compressed_cache_hits: u32,
	#[serde(default)]
	compressed_cache_misses: u32,
	#[serde(default)]
	compressed_cache_writes: u32,
	#[serde(default)]
	source_bytes: u64,
	#[serde(default)]
	uploaded_mip_bytes: u64,
	#[serde(default)]
	cubemap_uploaded_bytes: u64,
	#[serde(default)]
	max_source_dimension: u32,
	#[serde(default)]
	max_uploaded_dimension: u32,
	#[serde(default)]
	limit_max_dimension: Option<u32>,
}

#[derive(Clone, Deserialize)]
struct RendererRuntimeTelemetry {
	connected: bool,
	#[serde(default)]
	pid: Option<u32>,
	#[serde(default)]
	protocol: Option<String>,
	#[serde(default)]
	control_capabilities: Vec<String>,
	#[serde(default)]
	scene_state: String,
	uptime_secs: u64,
	fps: Option<f32>,
	#[serde(default)]
	target_fps: Option<f32>,
	#[serde(default)]
	frame_target_ms: Option<f32>,
	cpu_ms: Option<f32>,
	#[serde(default)]
	frame_wall_ms: Option<f32>,
	#[serde(default)]
	frame_wall_max_recent_ms: Option<f32>,
	#[serde(default)]
	frame_wall_spike_count_recent: Option<u32>,
	#[serde(default)]
	frame_cpu_total_ms: Option<f32>,
	#[serde(default)]
	frame_motion_apply_ms: Option<f32>,
	#[serde(default)]
	frame_dynamics_step_ms: Option<f32>,
	#[serde(default)]
	frame_globals_ms: Option<f32>,
	#[serde(default)]
	frame_surface_acquire_ms: Option<f32>,
	#[serde(default)]
	frame_target_prepare_ms: Option<f32>,
	#[serde(default)]
	frame_draw_state_refresh_ms: Option<f32>,
	#[serde(default)]
	frame_scene_world_ms: Option<f32>,
	#[serde(default)]
	frame_draw_skin_palette_ms: Option<f32>,
	#[serde(default)]
	frame_draw_skin_palette_write_ms: Option<f32>,
	#[serde(default)]
	frame_draw_fur_source_vertices_ms: Option<f32>,
	#[serde(default)]
	frame_draw_expression_values_ms: Option<f32>,
	#[serde(default)]
	frame_draw_morph_weights_ms: Option<f32>,
	#[serde(default)]
	frame_draw_transform_loop_ms: Option<f32>,
	#[serde(default)]
	frame_bone_collider_debug_ms: Option<f32>,
	#[serde(default)]
	frame_command_encode_ms: Option<f32>,
	#[serde(default)]
	frame_submit_present_ms: Option<f32>,
	#[serde(default)]
	frame_spout_cpu_ms: Option<f32>,
	#[serde(default)]
	frame_contact_eval_ms: Option<f32>,
	#[serde(default)]
	frame_runtime_action_eval_ms: Option<f32>,
	gpu_ms: Option<f32>,
	ram_mb: Option<u64>,
	surface_width: Option<u32>,
	surface_height: Option<u32>,
	/// 現在のウィンドウ outer 位置（px）。Save Window State でプロファイル `[window] x/y` に書き戻す。
	#[serde(default)]
	window_position: Option<[i32; 2]>,
	/// 現在のウィンドウ inner サイズ（px）。Save Window State でプロファイル `[window] width/height` に書き戻す。
	#[serde(default)]
	window_inner_size: Option<[u32; 2]>,
	#[serde(default)]
	aa: Option<String>,
	#[serde(default)]
	texture_resolution_limit: Option<String>,
	#[serde(default)]
	texture_compression: Option<String>,
	#[serde(default)]
	mipmap_filter: Option<String>,
	#[serde(default)]
	processed_texture_cache: Option<bool>,
	#[serde(default)]
	texture_summary: Option<TextureRuntimeSummary>,
	#[serde(default)]
	wardrobe_asset_upload: Option<serde_json::Value>,
	#[serde(default)]
	active_wardrobe_set: Option<String>,
	#[serde(default)]
	spout_available: bool,
	spout_enabled: bool,
	spout_name: Option<String>,
	spout_width: Option<u32>,
	spout_height: Option<u32>,
	#[serde(default)]
	spout_frames_attempted: u64,
	#[serde(default)]
	spout_frames_sent: u64,
	#[serde(default)]
	spout_frame_failures: u64,
	#[serde(default)]
	spout_consecutive_failures: u32,
	#[serde(default)]
	spout_last_send_ok: Option<bool>,
	#[serde(default)]
	spout_last_readback_ms: Option<f32>,
	#[serde(default)]
	spout_last_send_ms: Option<f32>,
	#[serde(default)]
	spout_last_total_ms: Option<f32>,
	#[serde(default)]
	spout_sender_initialized: Option<bool>,
	#[serde(default)]
	spout_sender_width: Option<u32>,
	#[serde(default)]
	spout_sender_height: Option<u32>,
	#[serde(default)]
	expression_presets: Vec<String>,
	#[serde(default)]
	look_at_enabled: bool,
	#[serde(default)]
	look_at_clamp_deg: Option<f32>,
	#[serde(default)]
	apply_vmc_root_translation: bool,
	#[serde(default)]
	unmotion_zenoh_enabled: bool,
	#[serde(default)]
	unmotion_zenoh_key: String,
	#[serde(default)]
	unmotion_zenoh_received_frames: u64,
	#[serde(default)]
	motion_applied_frames: u64,
	#[serde(default)]
	audio_link_texture_needed: bool,
	#[serde(default)]
	lip_sync_status: Option<String>,
	#[serde(default)]
	primary_motion_source: String,
	#[serde(default)]
	show_axes: bool,
	#[serde(default)]
	show_bone_colliders: bool,
	#[serde(default)]
	bone_collider_count: u32,
	#[serde(default)]
	bone_collider_source: String,
	#[serde(default)]
	dynamics_group_count: u32,
	#[serde(default)]
	dynamics_enabled_group_count: u32,
	#[serde(default)]
	dynamics_source_enabled_group_count: u32,
	#[serde(default)]
	dynamics_enabled_override_count: u32,
	#[serde(default)]
	dynamics_vrm_spring_bone_group_count: u32,
	#[serde(default)]
	dynamics_vrc_physbone_group_count: u32,
	#[serde(default)]
	dynamics_unknown_group_count: u32,
	#[serde(default)]
	dynamics_limit_group_count: u32,
	#[serde(default)]
	dynamics_angle_limit_group_count: u32,
	#[serde(default)]
	dynamics_stretch_limit_group_count: u32,
	#[serde(default)]
	dynamics_rotation_translation_writeback_group_count: u32,
	#[serde(default)]
	dynamics_translation_writeback_candidate_count: u32,
	#[serde(default)]
	dynamics_translation_writeback_target_count: u32,
	#[serde(default)]
	dynamics_stretch_translation_writeback_group_count: u32,
	#[serde(default)]
	dynamics_stretch_translation_writeback_target_group_count: u32,
	#[serde(default)]
	dynamics_grabbing_enabled_group_count: u32,
	#[serde(default)]
	dynamics_posing_enabled_group_count: u32,
	#[serde(default)]
	dynamics_collider_count: u32,
	#[serde(default)]
	dynamics_vrm_spring_bone_collider_count: u32,
	#[serde(default)]
	dynamics_vrc_physbone_collider_count: u32,
	#[serde(default)]
	dynamics_unknown_collider_count: u32,
	#[serde(default)]
	dynamics_surface_constraint_count: u32,
	#[serde(default)]
	dynamics_collision_projection_count: u32,
	#[serde(default)]
	dynamics_collision_projection_source_ids: Vec<String>,
	#[serde(default)]
	dynamics_collision_projection_collider_paths: Vec<String>,
	#[serde(default)]
	dynamics_collision_projection_collider_path_counts: Vec<RuntimeCountEntry>,
	#[serde(default)]
	dynamics_collision_projection_top_collider_path: Option<String>,
	#[serde(default)]
	dynamics_collision_projection_top_collider_count: Option<u32>,
	#[serde(default)]
	dynamics_contact_count: u32,
	#[serde(default)]
	dynamics_vrc_contact_sender_count: u32,
	#[serde(default)]
	dynamics_vrc_contact_receiver_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_declaration_count: u32,
	#[serde(default)]
	dynamics_contact_probe_count: u32,
	#[serde(default)]
	dynamics_contact_probe_would_emit_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_emission_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_emitted_count: u32,
	#[serde(default)]
	dynamics_contact_parameter_reset_to_zero_count: u32,
	#[serde(default)]
	dynamics_constraint_ref_count: u32,
	#[serde(default)]
	dynamics_vrc_constraint_ref_count: u32,
	#[serde(default)]
	runtime_parameter_definitions: Vec<serde_json::Value>,
	#[serde(default)]
	runtime_parameter_conflicts: Vec<serde_json::Value>,
	#[serde(default)]
	runtime_actions: Vec<serde_json::Value>,
	#[serde(default)]
	runtime_action_target_write_collisions: Vec<serde_json::Value>,
	#[serde(default)]
	runtime_action_restore_readiness: Vec<serde_json::Value>,
	#[serde(default)]
	runtime_action_restore_baseline_candidates: Vec<serde_json::Value>,
	#[serde(default)]
	runtime_action_restore_baseline_capture_plan: Vec<serde_json::Value>,
	#[serde(default)]
	runtime_action_restore_apply_plan: Vec<serde_json::Value>,
	#[serde(default)]
	menu_action_candidates: Vec<serde_json::Value>,
	#[serde(default)]
	menu_wardrobe_candidates: Vec<serde_json::Value>,
	#[serde(default)]
	contact_parameter_declarations: Vec<serde_json::Value>,
	#[serde(default)]
	contact_parameter_emission_enabled: bool,
	#[serde(default)]
	contact_parameter_emissions: Vec<serde_json::Value>,
	#[serde(default)]
	contact_probes: Vec<serde_json::Value>,
	#[serde(default)]
	dynamics_response_categories: Vec<serde_json::Value>,
	#[serde(default)]
	dynamics_response_groups: Vec<serde_json::Value>,
	#[serde(default)]
	dynamics_groups: Vec<serde_json::Value>,
	#[serde(default)]
	dynamics_interaction_hooks: Vec<serde_json::Value>,
	#[serde(default)]
	dynamics_colliders: Vec<serde_json::Value>,
	#[serde(default)]
	dynamics_constraint_refs: Vec<serde_json::Value>,
	#[serde(default)]
	dynamics_warnings: Vec<String>,
	#[serde(default)]
	camera_locked: bool,
	#[serde(default)]
	window_focused: bool,
	#[serde(default)]
	window_activation_seq: u64,
	#[serde(default)]
	minimized: bool,
	#[serde(default)]
	camera: Option<RendererCameraSnapshot>,
	#[serde(default)]
	clear_color: [f64; 4],
	#[serde(default)]
	transparent_window: bool,
	#[serde(default)]
	input_passthrough: bool,
	#[serde(default)]
	startup_phase: Option<String>,
	#[serde(default)]
	startup_progress: Option<[u32; 2]>,
	#[serde(default)]
	startup_message: Option<String>,
	note: Option<String>,
}

#[derive(Serialize)]
struct SupervisorDiagnosticsBundle {
	version: &'static str,
	generated_at_secs: u64,
	repo_root: String,
	build: SupervisorBuildInfo,
	app_settings: AppRuntimeSettings,
	native_notifications: NativeNotificationStatus,
	profiles: SupervisorProfileDiagnostics,
	renderers: Vec<RendererDiagnostics>,
	notifications: Vec<AppNotification>,
}

#[derive(Serialize)]
struct SupervisorProfileDiagnostics {
	seed_dir: String,
	user_dir: String,
	settings: Vec<AvatarSetting>,
	launcher_settings: Vec<AvatarSetting>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	tray_launch_settings: Vec<AvatarSetting>,
	error: Option<String>,
}

#[derive(Serialize)]
struct RendererDiagnostics {
	info: RendererInstance,
	runtime_bus_key: String,
	runtime_status: RendererRuntimeStatus,
}

#[derive(Clone, Serialize)]
struct DiagnosticsExportEntry {
	path: String,
	archive_path: Option<String>,
	generated_at_secs: Option<u64>,
	modified_at_secs: Option<u64>,
	size_bytes: u64,
	archive_size_bytes: Option<u64>,
}

#[derive(Clone, Serialize)]
struct PrewarmSceneCacheResult {
	profile_name: String,
	elapsed_secs: f64,
	detail: Option<String>,
}

#[derive(Clone, Serialize)]
struct SceneCachePrewarmProgress {
	setting_id: String,
	phase: String,
	current: u64,
	total: u64,
	detail: String,
	elapsed_secs: f64,
}

#[derive(Serialize)]
struct SupervisorBuildInfo {
	supervisor_version: &'static str,
	frontend_version: Option<String>,
	git_head: Option<String>,
	current_exe: Option<String>,
	renderer_exe: String,
}

#[derive(Clone, Copy, Serialize)]
struct RendererBoneColliderConfig {
	enabled: bool,
	radius_mm: RendererBoneColliderRadiiMm,
}

#[derive(Clone, Copy, Serialize)]
struct RendererBoneColliderRadiiMm {
	head: f32,
	neck_chest: f32,
	torso: f32,
	upper_arms: f32,
	lower_arms: f32,
	hands: f32,
}

#[derive(Clone, Serialize)]
struct RendererDynamicsPhysicsConfig {
	time_mode: String,
	simulation_hz: f32,
	substeps: u32,
	surface_constraints_enabled: bool,
	surface_constraint_topology_max_edge_distance_m: f32,
	surface_constraint_topology_max_mean_edge_distance_m: f32,
	surface_constraint_spatial_max_distance_m: f32,
	surface_constraint_topology_stiffness: f32,
	surface_constraint_spatial_stiffness: f32,
	surface_constraint_min_edge_count: u32,
	#[serde(skip_serializing_if = "Option::is_none")]
	mesh_cloth_assist: Option<RendererDynamicsMeshClothAssistConfig>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	overrides: Vec<RendererDynamicsCategoryOverride>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	match_overrides: Vec<RendererDynamicsMatchOverride>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	collider_augment_overrides: Vec<RendererDynamicsColliderAugmentOverride>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	group_overrides: Vec<RendererDynamicsGroupOverride>,
}

#[derive(Clone, Serialize, Deserialize)]
struct RendererDynamicsMeshClothAssistConfig {
	enabled: bool,
	body_dominance_threshold: f32,
	min_existing_dynamic_weight: f32,
	seed_missing_dynamic_influence: bool,
	max_assist_weight: f32,
	mesh_path_contains: Vec<String>,
}

#[derive(Clone, Serialize)]
struct RendererDynamicsCategoryOverride {
	category: String,
	#[serde(flatten)]
	params: RendererDynamicsPhysicsParams,
}

#[derive(Clone, Serialize, Deserialize)]
struct RendererDynamicsMatchOverride {
	name: String,
	#[serde(alias = "sourceId", alias = "source")]
	source_id: String,
	#[serde(default, alias = "sourceIdContains", alias = "source_contains", alias = "contains")]
	source_id_contains: Vec<String>,
	#[serde(default, alias = "sourceIdRegex", alias = "source_regex", alias = "regex")]
	source_id_regex: Vec<String>,
	#[serde(flatten)]
	params: RendererDynamicsPhysicsParams,
}

#[derive(Clone, Serialize, Deserialize)]
struct RendererDynamicsGroupOverride {
	#[serde(alias = "sourceId", alias = "source")]
	source_id: String,
	#[serde(flatten)]
	params: RendererDynamicsPhysicsParams,
}

#[derive(Clone, Serialize, Deserialize)]
struct RendererDynamicsColliderAugmentOverride {
	name: String,
	#[serde(default, alias = "sourceIdContains", alias = "source_contains", alias = "contains")]
	source_id_contains: Vec<String>,
	#[serde(default, alias = "colliderPathContains", alias = "collider_contains")]
	collider_path_contains: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct RendererDynamicsPhysicsParams {
	#[serde(skip_serializing_if = "Option::is_none")]
	solver: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	damping_half_life_ms: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	rest_response: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	stiffness_hz: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	shape_preservation: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	bounce_scale: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	stretch_range_scale: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	stretch_motion: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	xpbd_compliance: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	motion_coupling: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	gravity_scale: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	drag_scale: Option<f32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	constraint_iterations: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
struct RendererDynamicsSetting {
	dynamics_enabled: bool,
	dynamics_physics_configured: bool,
	dynamics_simulation_hz: f32,
	dynamics_substeps: u32,
	#[serde(default = "default_dynamics_surface_constraints_enabled_setting")]
	dynamics_surface_constraints_enabled: bool,
	#[serde(default = "default_dynamics_surface_constraint_topology_max_edge_distance_m_setting")]
	dynamics_surface_constraint_topology_max_edge_distance_m: f32,
	#[serde(default = "default_dynamics_surface_constraint_topology_max_mean_edge_distance_m_setting")]
	dynamics_surface_constraint_topology_max_mean_edge_distance_m: f32,
	#[serde(default = "default_dynamics_surface_constraint_spatial_max_distance_m_setting")]
	dynamics_surface_constraint_spatial_max_distance_m: f32,
	#[serde(default = "default_dynamics_surface_constraint_topology_stiffness_setting")]
	dynamics_surface_constraint_topology_stiffness: f32,
	#[serde(default = "default_dynamics_surface_constraint_spatial_stiffness_setting")]
	dynamics_surface_constraint_spatial_stiffness: f32,
	#[serde(default = "default_dynamics_surface_constraint_min_edge_count_setting")]
	dynamics_surface_constraint_min_edge_count: u32,
	#[serde(default)]
	dynamics_mesh_cloth_assist: Option<RendererDynamicsMeshClothAssistConfig>,
	dynamics_category_overrides: Vec<DynamicsCategoryOverrideSetting>,
	#[serde(default)]
	dynamics_match_overrides: Vec<RendererDynamicsMatchOverride>,
	#[serde(default)]
	dynamics_collider_augment_overrides: Vec<RendererDynamicsColliderAugmentOverride>,
	#[serde(default)]
	dynamics_group_overrides: Vec<RendererDynamicsGroupOverride>,
	bone_colliders_enabled: bool,
	bone_collider_head: f32,
	bone_collider_neck_chest: f32,
	bone_collider_torso: f32,
	bone_collider_upper_arms: f32,
	bone_collider_lower_arms: f32,
	bone_collider_hands: f32,
}

#[derive(Serialize, Deserialize)]
struct RendererCameraTransition {
	#[serde(alias = "durationMs")]
	duration_ms: u32,
	easing: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	mode: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AvatarSettingValueUpdate {
	field: String,
	value: serde_json::Value,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct AnimatorActionSetting {
	id: String,
	mode: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	value: Option<f64>,
	#[serde(skip_serializing_if = "Option::is_none")]
	transition_curve: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	transition_ms: Option<u32>,
}

impl Default for AnimatorActionSetting {
	fn default() -> Self {
		Self {
			id: String::new(),
			mode: "off".to_string(),
			value: None,
			transition_curve: None,
			transition_ms: None,
		}
	}
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct AnimatorBindingSetting {
	action_id: String,
	kind: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	binding: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	device: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	channel: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	note: Option<u8>,
}

impl Default for AnimatorBindingSetting {
	fn default() -> Self {
		Self {
			action_id: String::new(),
			kind: "keyboard".to_string(),
			binding: None,
			device: None,
			channel: None,
			note: None,
		}
	}
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct WardrobeShortcutSetting {
	set_id: String,
	shortcut: String,
}

impl Default for WardrobeShortcutSetting {
	fn default() -> Self {
		Self {
			set_id: String::new(),
			shortcut: String::new(),
		}
	}
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct WardrobeBindingSetting {
	set_id: String,
	kind: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	binding: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	device: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	channel: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	note: Option<u8>,
}

impl Default for WardrobeBindingSetting {
	fn default() -> Self {
		Self {
			set_id: String::new(),
			kind: "keyboard".to_string(),
			binding: None,
			device: None,
			channel: None,
			note: None,
		}
	}
}

#[derive(Clone, Serialize)]
struct UnavatarAnimatorActionCandidate {
	id: String,
	label: String,
	controller: String,
	layer: String,
	state_path: String,
	effect_count: usize,
	condition_count: usize,
	selected_mode: String,
}

#[derive(Clone, Serialize)]
struct UnavatarAnimatorActionPage {
	available: bool,
	total_count: usize,
	matched_count: usize,
	selected_count: usize,
	offset: usize,
	limit: usize,
	candidates: Vec<UnavatarAnimatorActionCandidate>,
	error: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "command", rename_all = "snake_case")]
enum RendererControlCommand {
	Shutdown,
	ResetCamera,
	SetClearColor {
		r: f64,
		g: f64,
		b: f64,
		a: f64,
	},
	SetSpoutOutput {
		enabled: bool,
		name: Option<String>,
		width: Option<u32>,
		height: Option<u32>,
	},
	SetWindow {
		decorations: Option<bool>,
		transparent: Option<bool>,
		input_passthrough: Option<bool>,
		always_on_top: Option<bool>,
		#[serde(skip_serializing_if = "Option::is_none")]
		minimized: Option<bool>,
		width: Option<u32>,
		height: Option<u32>,
	},
	Screenshot {
		path: String,
	},
	SetExpressionOverride {
		name: String,
		weight: f32,
	},
	ActivateAction {
		#[serde(skip_serializing_if = "Option::is_none")]
		action_id: Option<String>,
		#[serde(skip_serializing_if = "Option::is_none")]
		menu_path: Option<String>,
		#[serde(skip_serializing_if = "Option::is_none")]
		wardrobe_set_id: Option<String>,
	},
	SetParameter {
		name: String,
		value: f32,
	},
	ClearExpressionOverrides,
	SetLookAt {
		enabled: bool,
		clamp_deg: Option<f32>,
	},
	Activate,
	SetShowAxes {
		enabled: bool,
	},
	SetShowBoneColliders {
		enabled: bool,
	},
	SetCameraLock {
		locked: bool,
	},
	SetCameraFov {
		diagonal_deg: f32,
	},
	SetCameraState {
		#[serde(skip_serializing_if = "Option::is_none")]
		target: Option<[f32; 3]>,
		#[serde(skip_serializing_if = "Option::is_none")]
		longitude_deg: Option<f32>,
		#[serde(skip_serializing_if = "Option::is_none")]
		latitude_deg: Option<f32>,
		#[serde(skip_serializing_if = "Option::is_none")]
		radius: Option<f32>,
		#[serde(skip_serializing_if = "Option::is_none")]
		diagonal_fov_deg: Option<f32>,
		#[serde(skip_serializing_if = "Option::is_none")]
		transition: Option<RendererCameraTransition>,
	},
	/// プロファイル `[window] x/y` を実行中レンダラーへ反映する用。`SetWindow` の x/y 拡張版。
	SetWindowPosition {
		#[serde(skip_serializing_if = "Option::is_none")]
		x: Option<i32>,
		#[serde(skip_serializing_if = "Option::is_none")]
		y: Option<i32>,
	},
	/// VMC `Root.translation` を scene root に加算するかの切替。
	SetApplyVmcRootTranslation {
		enabled: bool,
	},
	ReloadArmPose {
		pose: un_avatar_core::ArmPose,
	},
	ReloadLipSync,
	/// VMC と UNMF/Z 両方を受信できる構成での primary 選択。
	/// `source` は `"vmc"` か `"unmotion_zenoh"`（`crate::options::PrimaryMotionSource` と同じ）。
	SetPrimaryMotionSource {
		source: String,
	},
	SetMotionReceivers {
		#[serde(skip_serializing_if = "Option::is_none")]
		vmc_address: Option<String>,
		unmotion_zenoh_enabled: bool,
		unmotion_zenoh_key: String,
		#[serde(skip_serializing_if = "Option::is_none")]
		unmotion_zenoh_connect: Option<String>,
		unmotion_zenoh_subscriptions: Vec<UnmotionZenohSubscriptionSetting>,
	},
	SetDynamics {
		enabled: bool,
		bone_colliders: RendererBoneColliderConfig,
		#[serde(skip_serializing_if = "Option::is_none")]
		physics_config: Option<RendererDynamicsPhysicsConfig>,
	},
	SetDynamicsEnabled {
		source_id: String,
		enabled: bool,
	},
	SetAnimatorProfile {
		actions: Vec<AnimatorActionSetting>,
		bindings: Vec<AnimatorBindingSetting>,
	},
	SetInputBindings {
		wardrobe_bindings: Vec<WardrobeBindingSetting>,
		animator_bindings: Vec<AnimatorBindingSetting>,
	},
	SetTargetFps {
		target_fps: f32,
	},
	SetWardrobeTransition {
		billboard_anchor: String,
		billboard_y_offset_mm: f32,
	},
	SetAvatarOutline {
		policy: Option<String>,
		#[serde(skip_serializing_if = "Option::is_none")]
		r#type: Option<String>,
		width: Option<f32>,
		color: Option<[f32; 3]>,
		lighting_mix: Option<f32>,
		roundness: Option<f32>,
	},
	SetLighting {
		environment_enabled: Option<bool>,
		environment_color: Option<[f32; 3]>,
		environment_intensity: Option<f32>,
		directional_enabled: Option<bool>,
		directional_color: Option<[f32; 3]>,
		directional_intensity: Option<f32>,
		directional_azimuth_deg: Option<f32>,
		directional_elevation_deg: Option<f32>,
		directional_follow_camera_yaw: Option<bool>,
		directional_follow_camera_pitch: Option<bool>,
	},
	SetEnvironmentColor {
		exposure: Option<f32>,
		contrast: Option<f32>,
		saturation: Option<f32>,
		look: Option<String>,
		intensity: Option<f32>,
		temperature: Option<f32>,
		tint: Option<f32>,
	},
	SetBloom {
		enabled: Option<bool>,
		strength: Option<f32>,
		threshold: Option<f32>,
		radius: Option<f32>,
		quality: Option<String>,
	},
	SetSsao {
		enabled: Option<bool>,
		strength: Option<f32>,
		radius: Option<f32>,
		bias: Option<f32>,
		range: Option<f32>,
	},
	SetContactShadow {
		enabled: Option<bool>,
		strength: Option<f32>,
		radius: Option<f32>,
		softness: Option<f32>,
		height: Option<f32>,
	},
}

#[derive(Clone, Serialize)]
enum RendererState {
	#[allow(dead_code)]
	Starting,
	Running,
	Stopping,
	Exited,
	Crashed,
	Degraded,
}

const DEFAULT_UNMFZ_TCP_PORT: u16 = 47_447;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct UnmotionZenohSubscriptionSetting {
	id: String,
	lan_enabled: bool,
	host: Option<String>,
	port: u16,
}

impl Default for UnmotionZenohSubscriptionSetting {
	fn default() -> Self {
		Self {
			id: "un-motion/frame".to_string(),
			lan_enabled: false,
			host: None,
			port: DEFAULT_UNMFZ_TCP_PORT,
		}
	}
}

#[derive(Clone, Serialize)]
struct AvatarSetting {
	id: String,
	revision: String,
	name: String,
	created_at: String,
	sort_order: u32,
	storage: ProfileStorage,
	manifest_path: String,
	avatar_path: Option<String>,
	wardrobe_set: Option<String>,
	wardrobe_billboard_anchor: String,
	wardrobe_billboard_y_offset_mm: f32,
	wardrobe_shortcuts: Vec<WardrobeShortcutSetting>,
	wardrobe_bindings: Vec<WardrobeBindingSetting>,
	animator_actions: Vec<AnimatorActionSetting>,
	animator_bindings: Vec<AnimatorBindingSetting>,
	vmc_address: Option<String>,
	vmc_port: Option<u16>,
	motion_vmc_enabled: bool,
	motion_unmotion_enabled: bool,
	unmotion_zenoh_key: Option<String>,
	unmotion_zenoh_connect: Option<String>,
	unmotion_zenoh_subscriptions: Vec<UnmotionZenohSubscriptionSetting>,
	arm_pose_mode: un_avatar_core::ArmPoseMode,
	arm_pose_height: f32,
	arm_pose_depth: f32,
	arm_pose_elbow: f32,
	arm_pose_roll: f32,
	arm_pose_pitch: f32,
	arm_pose_width: f32,
	lip_sync_enabled: bool,
	lip_sync_device: Option<String>,
	lip_sync_gain: f32,
	audio_link_source: String,
	audio_link_input_device_id: Option<String>,
	audio_link_input_device_name_hint: Option<String>,
	look_at_enabled: bool,
	look_at_clamp_deg: Option<f32>,
	/// VMC と UNMF/Z の両方を受信可能な構成で primary 側として実際にアバターに反映する
	/// motion source の選択。manifest `[motion] primary_source` に対応。
	/// 値は `"vmc"` / `"unmotion_zenoh"`。未指定時は VMC（Phase 1 からの既存挙動）。
	primary_motion_source: String,
	/// UNPhysics / UNDynamics の runtime solver を有効化するか。
	/// manifest `[physics.dynamics] enabled` に対応。
	dynamics_enabled: bool,
	/// VRC Contact Receiver の runtime parameter emission を有効化するか。
	/// manifest `[physics.contacts] parameter_emission` に対応。既定 false。
	contact_parameter_emission: bool,
	dynamics_physics_configured: bool,
	dynamics_simulation_hz: f32,
	dynamics_substeps: u32,
	dynamics_surface_constraints_enabled: bool,
	dynamics_surface_constraint_topology_max_edge_distance_m: f32,
	dynamics_surface_constraint_topology_max_mean_edge_distance_m: f32,
	dynamics_surface_constraint_spatial_max_distance_m: f32,
	dynamics_surface_constraint_topology_stiffness: f32,
	dynamics_surface_constraint_spatial_stiffness: f32,
	dynamics_surface_constraint_min_edge_count: u32,
	dynamics_mesh_cloth_assist: Option<RendererDynamicsMeshClothAssistConfig>,
	dynamics_category_overrides: Vec<DynamicsCategoryOverrideSetting>,
	dynamics_match_overrides: Vec<RendererDynamicsMatchOverride>,
	dynamics_collider_augment_overrides: Vec<RendererDynamicsColliderAugmentOverride>,
	dynamics_group_overrides: Vec<RendererDynamicsGroupOverride>,
	/// VMC `/VMC/Ext/Root/Pos` の translation を scene root へ加算するか。
	/// manifest `[motion] apply_vmc_root_translation` に対応。既定 false（Waidayo 等の calibration 都合で
	/// 意図せず非ゼロな translation が送られアバターが前後にズレる問題を防ぐため）。フルボディトラッカー
	/// で位置移動も載せたい時のみ true にする。
	apply_vmc_root_translation: bool,
	spout_enabled: bool,
	spout_name: Option<String>,
	spout_width: Option<u32>,
	spout_height: Option<u32>,
	target_fps: f32,
	aa: String,
	texture_resolution_limit: String,
	texture_compression: String,
	mipmap_filter: String,
	render_backend: String,
	block_compression_encoder: String,
	block_compression_cpu_threads: usize,
	/// Advanced モードで参照する、テクスチャ用途別の圧縮 preference。
	/// 開発者向けの用途別 override。8 役割 × 5 preference (source/auto/high_quality/small/gpu_native)。
	texture_compression_advanced: TextureCompressionAdvancedSetting,
	processed_texture_cache: bool,
	skin_tone_matching: bool,
	background_color: [f32; 3],
	transparent: bool,
	input_passthrough: bool,
	decorations: bool,
	always_on_top: bool,
	/// 起動直後にウィンドウを最小化するか。`[window] minimized` に対応。
	minimized: bool,
	/// XYZ デバッグ軸の初期表示。`[debug] show_axes` に対応。
	show_axes: bool,
	/// ボーンベースコライダーの debug 表示初期値。`[debug] show_bone_colliders` に対応。
	show_bone_colliders: bool,
	bone_colliders_enabled: bool,
	bone_collider_head: f32,
	bone_collider_neck_chest: f32,
	bone_collider_torso: f32,
	bone_collider_upper_arms: f32,
	bone_collider_lower_arms: f32,
	bone_collider_hands: f32,
	/// UNToon geometry outline 描画を無効化する診断 toggle。`[debug] disable_mtoon_outlines` に対応。
	/// 一部 toon material で目周辺に肌色寄りの太い outline が出る現象の切り分け用。
	debug_disable_mtoon_outlines: bool,
	/// UNToon parametric Rim Lighting 寄与を 0 にする診断 toggle。`[debug] disable_rim_lighting` に対応。
	debug_disable_rim_lighting: bool,
	/// `shading_shift_factor` と `shadingShiftTexture` の寄与を 0 固定にする診断 toggle。
	/// `[debug] force_shading_shift_zero` に対応。
	debug_force_shading_shift_zero: bool,
	/// matcap (sphere add) 寄与を 0 にする診断 toggle。`[debug] disable_matcap` に対応。
	debug_disable_matcap: bool,
	/// emissive 寄与を 0 にする診断 toggle。`[debug] disable_emissive` に対応。
	debug_disable_emissive: bool,
	/// UNToon shade color/texture の代わりに base を使う診断 toggle。`[debug] disable_shade_color` に対応。
	debug_disable_shade_color: bool,
	/// normalTexture を使わず頂点法線のみで shading / rim を計算する診断 toggle。`[debug] disable_normal_map` に対応。
	debug_disable_normal_map: bool,
	/// UNToon fragment path を base のみで早期 return する診断 toggle。`[debug] base_texture_only` に対応。
	debug_base_texture_only: bool,
	/// すべての morph/blendshape を 0 に固定する診断 toggle。`[debug] zero_morphs` に対応。
	debug_zero_morphs: bool,
	/// Rendererで左クリックした位置の近傍頂点診断 JSON を出力する toggle。`[debug] vertex_pick_diagnostics` に対応。
	debug_vertex_pick_diagnostics: bool,
	/// UN Avatar silhouette outline の扱い。`[effects.avatar.outline] policy` に対応。
	outline_policy: String,
	/// UN Avatar silhouette outline の種類。v2 UI では固定。`ink` / `brush` / `double` は予約値。
	outline_type: String,
	/// UN Avatar silhouette outline の幅（メートル）。`None` は既定値。
	outline_width: Option<f32>,
	/// UN Avatar silhouette outline の色（linear RGB 0..1）。`None` は既定値。
	outline_color: Option<[f32; 3]>,
	/// UN Avatar silhouette outline にライティングを混ぜる量。0 は完全な指定色、1 は scene lighting 寄り。
	outline_lighting_mix: Option<f32>,
	/// UNAvatar screen-space outline の角の丸み。0 は角張る、1 は丸い。
	outline_roundness: Option<f32>,
	rim_policy: String,
	rim_color: Option<[f32; 3]>,
	rim_intensity: Option<f32>,
	rim_lighting_mix: Option<f32>,
	rim_fresnel_power: Option<f32>,
	rim_lift: Option<f32>,
	matcap_scale: f32,
	specular_enabled: bool,
	specular_intensity: f32,
	specular_power: f32,
	ambient_occlusion_strength: f32,
	lighting_environment_enabled: bool,
	lighting_environment_color: [f32; 3],
	lighting_environment_intensity: f32,
	lighting_directional_enabled: bool,
	lighting_directional_color: [f32; 3],
	lighting_directional_intensity: f32,
	lighting_directional_azimuth_deg: f32,
	lighting_directional_elevation_deg: f32,
	lighting_directional_follow_camera_yaw: bool,
	lighting_directional_follow_camera_pitch: bool,
	color_exposure: f32,
	color_contrast: f32,
	color_saturation: f32,
	color_look: String,
	color_look_intensity: f32,
	color_temperature: f32,
	color_tint: f32,
	bloom_enabled: bool,
	bloom_strength: f32,
	bloom_threshold: f32,
	bloom_radius: f32,
	bloom_quality: String,
	ssao_enabled: bool,
	ssao_strength: f32,
	ssao_radius: f32,
	ssao_bias: f32,
	ssao_range: f32,
	contact_shadow_enabled: bool,
	contact_shadow_strength: f32,
	contact_shadow_radius: f32,
	contact_shadow_softness: f32,
	contact_shadow_height: f32,
	/// カメラ操作ロックの初期状態。`[camera] locked` に対応。
	camera_locked: bool,
	/// レンダラーウィンドウの起動時 outer 位置（px）。manifest `[window] x`/`[window] y` に対応。
	/// 両方が `Some` のときだけ renderer 側に適用される。
	window_x: Option<i32>,
	window_y: Option<i32>,
	/// カメラ注視点の初期座標。manifest `[camera] target = [x, y, z]` に対応。
	/// `None` のとき renderer 既定値（モデル中心）を使用。
	camera_target: Option<[f32; 3]>,
	/// カメラの経度（degree）。manifest `[camera] longitude_deg` に対応。
	camera_longitude_deg: Option<f32>,
	/// カメラの緯度（degree）。manifest `[camera] latitude_deg` に対応。
	camera_latitude_deg: Option<f32>,
	/// 注視点からカメラまでの距離（メートル）。manifest `[camera] radius` に対応。
	camera_radius: Option<f32>,
	/// 対角視野角（degree）。manifest `[camera] diagonal_fov_deg` に対応。35mm 換算 ≒ 35。
	camera_diagonal_fov_deg: Option<f32>,
	window_width: u32,
	window_height: u32,
	icon_path: Option<String>,
	allow_multiple_renderers: bool,
	gpu_adapter: String,
	notes: Option<String>,
	group: String,
	scene_cache_fingerprint: String,
	scene_cache_prewarmed_fingerprint: Option<String>,
	scene_cache_prewarmed_at: Option<String>,
}

struct PostEffectSettings {
	bloom_enabled: bool,
	bloom_strength: f32,
	bloom_threshold: f32,
	bloom_radius: f32,
	bloom_quality: String,
	ssao_enabled: bool,
	ssao_strength: f32,
	ssao_radius: f32,
	ssao_bias: f32,
	ssao_range: f32,
}

struct AvatarEffectSettings {
	outline_policy: String,
	outline_type: String,
	outline_width: Option<f32>,
	outline_color: Option<[f32; 3]>,
	outline_lighting_mix: Option<f32>,
	outline_roundness: Option<f32>,
	rim_policy: String,
	rim_color: Option<[f32; 3]>,
	rim_intensity: Option<f32>,
	rim_lighting_mix: Option<f32>,
	rim_fresnel_power: Option<f32>,
	rim_lift: Option<f32>,
	matcap_scale: f32,
	specular_enabled: bool,
	specular_intensity: f32,
	specular_power: f32,
	ambient_occlusion_strength: f32,
	contact_shadow_enabled: bool,
	contact_shadow_strength: f32,
	contact_shadow_radius: f32,
	contact_shadow_softness: f32,
	contact_shadow_height: f32,
}

struct ColorAdjustmentSettings {
	color_exposure: f32,
	color_contrast: f32,
	color_saturation: f32,
	color_look: String,
	color_look_intensity: f32,
	color_temperature: f32,
	color_tint: f32,
}

struct LightingSettings {
	lighting_environment_enabled: bool,
	lighting_environment_color: [f32; 3],
	lighting_environment_intensity: f32,
	lighting_directional_enabled: bool,
	lighting_directional_color: [f32; 3],
	lighting_directional_intensity: f32,
	lighting_directional_azimuth_deg: f32,
	lighting_directional_elevation_deg: f32,
	lighting_directional_follow_camera_yaw: bool,
	lighting_directional_follow_camera_pitch: bool,
}

struct DebugSettings {
	show_axes: bool,
	show_bone_colliders: bool,
	disable_mtoon_outlines: bool,
	disable_rim_lighting: bool,
	force_shading_shift_zero: bool,
	disable_matcap: bool,
	disable_emissive: bool,
	disable_shade_color: bool,
	disable_normal_map: bool,
	base_texture_only: bool,
	zero_morphs: bool,
	vertex_pick_diagnostics: bool,
}

struct PhysicsSettings {
	dynamics_enabled: Option<bool>,
	contact_parameter_emission: bool,
	dynamics_physics_configured: bool,
	dynamics_simulation_hz: f32,
	dynamics_substeps: u32,
	dynamics_surface_constraints_enabled: bool,
	dynamics_surface_constraint_topology_max_edge_distance_m: f32,
	dynamics_surface_constraint_topology_max_mean_edge_distance_m: f32,
	dynamics_surface_constraint_spatial_max_distance_m: f32,
	dynamics_surface_constraint_topology_stiffness: f32,
	dynamics_surface_constraint_spatial_stiffness: f32,
	dynamics_surface_constraint_min_edge_count: u32,
	dynamics_mesh_cloth_assist: Option<RendererDynamicsMeshClothAssistConfig>,
	dynamics_category_overrides: Vec<DynamicsCategoryOverrideSetting>,
	dynamics_match_overrides: Vec<RendererDynamicsMatchOverride>,
	dynamics_collider_augment_overrides: Vec<RendererDynamicsColliderAugmentOverride>,
	dynamics_group_overrides: Vec<RendererDynamicsGroupOverride>,
	bone_colliders_enabled: bool,
	bone_collider_head: f32,
	bone_collider_neck_chest: f32,
	bone_collider_torso: f32,
	bone_collider_upper_arms: f32,
	bone_collider_lower_arms: f32,
	bone_collider_hands: f32,
}

struct RenderQualitySettings {
	aa: String,
	texture_resolution_limit: String,
	texture_compression: String,
	mipmap_filter: String,
	render_backend: String,
	block_compression_encoder: String,
	block_compression_cpu_threads: usize,
	texture_compression_advanced: TextureCompressionAdvancedSetting,
	processed_texture_cache: bool,
	skin_tone_matching: bool,
}

struct MotionSettings {
	vmc_address: Option<String>,
	vmc_port: Option<u16>,
	motion_vmc_enabled: bool,
	motion_unmotion_enabled: bool,
	unmotion_zenoh_key: Option<String>,
	unmotion_zenoh_connect: Option<String>,
	unmotion_zenoh_subscriptions: Vec<UnmotionZenohSubscriptionSetting>,
	look_at_enabled: bool,
	look_at_clamp_deg: Option<f32>,
	apply_vmc_root_translation: bool,
	primary_motion_source: String,
}

struct AudioLinkSettings {
	source: String,
	input_device_id: Option<String>,
	input_device_name_hint: Option<String>,
}

struct WindowSettings {
	icon_path: Option<String>,
	transparent: bool,
	input_passthrough: bool,
	decorations: bool,
	always_on_top: bool,
	minimized: bool,
	x: Option<i32>,
	y: Option<i32>,
	width: u32,
	height: u32,
}

struct CameraSettings {
	locked: bool,
	target: Option<[f32; 3]>,
	longitude_deg: Option<f32>,
	latitude_deg: Option<f32>,
	radius: Option<f32>,
	diagonal_fov_deg: Option<f32>,
}

struct OutputSettings {
	spout_enabled: bool,
	spout_name: Option<String>,
	spout_width: Option<u32>,
	spout_height: Option<u32>,
}

#[derive(Clone, Serialize, Deserialize)]
struct DynamicsCategoryOverrideSetting {
	category: String,
	name: String,
	mode: String,
	dynamics_group_count: usize,
	solver: String,
	damping_configured: bool,
	damping_half_life_ms: f32,
	#[serde(alias = "stiffness_configured")]
	rest_response_configured: bool,
	#[serde(alias = "stiffness_hz")]
	rest_response: f32,
	shape_preservation_configured: bool,
	shape_preservation: f32,
	bounce_configured: bool,
	bounce_scale: f32,
	stretch_range_configured: bool,
	stretch_range_scale: f32,
	stretch_motion_configured: bool,
	stretch_motion: f32,
	motion_coupling_configured: bool,
	motion_coupling: f32,
	xpbd_compliance_configured: bool,
	xpbd_compliance: f32,
	constraint_iterations_configured: bool,
	constraint_iterations: u32,
	#[serde(alias = "authored_stiffness_hz")]
	authored_rest_response: f32,
	authored_shape_preservation: f32,
	authored_xpbd_compliance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum ProfileStorage {
	Seed,
	User,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
struct TextureCompressionAdvancedSetting {
	face: String,
	eyes: String,
	clothing: String,
	normal: String,
	occlusion: String,
	emissive: String,
	generic_color: String,
	data: String,
}

impl TextureCompressionAdvancedSetting {
	/// renderer 側の `TextureCompressionAdvancedOptions::default()` と一致させる値で初期化する。
	/// face/eyes/data は source、normal/occlusion は gpu_native、emissive は high_quality、その他は auto。
	fn renderer_defaults() -> Self {
		Self {
			face: "source".to_string(),
			eyes: "source".to_string(),
			clothing: "auto".to_string(),
			normal: "gpu_native".to_string(),
			occlusion: "gpu_native".to_string(),
			emissive: "high_quality".to_string(),
			generic_color: "auto".to_string(),
			data: "source".to_string(),
		}
	}

	fn from_manifest(advanced: Option<ManifestTextureCompressionAdvanced>) -> Self {
		let defaults = Self::renderer_defaults();
		let Some(a) = advanced else { return defaults };
		Self {
			face: a.face.unwrap_or(defaults.face),
			eyes: a.eyes.unwrap_or(defaults.eyes),
			clothing: a.clothing.unwrap_or(defaults.clothing),
			normal: a.normal.unwrap_or(defaults.normal),
			occlusion: a.occlusion.unwrap_or(defaults.occlusion),
			emissive: a.emissive.unwrap_or(defaults.emissive),
			generic_color: a.generic_color.unwrap_or(defaults.generic_color),
			data: a.data.unwrap_or(defaults.data),
		}
	}
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestProfile {
	id: Option<String>,
	display_name: Option<String>,
	created_at: Option<String>,
	sort_order: Option<u32>,
	allow_multiple_renderers: Option<bool>,
	gpu_adapter: Option<String>,
	notes: Option<String>,
	group: Option<String>,
	scene_cache: Option<ManifestProfileSceneCache>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestProfileSceneCache {
	fingerprint: Option<String>,
	prewarmed_at: Option<String>,
}

#[derive(Clone, Serialize)]
struct GpuAdapterOption {
	value: String,
	label: String,
	name: String,
	device_type: String,
	vendor: u32,
	device: u32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestSpout {
	enabled: Option<bool>,
	name: Option<String>,
	width: Option<u32>,
	height: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestMotion {
	vmc_udp: Option<ManifestVmcUdp>,
	unmotion_zenoh: Option<ManifestUnmotionZenoh>,
	look_at: Option<ManifestLookAt>,
	/// VMC `/VMC/Ext/Root/Pos` の translation を scene root に加算するか。
	/// 既定 false。Waidayo 等で意図せず非ゼロな Root.translation が送られアバターが前後にズレる
	/// 問題を回避するため、フルボディトラッカー利用時のみ true にする。
	apply_vmc_root_translation: Option<bool>,
	/// VMC と UNMF/Z 両方を受信可能なときに、どちらをアバターに反映させるか。
	/// 旧 manifest 互換の primary source。現在の renderer は姿勢入力を key 単位で後着優先マージする。
	primary_source: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestLipSync {
	enabled: bool,
	device: Option<String>,
	gain: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAudioLink {
	source: Option<String>,
	input_device_id: Option<String>,
	input_device_name_hint: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestLookAt {
	enabled: Option<bool>,
	clamp_deg: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestVmcUdp {
	enabled: Option<bool>,
	address: Option<String>,
	port: Option<u16>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestUnmotionZenoh {
	enabled: Option<bool>,
	key: Option<String>,
	connect: Option<String>,
	subscriptions: Vec<ManifestUnmotionZenohSubscription>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestUnmotionZenohSubscription {
	id: Option<String>,
	lan_enabled: Option<bool>,
	host: Option<String>,
	port: Option<u16>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestOutput {
	spout2: Option<ManifestSpout>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestRuntime {
	target_fps: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestRenderQuality {
	aa: Option<String>,
	texture_resolution_limit: Option<String>,
	texture_compression: Option<String>,
	mipmap_filter: Option<String>,
	render_backend: Option<String>,
	block_compression_encoder: Option<String>,
	block_compression_cpu_threads: Option<usize>,
	processed_texture_cache: Option<bool>,
	skin_tone_matching: Option<bool>,
	texture_compression_advanced: Option<ManifestTextureCompressionAdvanced>,
}

fn default_background_color() -> [f32; 3] {
	[0.12, 0.14, 0.18]
}

/// `Advanced` モードで使われる、テクスチャ用途別の圧縮 preference。
/// 値は `source` / `auto` / `high_quality` / `small` / `gpu_native`。
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct ManifestTextureCompressionAdvanced {
	face: Option<String>,
	eyes: Option<String>,
	clothing: Option<String>,
	normal: Option<String>,
	occlusion: Option<String>,
	emissive: Option<String>,
	generic_color: Option<String>,
	data: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestWindow {
	icon_path: Option<PathBuf>,
	decorations: Option<bool>,
	transparent: Option<bool>,
	input_passthrough: Option<bool>,
	always_on_top: Option<bool>,
	width: Option<u32>,
	height: Option<u32>,
	/// Outer ウィンドウ位置（px）。x/y は両方揃って指定されたときだけ renderer 側に適用される。
	x: Option<i32>,
	y: Option<i32>,
	minimized: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAnimator {
	action_ids: Option<Vec<String>>,
	actions: Option<Vec<ManifestAnimatorAction>>,
	bindings: Option<Vec<ManifestAnimatorBinding>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAnimatorAction {
	id: Option<String>,
	mode: Option<String>,
	value: Option<f64>,
	transition_curve: Option<String>,
	transition_ms: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAnimatorBinding {
	action_id: Option<String>,
	kind: Option<String>,
	binding: Option<String>,
	device: Option<String>,
	channel: Option<u8>,
	note: Option<u8>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestWardrobe {
	shortcuts: Option<Vec<ManifestWardrobeShortcut>>,
	bindings: Option<Vec<ManifestWardrobeBinding>>,
	transition: Option<ManifestWardrobeTransition>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestWardrobeTransition {
	billboard_anchor: Option<String>,
	billboard_y_offset_mm: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestWardrobeShortcut {
	set_id: Option<String>,
	shortcut: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestWardrobeBinding {
	set_id: Option<String>,
	kind: Option<String>,
	binding: Option<String>,
	device: Option<String>,
	channel: Option<u8>,
	note: Option<u8>,
}

fn manifest_background_color(manifest: &AvatarManifestSummary) -> [f32; 3] {
	if let Some(color) = manifest.background_color {
		return clamp_rgb(color);
	}
	if let Some([r, g, b, _]) = manifest.clear_color {
		return clamp_rgb([r as f32, g as f32, b as f32]);
	}
	default_background_color()
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDebug {
	show_axes: Option<bool>,
	show_bone_colliders: Option<bool>,
	disable_mtoon_outlines: Option<bool>,
	disable_rim_lighting: Option<bool>,
	force_shading_shift_zero: Option<bool>,
	disable_matcap: Option<bool>,
	disable_emissive: Option<bool>,
	disable_shade_color: Option<bool>,
	disable_normal_map: Option<bool>,
	base_texture_only: Option<bool>,
	zero_morphs: Option<bool>,
	vertex_pick_diagnostics: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestPhysics {
	bone_colliders: Option<ManifestBoneColliders>,
	contacts: Option<ManifestContactsPhysics>,
	dynamics: Option<ManifestDynamicsPhysics>,
	spring_bone: Option<ManifestDynamicsSolverPhysics>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestContactsPhysics {
	parameter_emission: Option<bool>,
	parameter_emission_enabled: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsPhysics {
	enabled: Option<bool>,
	solver: Option<ManifestDynamicsSolverPhysics>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsSolverPhysics {
	simulation_hz: Option<f32>,
	substeps: Option<u32>,
	surface_constraints: Option<ManifestDynamicsSurfaceConstraints>,
	mesh_cloth_assist: Option<ManifestDynamicsMeshClothAssist>,
	overrides: Option<Vec<ManifestDynamicsSolverCategoryOverride>>,
	match_overrides: Option<Vec<ManifestDynamicsSolverMatchOverride>>,
	collider_augment_overrides: Option<Vec<ManifestDynamicsSolverColliderAugmentOverride>>,
	group_overrides: Option<Vec<ManifestDynamicsSolverGroupOverride>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsSurfaceConstraints {
	enabled: Option<bool>,
	topology_max_edge_distance_m: Option<f32>,
	topology_max_mean_edge_distance_m: Option<f32>,
	spatial_max_distance_m: Option<f32>,
	topology_stiffness: Option<f32>,
	spatial_stiffness: Option<f32>,
	min_edge_count: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsMeshClothAssist {
	enabled: Option<bool>,
	body_dominance_threshold: Option<f32>,
	min_existing_dynamic_weight: Option<f32>,
	seed_missing_dynamic_influence: Option<bool>,
	max_assist_weight: Option<f32>,
	mesh_path_contains: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsSolverCategoryOverride {
	category: String,
	solver: Option<String>,
	damping_half_life_ms: Option<f32>,
	rest_response: Option<f32>,
	stiffness_hz: Option<f32>,
	shape_preservation: Option<f32>,
	bounce_scale: Option<f32>,
	stretch_range_scale: Option<f32>,
	stretch_motion: Option<f32>,
	xpbd_compliance: Option<f32>,
	motion_coupling: Option<f32>,
	constraint_iterations: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsSolverGroupOverride {
	#[serde(alias = "sourceId")]
	source_id: String,
	source: Option<String>,
	solver: Option<String>,
	damping_half_life_ms: Option<f32>,
	rest_response: Option<f32>,
	stiffness_hz: Option<f32>,
	shape_preservation: Option<f32>,
	bounce_scale: Option<f32>,
	stretch_range_scale: Option<f32>,
	stretch_motion: Option<f32>,
	xpbd_compliance: Option<f32>,
	motion_coupling: Option<f32>,
	drag_scale: Option<f32>,
	constraint_iterations: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsSolverMatchOverride {
	name: Option<String>,
	#[serde(alias = "sourceId")]
	source_id: Option<String>,
	source: Option<String>,
	#[serde(alias = "sourceIdContains", alias = "source_contains", alias = "contains")]
	source_id_contains: Option<Vec<String>>,
	#[serde(alias = "sourceIdRegex", alias = "source_regex", alias = "regex")]
	source_id_regex: Option<Vec<String>>,
	solver: Option<String>,
	damping_half_life_ms: Option<f32>,
	rest_response: Option<f32>,
	stiffness_hz: Option<f32>,
	shape_preservation: Option<f32>,
	bounce_scale: Option<f32>,
	stretch_range_scale: Option<f32>,
	stretch_motion: Option<f32>,
	xpbd_compliance: Option<f32>,
	motion_coupling: Option<f32>,
	drag_scale: Option<f32>,
	constraint_iterations: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDynamicsSolverColliderAugmentOverride {
	name: Option<String>,
	#[serde(alias = "sourceIdContains", alias = "source_contains", alias = "contains")]
	source_id_contains: Option<Vec<String>>,
	#[serde(alias = "colliderPathContains", alias = "collider_contains")]
	collider_path_contains: Option<Vec<String>>,
}

fn manifest_rest_response_override(rest_response: Option<f32>, legacy_stiffness_hz: Option<f32>) -> Option<f32> {
	rest_response
		.filter(|value| value.is_finite())
		.map(|value| value.clamp(0.0, 1.0))
		.or_else(|| {
			legacy_stiffness_hz.filter(|value| value.is_finite()).map(|value| {
				if value <= 1.0 {
					value.clamp(0.0, 1.0)
				} else {
					(value / 60.0).clamp(0.0, 1.0)
				}
			})
		})
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestBoneColliders {
	enabled: Option<bool>,
	radius_mm: Option<ManifestBoneColliderRadiiMm>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestBoneColliderRadiiMm {
	head: Option<f32>,
	neck_chest: Option<f32>,
	torso: Option<f32>,
	upper_arms: Option<f32>,
	lower_arms: Option<f32>,
	hands: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestCameraSetting {
	locked: Option<bool>,
	/// 注視点（world 座標 [x, y, z]）。renderer 側 `OrbitCamera::target` の初期値。
	target: Option<[f32; 3]>,
	/// 経度（degree）。アバター正面（+Z 側）を 0 として時計回り。
	longitude_deg: Option<f32>,
	/// 緯度（degree）。水平を 0、見下ろし方向が +。
	latitude_deg: Option<f32>,
	/// 注視点からカメラまでの距離（メートル）。
	radius: Option<f32>,
	/// 対角視野角（degree）。35mm 換算 ≒ 35deg。
	diagonal_fov_deg: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestEnvironment {
	color: Option<ManifestEnvironmentColor>,
	lighting: Option<ManifestLighting>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestEnvironmentColor {
	exposure: Option<f32>,
	contrast: Option<f32>,
	saturation: Option<f32>,
	look: Option<String>,
	intensity: Option<f32>,
	temperature: Option<f32>,
	tint: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestLighting {
	environment: Option<ManifestEnvironmentLight>,
	directional: Option<ManifestDirectionalLight>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestEnvironmentLight {
	enabled: Option<bool>,
	color: Option<[f32; 3]>,
	intensity: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestDirectionalLight {
	enabled: Option<bool>,
	color: Option<[f32; 3]>,
	intensity: Option<f32>,
	#[serde(alias = "longitude_deg")]
	azimuth_deg: Option<f32>,
	#[serde(alias = "latitude_deg")]
	elevation_deg: Option<f32>,
	follow_camera_yaw: Option<bool>,
	#[serde(rename = "reference")]
	/// Deprecated manifest spelling. Kept only to read existing profiles.
	legacy_reference: Option<String>,
	follow_camera_pitch: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestEffects {
	avatar: Option<ManifestAvatarEffects>,
	post: Option<ManifestPostEffects>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestPostEffects {
	bloom: Option<ManifestBloom>,
	ssao: Option<ManifestSsao>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestBloom {
	enabled: Option<bool>,
	strength: Option<f32>,
	threshold: Option<f32>,
	radius: Option<f32>,
	quality: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestSsao {
	enabled: Option<bool>,
	strength: Option<f32>,
	radius: Option<f32>,
	bias: Option<f32>,
	range: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAvatarEffects {
	outline_policy: Option<String>,
	#[serde(alias = "outline_kind")]
	outline_type: Option<String>,
	outline_width: Option<f32>,
	outline_color: Option<[f32; 3]>,
	outline_lighting_mix: Option<f32>,
	outline_roundness: Option<f32>,
	outline: Option<ManifestAvatarOutline>,
	rim: Option<ManifestAvatarRim>,
	matcap: Option<ManifestAvatarMatcap>,
	specular: Option<ManifestAvatarSpecular>,
	ambient_occlusion: Option<ManifestAvatarAmbientOcclusion>,
	contact_shadow: Option<ManifestContactShadow>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAvatarOutline {
	policy: Option<String>,
	#[serde(alias = "kind")]
	r#type: Option<String>,
	width: Option<f32>,
	color: Option<[f32; 3]>,
	lighting_mix: Option<f32>,
	roundness: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAvatarRim {
	policy: Option<String>,
	color: Option<[f32; 3]>,
	intensity: Option<f32>,
	lighting_mix: Option<f32>,
	fresnel_power: Option<f32>,
	lift: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAvatarMatcap {
	scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAvatarSpecular {
	enabled: Option<bool>,
	intensity: Option<f32>,
	power: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestAvatarAmbientOcclusion {
	strength: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ManifestContactShadow {
	enabled: Option<bool>,
	strength: Option<f32>,
	radius: Option<f32>,
	softness: Option<f32>,
	height: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AvatarManifestSummary {
	title: Option<String>,
	avatar_path: Option<PathBuf>,
	wardrobe_set: Option<String>,
	wardrobe: Option<ManifestWardrobe>,
	icon_path: Option<PathBuf>,
	vmc_address: Option<String>,
	vmc_port: Option<u16>,
	motion: Option<ManifestMotion>,
	arm_pose: Option<un_avatar_core::ArmPose>,
	lip_sync: Option<ManifestLipSync>,
	audio_link: Option<ManifestAudioLink>,
	physics: Option<ManifestPhysics>,
	output: Option<ManifestOutput>,
	runtime: Option<ManifestRuntime>,
	aa: Option<String>,
	render_quality: Option<ManifestRenderQuality>,
	transparent: Option<bool>,
	input_passthrough: Option<bool>,
	decorations: Option<bool>,
	background_color: Option<[f32; 3]>,
	clear_color: Option<[f64; 4]>,
	profile: Option<ManifestProfile>,
	spout: Option<ManifestSpout>,
	window: Option<ManifestWindow>,
	animator: Option<ManifestAnimator>,
	debug: Option<ManifestDebug>,
	camera: Option<ManifestCameraSetting>,
	environment: Option<ManifestEnvironment>,
	effects: Option<ManifestEffects>,
}

fn manifest_animator_action_settings(animator: Option<&ManifestAnimator>) -> Vec<AnimatorActionSetting> {
	let Some(animator) = animator else {
		return Vec::new();
	};
	let mut actions = Vec::new();
	for id in animator.action_ids.iter().flatten() {
		let id = id.trim();
		if id.is_empty() || actions.iter().any(|action: &AnimatorActionSetting| action.id == id) {
			continue;
		}
		actions.push(AnimatorActionSetting {
			id: id.to_string(),
			mode: "toggle".to_string(),
			value: None,
			transition_curve: None,
			transition_ms: None,
		});
	}
	for action in animator.actions.iter().flatten() {
		let id = action.id.as_deref().unwrap_or("").trim();
		let mode = normalize_animator_action_mode(action.mode.as_deref().unwrap_or("off"));
		if id.is_empty() || !animator_action_mode_is_enabled(&mode) {
			continue;
		}
		if let Some(existing) = actions.iter_mut().find(|existing| existing.id == id) {
			existing.mode = mode;
			existing.value = action.value.filter(|value| value.is_finite());
			existing.transition_curve = normalize_animator_transition_curve_opt(action.transition_curve.as_deref());
			existing.transition_ms = action.transition_ms.map(|value| value.min(3000)).filter(|value| *value > 0);
		} else {
			actions.push(AnimatorActionSetting {
				id: id.to_string(),
				mode,
				value: action.value.filter(|value| value.is_finite()),
				transition_curve: normalize_animator_transition_curve_opt(action.transition_curve.as_deref()),
				transition_ms: action.transition_ms.map(|value| value.min(3000)).filter(|value| *value > 0),
			});
		}
	}
	actions
}

fn manifest_animator_binding_settings(animator: Option<&ManifestAnimator>) -> Vec<AnimatorBindingSetting> {
	let Some(animator) = animator else {
		return Vec::new();
	};
	animator
		.bindings
		.iter()
		.flatten()
		.filter_map(|binding| {
			let action_id = binding.action_id.as_deref().unwrap_or("").trim();
			if action_id.is_empty() {
				return None;
			}
			let kind = normalize_wardrobe_binding_kind(binding.kind.as_deref().unwrap_or("keyboard"));
			if kind == "keyboard" {
				let value = binding.binding.as_deref().unwrap_or("").trim();
				if value.is_empty() {
					return None;
				}
				Some(AnimatorBindingSetting {
					action_id: action_id.to_string(),
					kind,
					binding: Some(value.to_string()),
					device: None,
					channel: None,
					note: None,
				})
			} else if kind == "midi_note" {
				let channel = binding.channel.filter(|channel| (1..=16).contains(channel));
				let note = binding.note.filter(|note| *note <= 127);
				if channel.is_none() || note.is_none() {
					return None;
				}
				Some(AnimatorBindingSetting {
					action_id: action_id.to_string(),
					kind,
					binding: None,
					device: binding
						.device
						.as_ref()
						.map(|device| device.trim().to_string())
						.filter(|device| !device.is_empty()),
					channel,
					note,
				})
			} else {
				None
			}
		})
		.collect()
}

fn manifest_wardrobe_shortcut_settings(wardrobe: Option<&ManifestWardrobe>) -> Vec<WardrobeShortcutSetting> {
	let Some(wardrobe) = wardrobe else {
		return Vec::new();
	};
	let mut shortcuts = Vec::new();
	for shortcut in wardrobe.shortcuts.iter().flatten() {
		let set_id = shortcut.set_id.as_deref().unwrap_or("").trim();
		let shortcut_value = shortcut.shortcut.as_deref().unwrap_or("").trim();
		if shortcut_value.is_empty() || shortcuts.iter().any(|existing: &WardrobeShortcutSetting| existing.set_id == set_id) {
			continue;
		}
		shortcuts.push(WardrobeShortcutSetting {
			set_id: set_id.to_string(),
			shortcut: shortcut_value.to_string(),
		});
	}
	shortcuts
}

fn manifest_wardrobe_binding_settings(wardrobe: Option<&ManifestWardrobe>) -> Vec<WardrobeBindingSetting> {
	let Some(wardrobe) = wardrobe else {
		return Vec::new();
	};
	let mut bindings = Vec::new();
	for shortcut in wardrobe.shortcuts.iter().flatten() {
		let set_id = shortcut.set_id.as_deref().unwrap_or("").trim();
		let shortcut_value = shortcut.shortcut.as_deref().unwrap_or("").trim();
		if shortcut_value.is_empty() {
			continue;
		}
		bindings.push(WardrobeBindingSetting {
			set_id: set_id.to_string(),
			kind: "keyboard".to_string(),
			binding: Some(shortcut_value.to_string()),
			device: None,
			channel: None,
			note: None,
		});
	}
	for binding in wardrobe.bindings.iter().flatten() {
		let set_id = binding.set_id.as_deref().unwrap_or("").trim();
		let kind = normalize_wardrobe_binding_kind(binding.kind.as_deref().unwrap_or("keyboard"));
		if kind == "keyboard" {
			let value = binding.binding.as_deref().unwrap_or("").trim();
			if value.is_empty() {
				continue;
			}
			bindings.push(WardrobeBindingSetting {
				set_id: set_id.to_string(),
				kind,
				binding: Some(value.to_string()),
				device: None,
				channel: None,
				note: None,
			});
		} else if kind == "midi_note" {
			let channel = binding.channel.filter(|channel| (1..=16).contains(channel));
			let note = binding.note.filter(|note| *note <= 127);
			if channel.is_none() || note.is_none() {
				continue;
			}
			bindings.push(WardrobeBindingSetting {
				set_id: set_id.to_string(),
				kind,
				binding: None,
				device: binding
					.device
					.as_ref()
					.map(|device| device.trim().to_string())
					.filter(|device| !device.is_empty()),
				channel,
				note,
			});
		}
	}
	bindings
}

fn manifest_wardrobe_billboard_anchor(wardrobe: Option<&ManifestWardrobe>) -> String {
	let value = wardrobe
		.and_then(|wardrobe| wardrobe.transition.as_ref())
		.and_then(|transition| transition.billboard_anchor.as_deref())
		.unwrap_or("neck")
		.trim()
		.to_ascii_lowercase();
	match value.as_str() {
		"head" | "neck" | "spine" => value,
		_ => "neck".to_string(),
	}
}

fn manifest_wardrobe_billboard_y_offset_mm(wardrobe: Option<&ManifestWardrobe>) -> f32 {
	wardrobe
		.and_then(|wardrobe| wardrobe.transition.as_ref())
		.and_then(|transition| transition.billboard_y_offset_mm)
		.filter(|value| value.is_finite())
		.unwrap_or(0.0)
		.clamp(-1000.0, 1000.0)
}

fn normalize_wardrobe_binding_kind(kind: &str) -> String {
	match kind.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"midi_note" | "midinote" | "midi note" => "midi_note".to_string(),
		_ => "keyboard".to_string(),
	}
}

fn read_manifest_animator_action_settings(path: &Path) -> Result<Vec<AnimatorActionSetting>, String> {
	let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
	let manifest: AvatarManifestSummary = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))?;
	Ok(manifest_animator_action_settings(manifest.animator.as_ref()))
}

fn normalize_animator_action_mode(mode: &str) -> String {
	match mode.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"toggle" => "toggle".to_string(),
		"one_shot" | "oneshot" | "one shot" => "one_shot".to_string(),
		_ => "off".to_string(),
	}
}

fn normalize_animator_transition_curve_opt(curve: Option<&str>) -> Option<String> {
	let curve = match curve.unwrap_or("none").trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"linear" => "linear",
		"ease_in" | "easein" => "ease_in",
		"ease_out" | "easeout" => "ease_out",
		"ease_in_out" | "easeinout" => "ease_in_out",
		_ => "none",
	};
	(curve != "none").then(|| curve.to_string())
}

fn animator_action_mode_is_enabled(mode: &str) -> bool {
	matches!(normalize_animator_action_mode(mode).as_str(), "toggle" | "one_shot")
}

pub fn run() {
	if let Err(error) = review_environment::initialize() {
		eprintln!("{error}");
		return;
	}
	let mut context = tauri::generate_context!();
	if review_environment::ENABLED {
		context.config_mut().identifier = "network.usagi.un-avatar.isolated-review".into();
	}
	let startup_started = Instant::now();
	let mut startup_entries = vec![StartupTimingEntry {
		phase: "process-start".to_string(),
		elapsed_ms: 0,
	}];
	if let Err(error) = set_process_app_user_model_id() {
		eprintln!("un-avatar-supervisor: set AppUserModelID failed: {error}");
	}
	match run_startup_proxy_command() {
		Ok(true) => return,
		Ok(false) => {}
		Err(error) => eprintln!("un-avatar-supervisor: startup proxy command failed: {error}"),
	}
	record_startup_timing(&mut startup_entries, startup_started, "startup-proxy-checked");
	// Phase E settings policy (decision 1+2): user dir が空のとき限定で
	// bundled テンプレートをコピーする。app builder 構築前 (Tauri 依存無し)
	// に実行することで、setup callback 内のどの順序で何が走るかに依存しない。
	ensure_user_profiles_seeded();
	record_startup_timing(&mut startup_entries, startup_started, "profiles-seeded");
	let mut initial_settings = load_app_settings();
	if prune_pinned_taskbar_profile_ids(&mut initial_settings).unwrap_or_else(|error| {
		eprintln!("un-avatar-supervisor: failed to prune taskbar profile pins: {error}");
		false
	}) {
		if let Err(error) = write_app_settings(&initial_settings) {
			eprintln!("un-avatar-supervisor: failed to save pruned taskbar profile pins: {error}");
		}
	}
	record_startup_timing(&mut startup_entries, startup_started, "settings-ready");
	let startup_open_profile_manifest = startup_open_profile_manifest_arg(env::args_os())
		.unwrap_or_else(|error| {
			eprintln!("un-avatar-supervisor: startup profile selection ignored: {error}");
			None
		})
		.or_else(review_environment::attached_manifest);
	if let Some(manifest_path) = startup_open_profile_manifest.as_deref() {
		if let Ok(setting) = read_avatar_setting(manifest_path, ProfileStorage::User) {
			initial_settings.last_selected_setting_id = Some(setting.id);
		}
	}
	// AppRuntimeSettings.locale が未設定 / 未サポートなら OS → ja-JP の順で解決し、
	// rust-i18n のグローバル locale を反映する (tray menu / native notification 用)。
	// 解決済の値は initial_settings 内に書き戻し、Mutex 化されたあともクライアントに
	// 一貫した locale が返るようにする。永続化は次回 sync_app_settings 経由。
	if initial_settings.locale.is_empty() || !crate::i18n::UN_I18N_STORE.has_locale(&initial_settings.locale) {
		let resolved = crate::i18n::resolve_default_locale(&crate::i18n::UN_I18N_STORE);
		tracing::info!(locale = %resolved, "i18n: resolving locale from OS / fallback");
		initial_settings.locale = resolved;
	}
	crate::i18n::apply_locale(&initial_settings.locale);
	record_startup_timing(&mut startup_entries, startup_started, "tauri-build-start");
	tauri::Builder::default()
		.plugin(tauri_plugin_single_instance::init(
			|app, args, _cwd| match startup_proxy_manifest_arg(args.clone()).and_then(|manifest_path| {
				if let Some(manifest_path) = manifest_path {
					launch_renderer_manifest_in_existing_app(app, &manifest_path).map(|_| true)
				} else {
					Ok(false)
				}
			}) {
				Ok(true) => {}
				Ok(false) => {
					if let Some(manifest_path) = startup_open_profile_manifest_arg(args).ok().flatten() {
						let _ = request_open_profile_manifest_in_existing_app(app, &manifest_path);
					}
					show_main_window(app);
				}
				Err(error) => {
					eprintln!("un-avatar-supervisor: single-instance proxy command failed: {error}");
					show_main_window(app);
				}
			},
		))
		.plugin(tauri_plugin_notification::init())
		.register_uri_scheme_protocol("un-avatar-profile-icon", |_ctx, request| profile_icon_protocol_response(request))
		.register_uri_scheme_protocol("un-avatar-thumbnail", |_ctx, request| thumbnail_protocol_response(request))
		.manage(Mutex::new(SupervisorState::default()))
		.manage(Mutex::new(close_gate::CloseGate::default()))
		.manage(Mutex::new(initial_settings.clone()))
		.manage(Mutex::new(StartupTimingState {
			started: startup_started,
			entries: startup_entries,
		}))
		.setup(move |app| {
			record_startup_timing_state(app.handle(), "tauri-setup-enter");
			prewarm_runtime_control_session();
			if let Some(manifest_path) = startup_open_profile_manifest.as_deref() {
				if let Some(state) = app.try_state::<Mutex<SupervisorState>>() {
					let _ = attach_standalone_renderer_manifest_in_state(manifest_path, state.inner());
				}
			}
			let window = setup_main_window(app)?;
			record_startup_timing_state(app.handle(), "main-window-created");
			refresh_taskbar_launcher_profile_tasks_in_background(app.handle().clone());
			if initial_settings.system_tray_enabled && initial_settings.start_minimized_to_tray {
				let _ = window.hide();
			}
			attach_hide_on_close(window, app.handle().clone());
			if initial_settings.system_tray_enabled {
				setup_tray_after_window_ready(app.handle().clone());
			}
			record_startup_timing_state(app.handle(), "tauri-setup-ready");
			Ok(())
		})
		.invoke_handler(tauri::generate_handler![
			resolve_supervisor_close,
			activate_renderer_window,
			app_version,
			open_external_url,
			clear_app_notifications,
			compress_diagnostics,
			duplicate_avatar_setting,
			delete_avatar_setting,
			list_deleted_avatar_settings,
			restore_avatar_setting,
			export_diagnostics,
			get_app_settings,
			get_avatar_setting_details,
			get_startup_timing,
			get_renderer_cache_status,
			get_renderer_runtime_status,
			get_native_notification_status,
			list_app_notifications,
			list_avatar_settings,
			list_gpu_adapters,
			list_diagnostics_exports,
			list_renderers,
			launch_renderer,
			new_avatar_setting,
			prewarm_renderer_scene_cache,
			create_renderer_desktop_shortcut,
			create_taskbar_launcher_shortcuts,
			set_taskbar_profile_pinned,
			clear_taskbar_profile_pins,
			pick_file_path,
			capture_midi_note_binding,
			begin_midi_note_capture,
			cancel_midi_note_capture,
			read_vrm_metadata,
			read_unavatar_metadata,
			save_avatar_thumbnail_icon,
			save_profile_icon_from_data_url,
			read_diagnostics_export,
			reveal_profiles_dir,
			reorder_avatar_settings,
			list_profile_order_recovery,
			restore_profile_order,
			reveal_path,
			save_supervisor_logs,
			log_frontend_error,
			reveal_supervisor_logs_dir,
			capture_renderer_screenshot,
			set_renderer_expression_override,
			activate_renderer_runtime_action,
			set_renderer_runtime_parameter,
			clear_renderer_expression_overrides,
			set_renderer_look_at,
			set_renderer_show_axes,
			set_renderer_show_bone_colliders,
			set_renderer_camera_lock,
			list_lip_sync_inputs,
			reload_renderer_arm_pose,
			reload_renderer_lip_sync,
			set_renderer_apply_vmc_root_translation,
			set_renderer_motion_receivers,
			set_renderer_dynamics,
			set_renderer_dynamics_enabled,
			set_renderer_primary_motion_source,
			set_renderer_avatar_outline,
			set_renderer_lighting,
			set_renderer_environment_color,
			set_renderer_bloom,
			set_renderer_ssao,
			set_renderer_contact_shadow,
			set_renderer_camera_fov,
			set_renderer_camera_state,
			save_renderer_camera_to_profile,
			restore_renderer_camera_from_profile,
			save_renderer_spout_profile,
			restore_renderer_output_from_profile,
			save_renderer_window_to_profile,
			restore_renderer_window_from_profile,
			reset_renderer_camera,
			set_renderer_clear_color,
			set_renderer_camera_orbit,
			set_renderer_spout_output,
			set_renderer_window,
			send_test_native_notification,
			stop_renderer,
			stop_all_renderers,
			clear_renderer_cache,
			sync_app_settings,
			read_unavatar_wardrobe_options,
			read_unavatar_animator_action_page,
			set_last_selected_setting_id,
			update_avatar_setting_path,
			update_avatar_setting_value,
			update_avatar_setting_values,
			crate::i18n::i18n_get_svelte_bundle,
			crate::i18n::i18n_available_locales,
			crate::i18n::i18n_resolve_default_locale,
		])
		.run(context)
		.expect("error while running UN Avatar Supervisor");
}

fn record_startup_timing(entries: &mut Vec<StartupTimingEntry>, started: Instant, phase: &str) {
	entries.push(StartupTimingEntry {
		phase: phase.to_string(),
		elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
	});
}

fn record_startup_timing_state(app: &tauri::AppHandle, phase: &str) {
	let Some(state) = app.try_state::<Mutex<StartupTimingState>>() else {
		return;
	};
	if let Ok(mut state) = state.lock() {
		let started = state.started;
		record_startup_timing(&mut state.entries, started, phase);
	};
}

#[tauri::command]
fn get_startup_timing(state: State<'_, Mutex<StartupTimingState>>) -> Result<StartupTimingSnapshot, String> {
	let state = state.lock().map_err(|_| "startup timing state poisoned".to_string())?;
	Ok(StartupTimingSnapshot {
		entries: state.entries.clone(),
		total_ms: state.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
	})
}

fn refresh_taskbar_launcher_profile_tasks_in_background(app: tauri::AppHandle) {
	if review_environment::ENABLED {
		return;
	}
	let _ = std::thread::Builder::new()
		.name("un-avatar-taskbar-refresh".to_string())
		.spawn(move || {
			std::thread::sleep(Duration::from_secs(1));
			// Read after the delay and hold the same mutex as pin edits through
			// publication: a startup snapshot must not overwrite newer pins.
			let Some(state) = app.try_state::<Mutex<AppRuntimeSettings>>() else {
				return;
			};
			let Ok(settings) = state.lock() else {
				return;
			};
			if ensure_app_settings_loaded(&settings).is_err() {
				return;
			}
			if let Err(error) = update_taskbar_launcher_profile_tasks(&settings) {
				eprintln!("un-avatar-supervisor: failed to refresh taskbar profile tasks: {error}");
			}
		});
}

fn setup_tray_after_window_ready(app: tauri::AppHandle) {
	let _ = std::thread::Builder::new().name("un-avatar-tray-setup".to_string()).spawn(move || {
		std::thread::sleep(Duration::from_millis(250));
		let app_for_setup = app.clone();
		if let Err(error) = app.run_on_main_thread(move || {
			if let Err(error) = setup_tray(&app_for_setup) {
				eprintln!("un-avatar-supervisor: delayed tray setup failed: {error}");
			}
		}) {
			eprintln!("un-avatar-supervisor: schedule delayed tray setup failed: {error}");
		}
	});
}

fn setup_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
	if app.tray_by_id("un-avatar-tray").is_some() {
		return Ok(());
	}
	let menu = build_tray_menu(app)?;
	let icon = Image::from_bytes(include_bytes!("../../../../assets/brand/un-avatar-artwork-supervisor.png"))?;
	TrayIconBuilder::with_id("un-avatar-tray")
		.tooltip(APP_TITLE)
		.icon(icon)
		.menu(&menu)
		.show_menu_on_left_click(false)
		.on_menu_event(handle_tray_menu_event)
		.on_tray_icon_event(|tray, event| {
			if let TrayIconEvent::DoubleClick {
				button: MouseButton::Left, ..
			} = event
			{
				show_main_window(tray.app_handle());
			}
		})
		.build(app)?;
	Ok(())
}

fn build_tray_menu<R: Runtime, M: Manager<R>>(manager: &M) -> tauri::Result<Menu<R>> {
	let launch_menu = Submenu::new(manager, &t!("tray.launch"), true)?;
	let tray_settings = tray_launch_settings().unwrap_or_default();
	if tray_settings.is_empty() {
		let empty = MenuItem::with_id(manager, "launch:none", &t!("tray.launch_none"), false, None::<&str>)?;
		launch_menu.append(&empty)?;
	} else {
		for setting in tray_settings {
			let item = MenuItem::with_id(manager, format!("launch:{}", setting.id), setting.name, true, None::<&str>)?;
			launch_menu.append(&item)?;
		}
	}
	let open = MenuItem::with_id(manager, "open", &t!("tray.open"), true, None::<&str>)?;
	let stop_all = MenuItem::with_id(manager, "stop_all", &t!("tray.stop_all"), true, None::<&str>)?;
	let quit = MenuItem::with_id(manager, "quit", &t!("tray.quit"), true, None::<&str>)?;
	let menu = Menu::new(manager)?;
	menu.append(&open)?;
	menu.append(&launch_menu)?;
	menu.append(&stop_all)?;
	menu.append(&quit)?;
	Ok(menu)
}

fn handle_tray_menu_event(app: &tauri::AppHandle, event: tauri::menu::MenuEvent) {
	match event.id().as_ref() {
		"open" => show_main_window(app),
		id if id.starts_with("launch:") => {
			let setting_id = id.trim_start_matches("launch:");
			if setting_id != "none" {
				if let Some(state) = app.try_state::<Mutex<SupervisorState>>() {
					let settings = app
						.try_state::<Mutex<AppRuntimeSettings>>()
						.and_then(|settings| settings.lock().ok().map(|settings| settings.clone()))
						.unwrap_or_default();
					let _ = launch_renderer_in_state(setting_id, &state, &settings);
				}
			}
		}
		"stop_all" => {
			if let Some(state) = app.try_state::<Mutex<SupervisorState>>() {
				if let Err(error) = stop_all_in_state(&state) {
					eprintln!("Renderer shutdown failed: {error}");
					show_main_window(app);
				}
			}
		}
		"quit" => request_supervisor_close(app, close_gate::CloseIntent::Quit),
		_ => {}
	}
}

fn refresh_tray_menu(app: &tauri::AppHandle) -> Result<(), String> {
	let Some(tray) = app.tray_by_id("un-avatar-tray") else {
		return Ok(());
	};
	let menu = build_tray_menu(app).map_err(|e| format!("build tray menu: {e}"))?;
	tray.set_menu(Some(menu)).map_err(|e| format!("set tray menu: {e}"))
}

fn quit_from_tray(app: &tauri::AppHandle) -> Result<bool, String> {
	let settings = app
		.try_state::<Mutex<AppRuntimeSettings>>()
		.and_then(|settings| settings.lock().ok().map(|settings| settings.clone()))
		.unwrap_or_default();
	match settings.quit_behavior {
		QuitBehavior::StopRenderers => {
			if let Some(state) = app.try_state::<Mutex<SupervisorState>>() {
				stop_all_in_state(&state)?;
			}
		}
		QuitBehavior::LeaveRenderers => {}
		QuitBehavior::Ask => {
			if renderer_running(app) {
				match ask_quit_with_renderers() {
					rfd::MessageDialogResult::Yes => {
						if let Some(state) = app.try_state::<Mutex<SupervisorState>>() {
							stop_all_in_state(&state)?;
						}
					}
					rfd::MessageDialogResult::No => {}
					_ => {
						show_main_window(app);
						return Ok(false);
					}
				}
			}
		}
	}
	app.exit(0);
	Ok(true)
}

fn request_supervisor_close(app: &tauri::AppHandle, intent: close_gate::CloseIntent) {
	let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
		return;
	};
	let gate = app.state::<Mutex<close_gate::CloseGate>>();
	let Some(id) = gate.lock().expect("close gate").request(intent) else {
		return;
	};
	let script = include_str!("close_review.js").replace("__REQUEST_ID__", &id.to_string());
	if let Err(error) = window.eval(script) {
		let _ = gate.lock().expect("close gate").resolve(id, false);
		eprintln!("Close review failed; keeping Supervisor open: {error}");
		show_main_window(app);
	}
}

#[tauri::command]
async fn resolve_supervisor_close(app: tauri::AppHandle, window: WebviewWindow, request_id: u64, allowed: bool) -> Result<bool, String> {
	if window.label() != MAIN_WINDOW_LABEL {
		return Err("Wrong close review window".into());
	}
	let intent = app
		.state::<Mutex<close_gate::CloseGate>>()
		.lock()
		.map_err(|e| e.to_string())?
		.resolve(request_id, allowed)
		.map_err(str::to_owned)?;
	let Some(intent) = intent else {
		show_main_window(&app);
		return Ok(false);
	};
	// Draft approval precedes all Renderer shutdown actions. Preserve the distinct
	// window-close policy and tray Quit's Stop/Leave/Ask policy.
	if intent == close_gate::CloseIntent::Quit {
		let quit = quit_from_tray(&app);
		if let Err(error) = quit {
			app.state::<Mutex<close_gate::CloseGate>>()
				.lock()
				.map_err(|e| e.to_string())?
				.completion_failed();
			show_main_window(&app);
			return Err(error);
		}
		if !quit.unwrap_or(false) {
			app.state::<Mutex<close_gate::CloseGate>>()
				.lock()
				.map_err(|e| e.to_string())?
				.completion_failed();
			return Ok(false);
		}
	} else if should_stop_all_on_console_exit(&app) {
		if let Some(state) = app.try_state::<Mutex<SupervisorState>>() {
			if let Err(error) = stop_all_in_state(&state) {
				app.state::<Mutex<close_gate::CloseGate>>()
					.lock()
					.map_err(|e| e.to_string())?
					.completion_failed();
				show_main_window(&app);
				return Err(error);
			}
		}
		app.exit(0);
	} else {
		match window.destroy() {
			Err(error) => {
				app.state::<Mutex<close_gate::CloseGate>>()
					.lock()
					.map_err(|e| e.to_string())?
					.completion_failed();
				return Err(error.to_string());
			}
			_ => {}
		}
	}
	Ok(true)
}

fn ask_quit_with_renderers() -> rfd::MessageDialogResult {
	rfd::MessageDialog::new()
		.set_level(rfd::MessageLevel::Warning)
		.set_title(t!("tray.quit_confirm_title"))
		.set_description(t!("tray.quit_confirm_description"))
		.set_buttons(rfd::MessageButtons::YesNoCancel)
		.show()
}

fn setup_main_window(app: &mut tauri::App) -> tauri::Result<WebviewWindow> {
	// 終了時に保存した位置・サイズが Settings にあるなら復元する。保存値は logical px。
	// 旧バージョンが誤って physical px を保存していた場合は、ここで sane な範囲にクランプして
	// 「DPI 150% 環境で毎起動 1.5 倍に膨らみ続ける」状態から自動復旧させる。
	let app_settings = app
		.try_state::<Mutex<AppRuntimeSettings>>()
		.and_then(|s| s.lock().ok().map(|s| s.clone()))
		.unwrap_or_default();
	// 1080p < 通常モニタ <= 4K と仮定して、logical 入力としてあり得ない極端値は
	// builder に渡さず既定値にフォールバックする。
	const MIN_LOGICAL_W: u32 = 820;
	const MIN_LOGICAL_H: u32 = 620;
	const MAX_LOGICAL_W: u32 = 3840;
	const MAX_LOGICAL_H: u32 = 2160;
	let width = app_settings
		.console_window_width
		.filter(|w| (MIN_LOGICAL_W..=MAX_LOGICAL_W).contains(w))
		.unwrap_or(1190);
	let height = app_settings
		.console_window_height
		.filter(|h| (MIN_LOGICAL_H..=MAX_LOGICAL_H).contains(h))
		.unwrap_or(620);
	let mut builder = WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
		.title(app_title_with_version())
		.icon(Image::from_bytes(include_bytes!(
			"../../../../assets/brand/un-avatar-artwork-supervisor.png"
		))?)?
		.inner_size(f64::from(width), f64::from(height))
		.min_inner_size(f64::from(MIN_LOGICAL_W), f64::from(MIN_LOGICAL_H))
		.resizable(true)
		.visible(true);
	if let Some(root) = review_environment::root() {
		builder = builder.data_directory(root.join("webview"));
	}
	// 位置も logical px。負値や極端な座標は OS が画面外スナップしてくれるが、保存値の sanity check は行う。
	if let (Some(x), Some(y)) = (app_settings.console_window_x, app_settings.console_window_y) {
		if (-16384..=16384).contains(&x) && (-16384..=16384).contains(&y) {
			builder = builder.position(f64::from(x), f64::from(y));
		}
	}
	builder.build()
}

fn attach_hide_on_close(window: WebviewWindow, app_handle: tauri::AppHandle) {
	window.on_window_event(move |event| match event {
		WindowEvent::CloseRequested { api, .. } => {
			persist_console_window_geometry(&app_handle);
			if should_hide_on_close(&app_handle) {
				api.prevent_close();
				if let Some(window) = app_handle.get_webview_window(MAIN_WINDOW_LABEL) {
					let _ = window.hide();
				}
				return;
			}
			api.prevent_close();
			request_supervisor_close(&app_handle, close_gate::CloseIntent::Window);
		}
		// ユーザーが移動/リサイズしたタイミングでもメモリ更新だけ行い、Disk 書き込みは閉じるとき。
		// （頻繁な move/resize で write_app_settings を毎回叩くと体感が悪く、また権限要求でブロックされかねない）
		WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
			update_console_window_geometry_in_memory(&app_handle);
		}
		_ => {}
	});
}

/// 現在の Console ウィンドウの outer 位置 / inner サイズを `AppRuntimeSettings` (in-memory) に書き込む。
/// Disk への保存は呼び出し側の `persist_console_window_geometry` 経由で行う。
///
/// **DPI 注意**: `outer_position()` / `inner_size()` は OS のスケーリングが乗った physical px を返すが、
/// `WebviewWindowBuilder::position` / `inner_size` は **logical px** を受け取る（Tauri 2 既定）。
/// このため physical 値をそのまま保存・復元すると、終了→起動で `scale_factor` 倍に拡大される
/// （150% DPI モニタでは毎回ウィンドウが 1.5 倍ずつ巨大化していく）。
/// ここで `scale_factor` で割って logical に正規化してから保存する。
fn update_console_window_geometry_in_memory(app_handle: &tauri::AppHandle) {
	let Some(window) = app_handle.get_webview_window(MAIN_WINDOW_LABEL) else {
		return;
	};
	let Some(state) = app_handle.try_state::<Mutex<AppRuntimeSettings>>() else {
		return;
	};
	let scale = window.scale_factor().unwrap_or(1.0).max(0.1);
	let Ok(mut state) = state.lock() else { return };
	if let Ok(pos) = window.outer_position() {
		let logical = pos.to_logical::<f64>(scale);
		state.console_window_x = Some(logical.x.round() as i32);
		state.console_window_y = Some(logical.y.round() as i32);
	}
	if let Ok(size) = window.inner_size() {
		let logical = size.to_logical::<f64>(scale);
		state.console_window_width = Some(logical.width.round().max(0.0) as u32);
		state.console_window_height = Some(logical.height.round().max(0.0) as u32);
	}
}

/// in-memory 更新したあと Disk へ書き出す。CloseRequested など終端で 1 度だけ呼ぶ想定。
fn persist_console_window_geometry(app_handle: &tauri::AppHandle) {
	update_console_window_geometry_in_memory(app_handle);
	let Some(state) = app_handle.try_state::<Mutex<AppRuntimeSettings>>() else {
		return;
	};
	let Ok(state) = state.lock() else { return };
	if let Err(e) = write_app_settings(&state) {
		eprintln!("un-avatar-supervisor: persist console window geometry failed: {e}");
	}
}

fn should_hide_on_close(app_handle: &tauri::AppHandle) -> bool {
	let Some((system_tray_enabled, minimize_to_tray, close_to_tray_while_running)) =
		app_handle.try_state::<Mutex<AppRuntimeSettings>>().and_then(|settings| {
			settings.lock().ok().map(|settings| {
				(
					settings.system_tray_enabled,
					settings.minimize_to_tray,
					settings.close_to_tray_while_running,
				)
			})
		})
	else {
		return false;
	};
	if !system_tray_enabled {
		return false;
	}
	minimize_to_tray || (close_to_tray_while_running && renderer_running(app_handle))
}

fn should_stop_all_on_console_exit(app_handle: &tauri::AppHandle) -> bool {
	app_handle
		.try_state::<Mutex<AppRuntimeSettings>>()
		.and_then(|settings| settings.lock().ok().map(|settings| settings.stop_all_on_console_exit))
		.unwrap_or(false)
}

fn renderer_running(app_handle: &tauri::AppHandle) -> bool {
	app_handle
		.try_state::<Mutex<SupervisorState>>()
		.and_then(|state| {
			state.lock().ok().map(|state| {
				state.renderers.values().any(|renderer| {
					matches!(
						renderer.info.state,
						RendererState::Starting | RendererState::Running | RendererState::Degraded
					)
				})
			})
		})
		.unwrap_or(false)
}

fn show_main_window(app: &tauri::AppHandle) {
	if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
		let _ = window.show();
		let _ = window.set_focus();
	}
}

#[tauri::command]
fn list_avatar_settings() -> Result<Vec<AvatarSetting>, String> {
	let mut by_id = BTreeMap::new();
	let hidden_seed_ids = read_hidden_seed_profile_ids()?;
	for (storage, dir) in profile_dirs() {
		if !dir.is_dir() {
			continue;
		}
		let entries = fs::read_dir(&dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
		for entry in entries.flatten() {
			let path = entry.path();
			if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
				continue;
			}
			if let Ok(setting) = read_avatar_setting_summary(&path, storage) {
				if storage == ProfileStorage::Seed && hidden_seed_ids.iter().any(|id| id == &setting.id) {
					continue;
				}
				by_id.insert(setting.id.clone(), setting);
			}
		}
	}
	let mut settings = by_id.into_values().collect::<Vec<_>>();
	settings.sort_by(|a, b| {
		a.sort_order
			.cmp(&b.sort_order)
			.then(a.created_at.cmp(&b.created_at))
			.then(a.name.cmp(&b.name))
			.then(a.id.cmp(&b.id))
	});
	Ok(settings)
}

#[tauri::command]
fn get_avatar_setting_details(setting_id: String) -> Result<AvatarSetting, String> {
	let setting = resolve_avatar_setting(&setting_id)?;
	read_avatar_setting(Path::new(&setting.manifest_path), setting.storage)
}

fn tray_launch_settings() -> Result<Vec<AvatarSetting>, String> {
	list_avatar_settings()
}

#[tauri::command]
fn list_renderers(
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
	settings: State<'_, Mutex<AppRuntimeSettings>>,
) -> Result<Vec<RendererInstance>, String> {
	let crash_notifications = settings.lock().map(|settings| settings.crash_notifications).unwrap_or(true);
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	refresh_renderer_states(&mut state, crash_notifications, Some(&app));
	Ok(state.renderers.values().map(|renderer| renderer.info.clone()).collect())
}

#[tauri::command]
fn get_renderer_runtime_status(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<RendererRuntimeStatus, String> {
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	refresh_renderer_states(&mut state, false, None);
	let renderer = state.renderers.get(&id).ok_or_else(|| format!("renderer not found: {id}"))?;
	Ok(runtime_status_from_renderer(renderer))
}

#[tauri::command]
fn app_version() -> String {
	env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
	if !(url.starts_with("https://") || url.starts_with("http://")) {
		return Err(format!("refused to open non-http(s) url: {url}"));
	}
	#[cfg(windows)]
	{
		Command::new("cmd")
			.args(["/C", "start", "", &url])
			.spawn()
			.map_err(|e| format!("open url: {e}"))?;
		return Ok(());
	}
	#[cfg(target_os = "macos")]
	{
		Command::new("open").arg(&url).spawn().map_err(|e| format!("open url: {e}"))?;
		return Ok(());
	}
	#[cfg(target_os = "linux")]
	{
		Command::new("xdg-open").arg(&url).spawn().map_err(|e| format!("open url: {e}"))?;
		return Ok(());
	}
	#[cfg_attr(any(windows, target_os = "macos", target_os = "linux"), allow(unreachable_code))]
	Err("unsupported platform".to_string())
}

#[tauri::command]
fn list_app_notifications(state: State<'_, Mutex<SupervisorState>>) -> Result<Vec<AppNotification>, String> {
	let state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	Ok(state.notifications.clone())
}

#[tauri::command]
fn clear_app_notifications(state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	state.notifications.clear();
	Ok(())
}

#[tauri::command]
fn get_native_notification_status(app: tauri::AppHandle) -> Result<NativeNotificationStatus, String> {
	native_notification_status(&app)
}

fn native_notification_status(app: &tauri::AppHandle) -> Result<NativeNotificationStatus, String> {
	let permission_state = app
		.notification()
		.permission_state()
		.map_err(|error| format!("native notification status failed: {error}"))?;
	Ok(NativeNotificationStatus {
		permission_state: permission_state_label(permission_state).to_string(),
	})
}

#[tauri::command]
fn send_test_native_notification(app: tauri::AppHandle) -> Result<(), String> {
	shell_integration::require_enabled()?;
	app.notification()
		.builder()
		.title(t!("notifications.test.title"))
		.body(t!("notifications.test.body"))
		.show()
		.map_err(|error| format!("native notification test failed: {error}"))
}

#[tauri::command]
fn export_diagnostics(
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
	settings: State<'_, Mutex<AppRuntimeSettings>>,
) -> Result<String, String> {
	let app_settings = settings.lock().map_err(|_| "app settings state poisoned".to_string())?.clone();
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	refresh_renderer_states(&mut state, false, None);
	let generated_at_secs = current_unix_secs();
	let bundle = SupervisorDiagnosticsBundle {
		version: env!("CARGO_PKG_VERSION"),
		generated_at_secs,
		repo_root: repo_root().display().to_string(),
		build: supervisor_build_info(),
		app_settings,
		native_notifications: native_notification_status(&app)?,
		profiles: profile_diagnostics(),
		renderers: state.renderers.values().map(renderer_diagnostics).collect(),
		notifications: state.notifications.clone(),
	};
	let dir = diagnostics_dir();
	fs::create_dir_all(&dir).map_err(|e| format!("create diagnostics dir {}: {e}", dir.display()))?;
	let path = dir.join(format!("un-avatar-supervisor-{generated_at_secs}.json"));
	let text = serde_json::to_string_pretty(&bundle).map_err(|e| format!("serialize diagnostics: {e}"))?;
	fs::write(&path, text).map_err(|e| format!("write diagnostics {}: {e}", path.display()))?;
	Ok(path.display().to_string())
}

#[tauri::command]
fn list_diagnostics_exports() -> Result<Vec<DiagnosticsExportEntry>, String> {
	let dir = diagnostics_dir();
	if !dir.is_dir() {
		return Ok(Vec::new());
	}
	let mut entries = Vec::new();
	for entry in fs::read_dir(&dir).map_err(|e| format!("read diagnostics dir {}: {e}", dir.display()))? {
		let entry = entry.map_err(|e| format!("read diagnostics entry: {e}"))?;
		let path = entry.path();
		if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
			continue;
		}
		let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
			continue;
		};
		if !file_name.starts_with("un-avatar-supervisor-") {
			continue;
		}
		let metadata = entry
			.metadata()
			.map_err(|e| format!("read diagnostics metadata {}: {e}", path.display()))?;
		let archive_path = diagnostics_archive_path(&path);
		let archive_metadata = archive_path.metadata().ok();
		entries.push(DiagnosticsExportEntry {
			path: path.display().to_string(),
			archive_path: archive_metadata.as_ref().map(|_| archive_path.display().to_string()),
			generated_at_secs: diagnostics_generated_at_secs(&path),
			modified_at_secs: metadata.modified().ok().and_then(system_time_secs),
			size_bytes: metadata.len(),
			archive_size_bytes: archive_metadata.map(|metadata| metadata.len()),
		});
	}
	entries.sort_by(|a, b| {
		b.generated_at_secs
			.or(b.modified_at_secs)
			.cmp(&a.generated_at_secs.or(a.modified_at_secs))
	});
	Ok(entries)
}

#[tauri::command]
fn read_diagnostics_export(path: String) -> Result<String, String> {
	let path = resolve_repo_path(&path);
	let dir = diagnostics_dir();
	let path = path
		.canonicalize()
		.map_err(|e| format!("read diagnostics {}: {e}", path.display()))?;
	let dir = dir
		.canonicalize()
		.map_err(|e| format!("read diagnostics dir {}: {e}", dir.display()))?;
	if !path.starts_with(&dir) || path.extension().and_then(|ext| ext.to_str()) != Some("json") {
		return Err(format!("not a diagnostics bundle: {}", path.display()));
	}
	let metadata = path
		.metadata()
		.map_err(|e| format!("read diagnostics metadata {}: {e}", path.display()))?;
	if metadata.len() > MAX_DIAGNOSTICS_PREVIEW_BYTES {
		return Err(format!("diagnostics bundle is too large to preview: {}", path.display()));
	}
	fs::read_to_string(&path).map_err(|e| format!("read diagnostics {}: {e}", path.display()))
}

fn profile_diagnostics() -> SupervisorProfileDiagnostics {
	match list_avatar_settings() {
		Ok(settings) => SupervisorProfileDiagnostics {
			seed_dir: profiles_dir().display().to_string(),
			user_dir: user_profiles_dir().display().to_string(),
			launcher_settings: settings.clone(),
			tray_launch_settings: settings.clone(),
			settings,
			error: None,
		},
		Err(error) => SupervisorProfileDiagnostics {
			seed_dir: profiles_dir().display().to_string(),
			user_dir: user_profiles_dir().display().to_string(),
			settings: Vec::new(),
			launcher_settings: Vec::new(),
			tray_launch_settings: Vec::new(),
			error: Some(error),
		},
	}
}

#[tauri::command]
fn get_app_settings(settings: State<'_, Mutex<AppRuntimeSettings>>) -> Result<AppRuntimeSettings, String> {
	let mut settings = settings.lock().map_err(|_| "app settings state poisoned".to_string())?;
	ensure_app_settings_loaded(&settings)?;
	if prune_pinned_taskbar_profile_ids(&mut settings)? {
		write_app_settings(&settings)?;
		update_taskbar_launcher_profile_tasks(&settings)?;
	}
	Ok(settings.clone())
}

/// Renderers / Avatar Settings 画面の選択中アバター設定 ID を記録し、終了 → 再起動時に復元できるようにする。
/// `value` が `None` または空文字列のときは記録を消去（次回起動時は先頭プロファイルを既定にする）。
#[tauri::command]
fn set_last_selected_setting_id(value: Option<String>, state: State<'_, Mutex<AppRuntimeSettings>>) -> Result<(), String> {
	let mut state = state.lock().map_err(|_| "app settings state poisoned".to_string())?;
	persist_last_selection(&mut state, value, write_app_settings)
}

fn persist_last_selection(
	state: &mut AppRuntimeSettings,
	value: Option<String>,
	write: impl FnOnce(&AppRuntimeSettings) -> Result<(), String>,
) -> Result<(), String> {
	let normalized = value.and_then(|v| {
		let trimmed = v.trim().to_string();
		if trimmed.is_empty() { None } else { Some(trimmed) }
	});
	if state.last_selected_setting_id == normalized {
		return Ok(());
	}
	let mut updated = state.clone();
	updated.last_selected_setting_id = normalized;
	write(&updated)?;
	*state = updated;
	Ok(())
}

fn renderer_diagnostics(renderer: &ManagedRenderer) -> RendererDiagnostics {
	RendererDiagnostics {
		info: renderer.info.clone(),
		runtime_bus_key: renderer.runtime_bus_key.clone(),
		runtime_status: runtime_status_from_renderer(renderer),
	}
}

#[tauri::command]
fn sync_app_settings(
	app: tauri::AppHandle,
	mut settings: AppRuntimeSettings,
	state: State<'_, Mutex<AppRuntimeSettings>>,
) -> Result<(), String> {
	normalize_app_settings(&mut settings);
	let mut state = state.lock().map_err(|_| "app settings state poisoned".to_string())?;
	save_app_settings_with_effects(
		&mut state,
		settings,
		write_app_settings,
		|old, next| {
			let created = !old.system_tray_enabled && next.system_tray_enabled && app.tray_by_id("un-avatar-tray").is_none();
			if created {
				setup_tray(&app).map_err(|e| format!("setup tray: {e}"))?;
			}
			Ok(created)
		},
		|created| {
			if created {
				drop(app.remove_tray_by_id("un-avatar-tray"));
			}
		},
		|old, next| {
			if old.system_tray_enabled && !next.system_tray_enabled {
				drop(app.remove_tray_by_id("un-avatar-tray"));
			}
			if old.locale != next.locale && !next.locale.is_empty() {
				crate::i18n::apply_locale(&next.locale);
			}
		},
	)
}

fn save_app_settings_with_effects(
	state: &mut AppRuntimeSettings,
	settings: AppRuntimeSettings,
	write: impl FnOnce(&AppRuntimeSettings) -> Result<(), String>,
	prepare: impl FnOnce(&AppRuntimeSettings, &AppRuntimeSettings) -> Result<bool, String>,
	rollback: impl FnOnce(bool),
	apply: impl FnOnce(&AppRuntimeSettings, &AppRuntimeSettings),
) -> Result<(), String> {
	ensure_app_settings_loaded(state)?;
	let old = state.clone();
	let prepared = prepare(&old, &settings)?;
	if let Err(error) = persist_general_app_settings(state, settings, write) {
		rollback(prepared);
		return Err(error);
	}
	apply(&old, state);
	Ok(())
}

fn persist_general_app_settings(
	state: &mut AppRuntimeSettings,
	mut settings: AppRuntimeSettings,
	write: impl FnOnce(&AppRuntimeSettings) -> Result<(), String>,
) -> Result<(), String> {
	// This field has its own ordered command. A general-settings snapshot may
	// have been sent before the latest editor selection was acknowledged.
	ensure_app_settings_loaded(state)?;
	settings.last_selected_setting_id = state.last_selected_setting_id.clone();
	write(&settings)?;
	*state = settings;
	Ok(())
}

fn load_app_settings() -> AppRuntimeSettings {
	load_app_settings_at(&app_settings_path())
}

fn load_app_settings_at(path: &Path) -> AppRuntimeSettings {
	let result = match fs::read_to_string(path) {
		Ok(raw) => toml::from_str(&raw).map_err(|e| e.to_string()),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AppRuntimeSettings::default()),
		Err(e) => Err(e.to_string()),
	};
	let mut settings = result.unwrap_or_else(|error| AppRuntimeSettings {
		startup_read_error: Some(format!("設定を読み込めませんでした。元ファイルは保持しています。修復またはバックアップから復元した後、UNAvatarを再起動してください。 / Settings could not be loaded; repair or restore this file, then restart UNAvatar: {}: {error}", path.display())),
		..AppRuntimeSettings::default()
	});
	normalize_app_settings(&mut settings);
	settings
}

fn ensure_app_settings_loaded(settings: &AppRuntimeSettings) -> Result<(), String> {
	match &settings.startup_read_error {
		Some(error) => Err(error.clone()),
		None => Ok(()),
	}
}

fn normalize_app_settings(settings: &mut AppRuntimeSettings) {
	if settings.renderer_close_hotkey.trim().is_empty() {
		settings.renderer_close_hotkey = "Escape".to_string();
	} else {
		settings.renderer_close_hotkey = settings.renderer_close_hotkey.trim().to_string();
	}
	settings.last_avatar_model_dir = settings
		.last_avatar_model_dir
		.as_deref()
		.map(str::trim)
		.filter(|value| !value.is_empty())
		.map(str::to_string);
	// 不正な locale (TOML が無い) は空文字 (= 自動解決) に戻す。
	if !settings.locale.is_empty() && !crate::i18n::UN_I18N_STORE.has_locale(&settings.locale) {
		tracing::warn!(locale = %settings.locale, "i18n: unsupported locale value, resetting to auto");
		settings.locale.clear();
	}
	settings.pinned_taskbar_profile_ids = normalized_taskbar_profile_ids(&settings.pinned_taskbar_profile_ids);
}

fn normalized_taskbar_profile_ids(ids: &[String]) -> Vec<String> {
	let mut seen = BTreeSet::new();
	let mut normalized = Vec::new();
	for id in ids {
		let id = id.trim();
		if id.is_empty() || !seen.insert(id.to_string()) {
			continue;
		}
		normalized.push(id.to_string());
	}
	normalized
}

fn prune_pinned_taskbar_profile_ids(settings: &mut AppRuntimeSettings) -> Result<bool, String> {
	let available = list_avatar_settings()?
		.into_iter()
		.map(|setting| setting.id)
		.collect::<BTreeSet<_>>();
	let before = settings.pinned_taskbar_profile_ids.clone();
	settings.pinned_taskbar_profile_ids = normalized_taskbar_profile_ids(&settings.pinned_taskbar_profile_ids)
		.into_iter()
		.filter(|id| available.contains(id))
		.collect();
	Ok(before != settings.pinned_taskbar_profile_ids)
}

fn write_app_settings(settings: &AppRuntimeSettings) -> Result<(), String> {
	write_app_settings_at(&app_settings_path(), settings)
}

fn write_app_settings_at(path: &Path, settings: &AppRuntimeSettings) -> Result<(), String> {
	ensure_app_settings_loaded(settings)?;
	// Default startup values must not overwrite an unreadable existing file.
	match fs::read_to_string(path) {
		Ok(raw) => {
			toml::from_str::<AppRuntimeSettings>(&raw).map_err(|e| {
				format!(
					"既存の設定ファイルを読み取れないため上書きしていません。 / Existing settings are invalid; original file preserved: {}: {e}",
					path.display()
				)
			})?;
		}
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
		Err(e) => {
			return Err(format!(
				"既存の設定ファイルを読み取れないため上書きしていません。 / Cannot read existing settings; original file preserved: {}: {e}",
				path.display()
			));
		}
	}
	if let Some(dir) = path.parent() {
		fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
	}
	let text = toml::to_string_pretty(settings).map_err(|e| format!("serialize app settings: {e}"))?;
	profile_write::replace(&path, text.as_bytes()).map_err(|e| format!("write {}: {e}", path.display()))
}

#[tauri::command]
fn duplicate_avatar_setting(
	setting_id: String,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<AvatarSetting, String> {
	let guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let _transaction = lock_user_profile_store()?;
	let source = resolve_avatar_setting(&setting_id)?;
	let source_path = PathBuf::from(&source.manifest_path);
	let mut manifest = read_manifest_value(&source_path)?;
	migrate_avatar_manifest_to_v2(&mut manifest)?;
	let copy_name = unique_profile_name(&format!("{} Copy", source.name))?;
	let created_at = current_timestamp_compact();
	if let Some(table) = manifest.as_table_mut() {
		let profile = table
			.entry("profile")
			.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
			.as_table_mut()
			.ok_or_else(|| "profile must be a table".to_string())?;
		profile.insert("id".to_string(), toml::Value::String(unique_profile_id_for_name(&copy_name)?));
		profile.insert("display_name".to_string(), toml::Value::String(copy_name.clone()));
		profile.insert("created_at".to_string(), toml::Value::String(created_at.clone()));
		profile.insert("sort_order".to_string(), toml::Value::Integer(next_avatar_sort_order()? as i64));
		table.insert("title".to_string(), toml::Value::String(copy_name));
	}
	let target_path = unique_user_profile_path(&profile_file_stem(
		&created_at,
		manifest_profile_name(&manifest).as_deref().unwrap_or("Avatar"),
	));
	if let Some(dir) = target_path.parent() {
		fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
	}
	create_manifest_value(&target_path, &manifest)?;
	let setting = read_avatar_setting(&target_path, ProfileStorage::User)?;
	drop(guard);
	refresh_tray_menu(&app)?;
	Ok(setting)
}

#[tauri::command]
fn new_avatar_setting(app: tauri::AppHandle, state: State<'_, Mutex<SupervisorState>>) -> Result<AvatarSetting, String> {
	let guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let _transaction = lock_user_profile_store()?;
	let name = unique_profile_name("New Avatar")?;
	let id = unique_profile_id_for_name(&name)?;
	let created_at = current_timestamp_compact();
	let manifest = new_avatar_manifest(name.clone(), id, created_at.clone(), next_avatar_sort_order()?);
	let path = unique_user_profile_path(&profile_file_stem(&created_at, &name));
	if let Some(dir) = path.parent() {
		fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
	}
	create_manifest_value(&path, &manifest)?;
	let setting = read_avatar_setting(&path, ProfileStorage::User)?;
	drop(guard);
	refresh_tray_menu(&app)?;
	Ok(setting)
}

fn new_avatar_manifest(name: String, id: String, created_at: String, sort_order: u32) -> toml::Value {
	let mut manifest = toml::map::Map::new();
	manifest.insert("title".to_string(), toml::Value::String(name.clone()));
	manifest.insert(
		"background_color".to_string(),
		toml::Value::Array(
			default_background_color()
				.into_iter()
				.map(|value| toml::Value::Float(f64::from(value)))
				.collect(),
		),
	);
	manifest.insert("show_fps_in_title".to_string(), toml::Value::Boolean(true));
	manifest.insert(
		"profile".to_string(),
		toml::Value::Table(toml::map::Map::from_iter([
			("id".to_string(), toml::Value::String(id)),
			("display_name".to_string(), toml::Value::String(name.clone())),
			("created_at".to_string(), toml::Value::String(created_at.clone())),
			("sort_order".to_string(), toml::Value::Integer(sort_order as i64)),
			("allow_multiple_renderers".to_string(), toml::Value::Boolean(false)),
			("gpu_adapter".to_string(), toml::Value::String("auto".to_string())),
			("group".to_string(), toml::Value::String(String::new())),
			("notes".to_string(), toml::Value::String(String::new())),
		])),
	);
	manifest.insert(
		"render_quality".to_string(),
		toml::Value::Table(toml::map::Map::from_iter([
			("aa".to_string(), toml::Value::String("off".to_string())),
			("texture_resolution_limit".to_string(), toml::Value::String("off".to_string())),
			("texture_compression".to_string(), toml::Value::String("balanced".to_string())),
			("mipmap_filter".to_string(), toml::Value::String("mitchell".to_string())),
			("render_backend".to_string(), toml::Value::String("vulkan".to_string())),
			("block_compression_encoder".to_string(), toml::Value::String("gpu".to_string())),
			("block_compression_cpu_threads".to_string(), toml::Value::Integer(4)),
			("processed_texture_cache".to_string(), toml::Value::Boolean(true)),
			("skin_tone_matching".to_string(), toml::Value::Boolean(false)),
		])),
	);
	manifest.insert(
		"window".to_string(),
		toml::Value::Table(toml::map::Map::from_iter([
			("visible".to_string(), toml::Value::Boolean(true)),
			("drag_from_anywhere".to_string(), toml::Value::Boolean(false)),
			("decorations".to_string(), toml::Value::Boolean(true)),
			("transparent".to_string(), toml::Value::Boolean(false)),
			("input_passthrough".to_string(), toml::Value::Boolean(false)),
			("always_on_top".to_string(), toml::Value::Boolean(false)),
			("width".to_string(), toml::Value::Integer(800)),
			("height".to_string(), toml::Value::Integer(600)),
		])),
	);
	manifest.insert(
		"motion".to_string(),
		toml::Value::Table(toml::map::Map::from_iter([
			(
				"vmc_udp".to_string(),
				toml::Value::Table(toml::map::Map::from_iter([
					("enabled".to_string(), toml::Value::Boolean(false)),
					("address".to_string(), toml::Value::String(default_vmc_address())),
				])),
			),
			(
				"unmotion_zenoh".to_string(),
				toml::Value::Table(toml::map::Map::from_iter([
					("enabled".to_string(), toml::Value::Boolean(false)),
					("key".to_string(), toml::Value::String(String::new())),
				])),
			),
			("primary_source".to_string(), toml::Value::String("vmc".to_string())),
		])),
	);
	manifest.insert(
		"physics".to_string(),
		toml::Value::Table(toml::map::Map::from_iter([(
			"bone_colliders".to_string(),
			toml::Value::Table(toml::map::Map::from_iter([
				("enabled".to_string(), toml::Value::Boolean(true)),
				(
					"radius_mm".to_string(),
					toml::Value::Table(toml::map::Map::from_iter([
						("head".to_string(), toml::Value::Float(120.0)),
						("neck_chest".to_string(), toml::Value::Float(80.0)),
						("torso".to_string(), toml::Value::Float(140.0)),
						("upper_arms".to_string(), toml::Value::Float(55.0)),
						("lower_arms".to_string(), toml::Value::Float(45.0)),
						("hands".to_string(), toml::Value::Float(50.0)),
					])),
				),
			])),
		)])),
	);
	manifest.insert(
		"output".to_string(),
		toml::Value::Table(toml::map::Map::from_iter([(
			"spout2".to_string(),
			toml::Value::Table(toml::map::Map::from_iter([
				("enabled".to_string(), toml::Value::Boolean(false)),
				("name".to_string(), toml::Value::String("UN Avatar Spout".to_string())),
			])),
		)])),
	);
	toml::Value::Table(manifest)
}

fn avatar_archive_dir() -> PathBuf {
	app_config_dir().join("deleted_profiles")
}

#[cfg(test)]
mod new_profile_preview_contract {
	use super::*;

	#[test]
	fn native_new_profile_matches_preview_fixture() {
		let path = std::env::temp_dir().join(format!("una-new-profile-contract-{}.toml", std::process::id()));
		let manifest = new_avatar_manifest("New Avatar".into(), "preview-new".into(), "20261018T000000Z".into(), 0);
		fs::write(&path, toml::to_string_pretty(&manifest).unwrap()).unwrap();
		let result = read_avatar_setting(&path, ProfileStorage::User);
		fs::remove_file(&path).unwrap();
		let mut actual = serde_json::to_value(result.unwrap()).unwrap();
		actual["manifest_path"] = serde_json::json!("profiles/preview-new.toml");
		assert!(actual["avatar_path"].is_null());
		assert_eq!(actual["motion_vmc_enabled"], false);
		assert_eq!(actual["motion_unmotion_enabled"], false);
		assert_eq!(actual["allow_multiple_renderers"], false);
		assert_eq!(actual["window_width"], 800);
		assert_eq!(actual["window_height"], 600);
		let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/fixtures/new-avatar-setting.json");
		let serialized = serde_json::to_string_pretty(&actual).unwrap() + "\n";
		if std::env::var_os("UNAVATAR_REGENERATE_PREVIEW_DEFAULTS").is_some() {
			fs::create_dir_all(fixture.parent().unwrap()).unwrap();
			fs::write(&fixture, &serialized).unwrap();
		}
		let expected = fs::read_to_string(fixture).unwrap();
		assert_eq!(
			serialized,
			expected.replace("\r\n", "\n"),
			"Regenerate preview defaults after reviewing native default changes"
		);
	}
}

#[tauri::command]
fn delete_avatar_setting(
	setting_id: String,
	expected_revision: Option<String>,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	refresh_renderer_states(&mut state, false, None);
	let _transaction = lock_user_profile_store()?;
	let setting = resolve_avatar_setting_direct(&setting_id)?;
	if state.renderers.values().any(|r| {
		!matches!(r.info.state, RendererState::Exited | RendererState::Crashed)
			&& renderer_matches_profile(&r.info, &setting.id, &setting.manifest_path)
	}) {
		return Err(format!("Profile is in use by a Renderer: {}", setting.name));
	}
	let path = PathBuf::from(&setting.manifest_path);
	let hidden = read_hidden_seed_profile_ids()?;
	let record = profile_archive::ArchivedProfile {
		version: 1,
		profile_id: setting.id.clone(),
		name: setting.name.clone(),
		original_filename: path
			.file_name()
			.and_then(|v| v.to_str())
			.ok_or("invalid profile filename")?
			.to_string(),
		origin: if setting.storage == ProfileStorage::User {
			profile_archive::Origin::User
		} else {
			profile_archive::Origin::Seed
		},
		seed_was_hidden: hidden.contains(&setting.id),
		manifest: fs::read(&path).map_err(|e| format!("read profile before archive: {e}"))?,
	};
	profile_write::check_revision(&record.manifest, expected_revision.as_deref())?;
	let archive_id =
		profile_archive::store(&avatar_archive_dir(), &record).map_err(|e| format!("archive profile; original retained: {e}"))?;
	match setting.storage {
		ProfileStorage::User => profile_archive::remove_archived_user(
			&path,
			&record.manifest,
			&hidden_seed_profiles_path(),
			&setting.id,
			seed_avatar_setting_exists(&setting.id),
		)
		.map_err(|e| format!("delete {}; archive retained as {archive_id}: {e}", path.display()))?,
		ProfileStorage::Seed => hide_seed_avatar_setting(&setting.id).map_err(|e| format!("{e}; archive: {archive_id}"))?,
	}
	// Archived manifests still reference thumbnail assets; retain them for recovery.
	drop(state);
	// Deletion has committed. A tray failure must not report that deletion failed.
	if let Err(error) = refresh_tray_menu(&app) {
		tracing::warn!(%error, "profile deleted; tray refresh failed");
	}
	Ok(())
}

#[derive(Serialize)]
struct DeletedAvatarSetting {
	archive_id: String,
	profile_id: String,
	name: String,
}
#[tauri::command]
fn list_deleted_avatar_settings() -> Result<Vec<DeletedAvatarSetting>, String> {
	Ok(profile_archive::list(&avatar_archive_dir())
		.map_err(|e| format!("read deleted profiles: {e}"))?
		.into_iter()
		.map(|e| DeletedAvatarSetting {
			archive_id: e.archive_id,
			profile_id: e.profile.profile_id,
			name: e.profile.name,
		})
		.collect())
}

#[tauri::command]
fn restore_avatar_setting(archive_id: String, app: tauri::AppHandle, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let _state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let _transaction = lock_user_profile_store()?;
	let root = avatar_archive_dir();
	let record = profile_archive::load(&root, &archive_id).map_err(|e| format!("read deleted profile: {e}"))?;
	if list_avatar_settings()?.iter().any(|s| s.id == record.profile_id) {
		return Err(format!("A profile with this ID already exists: {}", record.profile_id));
	}
	match record.origin {
		profile_archive::Origin::User => {
			profile_archive::restore_user(&root, &archive_id, &user_profiles_dir()).map_err(|e| format!("restore profile: {e}"))?;
			// The user profile takes precedence over a hidden seed. Keep seed
			// visibility unchanged here; restoring it is unnecessary for use.
		}
		profile_archive::Origin::Seed => {
			if !seed_avatar_setting_exists(&record.profile_id) {
				return Err("The bundled profile is no longer installed; archive retained".into());
			}
			profile_archive::set_seed_hidden(&hidden_seed_profiles_path(), &record.profile_id, false)
				.map_err(|e| format!("restore bundled profile visibility: {e}"))?;
		}
	}
	drop(_state);
	if let Err(error) = refresh_tray_menu(&app) {
		tracing::warn!(%error, "profile restored; tray refresh failed");
	}
	Ok(())
}

#[tauri::command]
fn reorder_avatar_settings(
	setting_ids: Vec<String>,
	expected_revisions: Option<BTreeMap<String, String>>,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<Vec<AvatarSetting>, String> {
	let guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let _transaction = lock_user_profile_store()?;
	let paths = setting_ids
		.iter()
		.map(|id| resolve_avatar_setting(id).map(|setting| (id.clone(), PathBuf::from(setting.manifest_path))))
		.collect::<Result<Vec<_>, _>>()?;
	profile_write::check_reorder(&paths, expected_revisions.as_ref())?;
	let settings = setting_ids
		.iter()
		.map(|id| resolve_avatar_setting(id))
		.collect::<Result<Vec<_>, _>>()?;
	let root = user_profiles_dir();
	let changes = plan_avatar_settings_reorder(&settings, &root)?;
	if !changes.is_empty() {
		let outcome = profile_batch::apply(&root, changes).map_err(|e| format!("prepare profile order: {e}"))?;
		if let Some(error) = outcome.error {
			return match profile_batch::restore(&root, &outcome.journal) {
				Ok(()) => Err(format!("profile order failed and original files restored: {error}")),
				Err(recovery) => Err(format!(
					"profile order partially saved ({} steps): {error}; recovery failed: {recovery}; journal: {}",
					outcome.completed,
					outcome.journal.display()
				)),
			};
		}
	}
	drop(guard);
	// Storage has committed. A tray rendering failure must not invite a retry
	// of the already-published profile transaction.
	if let Err(error) = refresh_tray_menu(&app) {
		tracing::warn!(%error, "profile order saved; tray refresh failed");
	}
	let order = setting_ids
		.iter()
		.enumerate()
		.map(|(index, id)| (id.as_str(), index))
		.collect::<BTreeMap<_, _>>();
	let mut settings = list_avatar_settings().map_err(|error| format!("profile_order_committed_refresh_failed: {error}"))?;
	settings.sort_by(|a, b| {
		order
			.get(a.id.as_str())
			.copied()
			.unwrap_or(usize::MAX)
			.cmp(&order.get(b.id.as_str()).copied().unwrap_or(usize::MAX))
			.then_with(|| a.sort_order.cmp(&b.sort_order))
			.then_with(|| a.name.cmp(&b.name))
	});
	Ok(settings)
}

// Build the complete publication set without copying, updating or renaming sources.
#[tauri::command]
fn list_profile_order_recovery() -> Result<serde_json::Value, String> {
	let _transaction = lock_user_profile_store()?;
	let root = user_profiles_dir().canonicalize().map_err(|e| e.to_string())?;
	Ok(serde_json::json!({"root":root,"entries":profile_batch::history(&root).map_err(|e|e.to_string())?}))
}
#[tauri::command]
fn restore_profile_order(
	expected_root: String,
	name: String,
	revision: String,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<Vec<AvatarSetting>, String> {
	let guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let _transaction = lock_user_profile_store()?;
	let root = user_profiles_dir().canonicalize().map_err(|e| e.to_string())?;
	if root != PathBuf::from(expected_root) {
		return Err("profile_conflict: recovery store changed".into());
	}
	profile_batch::restore_reviewed(&root, &name, &revision).map_err(|e| e.to_string())?;
	drop(guard);
	if let Err(error) = refresh_tray_menu(&app) {
		tracing::warn!(%error, "profile order restored; tray refresh failed");
	}
	list_avatar_settings().map_err(|error| format!("profile_order_committed_refresh_failed: {error}"))
}

fn plan_avatar_settings_reorder(settings: &[AvatarSetting], root: &Path) -> Result<Vec<profile_batch::Change>, String> {
	let canonical = root.canonicalize().map_err(|e| e.to_string())?;
	let mut reserved = fs::read_dir(root)
		.map_err(|e| e.to_string())?
		.map(|entry| {
			entry
				.map(|e| e.file_name().to_string_lossy().to_lowercase())
				.map_err(|e| e.to_string())
		})
		.collect::<Result<std::collections::BTreeSet<_>, _>>()?;
	let mut changes = vec![];
	for (index, setting) in settings.iter().enumerate() {
		let source = PathBuf::from(&setting.manifest_path);
		let bytes = fs::read(&source).map_err(|e| e.to_string())?;
		profile_write::check_revision(&bytes, Some(&setting.revision))?;
		let original = source
			.file_name()
			.and_then(|n| n.to_str())
			.ok_or("invalid profile filename")?
			.to_string();
		let user = setting.storage == ProfileStorage::User;
		if user && fs::metadata(&source).map_err(|e| e.to_string())?.permissions().readonly() {
			return Err("profile is read-only".into());
		}
		if user
			&& source
				.parent()
				.ok_or("missing profile directory")?
				.canonicalize()
				.map_err(|e| e.to_string())?
				!= canonical
		{
			return Err("profile outside user store".into());
		}
		if !user && root.join(&original).exists() {
			return Err("profile_conflict: seed copy destination occupied".into());
		}
		let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
		let mut manifest = parse_manifest_value(text, &source)?;
		let order = u32::try_from(index + 1)
			.ok()
			.and_then(|n| n.checked_mul(1000))
			.ok_or("too many profiles")?;
		ensure_avatar_profile_metadata(&mut manifest, &source, Some(order))?;
		let created = manifest
			.get("profile")
			.and_then(|p| p.get("created_at"))
			.and_then(toml::Value::as_str)
			.ok_or("missing profile creation date")?;
		let stem = profile_file_stem(created, &setting.name);
		let mut suffix = 1u32;
		let destination = loop {
			let name = if suffix == 1 {
				format!("{stem}.toml")
			} else {
				format!("{stem}-{suffix}.toml")
			};
			if (user && name == original) || !reserved.contains(&name.to_lowercase()) {
				break name;
			}
			suffix = suffix.checked_add(1).ok_or("profile name collision overflow")?;
		};
		reserved.insert(destination.to_lowercase());
		let after = toml::to_string_pretty(&manifest).map_err(|e| e.to_string())?.into_bytes();
		if user && destination == original {
			if after != bytes {
				changes.push(profile_batch::Change {
					name: original,
					before: Some(bytes),
					after: Some(after),
				});
			}
		} else {
			changes.push(profile_batch::Change {
				name: destination,
				before: None,
				after: Some(after),
			});
			if user {
				changes.push(profile_batch::Change {
					name: original,
					before: Some(bytes),
					after: None,
				});
			}
		}
	}
	Ok(changes)
}

fn supervisor_logs_dir() -> PathBuf {
	let development = (cfg!(debug_assertions) && !review_environment::ENABLED).then(repo_root);
	supervisor_logs_dir_for(&app_config_dir(), development.as_deref())
}

fn supervisor_logs_dir_for(config: &Path, development: Option<&Path>) -> PathBuf {
	development
		.map(|repo| repo.join("target/tmp/supervisor-logs"))
		.unwrap_or_else(|| config.join("logs"))
}

#[tauri::command]
fn save_supervisor_logs(content: String, file_prefix: String) -> Result<String, String> {
	let dir = supervisor_logs_dir();
	std::fs::create_dir_all(&dir).map_err(|e| format!("create logs dir: {e}"))?;
	let ts = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or(0);
	let path = log_export::save(&dir, &content, &file_prefix, ts)?;
	Ok(path.display().to_string())
}

#[tauri::command]
fn log_frontend_error(message: String) -> Result<(), String> {
	let dir = supervisor_logs_dir();
	std::fs::create_dir_all(&dir).map_err(|e| format!("create logs dir: {e}"))?;
	let ts = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or(0);
	let line = format!("[{ts}] {message}\n");
	std::fs::OpenOptions::new()
		.create(true)
		.append(true)
		.open(dir.join("frontend-errors.log"))
		.and_then(|mut file| std::io::Write::write_all(&mut file, line.as_bytes()))
		.map_err(|e| format!("write frontend error log: {e}"))
}

#[tauri::command]
fn reveal_supervisor_logs_dir() -> Result<(), String> {
	let dir = supervisor_logs_dir();
	std::fs::create_dir_all(&dir).map_err(|e| format!("create logs dir: {e}"))?;
	open_path_in_file_manager(&dir)
}

#[tauri::command]
fn reveal_profiles_dir() -> Result<(), String> {
	let dir = user_profiles_dir();
	std::fs::create_dir_all(&dir).map_err(|e| format!("create profiles dir: {e}"))?;
	open_path_in_file_manager(&dir)
}

#[tauri::command]
fn reveal_path(path: String) -> Result<(), String> {
	let path = resolve_repo_path(&path);
	if !path.exists() {
		return Err(format!("path does not exist: {}", path.display()));
	}
	open_path_in_file_manager(&path)
}

#[tauri::command]
fn compress_diagnostics(path: String) -> Result<String, String> {
	let path = resolve_repo_path(&path);
	if !path.is_file() {
		return Err(format!("diagnostics file does not exist: {}", path.display()));
	}
	let archive_path = diagnostics_archive_path(&path);
	compress_file_to_zip(&path, &archive_path)?;
	Ok(archive_path.display().to_string())
}

#[tauri::command]
fn activate_renderer_window(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	refresh_renderer_states(&mut state, false, None);
	let renderer = state.renderers.get(&id).ok_or_else(|| format!("renderer not found: {id}"))?;
	let pid = renderer
		.info
		.pid
		.or_else(|| cached_runtime_telemetry(renderer).0.and_then(|telemetry| telemetry.pid))
		.ok_or_else(|| format!("renderer {id} is not running"))?;
	// renderer プロセス自身に winit::Window::focus_window() を呼ばせる。
	// renderer は Supervisor の子プロセスなので Windows のフォアグラウンドポリシー(2) を通常満たし、
	// PowerShell 経由で別プロセスから SetForegroundWindow するより確実。失敗時のみ PowerShell へフォールバック。
	if send_managed_renderer_control(renderer, &RendererControlCommand::Activate).is_ok() {
		return Ok(());
	}
	activate_process_window(pid)
}

// Native modal dialogs must not block WebView IPC dispatch.
#[tauri::command(async)]
fn pick_file_path(kind: String, settings: State<'_, Mutex<AppRuntimeSettings>>) -> Result<Option<String>, String> {
	static PICKER: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _picker = PICKER.try_lock().map_err(|_| "A file picker is already open".to_string())?;
	let start_dir = if kind == "avatar" {
		let settings = settings.lock().map_err(|_| "app settings state poisoned".to_string())?;
		avatar_model_picker_dir(&settings)
	} else {
		application_asset_root()
	};
	let mut dialog = rfd::FileDialog::new().set_directory(start_dir);
	dialog = match kind.as_str() {
		"avatar" => dialog
			.add_filter("Avatar model", &["vrm", "gltf", "glb", "unavatar"])
			.add_filter("All files", &["*"]),
		"icon" => dialog
			.add_filter("Image", &["png", "jpg", "jpeg", "ico", "webp"])
			.add_filter("All files", &["*"]),
		_ => dialog.add_filter("All files", &["*"]),
	};
	let picked = dialog.pick_file();
	if kind == "avatar" {
		if let Some(path) = picked.as_deref() {
			let mut settings = settings.lock().map_err(|_| "app settings state poisoned".to_string())?;
			remember_avatar_model_picker_dir(&mut settings, path)?;
		}
	}
	Ok(picked.map(|path| path_for_manifest(&path)))
}

fn avatar_model_picker_dir(settings: &AppRuntimeSettings) -> PathBuf {
	settings
		.last_avatar_model_dir
		.as_deref()
		.map(str::trim)
		.filter(|value| !value.is_empty())
		.map(PathBuf::from)
		.filter(|path| path.is_dir())
		.or_else(dirs::document_dir)
		.unwrap_or_else(repo_root)
}

fn remember_avatar_model_picker_dir(settings: &mut AppRuntimeSettings, picked: &Path) -> Result<(), String> {
	let Some(parent) = avatar_model_picker_parent(picked) else {
		return Ok(());
	};
	if settings.last_avatar_model_dir.as_deref() == Some(parent.as_str()) {
		return Ok(());
	}
	let mut next = settings.clone();
	next.last_avatar_model_dir = Some(parent);
	persist_general_app_settings(settings, next, write_app_settings)
}

fn avatar_model_picker_parent(picked: &Path) -> Option<String> {
	picked
		.parent()
		.map(|parent| parent.to_string_lossy().trim().to_string())
		.filter(|parent| !parent.is_empty())
}

#[tauri::command]
fn read_vrm_metadata(path: String, manifest_path: Option<String>) -> Result<Option<VrmMetadataInfo>, String> {
	let resolved = resolve_avatar_metadata_path(&path, manifest_path.as_deref());
	if !resolved.is_file() {
		return Err(format!("avatar file not found: {}", resolved.display()));
	}
	let bytes = fs::read(&resolved).map_err(|e| format!("read {}: {e}", resolved.display()))?;
	let root = un_avatar_io_vrm::gltf_root_json_from_bytes(&bytes).map_err(|e| format!("read VRM metadata: {e}"))?;
	let Some(extensions) = root.get("extensions").and_then(|value| value.as_object()) else {
		return Ok(None);
	};
	let (flavor, vrm) = if let Some(vrm) = extensions.get("VRM") {
		("VRM 0.x", vrm)
	} else if let Some(vrm) = extensions.get("VRMC_vrm") {
		("VRM 1.0", vrm)
	} else {
		return Ok(None);
	};
	let meta = vrm.get("meta").unwrap_or(&serde_json::Value::Null);
	let spec_version = vrm
		.get("specVersion")
		.or_else(|| vrm.get("spec_version"))
		.and_then(|value| value.as_str())
		.map(str::to_string)
		.unwrap_or_else(|| flavor.to_string());
	let file_size = fs::metadata(&resolved).ok().map(|metadata| metadata.len());
	let file_name = resolved
		.file_name()
		.and_then(|name| name.to_str())
		.unwrap_or(path.as_str())
		.to_string();
	Ok(Some(VrmMetadataInfo {
		path,
		file_name,
		vrm_format: flavor.to_string(),
		spec_version,
		title: first_meta_string(meta, &["name", "title"]),
		version: first_meta_string(meta, &["version"]),
		authors: meta_string_array(meta, "authors")
			.or_else(|| first_meta_string(meta, &["author"]).map(|author| vec![author]))
			.unwrap_or_default(),
		contact_information: first_meta_string(meta, &["contactInformation", "contact_information"]),
		references: meta_string_array(meta, "references")
			.or_else(|| first_meta_string(meta, &["reference"]).map(|reference| vec![reference]))
			.unwrap_or_default(),
		copyright_information: first_meta_string(meta, &["copyrightInformation"]),
		third_party_licenses: first_meta_string(meta, &["thirdPartyLicenses"]),
		license_name: first_meta_string(meta, &["licenseName"]),
		other_license_url: first_meta_string(meta, &["otherLicenseUrl"]),
		other_permission_url: first_meta_string(meta, &["otherPermissionUrl"]),
		thumbnail_data_url: vrm_metadata_thumbnail_data_url(meta, &root, &bytes, &resolved),
		technical_stats: vrm_metadata_technical_stats(vrm, &root, &bytes, &resolved, file_size),
		permissions: vrm_metadata_permissions(meta),
	}))
}

#[tauri::command]
fn read_unavatar_metadata(
	path: String,
	manifest_path: Option<String>,
	wardrobe_set: Option<String>,
) -> Result<Option<UnavatarMetadataInfo>, String> {
	let resolved = resolve_avatar_metadata_path(&path, manifest_path.as_deref());
	if !resolved.is_file() {
		return Err(format!("avatar file not found: {}", resolved.display()));
	}
	let (root, source) = read_gltf_metadata_root_and_source(&resolved).map_err(|e| format!("read .unavatar metadata: {e}"))?;
	let Some(unavatar) = root.get("extensions").and_then(|extensions| extensions.get("UN_avatar")) else {
		return Ok(None);
	};
	let manifest = unavatar.get("manifest").unwrap_or(&serde_json::Value::Null);
	let provenance = unavatar.get("provenance").unwrap_or(&serde_json::Value::Null);
	let wardrobe_set_count = unavatar
		.get("wardrobe")
		.map(|wardrobe| unavatar_metadata_count(wardrobe, &["sets"], &["setCount", "wardrobeSetCount"]))
		.unwrap_or_default();
	let modular_avatar_component_count = unavatar
		.get("modularAvatar")
		.map(|ma| unavatar_metadata_count(ma, &["components"], &["componentCount"]))
		.unwrap_or_default();
	let file_name = resolved
		.file_name()
		.and_then(|name| name.to_str())
		.unwrap_or(path.as_str())
		.to_string();
	let preview_sets = unavatar_wardrobe_preview_sets(unavatar, &root, &source);
	let preview_images = unavatar_preview_images(unavatar, &root, &source, wardrobe_set.as_deref(), &preview_sets);
	Ok(Some(UnavatarMetadataInfo {
		path,
		file_name,
		name: first_meta_string(manifest, &["name", "title"]),
		spec_version: first_meta_string(unavatar, &["specVersion", "spec_version"]),
		generator: first_meta_string(unavatar, &["generator"]),
		source_type: first_meta_string(manifest, &["sourceType", "source_type"]),
		export_mode: first_meta_string(manifest, &["exportMode", "export_mode"]),
		created_utc: first_meta_string(manifest, &["createdUtc", "created_utc"]),
		wardrobe_set_count,
		dynamics_count: unavatar
			.get("dynamics")
			.map(|dynamics| unavatar_metadata_count(dynamics, &["groups"], &["groupCount", "dynamicsGroupCount"]))
			.unwrap_or_default(),
		contact_count: unavatar
			.get("contacts")
			.map(|contacts| unavatar_metadata_count(contacts, &["contacts", "samples"], &["contactCount"]))
			.unwrap_or_default(),
		modular_avatar_component_count,
		redistribution_allowed: provenance.get("redistributionAllowed").and_then(serde_json::Value::as_bool),
		preview_images,
		preview_sets,
	}))
}

fn unavatar_preview_images(
	unavatar: &serde_json::Value,
	root: &serde_json::Value,
	source: &GltfMetadataSource,
	wardrobe_set: Option<&str>,
	preview_sets: &[UnavatarPreviewSet],
) -> Vec<UnavatarPreviewImage> {
	let mut out = unavatar_selected_preview_images(unavatar, preview_sets, wardrobe_set);
	if out.is_empty() {
		out = unavatar_sample_screenshot_images(unavatar, root, source);
	}
	out
}

fn unavatar_metadata_count(value: &serde_json::Value, array_keys: &[&str], count_keys: &[&str]) -> u32 {
	if let Some(len) = value.as_array().and_then(|items| u32::try_from(items.len()).ok()) {
		return len;
	}
	for key in count_keys {
		if let Some(count) = value
			.get(*key)
			.and_then(serde_json::Value::as_u64)
			.and_then(|count| u32::try_from(count).ok())
		{
			return count;
		}
	}
	for key in array_keys {
		if let Some(len) = value
			.get(*key)
			.and_then(serde_json::Value::as_array)
			.and_then(|items| u32::try_from(items.len()).ok())
		{
			return len;
		}
	}
	0
}

fn unavatar_selected_preview_images(
	unavatar: &serde_json::Value,
	preview_sets: &[UnavatarPreviewSet],
	wardrobe_set: Option<&str>,
) -> Vec<UnavatarPreviewImage> {
	let selected = wardrobe_set
		.and_then(|id| {
			let id = id.trim();
			(!id.is_empty()).then_some(id)
		})
		.and_then(|id| preview_sets.iter().find(|set| set.id == id))
		.or_else(|| {
			unavatar
				.get("wardrobe")
				.and_then(|wardrobe| wardrobe.get("baseSet"))
				.and_then(serde_json::Value::as_str)
				.and_then(|base| preview_sets.iter().find(|set| set.id == base))
		})
		.or_else(|| preview_sets.first());
	selected.map(|set| set.preview_images.clone()).unwrap_or_default()
}

fn unavatar_wardrobe_preview_sets(
	unavatar: &serde_json::Value,
	root: &serde_json::Value,
	source: &GltfMetadataSource,
) -> Vec<UnavatarPreviewSet> {
	let Some(wardrobe) = unavatar.get("wardrobe") else {
		return Vec::new();
	};
	let Some(sets) = wardrobe.get("sets").and_then(serde_json::Value::as_array) else {
		return Vec::new();
	};
	let base_set_id = wardrobe
		.get("baseSet")
		.and_then(serde_json::Value::as_str)
		.map(str::trim)
		.unwrap_or("");
	let base_set_name = unavatar_wardrobe_base_label(wardrobe);
	sets.iter()
		.filter_map(|set| {
			let id = set.get("id").and_then(serde_json::Value::as_str).map(str::trim).unwrap_or("");
			let previews = unavatar_set_preview_images(set)?;
			let preview_images = previews
				.iter()
				.filter_map(|preview| unavatar_preview_image_from_item(preview, root, source))
				.collect::<Vec<_>>();
			(!preview_images.is_empty()).then(|| UnavatarPreviewSet {
				id: id.to_string(),
				name: unavatar_wardrobe_set_label(set, id, base_set_id, &base_set_name),
				preview_images,
			})
		})
		.collect()
}

fn unavatar_wardrobe_base_label(wardrobe: &serde_json::Value) -> String {
	wardrobe
		.get("baseName")
		.or_else(|| wardrobe.get("baseLabel"))
		.and_then(serde_json::Value::as_str)
		.map(str::trim)
		.filter(|name| !name.is_empty())
		.unwrap_or("Base")
		.to_string()
}

fn unavatar_wardrobe_set_label(set: &serde_json::Value, id: &str, base_set_id: &str, base_label: &str) -> String {
	set.get("name")
		.or_else(|| set.get("displayName"))
		.or_else(|| set.get("label"))
		.and_then(serde_json::Value::as_str)
		.map(str::trim)
		.filter(|name| !name.is_empty())
		.unwrap_or(if id.is_empty() || (!base_set_id.is_empty() && id == base_set_id) {
			base_label
		} else {
			id
		})
		.to_string()
}

fn unavatar_set_preview_images(set: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
	set.get("previewImages")
		.and_then(serde_json::Value::as_array)
		.filter(|images| !images.is_empty())
}

fn unavatar_sample_screenshot_images(
	unavatar: &serde_json::Value,
	root: &serde_json::Value,
	source: &GltfMetadataSource,
) -> Vec<UnavatarPreviewImage> {
	let Some(images) = root.get("images").and_then(serde_json::Value::as_array) else {
		return unavatar_direct_sample_screenshot_images(unavatar, root, source);
	};
	let mut out = Vec::new();
	let mut seen = BTreeSet::new();
	for item in unavatar_sample_screenshot_items(unavatar) {
		if let Some(buffer_view) = item.get("bufferView").and_then(serde_json::Value::as_u64) {
			let key = format!("bufferView:{buffer_view}");
			if !seen.insert(key) {
				continue;
			}
			if let Some(image) = unavatar_preview_image_from_buffer_view(item, root, source) {
				out.push(image);
			}
			continue;
		}
		let Some(index) = unavatar_preview_image_index_from_object(item) else {
			continue;
		};
		let key = format!("image:{index}");
		if !seen.insert(key) {
			continue;
		}
		let Some(image) = images.get(index as usize) else {
			continue;
		};
		let Some(bytes) = gltf_image_bytes_from_metadata_source(image, root, source) else {
			continue;
		};
		let Some(mime) = image_mime_type(image, "") else {
			continue;
		};
		out.push(UnavatarPreviewImage {
			view: item.get("view").and_then(serde_json::Value::as_str).map(str::to_string),
			width: item
				.get("width")
				.and_then(serde_json::Value::as_u64)
				.and_then(|value| u32::try_from(value).ok()),
			height: item
				.get("height")
				.and_then(serde_json::Value::as_u64)
				.and_then(|value| u32::try_from(value).ok()),
			data_url: format!("data:{mime};base64,{}", BASE64_STANDARD.encode(bytes)),
		});
	}
	out
}

fn unavatar_direct_sample_screenshot_images(
	unavatar: &serde_json::Value,
	root: &serde_json::Value,
	source: &GltfMetadataSource,
) -> Vec<UnavatarPreviewImage> {
	let mut out = Vec::new();
	let mut seen = BTreeSet::new();
	for item in unavatar_sample_screenshot_items(unavatar) {
		let Some(buffer_view) = item.get("bufferView").and_then(serde_json::Value::as_u64) else {
			continue;
		};
		if !seen.insert(buffer_view) {
			continue;
		}
		if let Some(image) = unavatar_preview_image_from_buffer_view(item, root, source) {
			out.push(image);
		}
	}
	out
}

fn unavatar_preview_image_from_buffer_view(
	item: &serde_json::Value,
	root: &serde_json::Value,
	source: &GltfMetadataSource,
) -> Option<UnavatarPreviewImage> {
	let buffer_view = item.get("bufferView").and_then(serde_json::Value::as_u64)? as usize;
	let bytes = gltf_buffer_view_bytes_from_source(root, source, buffer_view)?;
	let mime = item
		.get("mimeType")
		.and_then(serde_json::Value::as_str)
		.and_then(supported_image_mime_type)?;
	Some(UnavatarPreviewImage {
		view: item.get("view").and_then(serde_json::Value::as_str).map(str::to_string),
		width: item
			.get("width")
			.and_then(serde_json::Value::as_u64)
			.and_then(|value| u32::try_from(value).ok()),
		height: item
			.get("height")
			.and_then(serde_json::Value::as_u64)
			.and_then(|value| u32::try_from(value).ok()),
		data_url: format!("data:{mime};base64,{}", BASE64_STANDARD.encode(bytes)),
	})
}

fn unavatar_preview_image_from_item(
	item: &serde_json::Value,
	root: &serde_json::Value,
	source: &GltfMetadataSource,
) -> Option<UnavatarPreviewImage> {
	if item.get("bufferView").is_some() {
		return unavatar_preview_image_from_buffer_view(item, root, source);
	}
	let images = root.get("images").and_then(serde_json::Value::as_array)?;
	let index = unavatar_preview_image_index_from_object(item)? as usize;
	let image = images.get(index)?;
	let bytes = gltf_image_bytes_from_metadata_source(image, root, source)?;
	let mime = item
		.get("mimeType")
		.and_then(serde_json::Value::as_str)
		.and_then(supported_image_mime_type)
		.or_else(|| image_mime_type(image, ""))?;
	Some(UnavatarPreviewImage {
		view: item.get("view").and_then(serde_json::Value::as_str).map(str::to_string),
		width: item
			.get("width")
			.and_then(serde_json::Value::as_u64)
			.and_then(|value| u32::try_from(value).ok()),
		height: item
			.get("height")
			.and_then(serde_json::Value::as_u64)
			.and_then(|value| u32::try_from(value).ok()),
		data_url: format!("data:{mime};base64,{}", BASE64_STANDARD.encode(bytes)),
	})
}

fn unavatar_sample_screenshot_items(unavatar: &serde_json::Value) -> Vec<&serde_json::Value> {
	let mut out = Vec::new();
	for key in ["previewImages", "sampleScreenshots", "screenshots", "previews"] {
		if let Some(items) = unavatar.get(key).and_then(serde_json::Value::as_array) {
			out.extend(items);
		}
	}
	for object in [
		unavatar.get("preview"),
		unavatar.get("manifest"),
		unavatar.get("sample"),
		unavatar.get("thumbnail"),
	]
	.into_iter()
	.flatten()
	{
		out.push(object);
	}
	out
}

fn unavatar_preview_image_index_from_object(object: &serde_json::Value) -> Option<u64> {
	for key in ["sampleScreenshotImage", "screenshotImage", "thumbnailImage", "image", "imageIndex"] {
		if let Some(index) = object.get(key).and_then(serde_json::Value::as_u64) {
			return Some(index);
		}
	}
	None
}

fn read_gltf_metadata_root_and_source(path: &Path) -> Result<(serde_json::Value, GltfMetadataSource), String> {
	let mut file = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
	let mut header = [0u8; 12];
	let read = file.read(&mut header).map_err(|e| format!("read {} header: {e}", path.display()))?;
	if read == header.len() && &header[0..4] == b"glTF" && u32::from_le_bytes(header[4..8].try_into().expect("slice")) == 2 {
		let mut json: Option<Vec<u8>> = None;
		let mut bin_offset: Option<u64> = None;
		loop {
			let mut chunk_header = [0u8; 8];
			match file.read_exact(&mut chunk_header) {
				Ok(()) => {}
				Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
				Err(e) => return Err(format!("read {} GLB chunk header: {e}", path.display())),
			}
			let length = u32::from_le_bytes(chunk_header[0..4].try_into().expect("slice")) as u64;
			let chunk_type = u32::from_le_bytes(chunk_header[4..8].try_into().expect("slice"));
			let payload_offset = file
				.stream_position()
				.map_err(|e| format!("tell {} GLB chunk: {e}", path.display()))?;
			match chunk_type {
				0x4E4F534A => {
					if length > MAX_UNAVATAR_METADATA_JSON_BYTES {
						return Err(format!("GLB JSON chunk is too large in {}: {} bytes", path.display(), length));
					}
					let length = usize::try_from(length).map_err(|_| format!("GLB JSON chunk is too large in {}", path.display()))?;
					let mut bytes = vec![0u8; length];
					file.read_exact(&mut bytes)
						.map_err(|e| format!("read {} GLB JSON chunk: {e}", path.display()))?;
					json = Some(bytes);
				}
				0x004E4942 => {
					bin_offset = Some(payload_offset);
					file.seek(SeekFrom::Current(length as i64))
						.map_err(|e| format!("skip {} GLB BIN chunk: {e}", path.display()))?;
				}
				_ => {
					file.seek(SeekFrom::Current(length as i64))
						.map_err(|e| format!("skip {} GLB chunk: {e}", path.display()))?;
				}
			}
			if json.is_some() && bin_offset.is_some() {
				break;
			}
		}
		let json = json.ok_or_else(|| format!("GLB JSON chunk is missing in {}", path.display()))?;
		let root = serde_json::from_slice::<serde_json::Value>(&json).map_err(|e| format!("GLB JSON: {e}"))?;
		return Ok((
			root,
			GltfMetadataSource::Glb {
				path: path.to_path_buf(),
				bin_offset: bin_offset.unwrap_or(0),
			},
		));
	}

	file.seek(SeekFrom::Start(0)).map_err(|e| format!("seek {}: {e}", path.display()))?;
	let file_len = file.metadata().map_err(|e| format!("stat {}: {e}", path.display()))?.len();
	if file_len > MAX_UNAVATAR_METADATA_JSON_BYTES {
		return Err(format!("glTF JSON is too large in {}: {} bytes", path.display(), file_len));
	}
	let mut bytes = Vec::new();
	file.read_to_end(&mut bytes).map_err(|e| format!("read {}: {e}", path.display()))?;
	let root = serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|e| format!("glTF JSON: {e}"))?;
	Ok((
		root,
		GltfMetadataSource::Json {
			path: path.to_path_buf(),
			bytes,
		},
	))
}

fn gltf_image_bytes_from_metadata_source(
	image: &serde_json::Value,
	root: &serde_json::Value,
	source: &GltfMetadataSource,
) -> Option<Vec<u8>> {
	if let Some(uri) = image.get("uri").and_then(|value| value.as_str()) {
		if let Some((_, encoded)) = uri.split_once(";base64,").filter(|(prefix, _)| prefix.starts_with("data:image/")) {
			return decode_limited_metadata_image_base64(encoded);
		}
		return read_limited_gltf_external_image(gltf_metadata_source_path(source), uri);
	}
	let buffer_view_index = image.get("bufferView").and_then(|value| value.as_u64())? as usize;
	gltf_buffer_view_bytes_from_source(root, source, buffer_view_index)
}

fn decode_limited_metadata_image_base64(encoded: &str) -> Option<Vec<u8>> {
	if base64_decoded_len_upper_bound(encoded)? > MAX_METADATA_IMAGE_BYTES as usize {
		return None;
	}
	let bytes = BASE64_STANDARD.decode(encoded).ok()?;
	(bytes.len() as u64 <= MAX_METADATA_IMAGE_BYTES).then_some(bytes)
}

fn read_limited_gltf_external_image(source_path: &Path, uri: &str) -> Option<Vec<u8>> {
	let path = safe_gltf_external_uri_path(source_path, uri)?;
	if fs::metadata(&path).ok()?.len() > MAX_METADATA_IMAGE_BYTES {
		return None;
	}
	let bytes = fs::read(path).ok()?;
	(bytes.len() as u64 <= MAX_METADATA_IMAGE_BYTES).then_some(bytes)
}

fn safe_gltf_external_uri_path(source_path: &Path, uri: &str) -> Option<PathBuf> {
	let relative = Path::new(uri);
	// External glTF URIs are portable; a Windows drive prefix is never a relative asset.
	let drive_prefix = matches!(uri.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
	if uri.trim().is_empty() || relative.is_absolute() || drive_prefix {
		return None;
	}
	if relative
		.components()
		.any(|component| matches!(component, Component::Prefix(_) | Component::RootDir | Component::ParentDir))
	{
		return None;
	}
	Some(source_path.parent()?.join(relative))
}

fn base64_decoded_len_upper_bound(encoded: &str) -> Option<usize> {
	let full_chunks = encoded.len() / 4;
	let remainder = encoded.len() % 4;
	full_chunks.checked_mul(3)?.checked_add(remainder.min(3))
}

fn gltf_metadata_source_path(source: &GltfMetadataSource) -> &Path {
	match source {
		GltfMetadataSource::Glb { path, .. } | GltfMetadataSource::Json { path, .. } => path,
	}
}

fn gltf_buffer_view_bytes_from_source(root: &serde_json::Value, source: &GltfMetadataSource, buffer_view_index: usize) -> Option<Vec<u8>> {
	let buffer_view = root.get("bufferViews")?.as_array()?.get(buffer_view_index)?;
	let buffer_index = buffer_view.get("buffer").and_then(serde_json::Value::as_u64).unwrap_or(0) as usize;
	if buffer_index != 0 {
		return None;
	}
	let offset = buffer_view.get("byteOffset").and_then(|value| value.as_u64()).unwrap_or(0);
	let length = buffer_view.get("byteLength").and_then(|value| value.as_u64())?;
	if length > MAX_UNAVATAR_PREVIEW_IMAGE_BYTES {
		return None;
	}
	let end = offset.checked_add(length)?;
	if let Some(buffer_length) = root
		.get("buffers")
		.and_then(serde_json::Value::as_array)
		.and_then(|buffers| buffers.get(buffer_index))
		.and_then(|buffer| buffer.get("byteLength"))
		.and_then(serde_json::Value::as_u64)
	{
		if end > buffer_length {
			return None;
		}
	}
	match source {
		GltfMetadataSource::Glb { path, bin_offset } => {
			let start = bin_offset.checked_add(offset)?;
			let mut file = fs::File::open(path).ok()?;
			file.seek(SeekFrom::Start(start)).ok()?;
			let mut bytes = vec![0u8; length as usize];
			file.read_exact(&mut bytes).ok()?;
			Some(bytes)
		}
		GltfMetadataSource::Json { bytes, .. } => {
			let start = offset as usize;
			let end = start.checked_add(length as usize)?;
			bytes.get(start..end).map(|slice| slice.to_vec())
		}
	}
}

#[tauri::command]
fn read_unavatar_wardrobe_options(path: String, manifest_path: Option<String>) -> Result<UnavatarWardrobeOptions, String> {
	let resolved = resolve_avatar_metadata_path(&path, manifest_path.as_deref());
	if !resolved.is_file() {
		return Err(format!("avatar file not found: {}", resolved.display()));
	}
	let (root, _source) = read_gltf_metadata_root_and_source(&resolved).map_err(|e| format!("read .unavatar metadata: {e}"))?;
	let Some(wardrobe) = root
		.get("extensions")
		.and_then(|extensions| extensions.get("UN_avatar"))
		.and_then(|unavatar| unavatar.get("wardrobe"))
	else {
		return Ok(UnavatarWardrobeOptions {
			available: false,
			base_label: "Base".to_string(),
			sets: Vec::new(),
			error: None,
		});
	};
	let base_set_id = wardrobe
		.get("baseSet")
		.and_then(|value| value.as_str())
		.map(str::trim)
		.unwrap_or("");
	let base_label = unavatar_wardrobe_base_label(wardrobe);
	let sets = wardrobe
		.get("sets")
		.and_then(|value| value.as_array())
		.into_iter()
		.flatten()
		.filter_map(|set| {
			let id = set.get("id").and_then(|value| value.as_str())?.trim();
			if id.is_empty() || id == base_set_id {
				return None;
			}
			Some(UnavatarWardrobeSetOption {
				id: id.to_string(),
				name: unavatar_wardrobe_set_label(set, id, base_set_id, &base_label),
			})
		})
		.collect::<Vec<_>>();
	Ok(UnavatarWardrobeOptions {
		available: true,
		base_label,
		sets,
		error: None,
	})
}

#[tauri::command]
fn begin_midi_note_capture() -> Result<String, String> {
	midi_capture::CAPTURES.reserve()
}

#[tauri::command]
fn cancel_midi_note_capture(capture_id: String) -> Result<(), String> {
	midi_capture::CAPTURES.cancel(&capture_id)
}

#[tauri::command]
async fn capture_midi_note_binding(timeout_ms: Option<u64>, capture_id: Option<String>) -> Result<MidiNoteCaptureResult, String> {
	let id = match capture_id {
		Some(id) => id,
		None => midi_capture::CAPTURES.reserve()?,
	};
	tauri::async_runtime::spawn_blocking(move || {
		midi_capture::CAPTURES.run(&id, |ticket| capture_midi_note_binding_blocking(timeout_ms, ticket))
	})
	.await
	.map_err(|error| format!("MIDI capture worker failed: {error}"))?
}

fn capture_midi_note_binding_blocking(timeout_ms: Option<u64>, ticket: &midi_capture::Ticket) -> Result<MidiNoteCaptureResult, String> {
	#[cfg(feature = "isolated-review")]
	if review_environment::ENABLED {
		return capture_review_midi_input(timeout_ms, ticket);
	}
	let timeout = Duration::from_millis(timeout_ms.unwrap_or(10_000).clamp(500, 30_000));
	let discovery = midir::MidiInput::new("un-avatar-supervisor-midi-discovery").map_err(|e| format!("MIDI input unavailable: {e}"))?;
	let ports = discovery.ports();
	if ports.is_empty() {
		return Err("no MIDI input ports available".to_string());
	}
	let port_names = ports
		.iter()
		.enumerate()
		.map(|(index, port)| {
			(
				index,
				discovery.port_name(port).unwrap_or_else(|_| format!("unknown MIDI input {index}")),
			)
		})
		.collect::<Vec<_>>();
	let (tx, rx) = std::sync::mpsc::channel();
	let mut connections = Vec::new();
	for (port_index, port_name) in port_names {
		let mut input = midir::MidiInput::new(&format!("un-avatar-supervisor-midi-{port_index}"))
			.map_err(|e| format!("create MIDI input for {port_name}: {e}"))?;
		input.ignore(midir::Ignore::None);
		let ports = input.ports();
		let Some(port) = ports.get(port_index).cloned() else {
			continue;
		};
		let tx = tx.clone();
		let device = port_name.clone();
		match input.connect(
			&port,
			&format!("un-avatar-supervisor-learn-{port_index}"),
			move |_timestamp, message, _| {
				if let Some((channel, note)) = midi_note_on_event(message) {
					let _ = tx.send(MidiNoteCaptureResult {
						device: device.clone(),
						channel,
						note,
					});
				}
			},
			(),
		) {
			Ok(connection) => connections.push(connection),
			Err(error) => eprintln!("failed to open MIDI input {port_name}: {error}"),
		}
	}
	drop(tx);
	if connections.is_empty() {
		return Err("no MIDI input ports could be opened".to_string());
	}
	ticket.receive(&rx, timeout)
}

// Compile-time isolated review only; normal and release builds cannot use this input.
#[cfg(feature = "isolated-review")]
fn capture_review_midi_input(timeout_ms: Option<u64>, ticket: &midi_capture::Ticket) -> Result<MidiNoteCaptureResult, String> {
	#[derive(Deserialize)]
	struct Fixture {
		mode: String,
		delay_ms: u64,
		channel: u8,
		note: u8,
	}
	let root = review_environment::root().ok_or("Review root missing")?;
	let fixture: Fixture =
		serde_json::from_slice(&fs::read(root.join("midi-input.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
	if !matches!(fixture.mode.as_str(), "wait" | "note")
		|| fixture.delay_ms > 30_000
		|| !(1..=16).contains(&fixture.channel)
		|| fixture.note > 127
	{
		return Err("Invalid isolated MIDI fixture".into());
	}
	let timeout = Duration::from_millis(timeout_ms.unwrap_or(10_000).clamp(500, 30_000));
	let done = AtomicBool::new(false);
	let (tx, rx) = std::sync::mpsc::channel();
	std::thread::scope(|scope| {
		let done = &done;
		scope.spawn(move || {
			let start = Instant::now();
			while !done.load(Ordering::Acquire) {
				if fixture.mode == "note" && start.elapsed() >= Duration::from_millis(fixture.delay_ms) {
					let _ = tx.send(MidiNoteCaptureResult {
						device: "Isolated MIDI fixture".into(),
						channel: fixture.channel,
						note: fixture.note,
					});
					return;
				}
				std::thread::sleep(Duration::from_millis(10));
			}
		});
		let result = ticket.receive(&rx, timeout);
		done.store(true, Ordering::Release);
		result
	})
}

fn midi_note_on_event(message: &[u8]) -> Option<(u8, u8)> {
	if message.len() < 3 {
		return None;
	}
	let status = message[0];
	if status & 0xF0 != 0x90 || message[2] == 0 {
		return None;
	}
	Some(((status & 0x0F) + 1, message[1]))
}

#[tauri::command]
async fn read_unavatar_animator_action_page(
	path: String,
	manifest_path: Option<String>,
	query: Option<String>,
	offset: Option<usize>,
	limit: Option<usize>,
) -> Result<UnavatarAnimatorActionPage, String> {
	tauri::async_runtime::spawn_blocking(move || read_unavatar_animator_action_page_blocking(path, manifest_path, query, offset, limit))
		.await
		.map_err(|e| format!("read UNAnimator candidates task failed: {e}"))?
}

fn read_unavatar_animator_action_page_blocking(
	path: String,
	manifest_path: Option<String>,
	query: Option<String>,
	offset: Option<usize>,
	limit: Option<usize>,
) -> Result<UnavatarAnimatorActionPage, String> {
	let resolved = resolve_avatar_metadata_path(&path, manifest_path.as_deref());
	if !resolved.is_file() {
		return Err(format!("avatar file not found: {}", resolved.display()));
	}
	let selected_actions = manifest_path
		.as_deref()
		.and_then(|path| read_manifest_animator_action_settings(Path::new(path)).ok())
		.unwrap_or_default();
	let selected_modes = selected_actions
		.iter()
		.filter(|action| animator_action_mode_is_enabled(&action.mode))
		.map(|action| (action.id.as_str(), action.mode.as_str()))
		.collect::<BTreeMap<_, _>>();
	let selected_count = selected_modes.len();
	let (root, _source) = read_gltf_metadata_root_and_source(&resolved).map_err(|e| format!("read avatar metadata: {e}"))?;
	let candidates = if let Some(animator) = root
		.get("extensions")
		.and_then(|extensions| extensions.get("UN_avatar"))
		.and_then(|unavatar| unavatar.get("source"))
		.and_then(|source| source.get("animator"))
	{
		unavatar_animator_action_candidates(animator, &selected_modes)
	} else if let Some(vrm) = root.get("extensions").and_then(|extensions| extensions.get("VRM")) {
		vrm0_expression_action_candidates(vrm, &selected_modes)
	} else if let Some(vrm) = root.get("extensions").and_then(|extensions| extensions.get("VRMC_vrm")) {
		vrm1_expression_action_candidates(vrm, &selected_modes)
	} else {
		return Ok(UnavatarAnimatorActionPage {
			available: false,
			total_count: 0,
			matched_count: 0,
			selected_count,
			offset: offset.unwrap_or(0),
			limit: limit.unwrap_or(80).clamp(1, 2000),
			candidates: Vec::new(),
			error: None,
		});
	};
	let total_count = candidates.len();
	let query = query.unwrap_or_default().trim().to_ascii_lowercase();
	let mut matched = candidates
		.into_iter()
		.filter(|candidate| {
			query.is_empty()
				|| candidate.label.to_ascii_lowercase().contains(&query)
				|| candidate.controller.to_ascii_lowercase().contains(&query)
				|| candidate.layer.to_ascii_lowercase().contains(&query)
				|| candidate.state_path.to_ascii_lowercase().contains(&query)
		})
		.collect::<Vec<_>>();
	matched.sort_by(|a, b| {
		let a_enabled = animator_action_mode_is_enabled(&a.selected_mode);
		let b_enabled = animator_action_mode_is_enabled(&b.selected_mode);
		b_enabled
			.cmp(&a_enabled)
			.then_with(|| a.controller.cmp(&b.controller))
			.then_with(|| a.layer.cmp(&b.layer))
			.then_with(|| a.label.cmp(&b.label))
	});
	let matched_count = matched.len();
	let offset = offset.unwrap_or(0).min(matched_count);
	let limit = limit.unwrap_or(80).clamp(1, 2000);
	let candidates = matched.into_iter().skip(offset).take(limit).collect();
	Ok(UnavatarAnimatorActionPage {
		available: true,
		total_count,
		matched_count,
		selected_count,
		offset,
		limit,
		candidates,
		error: None,
	})
}

fn unavatar_animator_action_candidates(
	animator: &serde_json::Value,
	selected_modes: &BTreeMap<&str, &str>,
) -> Vec<UnavatarAnimatorActionCandidate> {
	let Some(controllers) = animator.get("controllers").and_then(serde_json::Value::as_array) else {
		return Vec::new();
	};
	let mut candidates = Vec::new();
	for (controller_index, controller) in controllers.iter().enumerate() {
		let controller_name = controller
			.get("name")
			.and_then(serde_json::Value::as_str)
			.filter(|value| !value.is_empty())
			.unwrap_or("Animator");
		let Some(layers) = controller.get("layers").and_then(serde_json::Value::as_array) else {
			continue;
		};
		for (layer_index, layer) in layers.iter().enumerate() {
			let layer_name = layer
				.get("name")
				.and_then(serde_json::Value::as_str)
				.filter(|value| !value.is_empty())
				.unwrap_or("Layer");
			let Some(states) = layer.get("states").and_then(serde_json::Value::as_array) else {
				continue;
			};
			let Some(transitions) = layer.get("anyStateTransitions").and_then(serde_json::Value::as_array) else {
				continue;
			};
			let mut transitions_by_destination: BTreeMap<&str, Vec<(usize, &serde_json::Value)>> = BTreeMap::new();
			for (transition_index, transition) in transitions.iter().enumerate() {
				let Some(destination) = transition
					.get("destinationState")
					.and_then(serde_json::Value::as_str)
					.filter(|value| !value.is_empty())
				else {
					continue;
				};
				transitions_by_destination
					.entry(destination)
					.or_default()
					.push((transition_index, transition));
			}
			for state in states {
				let Some(state_name) = state
					.get("name")
					.and_then(serde_json::Value::as_str)
					.filter(|value| !value.is_empty())
				else {
					continue;
				};
				let Some(state_transitions) = transitions_by_destination.get(state_name) else {
					continue;
				};
				let effect_count = unavatar_animator_motion_effect_count(state.get("motion")).min(64);
				if effect_count == 0 {
					continue;
				}
				let state_path = state.get("path").and_then(serde_json::Value::as_str).unwrap_or(state_name);
				for (transition_index, transition) in state_transitions {
					let condition_count = transition
						.get("conditions")
						.and_then(serde_json::Value::as_array)
						.map(|conditions| {
							conditions
								.iter()
								.filter(|condition| unavatar_animator_condition_has_parameter(condition))
								.count()
						})
						.unwrap_or(0);
					if condition_count == 0 {
						continue;
					}
					let id = format!(
						"animator:{controller_index}:{layer_index}:{}:{transition_index}",
						stable_identifier(state_path)
					);
					let selected_mode = selected_modes.get(id.as_str()).copied().unwrap_or("off").to_string();
					candidates.push(UnavatarAnimatorActionCandidate {
						id,
						label: if layer_name.is_empty() {
							state_path.to_string()
						} else {
							format!("{layer_name} / {state_path}")
						},
						controller: controller_name.to_string(),
						layer: layer_name.to_string(),
						state_path: state_path.to_string(),
						effect_count,
						condition_count,
						selected_mode,
					});
				}
			}
		}
	}
	candidates
}

fn vrm0_expression_action_candidates(
	vrm: &serde_json::Value,
	selected_modes: &BTreeMap<&str, &str>,
) -> Vec<UnavatarAnimatorActionCandidate> {
	let Some(groups) = vrm
		.get("blendShapeMaster")
		.or_else(|| vrm.get("blend_shape_master"))
		.and_then(|master| master.get("blendShapeGroups").or_else(|| master.get("blend_shape_groups")))
		.and_then(serde_json::Value::as_array)
	else {
		return Vec::new();
	};
	groups
		.iter()
		.filter_map(|group| {
			let preset_name = group
				.get("presetName")
				.or_else(|| group.get("preset_name"))
				.and_then(serde_json::Value::as_str)
				.unwrap_or("")
				.trim();
			let group_name = group.get("name").and_then(serde_json::Value::as_str).unwrap_or("").trim();
			let name = vrm0_expression_action_name(preset_name, group_name)?;
			let id_name = vrm0_expression_action_id_name(preset_name, group_name, name);
			let bind_count = group.get("binds").and_then(serde_json::Value::as_array).map(Vec::len).unwrap_or(0);
			vrm_expression_action_candidate_with_id_name(name, id_name.as_str(), bind_count, selected_modes)
		})
		.collect()
}

fn vrm0_expression_action_name<'a>(preset_name: &'a str, group_name: &'a str) -> Option<&'a str> {
	let preset_name = preset_name.trim();
	let group_name = group_name.trim();
	if !group_name.is_empty() && (preset_name.is_empty() || preset_name.eq_ignore_ascii_case("unknown")) {
		return Some(group_name);
	}
	if !preset_name.is_empty() {
		return Some(preset_name);
	}
	if !group_name.is_empty() {
		return Some(group_name);
	}
	None
}

fn vrm0_expression_action_id_name(preset_name: &str, group_name: &str, display_name: &str) -> String {
	let preset_name = preset_name.trim();
	let group_name = group_name.trim();
	if !group_name.is_empty() && !preset_name.is_empty() && !preset_name.eq_ignore_ascii_case(group_name) {
		format!("{preset_name}:{group_name}")
	} else {
		display_name.to_string()
	}
}

fn vrm1_expression_action_candidates(
	vrm: &serde_json::Value,
	selected_modes: &BTreeMap<&str, &str>,
) -> Vec<UnavatarAnimatorActionCandidate> {
	let Some(expressions) = vrm.get("expressions") else {
		return Vec::new();
	};
	let mut candidates = Vec::new();
	for group_key in ["preset", "custom"] {
		let Some(group) = expressions.get(group_key).and_then(serde_json::Value::as_object) else {
			continue;
		};
		for (name, expression) in group {
			let bind_count = expression
				.get("morphTargetBinds")
				.or_else(|| expression.get("morph_target_binds"))
				.and_then(serde_json::Value::as_array)
				.map(Vec::len)
				.unwrap_or(0);
			if let Some(candidate) = vrm_expression_action_candidate(name, bind_count, selected_modes) {
				candidates.push(candidate);
			}
		}
	}
	candidates
}

fn vrm_expression_action_candidate(
	name: &str,
	bind_count: usize,
	selected_modes: &BTreeMap<&str, &str>,
) -> Option<UnavatarAnimatorActionCandidate> {
	vrm_expression_action_candidate_with_id_name(name, name, bind_count, selected_modes)
}

fn vrm_expression_action_candidate_with_id_name(
	name: &str,
	id_name: &str,
	bind_count: usize,
	selected_modes: &BTreeMap<&str, &str>,
) -> Option<UnavatarAnimatorActionCandidate> {
	let name = name.trim();
	if name.is_empty() || !vrm_expression_is_user_action_candidate(name) {
		return None;
	}
	let id_name = id_name.trim();
	let id = format!("expression:{}", stable_identifier(if id_name.is_empty() { name } else { id_name }));
	Some(UnavatarAnimatorActionCandidate {
		id: id.clone(),
		label: format!("Expression / {name}"),
		controller: "VRM Expression".to_string(),
		layer: "Expression".to_string(),
		state_path: name.to_string(),
		effect_count: bind_count.max(1),
		condition_count: 0,
		selected_mode: selected_modes.get(id.as_str()).copied().unwrap_or("off").to_string(),
	})
}

fn vrm_expression_is_user_action_candidate(name: &str) -> bool {
	let normalized = name.trim().to_ascii_lowercase().replace('-', "_");
	if normalized.is_empty() {
		return false;
	}
	if matches!(
		normalized.as_str(),
		"neutral"
			| "aa"
			| "ih"
			| "ou"
			| "ee"
			| "oh"
			| "blink"
			| "blink_l"
			| "blink_r"
			| "look_up"
			| "look_down"
			| "look_left"
			| "look_right"
			| "lookup"
			| "lookdown"
			| "lookleft"
			| "lookright"
			| "jawopen"
	) {
		return false;
	}
	!normalized.starts_with("jaw_")
		&& !normalized.starts_with("eye_")
		&& !normalized.starts_with("mouth_")
		&& !normalized.starts_with("tongue_")
		&& !normalized.starts_with("cheek_")
		&& !normalized.starts_with("brow_")
}

fn unavatar_animator_motion_effect_count(motion: Option<&serde_json::Value>) -> usize {
	let Some(motion) = motion else {
		return 0;
	};
	let bindings = motion
		.get("curveBindings")
		.and_then(serde_json::Value::as_array)
		.map(|bindings| bindings.len())
		.unwrap_or(0);
	let children = motion
		.get("children")
		.and_then(serde_json::Value::as_array)
		.map(|children| {
			children
				.iter()
				.map(|child| unavatar_animator_motion_effect_count(Some(child)))
				.sum()
		})
		.unwrap_or(0);
	bindings.saturating_add(children)
}

fn unavatar_animator_condition_has_parameter(condition: &serde_json::Value) -> bool {
	condition
		.get("parameter")
		.and_then(serde_json::Value::as_str)
		.is_some_and(|value| !value.is_empty())
}

fn stable_identifier(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	for ch in value.chars() {
		if ch.is_ascii_alphanumeric() {
			out.push(ch.to_ascii_lowercase());
		} else if !out.ends_with('_') {
			out.push('_');
		}
	}
	out.trim_matches('_').to_string()
}

fn resolve_avatar_metadata_path(path: &str, manifest_path: Option<&str>) -> PathBuf {
	let trimmed = path.trim();
	let path = PathBuf::from(trimmed);
	if path.is_absolute() {
		return path;
	}
	if let Some(candidate) = manifest_path
		.map(PathBuf::from)
		.and_then(|path| path.parent().map(|parent| parent.join(trimmed)))
		.filter(|candidate| candidate.is_file())
	{
		return candidate;
	}
	application_asset_root().join(trimmed)
}

fn first_meta_string(meta: &serde_json::Value, keys: &[&str]) -> Option<String> {
	keys.iter()
		.find_map(|key| meta.get(*key).and_then(json_value_display_string))
		.filter(|value| !value.trim().is_empty())
}

fn meta_string_array(meta: &serde_json::Value, key: &str) -> Option<Vec<String>> {
	let values = meta
		.get(key)?
		.as_array()?
		.iter()
		.filter_map(json_value_display_string)
		.filter(|value| !value.trim().is_empty())
		.collect::<Vec<_>>();
	(!values.is_empty()).then_some(values)
}

fn json_value_display_string(value: &serde_json::Value) -> Option<String> {
	match value {
		serde_json::Value::String(value) => Some(value.clone()),
		serde_json::Value::Bool(value) => Some(if *value { "true" } else { "false" }.to_string()),
		serde_json::Value::Number(value) => Some(value.to_string()),
		_ => None,
	}
}

fn vrm_metadata_thumbnail_data_url(meta: &serde_json::Value, root: &serde_json::Value, source_bytes: &[u8], path: &Path) -> Option<String> {
	let (mime, bytes) = vrm_metadata_thumbnail_image(meta, root, source_bytes, path)?;
	Some(format!("data:{mime};base64,{}", BASE64_STANDARD.encode(bytes)))
}

fn vrm_metadata_thumbnail_image(
	meta: &serde_json::Value,
	root: &serde_json::Value,
	source_bytes: &[u8],
	path: &Path,
) -> Option<(&'static str, Vec<u8>)> {
	let image_index = meta
		.get("thumbnailImage")
		.or_else(|| meta.get("texture"))
		.and_then(|value| value.as_u64())? as usize;
	let image = root.get("images")?.as_array()?.get(image_index)?;
	if let Some(uri) = image.get("uri").and_then(|value| value.as_str()) {
		if uri.starts_with("data:image/") {
			let (mime, encoded) = data_image_base64_parts(uri)?;
			let bytes = decode_limited_metadata_image_base64(encoded)?;
			return Some((mime, bytes));
		}
		let bytes = read_limited_gltf_external_image(path, uri)?;
		let mime = image_mime_type(image, uri)?;
		return Some((mime, bytes));
	}
	let buffer_view_index = image.get("bufferView").and_then(|value| value.as_u64())? as usize;
	let buffer_view = root.get("bufferViews")?.as_array()?.get(buffer_view_index)?;
	let offset = buffer_view.get("byteOffset").and_then(|value| value.as_u64()).unwrap_or(0) as usize;
	let length = buffer_view.get("byteLength").and_then(|value| value.as_u64())? as usize;
	if length as u64 > MAX_METADATA_IMAGE_BYTES {
		return None;
	}
	let glb = gltf::Glb::from_slice(source_bytes).ok()?;
	let bin = glb.bin?;
	let end = offset.checked_add(length)?;
	let bytes = bin.get(offset..end)?;
	let mime = image_mime_type(image, "")?;
	Some((mime, bytes.to_vec()))
}

fn data_image_base64_parts(uri: &str) -> Option<(&'static str, &str)> {
	let (header, encoded) = uri.split_once(',')?;
	let mime = match header.strip_prefix("data:")?.split_once(';')?.0 {
		"image/png" => "image/png",
		"image/jpeg" => "image/jpeg",
		"image/webp" => "image/webp",
		_ => return None,
	};
	if !header.ends_with(";base64") {
		return None;
	}
	Some((mime, encoded))
}

fn image_mime_type(image: &serde_json::Value, uri: &str) -> Option<&'static str> {
	match image.get("mimeType").and_then(|value| value.as_str()) {
		Some(mime) => supported_image_mime_type(mime),
		_ if uri.ends_with(".png") => Some("image/png"),
		_ if uri.ends_with(".jpg") || uri.ends_with(".jpeg") => Some("image/jpeg"),
		_ if uri.ends_with(".webp") => Some("image/webp"),
		_ => None,
	}
}

fn supported_image_mime_type(mime: &str) -> Option<&'static str> {
	match mime {
		"image/png" => Some("image/png"),
		"image/jpeg" => Some("image/jpeg"),
		"image/webp" => Some("image/webp"),
		_ => None,
	}
}

fn encode_profile_icon_thumbnail_webp(bytes: &[u8]) -> Result<Vec<u8>, String> {
	let image = image::load_from_memory(bytes).map_err(|e| format!("decode avatar thumbnail: {e}"))?;
	let width = image.width();
	let height = image.height();
	let image = if width > PROFILE_ICON_THUMBNAIL_MAX_DIMENSION || height > PROFILE_ICON_THUMBNAIL_MAX_DIMENSION {
		image.resize(
			PROFILE_ICON_THUMBNAIL_MAX_DIMENSION,
			PROFILE_ICON_THUMBNAIL_MAX_DIMENSION,
			image::imageops::FilterType::Lanczos3,
		)
	} else {
		image
	};
	let rgba = image.to_rgba8();
	let mut output = Vec::new();
	image::codecs::webp::WebPEncoder::new_lossless(&mut output)
		.encode(rgba.as_raw(), rgba.width(), rgba.height(), image::ExtendedColorType::Rgba8)
		.map_err(|e| format!("encode avatar thumbnail WebP: {e}"))?;
	Ok(output)
}

fn encode_profile_icon_crop_webp(bytes: &[u8], crop: ProfileIconCropRequest) -> Result<Vec<u8>, String> {
	let image = image::load_from_memory(bytes).map_err(|e| format!("decode profile icon source: {e}"))?;
	let width = image.width();
	let height = image.height();
	if width == 0 || height == 0 {
		return Err("profile icon source image is empty".to_string());
	}
	let base = width.min(height) as f32;
	let zoom = crop.zoom.clamp(1.0, 4.0);
	let side = (base / zoom).round().clamp(1.0, base) as u32;
	let max_x = width.saturating_sub(side);
	let max_y = height.saturating_sub(side);
	let center_x = (width as f32 * 0.5) + crop.offset_x.clamp(-1.0, 1.0) * (max_x as f32 * 0.5);
	let center_y = (height as f32 * 0.5) + crop.offset_y.clamp(-1.0, 1.0) * (max_y as f32 * 0.5);
	let x = (center_x - side as f32 * 0.5).round().clamp(0.0, max_x as f32) as u32;
	let y = (center_y - side as f32 * 0.5).round().clamp(0.0, max_y as f32) as u32;
	let cropped = image.crop_imm(x, y, side, side);
	let resized = cropped.resize(
		PROFILE_ICON_THUMBNAIL_MAX_DIMENSION,
		PROFILE_ICON_THUMBNAIL_MAX_DIMENSION,
		image::imageops::FilterType::Lanczos3,
	);
	let mut output = Vec::new();
	let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut output);
	encoder
		.write_image(
			resized.to_rgba8().as_raw(),
			resized.width(),
			resized.height(),
			image::ExtendedColorType::Rgba8,
		)
		.map_err(|e| format!("encode profile icon WebP: {e}"))?;
	Ok(output)
}

#[tauri::command]
fn get_renderer_cache_status() -> Result<RendererCacheStatus, String> {
	renderer_cache_status()
}

#[tauri::command]
fn clear_renderer_cache(state: State<'_, Mutex<SupervisorState>>) -> Result<RendererCacheStatus, String> {
	let live_count = {
		let state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		state
			.renderers
			.values()
			.filter(|renderer| !matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed))
			.count()
	};
	if live_count > 0 {
		return Err(format!(
			"renderer cache cannot be cleared while {live_count} renderer(s) are active"
		));
	}
	for dir in renderer_cache_dirs()? {
		if dir.path.exists() {
			remove_renderer_cache_dir(&dir.path)?;
		}
		fs::create_dir_all(&dir.path).map_err(|e| format!("create {}: {e}", dir.path.display()))?;
	}
	invalidate_scene_cache_prewarm_records()?;
	renderer_cache_status()
}

fn invalidate_scene_cache_prewarm_records() -> Result<(), String> {
	for (storage, dir) in profile_dirs() {
		if !dir.is_dir() {
			continue;
		}
		let entries = fs::read_dir(&dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
		for entry in entries.flatten() {
			let path = entry.path();
			if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
				continue;
			}
			if let Err(error) = invalidate_scene_cache_prewarm_record_file(&path) {
				if storage == ProfileStorage::Seed {
					eprintln!(
						"un-avatar-supervisor: skip seed cache marker invalidation {}: {error}",
						path.display()
					);
					continue;
				}
				return Err(error);
			}
		}
	}
	Ok(())
}

fn invalidate_scene_cache_prewarm_record_file(path: &Path) -> Result<(), String> {
	let _transaction = profile_write::lock_directory(path).map_err(|e| format!("lock profile transaction: {e}"))?;
	let mut manifest = read_manifest_value(path)?;
	if clear_scene_cache_prewarm_record(&mut manifest) {
		write_manifest_value(path, &manifest)?;
	}
	Ok(())
}

fn clear_scene_cache_prewarm_record(manifest: &mut toml::Value) -> bool {
	let Some(scene_cache) = manifest
		.as_table_mut()
		.and_then(|root| root.get_mut("profile"))
		.and_then(toml::Value::as_table_mut)
		.and_then(|profile| profile.get_mut("scene_cache"))
		.and_then(toml::Value::as_table_mut)
	else {
		return false;
	};
	let fingerprint_removed = scene_cache.remove("fingerprint").is_some();
	let timestamp_removed = scene_cache.remove("prewarmed_at").is_some();
	fingerprint_removed || timestamp_removed
}

struct RendererCacheDir {
	label: &'static str,
	path: PathBuf,
}

fn renderer_cache_dirs() -> Result<[RendererCacheDir; 2], String> {
	let base = renderer_cache_base_dir()?;
	Ok([
		RendererCacheDir {
			label: "Texture",
			path: base.join("texture-cache").join("v1"),
		},
		RendererCacheDir {
			label: "Pipeline",
			path: base.join("pipeline-cache").join("v1"),
		},
	])
}

fn renderer_cache_base_dir() -> Result<PathBuf, String> {
	#[cfg(windows)]
	{
		env::var_os("LOCALAPPDATA")
			.map(PathBuf::from)
			.map(|path| path.join("UN Avatar"))
			.ok_or_else(|| "LOCALAPPDATA is not set".to_string())
	}
	#[cfg(not(windows))]
	{
		env::var_os("XDG_CACHE_HOME")
			.map(PathBuf::from)
			.or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
			.map(|path| path.join("un-avatar"))
			.ok_or_else(|| "XDG_CACHE_HOME and HOME are not set".to_string())
	}
}

fn renderer_cache_status() -> Result<RendererCacheStatus, String> {
	let dirs = renderer_cache_dirs()?;
	let texture = renderer_cache_group_status(&dirs[0])?;
	let pipeline = renderer_cache_group_status(&dirs[1])?;
	Ok(RendererCacheStatus {
		total_bytes: texture.bytes.saturating_add(pipeline.bytes),
		total_files: texture.files.saturating_add(pipeline.files),
		texture,
		pipeline,
	})
}

fn renderer_cache_group_status(dir: &RendererCacheDir) -> Result<RendererCacheGroupStatus, String> {
	let (files, bytes) = directory_file_count_and_bytes(&dir.path)?;
	Ok(RendererCacheGroupStatus {
		label: dir.label.to_string(),
		path: dir.path.display().to_string(),
		bytes,
		files,
	})
}

fn directory_file_count_and_bytes(path: &Path) -> Result<(u64, u64), String> {
	if !path.exists() {
		return Ok((0, 0));
	}
	let mut files = 0u64;
	let mut bytes = 0u64;
	let mut stack = vec![path.to_path_buf()];
	while let Some(dir) = stack.pop() {
		let entries = fs::read_dir(&dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
		for entry in entries {
			let entry = entry.map_err(|e| format!("read {} entry: {e}", dir.display()))?;
			let metadata = entry.metadata().map_err(|e| format!("metadata {}: {e}", entry.path().display()))?;
			if metadata.is_dir() {
				stack.push(entry.path());
			} else if metadata.is_file() {
				files = files.saturating_add(1);
				bytes = bytes.saturating_add(metadata.len());
			}
		}
	}
	Ok((files, bytes))
}

fn remove_renderer_cache_dir(path: &Path) -> Result<(), String> {
	let base = renderer_cache_base_dir()?;
	let full = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
	let base = base.canonicalize().unwrap_or(base);
	if !full.starts_with(&base) {
		return Err(format!("refusing to clear cache outside {}: {}", base.display(), full.display()));
	}
	fs::remove_dir_all(&full).map_err(|e| format!("remove {}: {e}", full.display()))
}

fn commit_profile_icon(
	setting_id: &str,
	expected_revision: Option<&str>,
	bytes: Vec<u8>,
	app: &tauri::AppHandle,
	state: &Mutex<SupervisorState>,
) -> Result<AvatarSetting, String> {
	let setting = {
		let _guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		update_avatar_setting_manifest(setting_id, expected_revision, |_, manifest| {
			// Revision validation happens before creating an asset; a stale editor
			// cannot publish an icon or overwrite another writer's manifest.
			let cache_dir = user_profiles_dir().join("assets").join("thumbnails");
			store_profile_icon_in_manifest(manifest, &cache_dir, &bytes)
		})?
	};
	refresh_tray_menu(app)?;
	Ok(setting)
}

fn store_profile_icon_in_manifest(manifest: &mut toml::Value, cache_dir: &Path, bytes: &[u8]) -> Result<(), String> {
	let icon_path = profile_archive::store_icon(cache_dir, bytes).map_err(|e| format!("save new profile icon: {e}"))?;
	set_optional_nested_string(manifest, &["window", "icon_path"], icon_path.display().to_string())
}

fn profile_icon_protocol_response(request: tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
	let Some(id) = percent_decode_utf8(request.uri().path().trim_start_matches('/')) else {
		return http_response(400, "text/plain", b"invalid profile id".to_vec());
	};
	// Resolve only a listed profile identity, never an arbitrary manifest or file path.
	let setting = list_avatar_settings()
		.ok()
		.and_then(|items| items.into_iter().find(|item| item.id == id));
	let Some(setting) = setting else {
		return http_response(404, "text/plain", b"profile not found".to_vec());
	};
	let image = setting
		.icon_path
		.as_deref()
		.and_then(|icon| resolve_manifest_asset_path(icon, Path::new(&setting.manifest_path)));
	let Some(image) = image else {
		return http_response(404, "text/plain", b"icon not found".to_vec());
	};
	let mime = match image
		.extension()
		.and_then(|v| v.to_str())
		.unwrap_or("")
		.to_ascii_lowercase()
		.as_str()
	{
		"png" => "image/png",
		"jpg" | "jpeg" => "image/jpeg",
		"webp" => "image/webp",
		"ico" => "image/x-icon",
		_ => return http_response(415, "text/plain", b"unsupported icon format".to_vec()),
	};
	match fs::read(image) {
		Ok(bytes) => http_response(200, mime, bytes),
		Err(_) => http_response(404, "text/plain", b"icon not found".to_vec()),
	}
}

fn thumbnail_protocol_response(request: tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
	let Some(file_name) = thumbnail_protocol_file_name(request.uri().path()) else {
		return http_response(400, "text/plain; charset=utf-8", b"bad thumbnail path".to_vec());
	};
	let path = user_profiles_dir().join("assets").join("thumbnails").join(file_name);
	let Ok(bytes) = fs::read(&path) else {
		return http_response(404, "text/plain; charset=utf-8", b"thumbnail not found".to_vec());
	};
	http_response(200, "image/webp", bytes)
}

fn thumbnail_protocol_file_name(path: &str) -> Option<String> {
	let encoded = path.trim_start_matches('/');
	if encoded.is_empty() {
		return None;
	}
	let file_name = percent_decode_utf8(encoded)?;
	if file_name.contains('/') || file_name.contains('\\') || !file_name.ends_with(".webp") {
		return None;
	}
	Some(file_name)
}

fn percent_decode_utf8(input: &str) -> Option<String> {
	let bytes = input.as_bytes();
	let mut output = Vec::with_capacity(bytes.len());
	let mut index = 0;
	while index < bytes.len() {
		if bytes[index] == b'%' {
			let hi = hex_value(*bytes.get(index + 1)?)?;
			let lo = hex_value(*bytes.get(index + 2)?)?;
			output.push((hi << 4) | lo);
			index += 3;
		} else {
			output.push(bytes[index]);
			index += 1;
		}
	}
	String::from_utf8(output).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
}

fn http_response(status: u16, content_type: &'static str, body: Vec<u8>) -> tauri::http::Response<Vec<u8>> {
	tauri::http::Response::builder()
		.status(status)
		.header("Content-Type", content_type)
		.header("Cache-Control", "no-store")
		.body(body)
		.unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

#[tauri::command]
fn save_avatar_thumbnail_icon(
	setting_id: String,
	avatar_path: Option<String>,
	expected_revision: Option<String>,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<AvatarSetting, String> {
	let setting = resolve_avatar_setting(&setting_id)?;
	let manifest_path = PathBuf::from(&setting.manifest_path);
	let avatar_path = avatar_path
		.as_deref()
		.or(setting.avatar_path.as_deref())
		.map(str::trim)
		.filter(|path| !path.is_empty())
		.ok_or_else(|| "avatar_path is not set".to_string())?;
	let resolved_avatar = resolve_avatar_metadata_path(avatar_path, Some(&manifest_path.display().to_string()));
	if !resolved_avatar.is_file() {
		return Err(format!("avatar file not found: {}", resolved_avatar.display()));
	}
	let bytes = fs::read(&resolved_avatar).map_err(|e| format!("read {}: {e}", resolved_avatar.display()))?;
	let root = un_avatar_io_vrm::gltf_root_json_from_bytes(&bytes).map_err(|e| format!("read VRM metadata: {e}"))?;
	let extensions = root
		.get("extensions")
		.and_then(|value| value.as_object())
		.ok_or_else(|| "VRM metadata extension not found".to_string())?;
	let vrm = extensions
		.get("VRM")
		.or_else(|| extensions.get("VRMC_vrm"))
		.ok_or_else(|| "VRM metadata extension not found".to_string())?;
	let meta = vrm.get("meta").unwrap_or(&serde_json::Value::Null);
	let (_mime, thumbnail_bytes) =
		vrm_metadata_thumbnail_image(meta, &root, &bytes, &resolved_avatar).ok_or_else(|| "avatar thumbnail not found".to_string())?;
	let thumbnail_bytes = encode_profile_icon_thumbnail_webp(&thumbnail_bytes)?;
	commit_profile_icon(&setting_id, expected_revision.as_deref(), thumbnail_bytes, &app, state.inner())
}

#[tauri::command]
fn save_profile_icon_from_data_url(
	setting_id: String,
	image_data_url: String,
	crop: ProfileIconCropRequest,
	expected_revision: Option<String>,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<AvatarSetting, String> {
	let (_mime, encoded) =
		data_image_base64_parts(&image_data_url).ok_or_else(|| "profile icon image must be a data:image/* base64 URL".to_string())?;
	let bytes = BASE64_STANDARD
		.decode(encoded)
		.map_err(|e| format!("decode profile icon image: {e}"))?;
	let icon_bytes = encode_profile_icon_crop_webp(&bytes, crop)?;
	commit_profile_icon(&setting_id, expected_revision.as_deref(), icon_bytes, &app, state.inner())
}

#[derive(Default)]
struct VrmTechnicalSummary {
	vertex_count: u64,
	triangle_count: u64,
	bone_count: u64,
	texture_count: u64,
	texture_memory_bytes: u64,
	max_texture_size: Option<(u32, u32)>,
	morph_target_count: u64,
	expression_count: u64,
	perfect_sync_hits: usize,
}

fn vrm_metadata_technical_stats(
	vrm: &serde_json::Value,
	root: &serde_json::Value,
	source_bytes: &[u8],
	path: &Path,
	file_size: Option<u64>,
) -> Vec<VrmMetadataField> {
	let summary = vrm_metadata_technical_summary(vrm, root, source_bytes, path);
	let mut stats = Vec::new();
	if let Some(file_size) = file_size {
		stats.push(VrmMetadataField {
			label: "File size".to_string(),
			value: format_bytes(file_size),
		});
	}
	stats.extend([
		VrmMetadataField {
			label: "Vertices".to_string(),
			value: format_count(summary.vertex_count),
		},
		VrmMetadataField {
			label: "Triangles".to_string(),
			value: format_count(summary.triangle_count),
		},
		VrmMetadataField {
			label: "Bones".to_string(),
			value: format_count(summary.bone_count),
		},
		VrmMetadataField {
			label: "Textures".to_string(),
			value: match summary.max_texture_size {
				Some((width, height)) => format!("{} · max {}x{}", format_count(summary.texture_count), width, height),
				None => format_count(summary.texture_count),
			},
		},
		VrmMetadataField {
			label: "Texture RAM".to_string(),
			value: if summary.texture_memory_bytes > 0 {
				format!("{} RGBA", format_bytes(summary.texture_memory_bytes))
			} else {
				"unknown".to_string()
			},
		},
		VrmMetadataField {
			label: "Morph targets".to_string(),
			value: format_count(summary.morph_target_count),
		},
		VrmMetadataField {
			label: "Expressions".to_string(),
			value: format_count(summary.expression_count),
		},
		VrmMetadataField {
			label: "PerfectSync".to_string(),
			value: if summary.perfect_sync_hits >= 45 {
				format!("supported ({}/52)", summary.perfect_sync_hits)
			} else if summary.perfect_sync_hits > 0 {
				format!("partial ({}/52)", summary.perfect_sync_hits)
			} else {
				"not detected".to_string()
			},
		},
	]);
	stats
}

fn vrm_metadata_technical_summary(
	vrm: &serde_json::Value,
	root: &serde_json::Value,
	source_bytes: &[u8],
	path: &Path,
) -> VrmTechnicalSummary {
	let mut summary = VrmTechnicalSummary::default();
	let accessors = root.get("accessors").and_then(|value| value.as_array());
	if let Some(meshes) = root.get("meshes").and_then(|value| value.as_array()) {
		for mesh in meshes {
			let Some(primitives) = mesh.get("primitives").and_then(|value| value.as_array()) else {
				continue;
			};
			for primitive in primitives {
				let position_count = primitive
					.get("attributes")
					.and_then(|value| value.get("POSITION"))
					.and_then(|value| accessor_count(accessors, value));
				if let Some(count) = position_count {
					summary.vertex_count = summary.vertex_count.saturating_add(count);
				}
				let mode = primitive.get("mode").and_then(|value| value.as_u64()).unwrap_or(4);
				if mode == 4 {
					if let Some(index_count) = primitive.get("indices").and_then(|value| accessor_count(accessors, value)) {
						summary.triangle_count = summary.triangle_count.saturating_add(index_count / 3);
					} else if let Some(position_count) = position_count {
						summary.triangle_count = summary.triangle_count.saturating_add(position_count / 3);
					}
				}
				if let Some(targets) = primitive.get("targets").and_then(|value| value.as_array()) {
					summary.morph_target_count = summary.morph_target_count.saturating_add(targets.len() as u64);
				}
			}
		}
	}

	let mut joints = BTreeSet::new();
	if let Some(skins) = root.get("skins").and_then(|value| value.as_array()) {
		for skin in skins {
			if let Some(values) = skin.get("joints").and_then(|value| value.as_array()) {
				for joint in values.iter().filter_map(|value| value.as_u64()) {
					joints.insert(joint);
				}
			}
		}
	}
	summary.bone_count = joints.len() as u64;

	if let Some(images) = root.get("images").and_then(|value| value.as_array()) {
		summary.texture_count = images.len() as u64;
		for image in images {
			let Some(bytes) = gltf_image_bytes(image, root, source_bytes, path) else {
				continue;
			};
			let Some((width, height)) = image_dimensions(&bytes) else {
				continue;
			};
			summary.texture_memory_bytes = summary.texture_memory_bytes.saturating_add(width as u64 * height as u64 * 4);
			summary.max_texture_size = match summary.max_texture_size {
				Some((max_width, max_height)) if max_width as u64 * max_height as u64 >= width as u64 * height as u64 => {
					Some((max_width, max_height))
				}
				_ => Some((width, height)),
			};
		}
	}

	let (expression_names, expression_count) = vrm_expression_summary(vrm, root);
	summary.expression_count = expression_count;
	summary.perfect_sync_hits = perfect_sync_hit_count(&expression_names);
	summary
}

fn accessor_count(accessors: Option<&Vec<serde_json::Value>>, index: &serde_json::Value) -> Option<u64> {
	let index = index.as_u64()? as usize;
	accessors?.get(index)?.get("count")?.as_u64()
}

fn gltf_image_bytes(image: &serde_json::Value, root: &serde_json::Value, source_bytes: &[u8], path: &Path) -> Option<Vec<u8>> {
	if let Some(uri) = image.get("uri").and_then(|value| value.as_str()) {
		if let Some((_, encoded)) = uri.split_once(";base64,").filter(|(prefix, _)| prefix.starts_with("data:image/")) {
			return decode_limited_metadata_image_base64(encoded);
		}
		return read_limited_gltf_external_image(path, uri);
	}
	let buffer_view_index = image.get("bufferView").and_then(|value| value.as_u64())? as usize;
	let buffer_view = root.get("bufferViews")?.as_array()?.get(buffer_view_index)?;
	let offset = buffer_view.get("byteOffset").and_then(|value| value.as_u64()).unwrap_or(0) as usize;
	let length = buffer_view.get("byteLength").and_then(|value| value.as_u64())? as usize;
	if length as u64 > MAX_METADATA_IMAGE_BYTES {
		return None;
	}
	let glb = gltf::Glb::from_slice(source_bytes).ok()?;
	let bin = glb.bin?;
	let end = offset.checked_add(length)?;
	Some(bin.get(offset..end)?.to_vec())
}

fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
	if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
		return Some((
			u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?),
			u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?),
		));
	}
	jpeg_dimensions(bytes).or_else(|| webp_dimensions(bytes))
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
	if !bytes.starts_with(&[0xff, 0xd8]) {
		return None;
	}
	let mut offset = 2usize;
	while offset + 9 < bytes.len() {
		if bytes[offset] != 0xff {
			offset += 1;
			continue;
		}
		let marker = bytes[offset + 1];
		offset += 2;
		if marker == 0xd9 || marker == 0xda {
			break;
		}
		let length = u16::from_be_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?) as usize;
		if length < 2 || offset + length > bytes.len() {
			return None;
		}
		if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) && length >= 7 {
			let height = u16::from_be_bytes(bytes.get(offset + 3..offset + 5)?.try_into().ok()?) as u32;
			let width = u16::from_be_bytes(bytes.get(offset + 5..offset + 7)?.try_into().ok()?) as u32;
			return Some((width, height));
		}
		offset += length;
	}
	None
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
	if bytes.len() < 30 || !bytes.starts_with(b"RIFF") || bytes.get(8..12)? != b"WEBP" {
		return None;
	}
	match bytes.get(12..16)? {
		b"VP8X" => Some((
			1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]),
			1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]),
		)),
		b"VP8L" if bytes.len() >= 25 => {
			let b0 = bytes[21] as u32;
			let b1 = bytes[22] as u32;
			let b2 = bytes[23] as u32;
			let b3 = bytes[24] as u32;
			Some((
				((b1 & 0x3f) << 8 | b0) + 1,
				(((b3 & 0x0f) << 10) | (b2 << 2) | ((b1 & 0xc0) >> 6)) + 1,
			))
		}
		b"VP8 " if bytes.len() >= 30 => Some((
			u16::from_le_bytes(bytes.get(26..28)?.try_into().ok()?) as u32 & 0x3fff,
			u16::from_le_bytes(bytes.get(28..30)?.try_into().ok()?) as u32 & 0x3fff,
		)),
		_ => None,
	}
}

fn vrm_expression_summary(vrm: &serde_json::Value, root: &serde_json::Value) -> (BTreeSet<String>, u64) {
	let mut names = BTreeSet::new();
	let mut count = 0u64;
	if let Some(groups) = vrm
		.get("blendShapeMaster")
		.and_then(|value| value.get("blendShapeGroups"))
		.and_then(|value| value.as_array())
		.or_else(|| vrm.get("blendShapeGroups").and_then(|value| value.as_array()))
	{
		count = count.saturating_add(groups.len() as u64);
		for group in groups {
			for key in ["name", "presetName"] {
				if let Some(name) = group.get(key).and_then(|value| value.as_str()) {
					names.extend(normalized_expression_name_variants(name));
				}
			}
		}
	}
	if let Some(expressions) = vrm.get("expressions").and_then(|value| value.as_object()) {
		for bucket in ["preset", "custom"] {
			if let Some(values) = expressions.get(bucket).and_then(|value| value.as_object()) {
				count = count.saturating_add(values.len() as u64);
				for name in values.keys() {
					names.extend(normalized_expression_name_variants(name));
				}
			}
		}
	}
	if let Some(meshes) = root.get("meshes").and_then(|value| value.as_array()) {
		for mesh in meshes {
			if let Some(target_names) = mesh
				.get("extras")
				.and_then(|value| value.get("targetNames"))
				.and_then(|value| value.as_array())
			{
				if count == 0 {
					count = count.saturating_add(target_names.len() as u64);
				}
				names.extend(
					target_names
						.iter()
						.filter_map(|value| value.as_str())
						.flat_map(normalized_expression_name_variants),
				);
			}
		}
	}
	names.retain(|name| !name.is_empty() && name != "unknown");
	(names, count)
}

fn normalize_expression_name(name: &str) -> String {
	name.chars()
		.filter(|c| c.is_ascii_alphanumeric())
		.flat_map(|c| c.to_lowercase())
		.collect()
}

fn normalized_expression_name_variants(name: &str) -> Vec<String> {
	let normalized = normalize_expression_name(name);
	let mut variants = vec![normalized.clone()];
	if let Some(stem) = normalized.strip_suffix('l').filter(|stem| !stem.ends_with("left")) {
		variants.push(format!("{stem}left"));
	}
	if let Some(stem) = normalized.strip_suffix('r').filter(|stem| !stem.ends_with("right")) {
		variants.push(format!("{stem}right"));
	}
	variants
}

fn perfect_sync_hit_count(names: &BTreeSet<String>) -> usize {
	const ARKIT_52: [&str; 52] = [
		"browdownleft",
		"browdownright",
		"browinnerup",
		"browouterupleft",
		"browouterupright",
		"cheekpuff",
		"cheeksquintleft",
		"cheeksquintright",
		"eyeblinkleft",
		"eyeblinkright",
		"eyelookdownleft",
		"eyelookdownright",
		"eyelookinleft",
		"eyelookinright",
		"eyelookoutleft",
		"eyelookoutright",
		"eyelookupleft",
		"eyelookupright",
		"eyesquintleft",
		"eyesquintright",
		"eyewideleft",
		"eyewideright",
		"jawforward",
		"jawleft",
		"jawopen",
		"jawright",
		"mouthclose",
		"mouthdimpleleft",
		"mouthdimpleright",
		"mouthfrownleft",
		"mouthfrownright",
		"mouthfunnel",
		"mouthleft",
		"mouthlowerdownleft",
		"mouthlowerdownright",
		"mouthpressleft",
		"mouthpressright",
		"mouthpucker",
		"mouthright",
		"mouthrolllower",
		"mouthrollupper",
		"mouthshruglower",
		"mouthshrugupper",
		"mouthsmileleft",
		"mouthsmileright",
		"mouthstretchleft",
		"mouthstretchright",
		"mouthupperupleft",
		"mouthupperupright",
		"nosesneerleft",
		"nosesneerright",
		"tongueout",
	];
	ARKIT_52.iter().filter(|name| names.contains(**name)).count()
}

fn format_count(value: u64) -> String {
	let text = value.to_string();
	let mut out = String::with_capacity(text.len() + text.len() / 3);
	for (i, ch) in text.chars().rev().enumerate() {
		if i > 0 && i % 3 == 0 {
			out.push(',');
		}
		out.push(ch);
	}
	out.chars().rev().collect()
}

fn format_bytes(value: u64) -> String {
	const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
	let mut scaled = value as f64;
	let mut unit = 0usize;
	while scaled >= 1024.0 && unit + 1 < UNITS.len() {
		scaled /= 1024.0;
		unit += 1;
	}
	if unit == 0 {
		format!("{value} {}", UNITS[unit])
	} else if scaled >= 10.0 {
		format!("{scaled:.1} {}", UNITS[unit])
	} else {
		format!("{scaled:.2} {}", UNITS[unit])
	}
}

fn vrm_metadata_permissions(meta: &serde_json::Value) -> Vec<VrmMetadataField> {
	[
		("Allowed user", &["allowedUserName", "avatarPermission"][..]),
		("Credit notation", &["creditNotation"]),
		("Redistribution", &["allowRedistribution"]),
		("Modification", &["modification"]),
		("Violent usage", &["violentUssageName", "allowExcessivelyViolentUsage"]),
		("Sexual usage", &["sexualUssageName", "allowExcessivelySexualUsage"]),
		("Commercial usage", &["commercialUssageName", "commercialUsage"]),
		("Political / religious usage", &["allowPoliticalOrReligiousUsage"]),
		("Antisocial / hate usage", &["allowAntisocialOrHateUsage"]),
	]
	.into_iter()
	.filter_map(|(label, keys)| {
		first_meta_string(meta, keys).map(|value| VrmMetadataField {
			label: label.to_string(),
			value,
		})
	})
	.collect()
}

#[tauri::command]
fn update_avatar_setting_path(
	setting_id: String,
	field: String,
	path: String,
	expected_revision: Option<String>,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<AvatarSetting, String> {
	let setting = {
		let _guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		update_avatar_setting_manifest(&setting_id, expected_revision.as_deref(), |setting, manifest| {
			let manifest_path = editable_avatar_setting_path(setting)?;
			apply_legacy_avatar_setting_path(manifest, &manifest_path, &field, &path)
		})?
	};
	refresh_tray_menu(&app)?;
	Ok(setting)
}

// Preserve the legacy path command's empty-string behavior for older callers.
fn apply_legacy_avatar_setting_path(manifest: &mut toml::Value, manifest_path: &Path, field: &str, path: &str) -> Result<(), String> {
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	match field {
		"avatar_path" => {
			table.insert(
				"avatar_path".to_string(),
				toml::Value::String(avatar_path_for_manifest_value(path, manifest_path)),
			);
		}
		"icon_path" => {
			let window = table
				.entry("window")
				.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
				.as_table_mut()
				.ok_or_else(|| "window must be a table".to_string())?;
			window.insert("icon_path".to_string(), toml::Value::String(path.to_owned()));
		}
		_ => return Err(format!("unsupported path field: {field}")),
	}
	Ok(())
}

#[tauri::command]
fn update_avatar_setting_value(
	setting_id: String,
	field: String,
	value: serde_json::Value,
	expected_revision: Option<String>,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<AvatarSetting, String> {
	let setting = {
		let _guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		update_avatar_setting_manifest(&setting_id, expected_revision.as_deref(), |setting, manifest| {
			apply_avatar_setting_value(manifest, setting, &field, value)
		})?
	};
	if avatar_setting_change_needs_tray_refresh(&field) {
		refresh_tray_menu(&app)?;
	}
	apply_avatar_setting_runtime_side_effects(&setting, &[field.as_str()], state.inner());
	Ok(setting)
}

#[tauri::command]
fn update_avatar_setting_values(
	setting_id: String,
	updates: Vec<AvatarSettingValueUpdate>,
	expected_revision: Option<String>,
	app: tauri::AppHandle,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<AvatarSetting, String> {
	if updates.is_empty() {
		return Err("updates must not be empty".to_string());
	}
	let setting = {
		let _guard = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		update_avatar_setting_manifest(&setting_id, expected_revision.as_deref(), |setting, manifest| {
			for update in &updates {
				apply_avatar_setting_value(manifest, setting, &update.field, update.value.clone())?;
			}
			Ok(())
		})?
	};
	let fields: Vec<&str> = updates.iter().map(|update| update.field.as_str()).collect();
	if fields.iter().any(|field| avatar_setting_change_needs_tray_refresh(field)) {
		refresh_tray_menu(&app)?;
	}
	apply_avatar_setting_runtime_side_effects(&setting, &fields, state.inner());
	Ok(setting)
}

fn update_avatar_setting_manifest(
	setting_id: &str,
	expected_revision: Option<&str>,
	apply: impl FnOnce(&AvatarSetting, &mut toml::Value) -> Result<(), String>,
) -> Result<AvatarSetting, String> {
	let _transaction = lock_user_profile_store()?;
	let setting = resolve_avatar_setting(setting_id)?;
	let manifest_path = editable_avatar_setting_path_in(&setting, &user_profiles_dir(), expected_revision)?;
	let setting = update_avatar_setting_contents_locked(&manifest_path, &setting, expected_revision, apply)?;
	let manifest_path = rename_avatar_setting_file_if_needed(&manifest_path, &setting)?;
	if manifest_path == Path::new(&setting.manifest_path) {
		Ok(setting)
	} else {
		read_avatar_setting(&manifest_path, ProfileStorage::User)
	}
}

// Caller holds the directory transaction lock through any subsequent rename.
fn update_avatar_setting_contents_locked(
	manifest_path: &Path,
	setting: &AvatarSetting,
	expected_revision: Option<&str>,
	apply: impl FnOnce(&AvatarSetting, &mut toml::Value) -> Result<(), String>,
) -> Result<AvatarSetting, String> {
	let text = fs::read_to_string(manifest_path).map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
	profile_write::check_revision(text.as_bytes(), expected_revision)?;
	let mut manifest = parse_manifest_value(&text, manifest_path)?;
	migrate_avatar_manifest_to_v2(&mut manifest)?;
	apply(setting, &mut manifest)?;
	ensure_avatar_profile_metadata(&mut manifest, manifest_path, None)?;
	write_manifest_value(manifest_path, &manifest)?;
	read_avatar_setting(manifest_path, ProfileStorage::User)
}

fn avatar_setting_change_needs_tray_refresh(field: &str) -> bool {
	matches!(field, "profile.display_name" | "profile.group")
}

type RuntimeSideEffectApply = fn(&AvatarSetting, &Mutex<SupervisorState>) -> Result<usize, String>;

fn apply_avatar_setting_runtime_side_effects(setting: &AvatarSetting, fields: &[&str], state: &Mutex<SupervisorState>) {
	const RUNTIME_SIDE_EFFECTS: &[(&str, &str, RuntimeSideEffectApply)] = &[
		(
			"effects.avatar.outline.",
			"apply avatar outline to running renderers",
			apply_avatar_outline_to_matching_renderers,
		),
		(
			"environment.color.",
			"apply environment color to running renderers",
			apply_environment_color_to_matching_renderers,
		),
		(
			"environment.lighting.",
			"apply lighting to running renderers",
			apply_lighting_to_matching_renderers,
		),
		(
			"effects.post.bloom.",
			"apply bloom to running renderers",
			apply_bloom_to_matching_renderers,
		),
		(
			"effects.post.ssao.",
			"apply ssao to running renderers",
			apply_ssao_to_matching_renderers,
		),
		(
			"effects.avatar.contact_shadow.",
			"apply contact shadow to running renderers",
			apply_contact_shadow_to_matching_renderers,
		),
		(
			"animator.",
			"apply UNAnimator profile to running renderers",
			apply_animator_profile_to_matching_renderers,
		),
		(
			"wardrobe.bindings",
			"apply input bindings to running renderers",
			apply_input_bindings_to_matching_renderers,
		),
		(
			"wardrobe.transition.",
			"apply wardrobe transition settings to running renderers",
			apply_wardrobe_transition_to_matching_renderers,
		),
		(
			"physics.dynamics.",
			"apply UNPhysics dynamics to running renderers",
			apply_dynamics_to_matching_renderers,
		),
		(
			"physics.bone_colliders.",
			"apply UNPhysics dynamics to running renderers",
			apply_dynamics_to_matching_renderers,
		),
		(
			"dynamics_enabled",
			"apply UNPhysics dynamics to running renderers",
			apply_dynamics_to_matching_renderers,
		),
		(
			"spring_bones",
			"apply UNPhysics dynamics to running renderers",
			apply_dynamics_to_matching_renderers,
		),
		(
			"output.spout2.",
			"apply Spout2 output settings to running renderers",
			apply_spout_output_to_matching_renderers,
		),
		(
			"runtime.target_fps",
			"apply target FPS to running renderers",
			apply_target_fps_to_matching_renderers,
		),
	];

	for (prefix, label, apply) in RUNTIME_SIDE_EFFECTS {
		if fields.iter().any(|field| field.starts_with(prefix)) {
			if let Err(error) = apply(setting, state) {
				eprintln!("un-avatar-supervisor: {label}: {error}");
			}
		}
	}
}

fn apply_avatar_setting_value(
	manifest: &mut toml::Value,
	setting: &AvatarSetting,
	field: &str,
	value: serde_json::Value,
) -> Result<(), String> {
	match avatar_setting_field_domain(field).ok_or_else(|| format!("unsupported setting field: {field}"))? {
		AvatarSettingFieldDomain::AvatarPath => {
			let path = json_string(&value, field)?;
			set_optional_root_string(
				manifest,
				"avatar_path",
				avatar_path_for_manifest_value(&path, Path::new(&setting.manifest_path)),
			)?;
		}
		AvatarSettingFieldDomain::WardrobeSet => {
			apply_wardrobe_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::IconPath => {
			let path = json_string(&value, field)?;
			set_optional_nested_string(manifest, &["window", "icon_path"], path)?;
		}
		AvatarSettingFieldDomain::Profile => {
			apply_profile_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::Motion => {
			apply_motion_setting_value(manifest, setting, field, value)?;
		}
		AvatarSettingFieldDomain::AudioLink => {
			apply_audio_link_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::RenderQuality => {
			apply_render_quality_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::Runtime => {
			apply_runtime_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::ContactShadow => {
			apply_contact_shadow_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::AvatarEffect => {
			apply_avatar_effect_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::Environment => {
			apply_environment_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::PostEffect => {
			apply_post_effect_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::Physics => {
			apply_physics_setting_value(manifest, setting, field, value)?;
		}
		AvatarSettingFieldDomain::Window => {
			apply_window_setting_value(manifest, setting, field, value)?;
		}
		AvatarSettingFieldDomain::Debug => {
			apply_debug_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::Camera => {
			apply_camera_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::Output => {
			apply_output_setting_value(manifest, field, value)?;
		}
		AvatarSettingFieldDomain::Animator => {
			apply_animator_setting_value(manifest, field, value)?;
		}
	}
	Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AvatarSettingFieldDomain {
	AvatarPath,
	WardrobeSet,
	IconPath,
	Profile,
	Motion,
	AudioLink,
	RenderQuality,
	Runtime,
	ContactShadow,
	AvatarEffect,
	Environment,
	PostEffect,
	Physics,
	Window,
	Debug,
	Camera,
	Output,
	Animator,
}

fn avatar_setting_field_domain(field: &str) -> Option<AvatarSettingFieldDomain> {
	match field {
		"avatar_path" => Some(AvatarSettingFieldDomain::AvatarPath),
		"wardrobe_set" => Some(AvatarSettingFieldDomain::WardrobeSet),
		_ if field.starts_with("wardrobe.") => Some(AvatarSettingFieldDomain::WardrobeSet),
		"icon_path" => Some(AvatarSettingFieldDomain::IconPath),
		"dynamics_enabled" | "spring_bones" => Some(AvatarSettingFieldDomain::Physics),
		_ if field.starts_with("profile.") => Some(AvatarSettingFieldDomain::Profile),
		_ if field.starts_with("motion.") || field.starts_with("arm_pose.") || field.starts_with("lip_sync.") => {
			Some(AvatarSettingFieldDomain::Motion)
		}
		_ if field.starts_with("audio_link.") => Some(AvatarSettingFieldDomain::AudioLink),
		_ if field.starts_with("render_quality.") => Some(AvatarSettingFieldDomain::RenderQuality),
		_ if field.starts_with("runtime.") => Some(AvatarSettingFieldDomain::Runtime),
		_ if field.starts_with("effects.avatar.contact_shadow.") => Some(AvatarSettingFieldDomain::ContactShadow),
		_ if field.starts_with("effects.avatar.") => Some(AvatarSettingFieldDomain::AvatarEffect),
		_ if field.starts_with("environment.") => Some(AvatarSettingFieldDomain::Environment),
		_ if field.starts_with("effects.post.") => Some(AvatarSettingFieldDomain::PostEffect),
		_ if field.starts_with("physics.") => Some(AvatarSettingFieldDomain::Physics),
		_ if field.starts_with("window.") => Some(AvatarSettingFieldDomain::Window),
		_ if field.starts_with("debug.") => Some(AvatarSettingFieldDomain::Debug),
		_ if field.starts_with("camera.") => Some(AvatarSettingFieldDomain::Camera),
		_ if field.starts_with("output.") => Some(AvatarSettingFieldDomain::Output),
		_ if field.starts_with("animator.") => Some(AvatarSettingFieldDomain::Animator),
		_ => None,
	}
}

fn apply_wardrobe_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"wardrobe_set" => set_optional_root_string(manifest, "wardrobe_set", json_string(&value, field)?.trim().to_string()),
		"wardrobe.transition.billboard_anchor" => {
			let anchor = json_string(&value, field)?.trim().to_ascii_lowercase();
			let anchor = match anchor.as_str() {
				"head" | "neck" | "spine" => anchor,
				_ => "neck".to_string(),
			};
			let root = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
			let wardrobe = root
				.entry("wardrobe".to_string())
				.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
				.as_table_mut()
				.ok_or_else(|| "wardrobe must be a table".to_string())?;
			let transition = wardrobe
				.entry("transition".to_string())
				.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
				.as_table_mut()
				.ok_or_else(|| "wardrobe.transition must be a table".to_string())?;
			transition.insert("billboard_anchor".to_string(), toml::Value::String(anchor));
			Ok(())
		}
		"wardrobe.transition.billboard_y_offset_mm" => {
			let offset = json_f32(&value, field)?.clamp(-1000.0, 1000.0);
			let root = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
			let wardrobe = root
				.entry("wardrobe".to_string())
				.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
				.as_table_mut()
				.ok_or_else(|| "wardrobe must be a table".to_string())?;
			let transition = wardrobe
				.entry("transition".to_string())
				.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
				.as_table_mut()
				.ok_or_else(|| "wardrobe.transition must be a table".to_string())?;
			transition.insert("billboard_y_offset_mm".to_string(), toml::Value::Float(f64::from(offset)));
			Ok(())
		}
		"wardrobe.shortcuts" => {
			let shortcuts: Vec<WardrobeShortcutSetting> =
				serde_json::from_value(value).map_err(|e| format!("wardrobe.shortcuts must be a shortcut array: {e}"))?;
			let mut out = Vec::new();
			for shortcut in shortcuts {
				let set_id = shortcut.set_id.trim();
				let shortcut_value = shortcut.shortcut.trim();
				if shortcut_value.is_empty() {
					continue;
				}
				if out.iter().any(|existing: &toml::Value| {
					existing
						.as_table()
						.and_then(|table| table.get("set_id"))
						.and_then(toml::Value::as_str)
						== Some(set_id)
				}) {
					continue;
				}
				let mut table = toml::map::Map::new();
				table.insert("set_id".to_string(), toml::Value::String(set_id.to_string()));
				table.insert("shortcut".to_string(), toml::Value::String(shortcut_value.to_string()));
				out.push(toml::Value::Table(table));
			}
			let root = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
			if out.is_empty() {
				if let Some(wardrobe) = root.get_mut("wardrobe").and_then(toml::Value::as_table_mut) {
					wardrobe.remove("shortcuts");
					if wardrobe.is_empty() {
						root.remove("wardrobe");
					}
				}
			} else {
				let wardrobe = root
					.entry("wardrobe".to_string())
					.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
					.as_table_mut()
					.ok_or_else(|| "wardrobe must be a table".to_string())?;
				wardrobe.insert("shortcuts".to_string(), toml::Value::Array(out));
			}
			Ok(())
		}
		"wardrobe.bindings" => {
			let bindings: Vec<WardrobeBindingSetting> =
				serde_json::from_value(value).map_err(|e| format!("wardrobe.bindings must be a binding array: {e}"))?;
			let mut out = Vec::new();
			for binding in bindings {
				let set_id = binding.set_id.trim();
				let kind = normalize_wardrobe_binding_kind(&binding.kind);
				let mut table = toml::map::Map::new();
				table.insert("set_id".to_string(), toml::Value::String(set_id.to_string()));
				table.insert("kind".to_string(), toml::Value::String(kind.clone()));
				if kind == "keyboard" {
					let binding_value = binding.binding.as_deref().unwrap_or("").trim();
					if binding_value.is_empty() {
						continue;
					}
					table.insert("binding".to_string(), toml::Value::String(binding_value.to_string()));
				} else if kind == "midi_note" {
					let channel = binding.channel.filter(|channel| (1..=16).contains(channel));
					let note = binding.note.filter(|note| *note <= 127);
					let (Some(channel), Some(note)) = (channel, note) else {
						continue;
					};
					if let Some(device) = binding.device.as_deref().map(str::trim).filter(|device| !device.is_empty()) {
						table.insert("device".to_string(), toml::Value::String(device.to_string()));
					}
					table.insert("channel".to_string(), toml::Value::Integer(i64::from(channel)));
					table.insert("note".to_string(), toml::Value::Integer(i64::from(note)));
				}
				out.push(toml::Value::Table(table));
			}
			let root = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
			if out.is_empty() {
				if let Some(wardrobe) = root.get_mut("wardrobe").and_then(toml::Value::as_table_mut) {
					wardrobe.remove("bindings");
					if wardrobe.is_empty() {
						root.remove("wardrobe");
					}
				}
			} else {
				let wardrobe = root
					.entry("wardrobe".to_string())
					.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
					.as_table_mut()
					.ok_or_else(|| "wardrobe must be a table".to_string())?;
				wardrobe.remove("shortcuts");
				wardrobe.insert("bindings".to_string(), toml::Value::Array(out));
			}
			Ok(())
		}
		_ => Err(format!("unsupported wardrobe setting field: {field}")),
	}
}

fn apply_animator_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"animator.actions" => {
			let actions: Vec<AnimatorActionSetting> =
				serde_json::from_value(value).map_err(|e| format!("animator.actions must be an action array: {e}"))?;
			let mut out = Vec::new();
			for action in actions {
				let id = action.id.trim();
				let mode = normalize_animator_action_mode(&action.mode);
				if id.is_empty() || !animator_action_mode_is_enabled(&mode) {
					continue;
				}
				if out.iter().any(|existing: &toml::Value| {
					existing.as_table().and_then(|table| table.get("id")).and_then(toml::Value::as_str) == Some(id)
				}) {
					continue;
				}
				let mut table = toml::map::Map::new();
				table.insert("id".to_string(), toml::Value::String(id.to_string()));
				table.insert("mode".to_string(), toml::Value::String(mode));
				if let Some(value) = action.value.filter(|value| value.is_finite()) {
					table.insert("value".to_string(), toml::Value::Float(value));
				}
				if let Some(curve) = normalize_animator_transition_curve_opt(action.transition_curve.as_deref()) {
					let duration_ms = action.transition_ms.unwrap_or(0).min(3000);
					if duration_ms > 0 {
						table.insert("transition_curve".to_string(), toml::Value::String(curve));
						table.insert("transition_ms".to_string(), toml::Value::Integer(i64::from(duration_ms)));
					}
				}
				out.push(toml::Value::Table(table));
			}
			let root = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
			if out.is_empty() {
				if let Some(animator) = root.get_mut("animator").and_then(toml::Value::as_table_mut) {
					animator.remove("actions");
					animator.remove("action_ids");
					if animator.is_empty() {
						root.remove("animator");
					}
				}
			} else {
				let animator = root
					.entry("animator".to_string())
					.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
					.as_table_mut()
					.ok_or_else(|| "animator must be a table".to_string())?;
				animator.remove("action_ids");
				animator.insert("actions".to_string(), toml::Value::Array(out));
			}
			Ok(())
		}
		"animator.bindings" => {
			let bindings: Vec<AnimatorBindingSetting> =
				serde_json::from_value(value).map_err(|e| format!("animator.bindings must be a binding array: {e}"))?;
			let mut out = Vec::new();
			for binding in bindings {
				let action_id = binding.action_id.trim();
				let kind = normalize_wardrobe_binding_kind(&binding.kind);
				if action_id.is_empty() {
					continue;
				}
				let mut table = toml::map::Map::new();
				table.insert("action_id".to_string(), toml::Value::String(action_id.to_string()));
				table.insert("kind".to_string(), toml::Value::String(kind.clone()));
				if kind == "keyboard" {
					let binding_value = binding.binding.as_deref().unwrap_or("").trim();
					if binding_value.is_empty() {
						continue;
					}
					table.insert("binding".to_string(), toml::Value::String(binding_value.to_string()));
				} else if kind == "midi_note" {
					let channel = binding.channel.filter(|channel| (1..=16).contains(channel));
					let note = binding.note.filter(|note| *note <= 127);
					let (Some(channel), Some(note)) = (channel, note) else {
						continue;
					};
					if let Some(device) = binding.device.as_deref().map(str::trim).filter(|device| !device.is_empty()) {
						table.insert("device".to_string(), toml::Value::String(device.to_string()));
					}
					table.insert("channel".to_string(), toml::Value::Integer(i64::from(channel)));
					table.insert("note".to_string(), toml::Value::Integer(i64::from(note)));
				}
				out.push(toml::Value::Table(table));
			}
			let root = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
			if out.is_empty() {
				if let Some(animator) = root.get_mut("animator").and_then(toml::Value::as_table_mut) {
					animator.remove("bindings");
					if animator.is_empty() {
						root.remove("animator");
					}
				}
			} else {
				let animator = root
					.entry("animator".to_string())
					.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
					.as_table_mut()
					.ok_or_else(|| "animator must be a table".to_string())?;
				animator.insert("bindings".to_string(), toml::Value::Array(out));
			}
			Ok(())
		}
		_ => Err(format!("unsupported animator setting field: {field}")),
	}
}

fn apply_environment_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"environment.color.exposure" => set_nested_ranged_float(
			manifest,
			&["environment", "color", "exposure"],
			&value,
			field,
			-4.0..=4.0,
			"[-4.0, 4.0]",
		),
		"environment.color.contrast" => set_nested_ranged_float(
			manifest,
			&["environment", "color", "contrast"],
			&value,
			field,
			0.0..=4.0,
			"[0.0, 4.0]",
		),
		"environment.color.saturation" => set_nested_ranged_float(
			manifest,
			&["environment", "color", "saturation"],
			&value,
			field,
			0.0..=4.0,
			"[0.0, 4.0]",
		),
		"environment.color.look" => {
			let look = validate_color_look(&json_string(&value, field)?)?;
			set_nested_string(manifest, &["environment", "color", "look"], look)
		}
		"environment.color.intensity" => set_nested_ranged_float(
			manifest,
			&["environment", "color", "intensity"],
			&value,
			field,
			0.0..=1.0,
			"[0.0, 1.0]",
		),
		"environment.color.temperature" => set_nested_ranged_float(
			manifest,
			&["environment", "color", "temperature"],
			&value,
			field,
			-1.0..=1.0,
			"[-1.0, 1.0]",
		),
		"environment.color.tint" => set_nested_ranged_float(
			manifest,
			&["environment", "color", "tint"],
			&value,
			field,
			-1.0..=1.0,
			"[-1.0, 1.0]",
		),
		"environment.lighting.environment.enabled" => {
			set_nested_json_bool(manifest, &["environment", "lighting", "environment", "enabled"], &value, field)
		}
		"environment.lighting.environment.color" => set_nested_rgb_array(
			manifest,
			&["environment", "lighting", "environment", "color"],
			json_rgb(&value, field)?,
		),
		"environment.lighting.environment.intensity" => set_nested_ranged_float(
			manifest,
			&["environment", "lighting", "environment", "intensity"],
			&value,
			field,
			0.0..=2.0,
			"[0.0, 2.0]",
		),
		"environment.lighting.directional.enabled" => {
			set_nested_json_bool(manifest, &["environment", "lighting", "directional", "enabled"], &value, field)
		}
		"environment.lighting.directional.color" => set_nested_rgb_array(
			manifest,
			&["environment", "lighting", "directional", "color"],
			json_rgb(&value, field)?,
		),
		"environment.lighting.directional.intensity" => set_nested_ranged_float(
			manifest,
			&["environment", "lighting", "directional", "intensity"],
			&value,
			field,
			0.0..=4.0,
			"[0.0, 4.0]",
		),
		"environment.lighting.directional.azimuth_deg" => set_nested_ranged_float(
			manifest,
			&["environment", "lighting", "directional", "azimuth_deg"],
			&value,
			field,
			-360.0..=360.0,
			"[-360.0, 360.0]",
		),
		"environment.lighting.directional.elevation_deg" => set_nested_ranged_float(
			manifest,
			&["environment", "lighting", "directional", "elevation_deg"],
			&value,
			field,
			-89.0..=89.0,
			"[-89.0, 89.0]",
		),
		"environment.lighting.directional.follow_camera_yaw" => set_nested_json_bool(
			manifest,
			&["environment", "lighting", "directional", "follow_camera_yaw"],
			&value,
			field,
		),
		"environment.lighting.directional.follow_camera_pitch" => set_nested_json_bool(
			manifest,
			&["environment", "lighting", "directional", "follow_camera_pitch"],
			&value,
			field,
		),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_audio_link_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"audio_link.source" => {
			let source = match json_string(&value, field)?.trim().to_ascii_lowercase().as_str() {
				"none" => "none".to_string(),
				"input_device" => "input_device".to_string(),
				other => return Err(format!("invalid {field}: {other}; expected none or input_device")),
			};
			set_nested_string(manifest, &["audio_link", "source"], source)
		}
		"audio_link.input_device_id" => {
			set_optional_nested_string(manifest, &["audio_link", "input_device_id"], json_string(&value, field)?)
		}
		"audio_link.input_device_name_hint" => {
			set_optional_nested_string(manifest, &["audio_link", "input_device_name_hint"], json_string(&value, field)?)
		}
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_avatar_effect_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"effects.avatar.outline.policy" => set_nested_string(
			manifest,
			&["effects", "avatar", "outline", "policy"],
			json_outline_policy(&value, field)?,
		),
		"effects.avatar.outline.type" => set_nested_string(
			manifest,
			&["effects", "avatar", "outline", "type"],
			json_outline_type(&value, field)?,
		),
		"effects.avatar.outline.width" => set_nested_ranged_float(
			manifest,
			&["effects", "avatar", "outline", "width"],
			&value,
			field,
			0.0..=0.05,
			"[0.0, 0.05] meters",
		),
		"effects.avatar.outline.color" => {
			set_nested_rgb_array(manifest, &["effects", "avatar", "outline", "color"], json_rgb(&value, field)?)
		}
		"effects.avatar.outline.lighting_mix" => set_nested_ranged_float(
			manifest,
			&["effects", "avatar", "outline", "lighting_mix"],
			&value,
			field,
			0.0..=1.0,
			"[0.0, 1.0]",
		),
		"effects.avatar.outline.roundness" => set_nested_ranged_float(
			manifest,
			&["effects", "avatar", "outline", "roundness"],
			&value,
			field,
			0.0..=1.0,
			"[0.0, 1.0]",
		),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_post_effect_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"effects.post.bloom.enabled" => set_nested_json_bool(manifest, &["effects", "post", "bloom", "enabled"], &value, field),
		"effects.post.bloom.strength" => set_nested_ranged_float(
			manifest,
			&["effects", "post", "bloom", "strength"],
			&value,
			field,
			0.0..=2.0,
			"[0.0, 2.0]",
		),
		"effects.post.bloom.threshold" => set_nested_ranged_float(
			manifest,
			&["effects", "post", "bloom", "threshold"],
			&value,
			field,
			0.0..=2.0,
			"[0.0, 2.0]",
		),
		"effects.post.bloom.radius" => set_nested_ranged_float(
			manifest,
			&["effects", "post", "bloom", "radius"],
			&value,
			field,
			0.0..=32.0,
			"[0.0, 32.0]",
		),
		"effects.post.bloom.quality" => {
			let quality = validate_bloom_quality(&json_string(&value, field)?)?;
			set_nested_string(manifest, &["effects", "post", "bloom", "quality"], quality)
		}
		"effects.post.ssao.enabled" => set_nested_json_bool(manifest, &["effects", "post", "ssao", "enabled"], &value, field),
		"effects.post.ssao.strength" => set_nested_ranged_float(
			manifest,
			&["effects", "post", "ssao", "strength"],
			&value,
			field,
			0.0..=1.0,
			"[0.0, 1.0]",
		),
		"effects.post.ssao.radius" => set_nested_ranged_float(
			manifest,
			&["effects", "post", "ssao", "radius"],
			&value,
			field,
			1.0..=24.0,
			"[1.0, 24.0]",
		),
		"effects.post.ssao.bias" => set_nested_ranged_float(
			manifest,
			&["effects", "post", "ssao", "bias"],
			&value,
			field,
			0.0..=0.02,
			"[0.0, 0.02]",
		),
		"effects.post.ssao.range" => set_nested_ranged_float(
			manifest,
			&["effects", "post", "ssao", "range"],
			&value,
			field,
			0.001..=0.2,
			"[0.001, 0.2]",
		),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_contact_shadow_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"effects.avatar.contact_shadow.enabled" => {
			set_nested_json_bool(manifest, &["effects", "avatar", "contact_shadow", "enabled"], &value, field)
		}
		"effects.avatar.contact_shadow.strength" => set_nested_ranged_float(
			manifest,
			&["effects", "avatar", "contact_shadow", "strength"],
			&value,
			field,
			0.0..=1.0,
			"[0.0, 1.0]",
		),
		"effects.avatar.contact_shadow.radius" => set_nested_ranged_float(
			manifest,
			&["effects", "avatar", "contact_shadow", "radius"],
			&value,
			field,
			0.05..=3.0,
			"[0.05, 3.0]",
		),
		"effects.avatar.contact_shadow.softness" => set_nested_ranged_float(
			manifest,
			&["effects", "avatar", "contact_shadow", "softness"],
			&value,
			field,
			0.1..=8.0,
			"[0.1, 8.0]",
		),
		"effects.avatar.contact_shadow.height" => set_nested_ranged_float(
			manifest,
			&["effects", "avatar", "contact_shadow", "height"],
			&value,
			field,
			-1.0..=1.0,
			"[-1.0, 1.0]",
		),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_camera_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"camera.locked" => set_nested_json_bool(manifest, &["camera", "locked"], &value, field),
		"camera.target_x" => update_camera_target_axis(manifest, 0, json_f32(&value, field)?),
		"camera.target_y" => update_camera_target_axis(manifest, 1, json_f32(&value, field)?),
		"camera.target_z" => update_camera_target_axis(manifest, 2, json_f32(&value, field)?),
		"camera.longitude_deg" => set_nested_float(manifest, &["camera", "longitude_deg"], json_f32(&value, field)?),
		"camera.latitude_deg" => set_nested_ranged_float(manifest, &["camera", "latitude_deg"], &value, field, -89.0..=89.0, "[-89, 89]"),
		"camera.radius" => set_nested_ranged_float(manifest, &["camera", "radius"], &value, field, 0.05..=200.0, "[0.05, 200.0]"),
		"camera.diagonal_fov_deg" => set_nested_ranged_float(
			manifest,
			&["camera", "diagonal_fov_deg"],
			&value,
			field,
			1.0..=160.0,
			"[1.0, 160.0]",
		),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_output_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"output.spout2.enabled" => set_nested_json_bool(manifest, &["output", "spout2", "enabled"], &value, field),
		"output.spout2.name" => set_nested_json_string(manifest, &["output", "spout2", "name"], &value, field),
		"output.spout2.width" => set_nested_integer(manifest, &["output", "spout2", "width"], i64::from(json_u32(&value, field)?)),
		"output.spout2.height" => set_nested_integer(manifest, &["output", "spout2", "height"], i64::from(json_u32(&value, field)?)),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_window_setting_value(
	manifest: &mut toml::Value,
	setting: &AvatarSetting,
	field: &str,
	value: serde_json::Value,
) -> Result<(), String> {
	match field {
		"window.background_color" => {
			let color = json_rgb(&value, field)?;
			set_root_rgb_array(manifest, "background_color", color)
		}
		"window.decorations" => {
			let decorations = json_bool(&value, field)?;
			remove_root_key(manifest, "decorations")?;
			set_nested_bool(manifest, &["window", "decorations"], decorations)
		}
		"window.transparent" => {
			let transparent = json_bool(&value, field)?;
			remove_root_key(manifest, "transparent")?;
			set_nested_bool(manifest, &["window", "transparent"], transparent)?;
			if !transparent {
				remove_root_key(manifest, "input_passthrough")?;
				set_nested_bool(manifest, &["window", "input_passthrough"], false)?;
			}
			Ok(())
		}
		"window.input_passthrough" => {
			let input_passthrough = json_bool(&value, field)?;
			let transparent = manifest_window_bool(manifest, "transparent", setting.transparent);
			if input_passthrough && !transparent {
				return Err("Click-through requires Transparent to be enabled".to_string());
			}
			remove_root_key(manifest, "input_passthrough")?;
			set_nested_bool(manifest, &["window", "input_passthrough"], input_passthrough)
		}
		"window.always_on_top" => set_nested_json_bool(manifest, &["window", "always_on_top"], &value, field),
		"window.width" => {
			let width = i64::from(validate_window_dimension(Some(json_u32(&value, field)?), "width")?.unwrap());
			set_nested_integer(manifest, &["window", "width"], width)
		}
		"window.height" => {
			let height = i64::from(validate_window_dimension(Some(json_u32(&value, field)?), "height")?.unwrap());
			set_nested_integer(manifest, &["window", "height"], height)
		}
		"window.x" => match json_optional_i16_px(&value, field)? {
			Some(v) => set_nested_integer(manifest, &["window", "x"], v),
			None => remove_nested_key(manifest, &["window", "x"]),
		},
		"window.y" => match json_optional_i16_px(&value, field)? {
			Some(v) => set_nested_integer(manifest, &["window", "y"], v),
			None => remove_nested_key(manifest, &["window", "y"]),
		},
		"window.minimized" => set_nested_json_bool(manifest, &["window", "minimized"], &value, field),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn manifest_window_bool(manifest: &toml::Value, key: &str, fallback: bool) -> bool {
	manifest
		.get("window")
		.and_then(|window| window.get(key))
		.and_then(toml::Value::as_bool)
		.unwrap_or(fallback)
}

fn apply_debug_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	let key = match field {
		"debug.show_axes" => "show_axes",
		"debug.show_bone_colliders" => "show_bone_colliders",
		"debug.disable_mtoon_outlines" => "disable_mtoon_outlines",
		"debug.disable_rim_lighting" => "disable_rim_lighting",
		"debug.force_shading_shift_zero" => "force_shading_shift_zero",
		"debug.disable_matcap" => "disable_matcap",
		"debug.disable_emissive" => "disable_emissive",
		"debug.disable_shade_color" => "disable_shade_color",
		"debug.disable_normal_map" => "disable_normal_map",
		"debug.base_texture_only" => "base_texture_only",
		"debug.zero_morphs" => "zero_morphs",
		"debug.vertex_pick_diagnostics" => "vertex_pick_diagnostics",
		_ => return Err(format!("unsupported setting field: {field}")),
	};
	set_nested_json_bool(manifest, &["debug", key], &value, field)
}

fn apply_motion_setting_value(
	manifest: &mut toml::Value,
	setting: &AvatarSetting,
	field: &str,
	value: serde_json::Value,
) -> Result<(), String> {
	match field {
		"arm_pose.mode" => {
			let mode = json_string(&value, field)?;
			if !matches!(mode.as_str(), "off" | "desk" | "gamepad") {
				return Err(format!("unknown arm pose: {mode}"));
			}
			set_nested_string(manifest, &["arm_pose", "mode"], mode)
		}
		"arm_pose.height" | "arm_pose.depth" | "arm_pose.width" | "arm_pose.elbow" | "arm_pose.roll" | "arm_pose.pitch" => {
			set_nested_float(
				manifest,
				&["arm_pose", &field["arm_pose.".len()..]],
				json_f32(&value, field)?.clamp(-20., 20.),
			)
		}
		"lip_sync.enabled" => set_nested_json_bool(manifest, &["lip_sync", "enabled"], &value, field),
		"lip_sync.device" => set_optional_nested_string(manifest, &["lip_sync", "device"], json_string(&value, field)?),
		"lip_sync.gain" => set_nested_float(manifest, &["lip_sync", "gain"], json_f32(&value, field)?.clamp(0.1, 4.)),
		"motion.vmc_udp.enabled" => {
			let enabled = json_bool(&value, field)?;
			set_nested_bool(manifest, &["motion", "vmc_udp", "enabled"], enabled)?;
			if enabled && setting.vmc_address.is_none() {
				set_nested_string(manifest, &["motion", "vmc_udp", "address"], default_vmc_address())?;
				remove_nested_key(manifest, &["motion", "vmc_udp", "port"])?;
				remove_root_key(manifest, "vmc_port")?;
			}
			Ok(())
		}
		"motion.vmc_udp.address" => {
			set_nested_string(manifest, &["motion", "vmc_udp", "address"], json_socket_addr_string(&value, field)?)?;
			remove_nested_key(manifest, &["motion", "vmc_udp", "port"])?;
			remove_root_key(manifest, "vmc_port")
		}
		"motion.unmotion_zenoh.enabled" => set_nested_json_bool(manifest, &["motion", "unmotion_zenoh", "enabled"], &value, field),
		"motion.unmotion_zenoh.key" => set_nested_json_string(manifest, &["motion", "unmotion_zenoh", "key"], &value, field),
		"motion.unmotion_zenoh.connect" => {
			let connect = json_optional_zenoh_connect_address(&value, field)?;
			match connect {
				Some(connect) => set_nested_string(manifest, &["motion", "unmotion_zenoh", "connect"], connect),
				None => remove_nested_key(manifest, &["motion", "unmotion_zenoh", "connect"]),
			}
		}
		"motion.unmotion_zenoh.subscriptions" => apply_unmotion_zenoh_subscriptions_value(manifest, value),
		"motion.primary_source" => {
			let raw = json_string(&value, field)?;
			let normalized = match raw.trim().to_ascii_lowercase().as_str() {
				"vmc" => "vmc".to_string(),
				"unmotion_zenoh" => "unmotion_zenoh".to_string(),
				_ => return Err(format!("invalid {field}: {raw} (expected 'vmc' or 'unmotion_zenoh')")),
			};
			set_nested_string(manifest, &["motion", "primary_source"], normalized)
		}
		"motion.apply_vmc_root_translation" => set_nested_json_bool(manifest, &["motion", "apply_vmc_root_translation"], &value, field),
		"motion.look_at.enabled" => set_nested_json_bool(manifest, &["motion", "look_at", "enabled"], &value, field),
		"motion.look_at.clamp_deg" => {
			let clamp_deg = json_f32(&value, field)?.clamp(0.0, 90.0);
			set_nested_float(manifest, &["motion", "look_at", "clamp_deg"], clamp_deg)
		}
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_unmotion_zenoh_subscriptions_value(manifest: &mut toml::Value, value: serde_json::Value) -> Result<(), String> {
	let items = value
		.as_array()
		.ok_or_else(|| "motion.unmotion_zenoh.subscriptions must be an array".to_string())?;
	if items.is_empty() || items.len() > 16 {
		return Err("motion.unmotion_zenoh.subscriptions must contain 1 to 16 entries".to_string());
	}
	let mut subscriptions = Vec::with_capacity(items.len());
	for (index, item) in items.iter().enumerate() {
		let object = item
			.as_object()
			.ok_or_else(|| format!("motion.unmotion_zenoh.subscriptions[{index}] must be an object"))?;
		let id = object
			.get("id")
			.and_then(serde_json::Value::as_str)
			.map(str::trim)
			.filter(|id| !id.is_empty())
			.ok_or_else(|| format!("motion.unmotion_zenoh.subscriptions[{index}].id must not be empty"))?;
		let lan_enabled = object
			.get("lan_enabled")
			.or_else(|| object.get("lanEnabled"))
			.and_then(serde_json::Value::as_bool)
			.unwrap_or(false);
		let host = object
			.get("host")
			.and_then(serde_json::Value::as_str)
			.map(str::trim)
			.filter(|host| !host.is_empty());
		if let Some(host) = host {
			host.parse::<Ipv4Addr>()
				.map_err(|_| format!("motion.unmotion_zenoh.subscriptions[{index}].host must be an IPv4 address"))?;
		}
		let port = object
			.get("port")
			.and_then(serde_json::Value::as_u64)
			.map(u16::try_from)
			.transpose()
			.map_err(|_| format!("motion.unmotion_zenoh.subscriptions[{index}].port must be 1 to 65535"))?
			.unwrap_or(DEFAULT_UNMFZ_TCP_PORT);
		if port == 0 {
			return Err(format!("motion.unmotion_zenoh.subscriptions[{index}].port must be 1 to 65535"));
		}

		let mut table = toml::map::Map::new();
		table.insert("id".to_string(), toml::Value::String(id.to_string()));
		table.insert("lan_enabled".to_string(), toml::Value::Boolean(lan_enabled));
		if let Some(host) = host {
			table.insert("host".to_string(), toml::Value::String(host.to_string()));
		}
		table.insert("port".to_string(), toml::Value::Integer(i64::from(port)));
		subscriptions.push(toml::Value::Table(table));
	}

	set_nested_value(
		manifest,
		&["motion", "unmotion_zenoh", "subscriptions"],
		toml::Value::Array(subscriptions),
	)?;
	remove_nested_key(manifest, &["motion", "unmotion_zenoh", "key"])?;
	remove_nested_key(manifest, &["motion", "unmotion_zenoh", "connect"])
}

fn apply_physics_setting_value(
	manifest: &mut toml::Value,
	setting: &AvatarSetting,
	field: &str,
	value: serde_json::Value,
) -> Result<(), String> {
	match field {
		"dynamics_enabled" | "spring_bones" => set_nested_json_bool(manifest, &["physics", "dynamics", "enabled"], &value, field),
		"physics.contacts.parameter_emission" => {
			set_nested_json_bool(manifest, &["physics", "contacts", "parameter_emission"], &value, field)
		}
		"physics.dynamics.solver.simulation_hz" | "physics.spring_bone.simulation_hz" => {
			migrate_legacy_spring_bone_solver_to_v2(manifest)?;
			set_nested_ranged_float(
				manifest,
				&["physics", "dynamics", "solver", "simulation_hz"],
				&value,
				field,
				30.0..=240.0,
				"[30, 240]",
			)
		}
		"physics.dynamics.solver.substeps" | "physics.spring_bone.substeps" => {
			migrate_legacy_spring_bone_solver_to_v2(manifest)?;
			set_nested_ranged_u32(
				manifest,
				&["physics", "dynamics", "solver", "substeps"],
				&value,
				field,
				1..=8,
				"[1, 8]",
			)
		}
		"physics.dynamics.solver.match_overrides" => apply_dynamics_match_overrides_value(manifest, value),
		"physics.dynamics.solver.collider_augment_overrides" => apply_dynamics_collider_augment_overrides_value(manifest, value),
		"physics.dynamics.solver.group_overrides" => apply_dynamics_group_overrides_value(manifest, value),
		"physics.dynamics.solver.surface_constraints" => apply_dynamics_surface_constraints_value(manifest, value),
		field if field.starts_with("physics.dynamics.solver.surface_constraints.") => {
			apply_dynamics_surface_constraints_field_value(manifest, field, value)
		}
		"physics.dynamics.solver.mesh_cloth_assist" => apply_dynamics_mesh_cloth_assist_value(manifest, value),
		field if field.starts_with("physics.dynamics.solver.mesh_cloth_assist.") => {
			apply_dynamics_mesh_cloth_assist_field_value(manifest, field, value)
		}
		field if field.starts_with("physics.dynamics.solver.overrides.") || field.starts_with("physics.spring_bone.overrides.") => {
			apply_dynamics_category_override_value(manifest, setting, field, value)
		}
		"physics.bone_colliders.enabled" => {
			set_nested_json_bool(manifest, &["physics", "bone_colliders", "enabled"], &value, field)?;
			let _ = remove_nested_key(manifest, &["physics", "bone_colliders", "parts"]);
			Ok(())
		}
		field if field.starts_with("physics.bone_colliders.radius_mm.") => {
			let part = field
				.strip_prefix("physics.bone_colliders.radius_mm.")
				.ok_or_else(|| format!("unsupported setting field: {field}"))?;
			match part {
				"head" | "neck_chest" | "torso" | "upper_arms" | "lower_arms" | "hands" => {
					set_collider_part_radius_mm(manifest, part, json_f32(&value, field)?)
				}
				_ => Err(format!("unsupported setting field: {field}")),
			}
		}
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_dynamics_mesh_cloth_assist_value(manifest: &mut toml::Value, value: serde_json::Value) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let object = value
		.as_object()
		.ok_or_else(|| "physics.dynamics.solver.mesh_cloth_assist must be an object".to_string())?;
	for (key, raw_value) in object {
		let field = format!("physics.dynamics.solver.mesh_cloth_assist.{key}");
		apply_dynamics_mesh_cloth_assist_field_value(manifest, &field, raw_value.clone())?;
	}
	Ok(())
}

fn apply_dynamics_surface_constraints_value(manifest: &mut toml::Value, value: serde_json::Value) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let object = value
		.as_object()
		.ok_or_else(|| "physics.dynamics.solver.surface_constraints must be an object".to_string())?;
	for (key, raw_value) in object {
		let field = format!("physics.dynamics.solver.surface_constraints.{key}");
		apply_dynamics_surface_constraints_field_value(manifest, &field, raw_value.clone())?;
	}
	Ok(())
}

fn apply_dynamics_surface_constraints_field_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let key = field
		.strip_prefix("physics.dynamics.solver.surface_constraints.")
		.ok_or_else(|| format!("unsupported setting field: {field}"))?;
	match key {
		"enabled" => set_nested_json_bool(
			manifest,
			&["physics", "dynamics", "solver", "surface_constraints", "enabled"],
			&value,
			field,
		),
		"topology_max_edge_distance_m" => set_nested_ranged_float(
			manifest,
			&[
				"physics",
				"dynamics",
				"solver",
				"surface_constraints",
				"topology_max_edge_distance_m",
			],
			&value,
			field,
			0.001..=0.2,
			"[0.001, 0.2]",
		),
		"topology_max_mean_edge_distance_m" => set_nested_ranged_float(
			manifest,
			&[
				"physics",
				"dynamics",
				"solver",
				"surface_constraints",
				"topology_max_mean_edge_distance_m",
			],
			&value,
			field,
			0.001..=0.2,
			"[0.001, 0.2]",
		),
		"spatial_max_distance_m" => set_nested_ranged_float(
			manifest,
			&["physics", "dynamics", "solver", "surface_constraints", "spatial_max_distance_m"],
			&value,
			field,
			0.001..=0.1,
			"[0.001, 0.1]",
		),
		"topology_stiffness" => set_nested_ranged_float(
			manifest,
			&["physics", "dynamics", "solver", "surface_constraints", "topology_stiffness"],
			&value,
			field,
			0.0..=1.0,
			"[0, 1]",
		),
		"spatial_stiffness" => set_nested_ranged_float(
			manifest,
			&["physics", "dynamics", "solver", "surface_constraints", "spatial_stiffness"],
			&value,
			field,
			0.0..=1.0,
			"[0, 1]",
		),
		"min_edge_count" => set_nested_ranged_u32(
			manifest,
			&["physics", "dynamics", "solver", "surface_constraints", "min_edge_count"],
			&value,
			field,
			1..=64,
			"[1, 64]",
		),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_dynamics_mesh_cloth_assist_field_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let key = field
		.strip_prefix("physics.dynamics.solver.mesh_cloth_assist.")
		.ok_or_else(|| format!("unsupported setting field: {field}"))?;
	match key {
		"enabled" => set_nested_json_bool(
			manifest,
			&["physics", "dynamics", "solver", "mesh_cloth_assist", "enabled"],
			&value,
			field,
		),
		"body_dominance_threshold" => set_nested_ranged_float(
			manifest,
			&["physics", "dynamics", "solver", "mesh_cloth_assist", "body_dominance_threshold"],
			&value,
			field,
			0.05..=0.99,
			"[0.05, 0.99]",
		),
		"min_existing_dynamic_weight" => set_nested_ranged_float(
			manifest,
			&["physics", "dynamics", "solver", "mesh_cloth_assist", "min_existing_dynamic_weight"],
			&value,
			field,
			0.0..=0.95,
			"[0, 0.95]",
		),
		"seed_missing_dynamic_influence" => set_nested_json_bool(
			manifest,
			&[
				"physics",
				"dynamics",
				"solver",
				"mesh_cloth_assist",
				"seed_missing_dynamic_influence",
			],
			&value,
			field,
		),
		"max_assist_weight" => set_nested_ranged_float(
			manifest,
			&["physics", "dynamics", "solver", "mesh_cloth_assist", "max_assist_weight"],
			&value,
			field,
			0.0..=0.95,
			"[0, 0.95]",
		),
		"mesh_path_contains" => {
			if let Some(value) = string_list_toml_value(&value, field)? {
				set_nested_value(
					manifest,
					&["physics", "dynamics", "solver", "mesh_cloth_assist", "mesh_path_contains"],
					value,
				)
			} else {
				remove_nested_key(
					manifest,
					&["physics", "dynamics", "solver", "mesh_cloth_assist", "mesh_path_contains"],
				)
			}
		}
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_render_quality_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"render_quality.aa" => {
			let aa = json_aa_mode(&value, field)?;
			set_nested_string(manifest, &["render_quality", "aa"], aa)
		}
		"render_quality.texture_resolution_limit" => set_nested_string(
			manifest,
			&["render_quality", "texture_resolution_limit"],
			json_texture_resolution_limit(&value, field)?,
		),
		"render_quality.texture_compression" => set_nested_string(
			manifest,
			&["render_quality", "texture_compression"],
			json_texture_compression_mode(&value, field)?,
		),
		"render_quality.mipmap_filter" => {
			set_nested_string(manifest, &["render_quality", "mipmap_filter"], json_mipmap_filter(&value, field)?)
		}
		"render_quality.render_backend" => {
			set_nested_string(manifest, &["render_quality", "render_backend"], json_render_backend(&value, field)?)
		}
		"render_quality.block_compression_encoder" => set_nested_string(
			manifest,
			&["render_quality", "block_compression_encoder"],
			json_block_compression_encoder(&value, field)?,
		),
		"render_quality.block_compression_cpu_threads" => {
			let threads = json_usize(&value, field)?.max(1);
			set_nested_integer(manifest, &["render_quality", "block_compression_cpu_threads"], threads as i64)
		}
		field if field.starts_with("render_quality.texture_compression_advanced.") => {
			let role = field
				.strip_prefix("render_quality.texture_compression_advanced.")
				.ok_or_else(|| format!("invalid advanced compression field: {field}"))?;
			match role {
				"face" | "eyes" | "clothing" | "normal" | "occlusion" | "emissive" | "generic_color" | "data" => {}
				_ => return Err(format!("unknown advanced compression role: {role}")),
			}
			set_nested_string(
				manifest,
				&["render_quality", "texture_compression_advanced", role],
				json_texture_compression_preference(&value, field)?,
			)
		}
		"render_quality.processed_texture_cache" => {
			set_nested_json_bool(manifest, &["render_quality", "processed_texture_cache"], &value, field)
		}
		"render_quality.skin_tone_matching" => set_nested_json_bool(manifest, &["render_quality", "skin_tone_matching"], &value, field),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

fn apply_runtime_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"runtime.target_fps" => {
			let fps = json_f32(&value, field)?;
			set_nested_float(manifest, &["runtime", "target_fps"], clamp_target_fps(fps))
		}
		_ => Err(format!("unsupported runtime setting field: {field}")),
	}
}

fn apply_profile_setting_value(manifest: &mut toml::Value, field: &str, value: serde_json::Value) -> Result<(), String> {
	match field {
		"profile.display_name" => {
			let name = json_string(&value, field)?;
			set_profile_value(manifest, "display_name", toml::Value::String(name.clone()))?;
			set_root_string(manifest, "title", name)
		}
		"profile.allow_multiple_renderers" => set_profile_value(
			manifest,
			"allow_multiple_renderers",
			toml::Value::Boolean(json_bool(&value, field)?),
		),
		"profile.gpu_adapter" => set_profile_value(manifest, "gpu_adapter", toml::Value::String(json_gpu_adapter(&value, field)?)),
		"profile.notes" => set_profile_value(manifest, "notes", toml::Value::String(json_string(&value, field)?)),
		"profile.group" => set_profile_value(
			manifest,
			"group",
			toml::Value::String(json_string(&value, field)?.trim().to_string()),
		),
		_ => Err(format!("unsupported setting field: {field}")),
	}
}

#[tauri::command]
fn launch_renderer(
	setting_id: String,
	state: State<'_, Mutex<SupervisorState>>,
	settings: State<'_, Mutex<AppRuntimeSettings>>,
) -> Result<RendererInstance, String> {
	let settings = settings
		.lock()
		.map(|settings| settings.clone())
		.map_err(|_| "app settings state poisoned".to_string())?;
	launch_renderer_in_state(&setting_id, &state, &settings)
}

fn launch_renderer_in_state(
	setting_id: &str,
	state: &Mutex<SupervisorState>,
	app_settings: &AppRuntimeSettings,
) -> Result<RendererInstance, String> {
	if review_environment::ENABLED && !review_environment::RUNTIME_ENABLED {
		return Err("Renderer launch disabled in isolated UI review".into());
	}
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let setting = resolve_avatar_setting(setting_id)?;
	let manifest_path = PathBuf::from(&setting.manifest_path);
	review_environment::validate_runtime_manifest(&manifest_path)?;
	let manifest_path_text = manifest_path.display().to_string();
	if let Some(info) = existing_renderer_for_setting(&state, &setting, &manifest_path_text) {
		return Ok(info);
	}
	push_transparent_window_backend_warning(&mut state, &setting);
	state.next_id = state.next_id.saturating_add(1);
	let id = state.next_id;
	let runtime_bus_key = renderer_runtime_bus_key(id);
	let mut command = renderer_command(
		&manifest_path,
		&runtime_bus_key,
		&app_settings.renderer_close_hotkey,
		resolve_renderer_window_icon_path(&setting).as_deref(),
		Some(&renderer_profile_app_user_model_id(&setting.id)),
		Some(&setting.id),
	)?;
	configure_hidden_child(&mut command);
	let mut child = command
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::piped())
		.spawn()
		.map_err(|e| format!("launch renderer: {e}"))?;
	let stderr_tail = spawn_stderr_tail(child.stderr.take());
	let pid = child.id();
	let (runtime_status_cache, runtime_status_stream_stop) =
		spawn_runtime_status_stream(runtime_bus_key.clone(), id, manifest_path_text.clone());
	let info = RendererInstance {
		id,
		profile_id: Some(setting.id.clone()),
		name: setting.name,
		state: RendererState::Running,
		pid: Some(pid),
		uptime_secs: 0,
		avatar_path: setting.avatar_path,
		manifest_path: Some(manifest_path_text),
		vmc_address: setting.vmc_address,
		vmc_port: setting.vmc_port,
		motion_vmc_enabled: setting.motion_vmc_enabled,
		motion_unmotion_enabled: setting.motion_unmotion_enabled,
		unmotion_zenoh_key: setting.unmotion_zenoh_key,
		primary_motion_source: setting.primary_motion_source,
		spout_enabled: setting.spout_enabled,
		spout_name: setting.spout_name,
		spout_width: setting.spout_width,
		spout_height: setting.spout_height,
		transparent: setting.transparent,
		input_passthrough: setting.input_passthrough,
		decorations: setting.decorations,
		always_on_top: setting.always_on_top,
		window_width: setting.window_width,
		window_height: setting.window_height,
		last_stderr: None,
		stderr_tail: Vec::new(),
		exit_code: None,
	};
	let info_for_return = info.clone();
	state.renderers.insert(
		id,
		ManagedRenderer {
			info,
			child: Some(child),
			attached_process_exit: None,
			started_at: Instant::now(),
			runtime_bus_key: runtime_bus_key.clone(),
			runtime_status_cache,
			runtime_status_stream_stop,
			stderr_tail,
			crash_notified: false,
		},
	);
	prewarm_runtime_control_session();
	Ok(info_for_return)
}

fn attach_standalone_renderer_manifest_in_state(manifest_path: &Path, state: &Mutex<SupervisorState>) -> Result<RendererInstance, String> {
	let setting = read_avatar_setting(manifest_path, ProfileStorage::User)?;
	let manifest_path = PathBuf::from(&setting.manifest_path);
	let manifest_path_text = manifest_path.display().to_string();
	{
		let state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		if let Some(info) = existing_renderer_for_setting(&state, &setting, &manifest_path_text) {
			return Ok(info);
		}
	}
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	if let Some(info) = existing_renderer_for_setting(&state, &setting, &manifest_path_text) {
		return Ok(info);
	}
	state.next_id = state.next_id.saturating_add(1);
	let id = state.next_id;
	let runtime_bus_key = standalone_renderer_runtime_bus_key(&manifest_path);
	let (runtime_status_cache, runtime_status_stream_stop) =
		spawn_runtime_status_stream(runtime_bus_key.clone(), id, manifest_path_text.clone());
	let info = RendererInstance {
		id,
		profile_id: Some(setting.id.clone()),
		name: setting.name,
		state: RendererState::Running,
		pid: None,
		uptime_secs: 0,
		avatar_path: setting.avatar_path,
		manifest_path: Some(manifest_path_text),
		vmc_address: setting.vmc_address,
		vmc_port: setting.vmc_port,
		motion_vmc_enabled: setting.motion_vmc_enabled,
		motion_unmotion_enabled: setting.motion_unmotion_enabled,
		unmotion_zenoh_key: setting.unmotion_zenoh_key,
		primary_motion_source: setting.primary_motion_source,
		spout_enabled: setting.spout_enabled,
		spout_name: setting.spout_name,
		spout_width: setting.spout_width,
		spout_height: setting.spout_height,
		transparent: setting.transparent,
		input_passthrough: setting.input_passthrough,
		decorations: setting.decorations,
		always_on_top: setting.always_on_top,
		window_width: setting.window_width,
		window_height: setting.window_height,
		last_stderr: None,
		stderr_tail: Vec::new(),
		exit_code: None,
	};
	let info_for_return = info.clone();
	state.renderers.insert(
		id,
		ManagedRenderer {
			info,
			child: None,
			attached_process_exit: None,
			started_at: Instant::now(),
			runtime_bus_key,
			runtime_status_cache,
			runtime_status_stream_stop,
			stderr_tail: Arc::new(Mutex::new(Vec::new())),
			crash_notified: false,
		},
	);
	prewarm_runtime_control_session();
	Ok(info_for_return)
}

#[tauri::command]
fn create_renderer_desktop_shortcut(setting_id: String) -> Result<String, String> {
	shell_integration::require_enabled()?;
	let setting = resolve_avatar_setting(&setting_id)?;
	let manifest_path = PathBuf::from(&setting.manifest_path);
	let renderer_exe = renderer_executable_path();
	if !renderer_exe.is_file() {
		return Err(format!("renderer executable not found: {}", renderer_exe.display()));
	}
	let desktop_dir = dirs::desktop_dir().ok_or_else(|| "desktop directory was not found".to_string())?;
	fs::create_dir_all(&desktop_dir).map_err(|e| format!("create desktop dir {}: {e}", desktop_dir.display()))?;
	let shortcut_path = desktop_dir.join(format!("{}.lnk", sanitize_shortcut_file_stem(&setting.name)));
	let working_dir = renderer_shortcut_working_dir(&renderer_exe);
	let icon_path = shortcut_icon_path_for_creation(&setting, &renderer_exe);
	let app_id = renderer_profile_app_user_model_id(&setting.id);
	create_windows_shortcut(
		&shortcut_path,
		&renderer_exe,
		&format!("--manifest {}", quote_windows_arg(&manifest_path)),
		&working_dir,
		icon_path.as_deref(),
		Some(&app_id),
	)?;
	Ok(shortcut_path.display().to_string())
}

fn persist_taskbar_profile_settings(
	state: &mut AppRuntimeSettings,
	next: AppRuntimeSettings,
	write: impl FnOnce(&AppRuntimeSettings) -> Result<(), String>,
	apply: impl FnOnce(&AppRuntimeSettings) -> Result<String, String>,
) -> Result<String, String> {
	persist_general_app_settings(state, next, write)?;
	apply(state).map_err(|error| format!("設定は保存済みですが、Windowsの起動メニューへの反映に失敗しました。再操作またはUNAvatarの再起動で再試行できます。 / Settings saved; Windows launcher update failed: {error}"))
}

#[tauri::command]
fn create_taskbar_launcher_shortcuts(setting_id: String, state: State<'_, Mutex<AppRuntimeSettings>>) -> Result<String, String> {
	shell_integration::require_enabled()?;
	let setting = resolve_avatar_setting(&setting_id)?;
	let mut state = state.lock().map_err(|_| "app settings state poisoned".to_string())?;
	let mut next = state.clone();
	if !next.pinned_taskbar_profile_ids.iter().any(|id| id == &setting.id) {
		next.pinned_taskbar_profile_ids.push(setting.id);
	}
	next.pinned_taskbar_profile_ids = normalized_taskbar_profile_ids(&next.pinned_taskbar_profile_ids);
	persist_taskbar_profile_settings(&mut state, next, write_app_settings, update_taskbar_launcher_profile_tasks)
}

#[tauri::command]
fn set_taskbar_profile_pinned(
	setting_id: String,
	pinned: bool,
	state: State<'_, Mutex<AppRuntimeSettings>>,
) -> Result<AppRuntimeSettings, String> {
	shell_integration::require_enabled()?;
	let setting = resolve_avatar_setting(&setting_id)?;
	let mut state = state.lock().map_err(|_| "app settings state poisoned".to_string())?;
	let mut next = state.clone();
	if pinned {
		if !next.pinned_taskbar_profile_ids.iter().any(|id| id == &setting.id) {
			next.pinned_taskbar_profile_ids.push(setting.id);
		}
	} else {
		next.pinned_taskbar_profile_ids.retain(|id| id != &setting.id);
	}
	next.pinned_taskbar_profile_ids = normalized_taskbar_profile_ids(&next.pinned_taskbar_profile_ids);
	persist_taskbar_profile_settings(&mut state, next, write_app_settings, update_taskbar_launcher_profile_tasks)?;
	Ok(state.clone())
}

#[tauri::command]
fn clear_taskbar_profile_pins(state: State<'_, Mutex<AppRuntimeSettings>>) -> Result<AppRuntimeSettings, String> {
	shell_integration::require_enabled()?;
	let mut state = state.lock().map_err(|_| "app settings state poisoned".to_string())?;
	let mut next = state.clone();
	next.pinned_taskbar_profile_ids.clear();
	persist_taskbar_profile_settings(&mut state, next, write_app_settings, update_taskbar_launcher_profile_tasks)?;
	Ok(state.clone())
}

fn update_taskbar_launcher_profile_tasks(settings: &AppRuntimeSettings) -> Result<String, String> {
	ensure_app_settings_loaded(settings)?;
	if shell_integration::disabled() {
		return Ok("Windows連携は --no-shell-integration により無効です".into());
	}
	if review_environment::ENABLED {
		return Ok("Disabled in isolated UI review".into());
	}
	let supervisor_exe = supervisor_executable_path()?;
	let start_menu_dir = start_menu_un_avatar_dir()?;
	fs::create_dir_all(&start_menu_dir).map_err(|e| format!("create start menu dir {}: {e}", start_menu_dir.display()))?;
	let supervisor_working_dir = supervisor_exe.parent().map(Path::to_path_buf).unwrap_or_else(repo_root);
	let launcher_path = start_menu_dir.join("UN Avatar.lnk");
	let visible_settings = list_avatar_settings()?;
	let pinned_ids = settings
		.pinned_taskbar_profile_ids
		.iter()
		.map(String::as_str)
		.collect::<BTreeSet<_>>();
	let pinned_settings = visible_settings
		.iter()
		.filter(|setting| pinned_ids.contains(setting.id.as_str()))
		.cloned()
		.collect::<Vec<_>>();
	let fingerprint = taskbar_launcher_profile_fingerprint(&supervisor_exe, &visible_settings, &pinned_settings);
	let fingerprint_path = app_config_dir().join("taskbar-launcher.fingerprint");
	if launcher_path.is_file() && fs::read_to_string(&fingerprint_path).ok().as_deref() == Some(fingerprint.as_str()) {
		return Ok(start_menu_dir.display().to_string());
	}
	create_windows_shortcut(
		&launcher_path,
		&supervisor_exe,
		"",
		&supervisor_working_dir,
		Some(&supervisor_exe),
		Some(UN_AVATAR_LAUNCHER_APP_ID),
	)?;
	remove_legacy_profile_launcher_shortcuts(&start_menu_dir);
	update_windows_jump_lists(&supervisor_exe, &supervisor_working_dir, &visible_settings, &pinned_settings)?;
	fs::write(&fingerprint_path, &fingerprint).map_err(|e| format!("write {}: {e}", fingerprint_path.display()))?;
	Ok(start_menu_dir.display().to_string())
}

fn taskbar_launcher_profile_fingerprint(
	supervisor_exe: &Path,
	visible_settings: &[AvatarSetting],
	pinned_settings: &[AvatarSetting],
) -> String {
	let mut input = format!("version={}\nexe={}\n", env!("CARGO_PKG_VERSION"), supervisor_exe.display());
	if let Ok(metadata) = fs::metadata(supervisor_exe) {
		let modified = metadata
			.modified()
			.ok()
			.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
			.map(|duration| duration.as_nanos())
			.unwrap_or_default();
		input.push_str(&format!("exe_size={}\nexe_modified={}\n", metadata.len(), modified));
	}
	for setting in visible_settings {
		input.push_str(&format!(
			"profile={}\t{}\t{}\t{}\n",
			setting.id,
			setting.name,
			setting.manifest_path,
			setting.icon_path.as_deref().unwrap_or_default()
		));
	}
	for setting in pinned_settings {
		input.push_str(&format!("pinned={}\n", setting.id));
	}
	format!("{:016x}", fnv1a64(input.as_bytes()))
}

fn remove_legacy_profile_launcher_shortcuts(start_menu_dir: &Path) {
	let Ok(entries) = fs::read_dir(start_menu_dir) else {
		return;
	};
	for entry in entries.flatten() {
		let path = entry.path();
		let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
			continue;
		};
		if name.starts_with("UN Avatar - ") && name.ends_with(".lnk") {
			let _ = fs::remove_file(path);
		}
	}
}

fn renderer_profile_app_user_model_ids(settings: &[AvatarSetting]) -> Vec<String> {
	let mut seen = BTreeSet::new();
	settings
		.into_iter()
		.map(|setting| renderer_profile_app_user_model_id(&setting.id))
		.filter(|app_id| seen.insert(app_id.clone()))
		.collect()
}

#[tauri::command]
async fn prewarm_renderer_scene_cache(
	setting_id: String,
	state: State<'_, Mutex<SupervisorState>>,
	app: tauri::AppHandle,
) -> Result<PrewarmSceneCacheResult, String> {
	let setting = resolve_avatar_setting(&setting_id)?;
	let manifest_path = PathBuf::from(&setting.manifest_path);
	let progress_setting_id = setting_id.clone();
	let progress_app = app.clone();
	let _ = app.emit(
		"scene-cache-prewarm-progress",
		SceneCachePrewarmProgress {
			setting_id: setting_id.clone(),
			phase: "starting".to_string(),
			current: 0,
			total: 0,
			detail: "Starting cache preparation".to_string(),
			elapsed_secs: 0.0,
		},
	);
	let (success, stderr, elapsed) =
		tauri::async_runtime::spawn_blocking(move || run_renderer_scene_cache_prewarm(&manifest_path, &progress_setting_id, &progress_app))
			.await
			.map_err(|e| format!("scene cache prewarm task failed: {e}"))??;
	let stderr = stderr.as_str();
	if success {
		mark_scene_cache_prewarmed(Path::new(&setting.manifest_path), &setting.scene_cache_fingerprint)?;
		let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		let detail = prewarm_renderer_scene_cache_detail(stderr);
		let elapsed_secs = format!("{elapsed:.1}");
		let message = detail
			.as_ref()
			.map(|detail| {
				t!(
					"notifications.cache.ready_body_detail",
					name = &setting.name,
					seconds = &elapsed_secs,
					detail = detail
				)
				.to_string()
			})
			.unwrap_or_else(|| t!("notifications.cache.ready_body", name = &setting.name, seconds = &elapsed_secs).to_string());
		push_notification(
			&mut state,
			NotificationLevel::Info,
			t!("notifications.cache.ready_title").to_string(),
			message.clone(),
		);
		return Ok(PrewarmSceneCacheResult {
			profile_name: setting.name,
			elapsed_secs: elapsed,
			detail,
		});
	}
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let error_detail = prewarm_renderer_scene_cache_error_detail(stderr).unwrap_or_else(|| "no stderr output".to_string());
	let elapsed_secs = format!("{elapsed:.1}");
	let message = t!(
		"notifications.cache.failed_body",
		name = &setting.name,
		seconds = &elapsed_secs,
		error = &error_detail
	)
	.to_string();
	push_notification(
		&mut state,
		NotificationLevel::Warning,
		t!("notifications.cache.failed_title").to_string(),
		message.clone(),
	);
	Err(message)
}

fn run_renderer_scene_cache_prewarm(manifest_path: &Path, setting_id: &str, app: &tauri::AppHandle) -> Result<(bool, String, f64), String> {
	let started = Instant::now();
	let mut command = renderer_scene_cache_prewarm_command(&manifest_path)?;
	configure_cache_prewarm_child(&mut command);
	let mut child = command
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::piped())
		.spawn()
		.map_err(|e| format!("scene cache prewarm launch failed: {e}"))?;
	let stderr = child
		.stderr
		.take()
		.ok_or_else(|| "scene cache prewarm stderr unavailable".to_string())?;
	let mut captured = String::new();
	for line in BufReader::new(stderr).lines() {
		let line = line.map_err(|e| format!("scene cache prewarm stderr read failed: {e}"))?;
		captured.push_str(&line);
		captured.push('\n');
		if let Some(progress) = scene_cache_prewarm_progress_from_line(setting_id, &line, started.elapsed().as_secs_f64()) {
			let _ = app.emit("scene-cache-prewarm-progress", progress);
		}
	}
	let status = child.wait().map_err(|e| format!("scene cache prewarm wait failed: {e}"))?;
	Ok((status.success(), captured, started.elapsed().as_secs_f64()))
}

fn scene_cache_prewarm_progress_from_line(setting_id: &str, line: &str, elapsed_secs: f64) -> Option<SceneCachePrewarmProgress> {
	let marker = "scene cache prewarm progress ";
	let progress = line.split_once(marker)?.1;
	let phase_start = progress.find("phase=")? + "phase=".len();
	let (phase, rest) = progress[phase_start..].split_once(' ')?;
	let (fraction, detail) = rest.split_once(' ').unwrap_or((rest, ""));
	let (current, total) = fraction.split_once('/')?;
	Some(SceneCachePrewarmProgress {
		setting_id: setting_id.to_string(),
		phase: phase.to_string(),
		current: current.parse().ok()?,
		total: total.parse().ok()?,
		detail: detail.trim().to_string(),
		elapsed_secs,
	})
}

fn prewarm_renderer_scene_cache_error_detail(stderr: &str) -> Option<String> {
	let mut last_nonempty = None;
	for line in stderr.lines() {
		let line = line.trim();
		if line.is_empty() {
			continue;
		}
		last_nonempty = Some(line);
		if line.starts_with("memory allocation of ") && line.ends_with(" failed") {
			return Some(line.to_string());
		}
		if line.contains("panicked at ") {
			return Some(line.to_string());
		}
		if line.starts_with("error:") {
			return Some(line.to_string());
		}
		if line.contains(": error:") {
			return Some(line.to_string());
		}
	}
	last_nonempty.map(str::to_string)
}

fn prewarm_renderer_scene_cache_detail(stderr: &str) -> Option<String> {
	let texture_line = stderr
		.lines()
		.rev()
		.find(|line| line.contains("texture cache prewarm summary") || line.contains("gpu scene texture prepare summary:"));
	let mut parts = Vec::new();
	if let Some(line) = texture_line {
		if let Some(resident) = metric_token(line, "resident=") {
			parts.push(format!("resident {resident}"));
		}
		if let Some(ready) = metric_token(line, "ready=") {
			parts.push(format!("ready {ready}"));
		}
		if let Some(processed) = metric_token(line, "processed_cache=") {
			parts.push(format!("processed {processed}"));
		}
		if let Some(compressed) = metric_token(line, "compressed_cache=") {
			parts.push(format!("compressed {compressed}"));
		}
	}
	if stderr.lines().any(|line| line.contains("pipeline cache store")) {
		parts.push("pipeline cache stored".to_string());
	}
	(!parts.is_empty()).then(|| parts.join(", "))
}

fn metric_token<'a>(line: &'a str, key: &str) -> Option<&'a str> {
	let start = line.find(key)? + key.len();
	let tail = &line[start..];
	let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
	let token = &tail[..end];
	(!token.is_empty()).then_some(token)
}

fn existing_renderer_for_setting(state: &SupervisorState, setting: &AvatarSetting, manifest_path_text: &str) -> Option<RendererInstance> {
	if setting.allow_multiple_renderers {
		return None;
	}
	state
		.renderers
		.values()
		.find(|renderer| {
			!matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed)
				&& renderer_matches_profile(&renderer.info, &setting.id, manifest_path_text)
		})
		.map(|renderer| renderer.info.clone())
}

fn push_transparent_window_backend_warning(state: &mut SupervisorState, setting: &AvatarSetting) {
	if !(cfg!(windows) && setting.transparent && setting.render_backend == "vulkan") {
		return;
	}
	push_notification(
		state,
		NotificationLevel::Warning,
		t!("notifications.transparent_dx12.title").to_string(),
		t!("notifications.transparent_dx12.body").to_string(),
	);
}

#[tauri::command]
fn stop_renderer(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	if let Some(renderer) = state.renderers.get_mut(&id) {
		stop_managed_renderer(id, renderer)?;
	}
	Ok(())
}

fn with_running_renderer<T>(
	id: u32,
	state: &Mutex<SupervisorState>,
	callback: impl FnOnce(&ManagedRenderer) -> Result<T, String>,
) -> Result<T, String> {
	let state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let renderer = state.renderers.get(&id).ok_or_else(|| format!("renderer not found: {id}"))?;
	if matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed) {
		return Err(format!("renderer {id} is not running"));
	}
	callback(renderer)
}

fn send_renderer_command_by_id(id: u32, state: &Mutex<SupervisorState>, command: RendererControlCommand) -> Result<(), String> {
	with_running_renderer(id, state, |renderer| send_managed_renderer_control(renderer, &command))
}

fn renderer_manifest_path(id: u32, state: &Mutex<SupervisorState>) -> Result<String, String> {
	with_running_renderer(id, state, |renderer| {
		renderer
			.info
			.manifest_path
			.clone()
			.ok_or_else(|| format!("renderer {id} has no manifest path"))
	})
}

#[tauri::command]
fn reset_renderer_camera(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::ResetCamera)
}

#[tauri::command]
fn set_renderer_camera_orbit(
	id: u32,
	longitude: Option<f32>,
	latitude: Option<f32>,
	radius: Option<f32>,
	transition: Option<RendererCameraTransition>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetCameraState {
			target: None,
			longitude_deg: longitude,
			latitude_deg: latitude,
			radius,
			diagonal_fov_deg: None,
			transition,
		},
	)
}

#[tauri::command]
// Tauri command parameters mirror the frontend invoke payload; grouping them would break the public command shape.
#[allow(clippy::too_many_arguments)]
fn set_renderer_camera_state(
	id: u32,
	target: Option<[f32; 3]>,
	longitude_deg: Option<f32>,
	latitude_deg: Option<f32>,
	radius: Option<f32>,
	diagonal_fov_deg: Option<f32>,
	transition: Option<RendererCameraTransition>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetCameraState {
			target,
			longitude_deg,
			latitude_deg,
			radius,
			diagonal_fov_deg,
			transition,
		},
	)
}

#[tauri::command]
fn set_renderer_clear_color(id: u32, r: f64, g: f64, b: f64, a: f64, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetClearColor {
			r: validated_color_component(r, "r")?,
			g: validated_color_component(g, "g")?,
			b: validated_color_component(b, "b")?,
			a: validated_color_component(a, "a")?,
		},
	)
}

fn validated_color_component(value: f64, field: &str) -> Result<f64, String> {
	if !value.is_finite() {
		return Err(format!("{field} must be finite"));
	}
	Ok(value.clamp(0.0, 1.0))
}

#[tauri::command]
fn set_renderer_spout_output(
	id: u32,
	enabled: bool,
	width: Option<u32>,
	height: Option<u32>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	let width = validate_spout_dimension(width, "width")?;
	let height = validate_spout_dimension(height, "height")?;
	if width.is_some() != height.is_some() {
		return Err("Spout width and height must be provided together".to_string());
	}
	with_running_renderer(id, state.inner(), |renderer| {
		send_managed_renderer_control(
			renderer,
			&RendererControlCommand::SetSpoutOutput {
				enabled,
				name: renderer.info.spout_name.clone(),
				width: width.or(renderer.info.spout_width),
				height: height.or(renderer.info.spout_height),
			},
		)
	})
}

#[tauri::command]
fn save_renderer_spout_profile(
	id: u32,
	state: State<'_, Mutex<SupervisorState>>,
	app: tauri::AppHandle,
) -> Result<RendererRuntimeStatus, String> {
	let (output, manifest_path) = {
		let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		refresh_renderer_states(&mut state, false, None);
		let renderer = state.renderers.get(&id).ok_or_else(|| format!("renderer not found: {id}"))?;
		if matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed) {
			return Err(format!("renderer {id} is not running"));
		}
		let (telemetry, _telemetry_err) = cached_runtime_telemetry(renderer);
		let telemetry = telemetry.ok_or_else(|| format!("renderer {id} has not reported output state yet"))?;
		let output = RendererSpoutProfileState {
			spout_enabled: telemetry.spout_enabled,
			spout_name: telemetry.spout_name.or_else(|| renderer.info.spout_name.clone()),
			spout_width: telemetry.spout_width.or(telemetry.spout_sender_width).or(renderer.info.spout_width),
			spout_height: telemetry
				.spout_height
				.or(telemetry.spout_sender_height)
				.or(renderer.info.spout_height),
		};
		let manifest_path = renderer.info.manifest_path.clone();
		(output, manifest_path)
	};
	let manifest_path = manifest_path.ok_or_else(|| format!("renderer {id} has no manifest path"))?;
	write_spout_state_to_manifest(Path::new(&manifest_path), &output)?;
	refresh_tray_menu(&app)?;
	get_renderer_runtime_status(id, state)
}

#[tauri::command]
fn restore_renderer_output_from_profile(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let manifest_path = renderer_manifest_path(id, state.inner())?;
	let manifest = read_manifest_value(Path::new(&manifest_path))?;
	let output = read_output_state_from_manifest(&manifest, &manifest_path)?;
	if output.spout_enabled {
		send_renderer_command_by_id(
			id,
			state.inner(),
			RendererControlCommand::SetSpoutOutput {
				enabled: true,
				name: output.spout_name.clone(),
				width: output.spout_width,
				height: output.spout_height,
			},
		)?;
		send_renderer_command_by_id(
			id,
			state.inner(),
			RendererControlCommand::SetWindow {
				decorations: None,
				transparent: None,
				input_passthrough: None,
				always_on_top: None,
				minimized: Some(output.minimized),
				width: None,
				height: None,
			},
		)
	} else {
		send_renderer_command_by_id(
			id,
			state.inner(),
			RendererControlCommand::SetWindow {
				decorations: None,
				transparent: None,
				input_passthrough: None,
				always_on_top: None,
				minimized: Some(output.minimized),
				width: None,
				height: None,
			},
		)?;
		send_renderer_command_by_id(
			id,
			state.inner(),
			RendererControlCommand::SetSpoutOutput {
				enabled: false,
				name: output.spout_name,
				width: output.spout_width,
				height: output.spout_height,
			},
		)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RendererOutputProfileState {
	spout_enabled: bool,
	spout_name: Option<String>,
	spout_width: Option<u32>,
	spout_height: Option<u32>,
	minimized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RendererSpoutProfileState {
	spout_enabled: bool,
	spout_name: Option<String>,
	spout_width: Option<u32>,
	spout_height: Option<u32>,
}

fn read_output_state_from_manifest(manifest: &toml::Value, manifest_path: &str) -> Result<RendererOutputProfileState, String> {
	let root = manifest
		.as_table()
		.ok_or_else(|| format!("manifest {manifest_path} root must be a table"))?;
	let output_table = root.get("output").and_then(toml::Value::as_table);
	let spout2_table = output_table
		.and_then(|output| output.get("spout2"))
		.and_then(toml::Value::as_table)
		.or_else(|| root.get("spout").and_then(toml::Value::as_table));
	let spout2_table = spout2_table.ok_or_else(|| format!("manifest {manifest_path} has no [output.spout2] section"))?;
	let window_table = root.get("window").and_then(toml::Value::as_table);
	Ok(RendererOutputProfileState {
		spout_enabled: spout2_table.get("enabled").and_then(toml::Value::as_bool).unwrap_or(false),
		spout_name: spout2_table
			.get("name")
			.and_then(toml::Value::as_str)
			.map(str::trim)
			.filter(|value| !value.is_empty())
			.map(ToOwned::to_owned),
		spout_width: spout2_table
			.get("width")
			.and_then(toml::Value::as_integer)
			.and_then(|value| u32::try_from(value).ok()),
		spout_height: spout2_table
			.get("height")
			.and_then(toml::Value::as_integer)
			.and_then(|value| u32::try_from(value).ok()),
		minimized: window_table
			.and_then(|window| window.get("minimized"))
			.and_then(toml::Value::as_bool)
			.unwrap_or(false),
	})
}

fn write_spout_state_to_manifest(manifest_path: &Path, output: &RendererSpoutProfileState) -> Result<(), String> {
	let _transaction = profile_write::lock_directory(manifest_path).map_err(|e| format!("lock profile transaction: {e}"))?;
	let mut manifest = read_manifest_value(manifest_path)?;
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	let output_table = table
		.entry("output".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "manifest [output] must be a table".to_string())?;
	let spout2_table = output_table
		.entry("spout2".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "manifest [output.spout2] must be a table".to_string())?;
	spout2_table.insert("enabled".to_string(), toml::Value::Boolean(output.spout_enabled));
	if let Some(name) = output.spout_name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
		spout2_table.insert("name".to_string(), toml::Value::String(name.to_string()));
	}
	if let Some(width) = output.spout_width {
		spout2_table.insert("width".to_string(), toml::Value::Integer(i64::from(width)));
	}
	if let Some(height) = output.spout_height {
		spout2_table.insert("height".to_string(), toml::Value::Integer(i64::from(height)));
	}
	write_manifest_value(manifest_path, &manifest)
}

#[tauri::command]
fn capture_renderer_screenshot(id: u32, path: Option<String>, state: State<'_, Mutex<SupervisorState>>) -> Result<String, String> {
	let renderer_name = with_running_renderer(id, state.inner(), |renderer| Ok(renderer.info.name.clone()))?;
	let resolved = resolve_screenshot_path(path, &renderer_name)?;
	let path_string = resolved.to_string_lossy().to_string();
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::Screenshot { path: path_string.clone() })?;
	Ok(path_string)
}

fn resolve_screenshot_path(requested: Option<String>, profile_name: &str) -> Result<PathBuf, String> {
	if let Some(req) = requested {
		let trimmed = req.trim();
		if !trimmed.is_empty() {
			return Ok(PathBuf::from(trimmed));
		}
	}
	let dir = default_screenshot_dir();
	std::fs::create_dir_all(&dir).map_err(|e| format!("create screenshots dir {}: {e}", dir.display()))?;
	let timestamp = jiff::Zoned::now().strftime("%Y-%m-%dT%H%M%S");
	let profile = screenshot_profile_filename_stem(profile_name);
	Ok(dir.join(format!("{timestamp}-{profile}.png")))
}

fn default_screenshot_dir() -> PathBuf {
	screenshot_dir_for(dirs::picture_dir().as_deref(), &app_config_dir())
}

fn screenshot_dir_for(pictures: Option<&Path>, config: &Path) -> PathBuf {
	pictures
		.map(|dir| dir.join("un-avatar"))
		.unwrap_or_else(|| config.join("screenshots"))
}

fn screenshot_profile_filename_stem(profile_name: &str) -> String {
	let mut slug = String::new();
	let mut last_dash = false;
	for ch in profile_name.trim().chars() {
		let replacement =
			if ch.is_control() || ch.is_whitespace() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '.') {
				'-'
			} else {
				ch
			};
		if replacement == '-' {
			if !last_dash && !slug.is_empty() {
				slug.push('-');
			}
			last_dash = true;
		} else {
			slug.push(replacement);
			last_dash = false;
		}
	}
	while slug.ends_with('-') {
		slug.pop();
	}
	if slug.is_empty() { "renderer".to_string() } else { slug }
}

#[tauri::command]
fn set_renderer_expression_override(id: u32, name: String, weight: f32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	if !weight.is_finite() {
		return Err("weight must be finite".to_string());
	}
	let weight = weight.clamp(0.0, 1.0);
	let trimmed = name.trim().to_string();
	if trimmed.is_empty() {
		return Err("expression name must not be empty".to_string());
	}
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetExpressionOverride { name: trimmed, weight },
	)
}

#[tauri::command]
fn activate_renderer_runtime_action(
	id: u32,
	action_id: Option<String>,
	menu_path: Option<String>,
	wardrobe_set_id: Option<String>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	let action_id = action_id.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
	let menu_path = menu_path.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
	let wardrobe_set_id = wardrobe_set_id
		.map(|value| value.trim().to_string())
		.filter(|value| !value.is_empty());
	if action_id.is_none() && menu_path.is_none() {
		return Err("action_id or menu_path is required".to_string());
	}
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::ActivateAction {
			action_id,
			menu_path,
			wardrobe_set_id,
		},
	)
}

#[tauri::command]
fn set_renderer_runtime_parameter(id: u32, name: String, value: f32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let name = name.trim().to_string();
	if name.is_empty() {
		return Err("parameter name is required".to_string());
	}
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetParameter { name, value })
}

#[tauri::command]
fn clear_renderer_expression_overrides(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::ClearExpressionOverrides)
}

#[tauri::command]
fn set_renderer_look_at(id: u32, enabled: bool, clamp_deg: Option<f32>, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let clamp_deg = match clamp_deg {
		Some(d) if d.is_finite() && d >= 0.0 => Some(d.clamp(0.0, 90.0)),
		Some(_) => return Err("clamp_deg must be a non-negative finite number".to_string()),
		None => None,
	};
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetLookAt { enabled, clamp_deg })
}

#[tauri::command]
fn set_renderer_show_axes(id: u32, enabled: bool, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetShowAxes { enabled })
}

#[tauri::command]
fn set_renderer_show_bone_colliders(id: u32, enabled: bool, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetShowBoneColliders { enabled })
}

#[tauri::command]
fn set_renderer_camera_lock(id: u32, locked: bool, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetCameraLock { locked })
}

/// 実行中レンダラーの `[motion] apply_vmc_root_translation` をライブ更新する。
/// プロファイル側 (`AvatarSetting`) は別途 `update_avatar_setting_value` で更新するが、ここでは
/// 動作中の renderer に IPC で即時反映するためのコマンド。
#[tauri::command]
fn set_renderer_apply_vmc_root_translation(id: u32, enabled: bool, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetApplyVmcRootTranslation { enabled })
}

#[tauri::command]
fn list_lip_sync_inputs() -> Result<Vec<String>, String> {
	use cpal::traits::{DeviceTrait, HostTrait};
	let mut names = cpal::default_host()
		.input_devices()
		.map_err(|e| e.to_string())?
		.filter_map(|d| d.name().ok())
		.collect::<Vec<_>>();
	names.sort();
	Ok(names)
}

#[tauri::command]
fn reload_renderer_arm_pose(id: u32, pose: un_avatar_core::ArmPose, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::ReloadArmPose { pose })
}

#[tauri::command]
fn reload_renderer_lip_sync(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::ReloadLipSync)
}

#[tauri::command]
fn set_renderer_motion_receivers(
	id: u32,
	vmc_address: Option<String>,
	unmotion_zenoh_enabled: bool,
	unmotion_zenoh_key: String,
	unmotion_zenoh_connect: Option<String>,
	unmotion_zenoh_subscriptions: Vec<UnmotionZenohSubscriptionSetting>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetMotionReceivers {
			vmc_address,
			unmotion_zenoh_enabled,
			unmotion_zenoh_key,
			unmotion_zenoh_connect,
			unmotion_zenoh_subscriptions,
		},
	)
}

#[tauri::command]
fn set_renderer_dynamics(id: u32, setting: RendererDynamicsSetting, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetDynamics {
			enabled: setting.dynamics_enabled,
			bone_colliders: renderer_bone_collider_config(&setting),
			physics_config: renderer_dynamics_physics_config(&setting),
		},
	)
}

#[tauri::command]
fn set_renderer_dynamics_enabled(
	id: u32,
	source_id: String,
	enabled: bool,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	let source_id = source_id.trim().to_string();
	if source_id.is_empty() {
		return Err("source_id must not be empty".to_string());
	}
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetDynamicsEnabled { source_id, enabled })
}

/// 旧 UI / IPC 互換の primary motion source 更新。
/// `source` は `"vmc"` / `"unmotion_zenoh"`。renderer 側 `PrimaryMotionSource` の serde 表現と一致させる。
/// プロファイル `[motion] primary_source` の永続化は `update_avatar_setting_value` で別途行う。
#[tauri::command]
fn set_renderer_primary_motion_source(id: u32, source: String, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	match source.as_str() {
		"vmc" | "unmotion_zenoh" => {}
		_ => return Err(format!("invalid primary_motion_source: {source}")),
	}
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetPrimaryMotionSource { source })
}

/// 実行中レンダラーの UN Avatar silhouette outline effect をライブ更新する。
/// プロファイルの永続化は `update_avatar_setting_value` が担当し、ここでは runtime 反映だけを行う。
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_renderer_avatar_outline(
	id: u32,
	policy: Option<String>,
	outline_type: Option<String>,
	width: Option<f32>,
	color: Option<[f32; 3]>,
	lighting_mix: Option<f32>,
	roundness: Option<f32>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	let policy = policy
		.as_deref()
		.map(|policy| normalize_outline_policy(policy).ok_or_else(|| format!("invalid avatar outline policy: {policy}")))
		.transpose()?;
	if let Some(outline_type) = outline_type.as_deref() {
		match outline_type {
			"silhouette" | "mtoon" | "ink" | "brush" | "double" => {}
			_ => return Err(format!("invalid avatar outline type: {outline_type}")),
		}
	}
	validate_optional_f32_range(width, "avatar outline width", 0.0..=0.05, "0..=0.05")?;
	validate_optional_f32_range(lighting_mix, "avatar outline lighting_mix", 0.0..=1.0, "0..=1")?;
	validate_optional_f32_range(roundness, "avatar outline roundness", 0.0..=1.0, "0..=1")?;
	let color = color.map(clamp_rgb);
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetAvatarOutline {
			policy,
			r#type: outline_type,
			width,
			color,
			lighting_mix,
			roundness,
		},
	)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_renderer_lighting(
	id: u32,
	environment_enabled: Option<bool>,
	environment_color: Option<[f32; 3]>,
	environment_intensity: Option<f32>,
	directional_enabled: Option<bool>,
	directional_color: Option<[f32; 3]>,
	directional_intensity: Option<f32>,
	directional_azimuth_deg: Option<f32>,
	directional_elevation_deg: Option<f32>,
	directional_follow_camera_yaw: Option<bool>,
	directional_follow_camera_pitch: Option<bool>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	validate_optional_f32_range(environment_intensity, "environment light intensity", 0.0..=2.0, "0..=2")?;
	validate_optional_f32_range(directional_intensity, "directional light intensity", 0.0..=4.0, "0..=4")?;
	validate_optional_f32_range(directional_azimuth_deg, "directional light azimuth", -360.0..=360.0, "-360..=360")?;
	validate_optional_f32_range(directional_elevation_deg, "directional light elevation", -89.0..=89.0, "-89..=89")?;
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetLighting {
			environment_enabled,
			environment_color: environment_color.map(clamp_rgb),
			environment_intensity,
			directional_enabled,
			directional_color: directional_color.map(clamp_rgb),
			directional_intensity,
			directional_azimuth_deg,
			directional_elevation_deg,
			directional_follow_camera_yaw,
			directional_follow_camera_pitch,
		},
	)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_renderer_environment_color(
	id: u32,
	exposure: Option<f32>,
	contrast: Option<f32>,
	saturation: Option<f32>,
	look: Option<String>,
	intensity: Option<f32>,
	temperature: Option<f32>,
	tint: Option<f32>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	validate_optional_f32_range(exposure, "environment color exposure", -4.0..=4.0, "-4..=4")?;
	validate_optional_f32_range(contrast, "environment color contrast", 0.0..=4.0, "0..=4")?;
	validate_optional_f32_range(saturation, "environment color saturation", 0.0..=4.0, "0..=4")?;
	let look = look.map(|value| validate_color_look(&value)).transpose()?;
	validate_optional_f32_range(intensity, "environment color look intensity", 0.0..=1.0, "0..=1")?;
	validate_optional_f32_range(temperature, "environment color temperature", -1.0..=1.0, "-1..=1")?;
	validate_optional_f32_range(tint, "environment color tint", -1.0..=1.0, "-1..=1")?;
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetEnvironmentColor {
			exposure,
			contrast,
			saturation,
			look,
			intensity,
			temperature,
			tint,
		},
	)
}

#[tauri::command]
fn set_renderer_bloom(
	id: u32,
	enabled: Option<bool>,
	strength: Option<f32>,
	threshold: Option<f32>,
	radius: Option<f32>,
	quality: Option<String>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	validate_optional_f32_range(strength, "bloom strength", 0.0..=2.0, "0..=2")?;
	validate_optional_f32_range(threshold, "bloom threshold", 0.0..=2.0, "0..=2")?;
	validate_optional_f32_range(radius, "bloom radius", 0.0..=32.0, "0..=32")?;
	let quality = quality.map(|value| validate_bloom_quality(&value)).transpose()?;
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetBloom {
			enabled,
			strength,
			threshold,
			radius,
			quality,
		},
	)
}

#[tauri::command]
fn set_renderer_ssao(
	id: u32,
	enabled: Option<bool>,
	strength: Option<f32>,
	radius: Option<f32>,
	bias: Option<f32>,
	range: Option<f32>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	validate_optional_f32_range(strength, "ssao strength", 0.0..=1.0, "0..=1")?;
	validate_optional_f32_range(radius, "ssao radius", 1.0..=24.0, "1..=24")?;
	validate_optional_f32_range(bias, "ssao bias", 0.0..=0.02, "0..=0.02")?;
	validate_optional_f32_range(range, "ssao range", 0.001..=0.2, "0.001..=0.2")?;
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetSsao {
			enabled,
			strength,
			radius,
			bias,
			range,
		},
	)
}

#[tauri::command]
fn set_renderer_contact_shadow(
	id: u32,
	enabled: Option<bool>,
	strength: Option<f32>,
	radius: Option<f32>,
	softness: Option<f32>,
	height: Option<f32>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	validate_optional_f32_range(strength, "contact shadow strength", 0.0..=1.0, "0..=1")?;
	validate_optional_f32_range(radius, "contact shadow radius", 0.05..=3.0, "0.05..=3")?;
	validate_optional_f32_range(softness, "contact shadow softness", 0.1..=8.0, "0.1..=8")?;
	validate_optional_f32_range(height, "contact shadow height", -1.0..=1.0, "-1..=1")?;
	send_renderer_command_by_id(
		id,
		state.inner(),
		RendererControlCommand::SetContactShadow {
			enabled,
			strength,
			radius,
			softness,
			height,
		},
	)
}

#[tauri::command]
fn set_renderer_camera_fov(id: u32, diagonal_deg: f32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	if !diagonal_deg.is_finite() || !(1.0..=160.0).contains(&diagonal_deg) {
		return Err(format!("diagonal_deg out of range (1..=160): {diagonal_deg}"));
	}
	send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetCameraFov { diagonal_deg })
}

/// 現在動作中の renderer のカメラ状態（telemetry に乗っている `camera` フィールド）を
/// `Avatar Settings` の manifest `[camera]` に書き込む。`Save to profile` ボタンが呼び出す。
#[tauri::command]
fn save_renderer_camera_to_profile(
	id: u32,
	state: State<'_, Mutex<SupervisorState>>,
	app: tauri::AppHandle,
) -> Result<RendererRuntimeStatus, String> {
	let (camera, manifest_path) = {
		let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		refresh_renderer_states(&mut state, false, None);
		let renderer = state.renderers.get(&id).ok_or_else(|| format!("renderer not found: {id}"))?;
		if matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed) {
			return Err(format!("renderer {id} is not running"));
		}
		let (telemetry, _telemetry_err) = cached_runtime_telemetry(renderer);
		let camera = telemetry
			.as_ref()
			.and_then(|t| t.camera)
			.ok_or_else(|| format!("renderer {id} has not reported camera state yet"))?;
		let manifest_path = renderer.info.manifest_path.clone();
		(camera, manifest_path)
	};
	let manifest_path = manifest_path.ok_or_else(|| format!("renderer {id} has no manifest path"))?;
	let manifest_path = Path::new(&manifest_path);
	write_camera_state_to_manifest(manifest_path, &camera)?;
	// manifest 変更を Avatar Settings の cache に反映するため tray メニュー等を再構築。
	refresh_tray_menu(&app)?;
	get_renderer_runtime_status(id, state)
}

/// 現在の manifest `[camera]` の値を実行中の renderer に適用する（profile から復元）。
/// renderer 起動後にカメラを動かしたあと「profile に保存した値へ戻す」用途。
#[tauri::command]
fn restore_renderer_camera_from_profile(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let manifest_path = renderer_manifest_path(id, state.inner())?;
	let manifest = read_manifest_value(Path::new(&manifest_path))?;
	let camera_table = manifest.as_table().and_then(|t| t.get("camera")).and_then(|v| v.as_table());
	let camera_table = camera_table.ok_or_else(|| format!("manifest {manifest_path} has no [camera] section"))?;
	let read_f32 = |key: &str| -> Option<f32> {
		camera_table.get(key).and_then(|v| match v {
			toml::Value::Float(f) => Some(*f as f32),
			toml::Value::Integer(i) => Some(*i as f32),
			_ => None,
		})
	};
	let read_target = || -> Option<[f32; 3]> {
		camera_table.get("target").and_then(|v| v.as_array()).and_then(|arr| {
			if arr.len() != 3 {
				return None;
			}
			let mut out = [0.0_f32; 3];
			for (i, item) in arr.iter().enumerate() {
				out[i] = match item {
					toml::Value::Float(f) => *f as f32,
					toml::Value::Integer(n) => *n as f32,
					_ => return None,
				};
			}
			Some(out)
		})
	};
	let cmd = RendererControlCommand::SetCameraState {
		target: read_target(),
		longitude_deg: read_f32("longitude_deg"),
		latitude_deg: read_f32("latitude_deg"),
		radius: read_f32("radius"),
		diagonal_fov_deg: read_f32("diagonal_fov_deg"),
		transition: None,
	};
	send_renderer_command_by_id(id, state.inner(), cmd)
}

/// 動作中の renderer の window 位置・サイズ（telemetry の `window_position` / `window_inner_size`）を
/// プロファイル `[window] x/y/width/height` に書き戻す。`Save window state` ボタンが呼ぶ。
#[tauri::command]
fn save_renderer_window_to_profile(
	id: u32,
	state: State<'_, Mutex<SupervisorState>>,
	app: tauri::AppHandle,
) -> Result<RendererRuntimeStatus, String> {
	let (position, inner_size, manifest_path) = {
		let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
		refresh_renderer_states(&mut state, false, None);
		let renderer = state.renderers.get(&id).ok_or_else(|| format!("renderer not found: {id}"))?;
		if matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed) {
			return Err(format!("renderer {id} is not running"));
		}
		let (telemetry, _telemetry_err) = cached_runtime_telemetry(renderer);
		let position = telemetry
			.as_ref()
			.and_then(|t| t.window_position)
			.ok_or_else(|| format!("renderer {id} has not reported window position yet"))?;
		let inner_size = telemetry.as_ref().and_then(|t| t.window_inner_size);
		let manifest_path = renderer.info.manifest_path.clone();
		(position, inner_size, manifest_path)
	};
	let manifest_path = manifest_path.ok_or_else(|| format!("renderer {id} has no manifest path"))?;
	let manifest_path = Path::new(&manifest_path);
	write_window_state_to_manifest(manifest_path, position, inner_size)?;
	refresh_tray_menu(&app)?;
	get_renderer_runtime_status(id, state)
}

/// プロファイル `[window] x/y/width/height` を実行中 renderer に適用する。`Restore from profile` の window 版。
#[tauri::command]
fn restore_renderer_window_from_profile(id: u32, state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	let manifest_path = renderer_manifest_path(id, state.inner())?;
	let manifest = read_manifest_value(Path::new(&manifest_path))?;
	let window_table = manifest.as_table().and_then(|t| t.get("window")).and_then(|v| v.as_table());
	let window_table = window_table.ok_or_else(|| format!("manifest {manifest_path} has no [window] section"))?;
	let read_i32 = |key: &str| -> Option<i32> {
		window_table.get(key).and_then(|v| match v {
			toml::Value::Integer(n) => i32::try_from(*n).ok(),
			toml::Value::Float(f) => Some(*f as i32),
			_ => None,
		})
	};
	let read_u32 = |key: &str| -> Option<u32> {
		window_table.get(key).and_then(|v| match v {
			toml::Value::Integer(n) => u32::try_from(*n).ok(),
			toml::Value::Float(f) => {
				if *f >= 0.0 {
					Some(*f as u32)
				} else {
					None
				}
			}
			_ => None,
		})
	};
	let x = read_i32("x");
	let y = read_i32("y");
	let width = read_u32("width");
	let height = read_u32("height");
	if x.is_none() && y.is_none() && width.is_none() && height.is_none() {
		return Err(format!("manifest {manifest_path} has no [window] x/y/width/height to restore"));
	}
	// 位置とサイズは別コマンドで送る。
	if x.is_some() || y.is_some() {
		send_renderer_command_by_id(id, state.inner(), RendererControlCommand::SetWindowPosition { x, y })?;
	}
	if width.is_some() || height.is_some() {
		send_renderer_command_by_id(
			id,
			state.inner(),
			RendererControlCommand::SetWindow {
				decorations: None,
				transparent: None,
				input_passthrough: None,
				always_on_top: None,
				minimized: None,
				width,
				height,
			},
		)?;
	}
	Ok(())
}

fn write_window_state_to_manifest(manifest_path: &Path, position: [i32; 2], inner_size: Option<[u32; 2]>) -> Result<(), String> {
	let _transaction = profile_write::lock_directory(manifest_path).map_err(|e| format!("lock profile transaction: {e}"))?;
	let mut manifest = read_manifest_value(manifest_path)?;
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	let window_table = table
		.entry("window".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "manifest [window] must be a table".to_string())?;
	window_table.insert("x".to_string(), toml::Value::Integer(i64::from(position[0])));
	window_table.insert("y".to_string(), toml::Value::Integer(i64::from(position[1])));
	if let Some([w, h]) = inner_size {
		window_table.insert("width".to_string(), toml::Value::Integer(i64::from(w)));
		window_table.insert("height".to_string(), toml::Value::Integer(i64::from(h)));
	}
	write_manifest_value(manifest_path, &manifest)
}

fn write_camera_state_to_manifest(manifest_path: &Path, camera: &RendererCameraSnapshot) -> Result<(), String> {
	let _transaction = profile_write::lock_directory(manifest_path).map_err(|e| format!("lock profile transaction: {e}"))?;
	let mut manifest = read_manifest_value(manifest_path)?;
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	let camera_table = table
		.entry("camera".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "manifest [camera] must be a table".to_string())?;
	let target = toml::Value::Array(camera.target.iter().map(|v| toml::Value::Float(f64::from(*v))).collect());
	camera_table.insert("target".to_string(), target);
	camera_table.insert("longitude_deg".to_string(), toml::Value::Float(f64::from(camera.longitude_deg)));
	camera_table.insert("latitude_deg".to_string(), toml::Value::Float(f64::from(camera.latitude_deg)));
	camera_table.insert("radius".to_string(), toml::Value::Float(f64::from(camera.radius)));
	camera_table.insert(
		"diagonal_fov_deg".to_string(),
		toml::Value::Float(f64::from(camera.diagonal_fov_deg)),
	);
	write_manifest_value(manifest_path, &manifest)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_renderer_window(
	id: u32,
	decorations: Option<bool>,
	transparent: Option<bool>,
	input_passthrough: Option<bool>,
	always_on_top: Option<bool>,
	minimized: Option<bool>,
	width: Option<u32>,
	height: Option<u32>,
	state: State<'_, Mutex<SupervisorState>>,
) -> Result<(), String> {
	let width = validate_window_dimension(width, "width")?;
	let height = validate_window_dimension(height, "height")?;
	let mut state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let renderer = state.renderers.get_mut(&id).ok_or_else(|| format!("renderer not found: {id}"))?;
	if matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed) {
		return Err(format!("renderer {id} is not running"));
	}
	send_managed_renderer_control(
		renderer,
		&RendererControlCommand::SetWindow {
			decorations,
			transparent,
			input_passthrough,
			always_on_top,
			minimized,
			width,
			height,
		},
	)?;
	if let Some(decorations) = decorations {
		renderer.info.decorations = decorations;
	}
	if let Some(transparent) = transparent {
		renderer.info.transparent = transparent;
		if !transparent {
			renderer.info.input_passthrough = false;
		}
	}
	if let Some(input_passthrough) = input_passthrough {
		renderer.info.input_passthrough = input_passthrough;
	}
	if !renderer.info.transparent {
		renderer.info.input_passthrough = false;
	}
	if let Some(always_on_top) = always_on_top {
		renderer.info.always_on_top = always_on_top;
	}
	if let Some(width) = width {
		renderer.info.window_width = width;
	}
	if let Some(height) = height {
		renderer.info.window_height = height;
	}
	Ok(())
}

fn validate_spout_dimension(value: Option<u32>, field: &str) -> Result<Option<u32>, String> {
	let Some(value) = value else {
		return Ok(None);
	};
	if !(1..=8192).contains(&value) {
		return Err(format!("Spout {field} must be between 1 and 8192"));
	}
	Ok(Some(value))
}

fn validate_window_dimension(value: Option<u32>, field: &str) -> Result<Option<u32>, String> {
	let Some(value) = value else {
		return Ok(None);
	};
	if !(160..=8192).contains(&value) {
		return Err(format!("Window {field} must be between 160 and 8192"));
	}
	Ok(Some(value))
}

fn validate_optional_f32_range(
	value: Option<f32>,
	label: &str,
	range: std::ops::RangeInclusive<f32>,
	range_label: &str,
) -> Result<(), String> {
	if let Some(value) = value {
		if !value.is_finite() || !range.contains(&value) {
			return Err(format!("{label} out of range ({range_label}): {value}"));
		}
	}
	Ok(())
}

#[tauri::command]
fn stop_all_renderers(state: State<'_, Mutex<SupervisorState>>) -> Result<(), String> {
	stop_all_in_state(&state)
}

fn stop_all_in_state(state: &Mutex<SupervisorState>) -> Result<(), String> {
	stop_all_in_state_with_grace(state, RENDERER_STOP_GRACE_NORMAL)
}

fn stop_all_in_state_with_grace(state: &Mutex<SupervisorState>, grace: Duration) -> Result<(), String> {
	let mut state = state.lock().map_err(|e| e.to_string())?;
	let mut failures = Vec::new();
	let mut stopping = Vec::new();
	for (id, renderer) in state.renderers.iter_mut() {
		if matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed) {
			continue;
		}
		if let Err(error) = prepare_attached_renderer_exit(renderer) {
			failures.push(format!("Renderer {id}: {error}"));
			continue;
		}
		renderer.info.state = RendererState::Stopping;
		drop_renderer_control_session(renderer);
		let graceful_requested = send_managed_renderer_shutdown(renderer).is_ok();
		stopping.push((*id, graceful_requested));
	}
	let deadline = Instant::now() + grace;
	for (id, graceful_requested) in stopping {
		let Some(renderer) = state.renderers.get_mut(&id) else {
			continue;
		};
		if let Some(observer) = renderer.attached_process_exit.as_ref() {
			if let Err(error) = observer.wait_until(deadline) {
				failures.push(format!("Renderer {id}: {error}"));
				continue;
			}
		}
		let exited = if graceful_requested {
			renderer
				.child
				.as_mut()
				.map(|child| wait_renderer_exit_until(child, deadline).unwrap_or(false))
				.unwrap_or(true)
		} else {
			false
		};
		if !exited {
			if let Some(child) = renderer.child.as_mut() {
				if let Err(error) = terminate_renderer_child(id, child) {
					failures.push(error);
					continue;
				}
			}
		}
		renderer.runtime_status_stream_stop.store(true, Ordering::Release);
		renderer.info.state = RendererState::Exited;
		renderer.info.pid = None;
		refresh_renderer_stderr(renderer);
	}
	if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
}

fn stop_managed_renderer(id: u32, renderer: &mut ManagedRenderer) -> Result<(), String> {
	prepare_attached_renderer_exit(renderer)?;
	renderer.info.state = RendererState::Stopping;
	let graceful_requested = send_managed_renderer_shutdown(renderer).is_ok();
	drop_renderer_control_session(renderer);
	if let Some(observer) = renderer.attached_process_exit.as_ref() {
		observer.wait_until(Instant::now() + RENDERER_STOP_GRACE_NORMAL)?;
		renderer.runtime_status_stream_stop.store(true, Ordering::Release);
		renderer.info.state = RendererState::Exited;
		renderer.info.pid = None;
		refresh_renderer_stderr(renderer);
		return Ok(());
	}
	let child = renderer.child.as_mut().expect("checked child above");
	if graceful_requested && wait_renderer_exit(child, RENDERER_STOP_GRACE_NORMAL)? {
		renderer.runtime_status_stream_stop.store(true, Ordering::Release);
		renderer.info.state = RendererState::Exited;
		renderer.info.pid = None;
		refresh_renderer_stderr(renderer);
		return Ok(());
	}
	terminate_renderer_child(id, child)?;
	renderer.runtime_status_stream_stop.store(true, Ordering::Release);
	renderer.info.state = RendererState::Exited;
	renderer.info.pid = None;
	refresh_renderer_stderr(renderer);
	Ok(())
}

// Capture a process handle before sending Shutdown. Waiting on this handle
// cannot accidentally observe a later process that reuses the same PID.
fn prepare_attached_renderer_exit(renderer: &mut ManagedRenderer) -> Result<(), String> {
	if renderer.child.is_some() || renderer.attached_process_exit.is_some() {
		return Ok(());
	}
	let pid = cached_runtime_telemetry(renderer)
		.0
		.and_then(|t| t.pid)
		.ok_or_else(|| "Fresh Renderer PID unavailable; refresh its connection before retrying".to_string())?;
	renderer.attached_process_exit = Some(process_exit::ProcessExit::open(pid)?);
	Ok(())
}

// Do not erase PID/state until the OS confirms exit. A failed termination can
// be retried using the retained Child; a process exiting during kill is success.
fn terminate_renderer_child(id: u32, child: &mut Child) -> Result<(), String> {
	if child.try_wait().map_err(|e| format!("check renderer {id}: {e}"))?.is_some() {
		return Ok(());
	}
	if let Err(error) = child.kill() {
		if child.try_wait().ok().flatten().is_none() {
			return Err(format!("stop renderer {id}: {error}"));
		}
	}
	child.wait().map_err(|e| format!("wait renderer {id}: {e}"))?;
	Ok(())
}

fn wait_renderer_exit(child: &mut Child, timeout: Duration) -> Result<bool, String> {
	wait_renderer_exit_until(child, Instant::now() + timeout)
}

fn wait_renderer_exit_until(child: &mut Child, deadline: Instant) -> Result<bool, String> {
	loop {
		match child.try_wait() {
			Ok(Some(_)) => return Ok(true),
			Ok(None) if Instant::now() < deadline => {
				let remaining = deadline.saturating_duration_since(Instant::now());
				std::thread::sleep(remaining.min(Duration::from_millis(25)));
			}
			Ok(None) => return Ok(false),
			Err(e) => return Err(format!("wait renderer exit: {e}")),
		}
	}
}

fn runtime_status_from_renderer(renderer: &ManagedRenderer) -> RendererRuntimeStatus {
	let info = &renderer.info;
	let runtime_running = matches!(
		info.state,
		RendererState::Running | RendererState::Starting | RendererState::Degraded
	);
	let (cached_telemetry, cache_note) = if runtime_running {
		cached_runtime_telemetry(renderer)
	} else {
		(None, None)
	};
	let telemetry = if runtime_running { cached_telemetry } else { None };
	let cache_note = if telemetry.is_some() { None } else { cache_note };
	let note = telemetry
		.as_ref()
		.and_then(|telemetry| {
			telemetry
				.note
				.clone()
				.or_else(|| spout_runtime_note(telemetry))
				.or_else(|| texture_runtime_note(telemetry))
		})
		.or(cache_note)
		.or_else(|| match &info.state {
			RendererState::Running | RendererState::Starting | RendererState::Degraded => telemetry
				.is_none()
				.then(|| format!("runtime status unavailable on {}", renderer.runtime_bus_key)),
			RendererState::Stopping | RendererState::Exited | RendererState::Crashed => None,
		});
	RendererRuntimeStatus {
		id: info.id,
		state: info.state.clone(),
		pid: info.pid.or_else(|| telemetry.as_ref().and_then(|telemetry| telemetry.pid)),
		connected: telemetry.as_ref().is_some_and(|telemetry| telemetry.connected),
		protocol: telemetry.as_ref().and_then(|telemetry| telemetry.protocol.clone()),
		control_capabilities: telemetry
			.as_ref()
			.map_or_else(Vec::new, |telemetry| telemetry.control_capabilities.clone()),
		scene_state: telemetry
			.as_ref()
			.map(|telemetry| telemetry.scene_state.clone())
			.filter(|state| !state.is_empty())
			.unwrap_or_else(|| "unknown".to_string()),
		uptime_secs: telemetry.as_ref().map_or(info.uptime_secs, |telemetry| telemetry.uptime_secs),
		fps: telemetry.as_ref().and_then(|telemetry| telemetry.fps),
		target_fps: telemetry.as_ref().and_then(|telemetry| telemetry.target_fps),
		frame_target_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_target_ms),
		cpu_ms: telemetry.as_ref().and_then(|telemetry| telemetry.cpu_ms),
		frame_wall_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_wall_ms),
		frame_wall_max_recent_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_wall_max_recent_ms),
		frame_wall_spike_count_recent: telemetry.as_ref().and_then(|telemetry| telemetry.frame_wall_spike_count_recent),
		frame_cpu_total_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_cpu_total_ms),
		frame_motion_apply_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_motion_apply_ms),
		frame_dynamics_step_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_dynamics_step_ms),
		frame_globals_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_globals_ms),
		frame_surface_acquire_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_surface_acquire_ms),
		frame_target_prepare_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_target_prepare_ms),
		frame_draw_state_refresh_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_draw_state_refresh_ms),
		frame_scene_world_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_scene_world_ms),
		frame_draw_skin_palette_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_draw_skin_palette_ms),
		frame_draw_skin_palette_write_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_draw_skin_palette_write_ms),
		frame_draw_fur_source_vertices_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_draw_fur_source_vertices_ms),
		frame_draw_expression_values_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_draw_expression_values_ms),
		frame_draw_morph_weights_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_draw_morph_weights_ms),
		frame_draw_transform_loop_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_draw_transform_loop_ms),
		frame_bone_collider_debug_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_bone_collider_debug_ms),
		frame_command_encode_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_command_encode_ms),
		frame_submit_present_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_submit_present_ms),
		frame_spout_cpu_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_spout_cpu_ms),
		frame_contact_eval_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_contact_eval_ms),
		frame_runtime_action_eval_ms: telemetry.as_ref().and_then(|telemetry| telemetry.frame_runtime_action_eval_ms),
		gpu_ms: telemetry.as_ref().and_then(|telemetry| telemetry.gpu_ms),
		ram_mb: telemetry.as_ref().and_then(|telemetry| telemetry.ram_mb),
		surface_width: telemetry
			.as_ref()
			.and_then(|telemetry| telemetry.surface_width)
			.or(info.spout_width),
		surface_height: telemetry
			.as_ref()
			.and_then(|telemetry| telemetry.surface_height)
			.or(info.spout_height),
		aa: telemetry.as_ref().and_then(|telemetry| telemetry.aa.clone()),
		texture_resolution_limit: telemetry.as_ref().and_then(|telemetry| telemetry.texture_resolution_limit.clone()),
		texture_compression: telemetry.as_ref().and_then(|telemetry| telemetry.texture_compression.clone()),
		mipmap_filter: telemetry.as_ref().and_then(|telemetry| telemetry.mipmap_filter.clone()),
		processed_texture_cache: telemetry.as_ref().and_then(|telemetry| telemetry.processed_texture_cache),
		texture_summary: telemetry.as_ref().and_then(|telemetry| telemetry.texture_summary.clone()),
		wardrobe_asset_upload: telemetry.as_ref().and_then(|telemetry| telemetry.wardrobe_asset_upload.clone()),
		active_wardrobe_set: telemetry.as_ref().and_then(|telemetry| telemetry.active_wardrobe_set.clone()),
		spout_available: telemetry.as_ref().is_some_and(|telemetry| telemetry.spout_available),
		spout_enabled: telemetry.as_ref().map_or(info.spout_enabled, |telemetry| telemetry.spout_enabled),
		spout_name: telemetry
			.as_ref()
			.and_then(|telemetry| telemetry.spout_name.clone())
			.or_else(|| info.spout_name.clone()),
		spout_width: telemetry.as_ref().and_then(|telemetry| telemetry.spout_width).or(info.spout_width),
		spout_height: telemetry
			.as_ref()
			.and_then(|telemetry| telemetry.spout_height)
			.or(info.spout_height),
		spout_frames_attempted: telemetry.as_ref().map_or(0, |telemetry| telemetry.spout_frames_attempted),
		spout_frames_sent: telemetry.as_ref().map_or(0, |telemetry| telemetry.spout_frames_sent),
		spout_frame_failures: telemetry.as_ref().map_or(0, |telemetry| telemetry.spout_frame_failures),
		spout_consecutive_failures: telemetry.as_ref().map_or(0, |telemetry| telemetry.spout_consecutive_failures),
		spout_last_send_ok: telemetry.as_ref().and_then(|telemetry| telemetry.spout_last_send_ok),
		spout_last_readback_ms: telemetry.as_ref().and_then(|telemetry| telemetry.spout_last_readback_ms),
		spout_last_send_ms: telemetry.as_ref().and_then(|telemetry| telemetry.spout_last_send_ms),
		spout_last_total_ms: telemetry.as_ref().and_then(|telemetry| telemetry.spout_last_total_ms),
		spout_sender_initialized: telemetry.as_ref().and_then(|telemetry| telemetry.spout_sender_initialized),
		spout_sender_width: telemetry.as_ref().and_then(|telemetry| telemetry.spout_sender_width),
		spout_sender_height: telemetry.as_ref().and_then(|telemetry| telemetry.spout_sender_height),
		expression_presets: telemetry
			.as_ref()
			.map_or_else(Vec::new, |telemetry| telemetry.expression_presets.clone()),
		look_at_enabled: telemetry.as_ref().is_some_and(|telemetry| telemetry.look_at_enabled),
		look_at_clamp_deg: telemetry.as_ref().and_then(|telemetry| telemetry.look_at_clamp_deg),
		apply_vmc_root_translation: telemetry.as_ref().is_some_and(|telemetry| telemetry.apply_vmc_root_translation),
		unmotion_zenoh_enabled: telemetry.as_ref().is_some_and(|telemetry| telemetry.unmotion_zenoh_enabled),
		unmotion_zenoh_key: telemetry
			.as_ref()
			.map(|telemetry| telemetry.unmotion_zenoh_key.clone())
			.unwrap_or_else(|| info.unmotion_zenoh_key.clone().unwrap_or_default()),
		unmotion_zenoh_received_frames: telemetry.as_ref().map_or(0, |telemetry| telemetry.unmotion_zenoh_received_frames),
		motion_applied_frames: telemetry.as_ref().map_or(0, |telemetry| telemetry.motion_applied_frames),
		lip_sync_status: telemetry.as_ref().and_then(|t| t.lip_sync_status.clone()),
		audio_link_texture_needed: telemetry.as_ref().is_some_and(|telemetry| telemetry.audio_link_texture_needed),
		primary_motion_source: telemetry
			.as_ref()
			.map(|telemetry| telemetry.primary_motion_source.clone())
			.filter(|s| !s.is_empty())
			.unwrap_or_else(|| info.primary_motion_source.clone()),
		show_axes: telemetry.as_ref().is_some_and(|telemetry| telemetry.show_axes),
		show_bone_colliders: telemetry.as_ref().is_some_and(|telemetry| telemetry.show_bone_colliders),
		bone_collider_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.bone_collider_count),
		bone_collider_source: telemetry
			.as_ref()
			.map(|telemetry| telemetry.bone_collider_source.clone())
			.unwrap_or_else(|| "off".to_string()),
		dynamics_group_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_group_count),
		dynamics_enabled_group_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_enabled_group_count),
		dynamics_source_enabled_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_source_enabled_group_count),
		dynamics_enabled_override_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_enabled_override_count),
		dynamics_vrm_spring_bone_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_vrm_spring_bone_group_count),
		dynamics_vrc_physbone_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_vrc_physbone_group_count),
		dynamics_unknown_group_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_unknown_group_count),
		dynamics_limit_group_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_limit_group_count),
		dynamics_angle_limit_group_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_angle_limit_group_count),
		dynamics_stretch_limit_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_stretch_limit_group_count),
		dynamics_rotation_translation_writeback_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_rotation_translation_writeback_group_count),
		dynamics_translation_writeback_candidate_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_translation_writeback_candidate_count),
		dynamics_translation_writeback_target_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_translation_writeback_target_count),
		dynamics_stretch_translation_writeback_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_stretch_translation_writeback_group_count),
		dynamics_stretch_translation_writeback_target_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_stretch_translation_writeback_target_group_count),
		dynamics_grabbing_enabled_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_grabbing_enabled_group_count),
		dynamics_posing_enabled_group_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_posing_enabled_group_count),
		dynamics_collider_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_collider_count),
		dynamics_vrm_spring_bone_collider_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_vrm_spring_bone_collider_count),
		dynamics_vrc_physbone_collider_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_vrc_physbone_collider_count),
		dynamics_unknown_collider_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_unknown_collider_count),
		dynamics_surface_constraint_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_surface_constraint_count),
		dynamics_collision_projection_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_collision_projection_count),
		dynamics_collision_projection_source_ids: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_collision_projection_source_ids.clone())
			.unwrap_or_default(),
		dynamics_collision_projection_collider_paths: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_collision_projection_collider_paths.clone())
			.unwrap_or_default(),
		dynamics_collision_projection_collider_path_counts: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_collision_projection_collider_path_counts.clone())
			.unwrap_or_default(),
		dynamics_collision_projection_top_collider_path: telemetry
			.as_ref()
			.and_then(|telemetry| telemetry.dynamics_collision_projection_top_collider_path.clone()),
		dynamics_collision_projection_top_collider_count: telemetry
			.as_ref()
			.and_then(|telemetry| telemetry.dynamics_collision_projection_top_collider_count),
		dynamics_contact_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_contact_count),
		dynamics_vrc_contact_sender_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_vrc_contact_sender_count),
		dynamics_vrc_contact_receiver_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_vrc_contact_receiver_count),
		dynamics_contact_parameter_declaration_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_contact_parameter_declaration_count),
		dynamics_contact_probe_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_contact_probe_count),
		dynamics_contact_probe_would_emit_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_contact_probe_would_emit_count),
		dynamics_contact_parameter_emission_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_contact_parameter_emission_count),
		dynamics_contact_parameter_emitted_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_contact_parameter_emitted_count),
		dynamics_contact_parameter_reset_to_zero_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_contact_parameter_reset_to_zero_count),
		dynamics_constraint_ref_count: telemetry.as_ref().map_or(0, |telemetry| telemetry.dynamics_constraint_ref_count),
		dynamics_vrc_constraint_ref_count: telemetry
			.as_ref()
			.map_or(0, |telemetry| telemetry.dynamics_vrc_constraint_ref_count),
		runtime_parameter_definitions: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_parameter_definitions.clone())
			.unwrap_or_default(),
		runtime_parameter_conflicts: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_parameter_conflicts.clone())
			.unwrap_or_default(),
		runtime_actions: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_actions.clone())
			.unwrap_or_default(),
		runtime_action_target_write_collisions: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_action_target_write_collisions.clone())
			.unwrap_or_default(),
		runtime_action_restore_readiness: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_action_restore_readiness.clone())
			.unwrap_or_default(),
		runtime_action_restore_baseline_candidates: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_action_restore_baseline_candidates.clone())
			.unwrap_or_default(),
		runtime_action_restore_baseline_capture_plan: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_action_restore_baseline_capture_plan.clone())
			.unwrap_or_default(),
		runtime_action_restore_apply_plan: telemetry
			.as_ref()
			.map(|telemetry| telemetry.runtime_action_restore_apply_plan.clone())
			.unwrap_or_default(),
		menu_action_candidates: telemetry
			.as_ref()
			.map(|telemetry| telemetry.menu_action_candidates.clone())
			.unwrap_or_default(),
		menu_wardrobe_candidates: telemetry
			.as_ref()
			.map(|telemetry| telemetry.menu_wardrobe_candidates.clone())
			.unwrap_or_default(),
		contact_parameter_declarations: telemetry
			.as_ref()
			.map(|telemetry| telemetry.contact_parameter_declarations.clone())
			.unwrap_or_default(),
		contact_parameter_emission_enabled: telemetry
			.as_ref()
			.is_some_and(|telemetry| telemetry.contact_parameter_emission_enabled),
		contact_parameter_emissions: telemetry
			.as_ref()
			.map(|telemetry| telemetry.contact_parameter_emissions.clone())
			.unwrap_or_default(),
		contact_probes: telemetry
			.as_ref()
			.map(|telemetry| telemetry.contact_probes.clone())
			.unwrap_or_default(),
		dynamics_response_categories: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_response_categories.clone())
			.unwrap_or_default(),
		dynamics_response_groups: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_response_groups.clone())
			.unwrap_or_default(),
		dynamics_groups: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_groups.clone())
			.unwrap_or_default(),
		dynamics_interaction_hooks: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_interaction_hooks.clone())
			.unwrap_or_default(),
		dynamics_colliders: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_colliders.clone())
			.unwrap_or_default(),
		dynamics_constraint_refs: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_constraint_refs.clone())
			.unwrap_or_default(),
		dynamics_warnings: telemetry
			.as_ref()
			.map(|telemetry| telemetry.dynamics_warnings.clone())
			.unwrap_or_default(),
		camera_locked: telemetry.as_ref().is_some_and(|telemetry| telemetry.camera_locked),
		window_focused: telemetry.as_ref().is_some_and(|telemetry| telemetry.window_focused),
		window_activation_seq: telemetry.as_ref().map_or(0, |telemetry| telemetry.window_activation_seq),
		minimized: telemetry.as_ref().is_some_and(|telemetry| telemetry.minimized),
		camera: telemetry.as_ref().and_then(|telemetry| telemetry.camera),
		clear_color: telemetry.as_ref().map(|telemetry| telemetry.clear_color).unwrap_or_default(),
		transparent_window: telemetry.as_ref().is_some_and(|telemetry| telemetry.transparent_window),
		input_passthrough: telemetry.as_ref().is_some_and(|telemetry| telemetry.input_passthrough),
		startup_phase: telemetry.as_ref().and_then(|telemetry| telemetry.startup_phase.clone()),
		startup_progress: telemetry.as_ref().and_then(|telemetry| telemetry.startup_progress),
		startup_message: telemetry.as_ref().and_then(|telemetry| telemetry.startup_message.clone()),
		note,
	}
}

fn spout_runtime_note(telemetry: &RendererRuntimeTelemetry) -> Option<String> {
	if !telemetry.spout_enabled {
		return None;
	}
	if telemetry.spout_consecutive_failures > 0 {
		return Some(format!(
			"Spout2 send failed for {} consecutive frame(s)",
			telemetry.spout_consecutive_failures
		));
	}
	if telemetry.spout_sender_initialized == Some(false) {
		return Some("Spout2 sender is not initialized".to_string());
	}
	if let (Some(requested_width), Some(requested_height), Some(sender_width), Some(sender_height)) = (
		telemetry.spout_width,
		telemetry.spout_height,
		telemetry.spout_sender_width,
		telemetry.spout_sender_height,
	) {
		if requested_width != sender_width || requested_height != sender_height {
			return Some(format!(
				"Spout2 sender size {sender_width} x {sender_height} differs from requested {requested_width} x {requested_height}"
			));
		}
	}
	None
}

fn texture_runtime_note(telemetry: &RendererRuntimeTelemetry) -> Option<String> {
	let summary = telemetry.texture_summary.as_ref()?;
	if summary.cubemap_fallback_count > 0 {
		return Some(format!(
			"Cubemap upload used fallback for {}/{} cube texture(s); re-export or check sourceLayout metadata",
			summary.cubemap_fallback_count, summary.cubemap_count
		));
	}
	if telemetry.texture_compression.as_deref() == Some("source") {
		return None;
	}
	if summary.compression_fallback_count == 0 {
		return None;
	}
	let fallback = summary.compression_fallback_count;
	if summary.compressed_count == 0 && !summary.compression_bc_supported {
		return Some(format!(
			"Texture compression fell back to RGBA for {fallback} image(s) because BC upload is unavailable"
		));
	}
	if summary.compressed_count == 0 {
		return Some(format!("Texture compression kept {fallback} requested image(s) as RGBA"));
	}
	Some(format!(
		"Texture compression used {} image(s), kept {fallback} as RGBA",
		summary.compressed_count
	))
}

fn cached_runtime_telemetry(renderer: &ManagedRenderer) -> (Option<RendererRuntimeTelemetry>, Option<String>) {
	let Ok(cache) = renderer.runtime_status_cache.lock() else {
		return (None, Some("runtime status cache unavailable".to_string()));
	};
	if let (Some(telemetry), Some(updated_at)) = (&cache.telemetry, cache.updated_at) {
		if updated_at.elapsed() <= Duration::from_secs(2) {
			return (Some(telemetry.clone()), None);
		}
		return (
			None,
			Some(format!(
				"runtime status stream stale for {:.1}s",
				updated_at.elapsed().as_secs_f32()
			)),
		);
	}
	(None, cache.last_error.clone())
}

fn runtime_session_id() -> &'static str {
	RUNTIME_SESSION_ID
		.get_or_init(|| {
			let pid = std::process::id();
			let millis = SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.map(|duration| duration.as_millis())
				.unwrap_or_default();
			format!("{pid}-{millis}")
		})
		.as_str()
}

fn renderer_runtime_bus_key(renderer_id: u32) -> String {
	format!("un-avatar/runtime/{}/renderer/{renderer_id}", runtime_session_id())
}

fn standalone_renderer_runtime_bus_key(manifest_path: &Path) -> String {
	format!("un-avatar/runtime/standalone/{:016x}", stable_manifest_path_hash(manifest_path))
}

fn stable_manifest_path_hash(path: &Path) -> u64 {
	let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
	let key = canonical.display().to_string().replace('\\', "/").to_ascii_lowercase();
	let mut hash = 0xcbf2_9ce4_8422_2325u64;
	for byte in key.as_bytes() {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(0x1000_0000_01b3);
	}
	hash
}

#[cfg(test)]
fn read_runtime_telemetry(address: SocketAddr) -> Result<RendererRuntimeTelemetry, String> {
	use std::io::Read as _;
	let mut stream = std::net::TcpStream::connect_timeout(&address, Duration::from_millis(80))
		.map_err(|e| format!("connect runtime status {address}: {e}"))?;
	stream
		.set_read_timeout(Some(Duration::from_millis(120)))
		.map_err(|e| format!("runtime status timeout: {e}"))?;
	let mut text = String::new();
	stream
		.read_to_string(&mut text)
		.map_err(|e| format!("read runtime status {address}: {e}"))?;
	serde_json::from_str(&text).map_err(|e| format!("parse runtime status {address}: {e}"))
}

fn spawn_runtime_status_stream(
	base_key: String,
	renderer_id: u32,
	manifest_path: String,
) -> (Arc<Mutex<RendererRuntimeTelemetryCache>>, Arc<AtomicBool>) {
	let cache = Arc::new(Mutex::new(RendererRuntimeTelemetryCache::default()));
	let stop = Arc::new(AtomicBool::new(false));
	let thread_cache = Arc::clone(&cache);
	let thread_stop = Arc::clone(&stop);
	std::thread::spawn(move || {
		while !thread_stop.load(Ordering::Acquire) {
			if let Err(error) = read_runtime_telemetry_stream(&base_key, renderer_id, &manifest_path, &thread_cache, &thread_stop) {
				if let Ok(mut cache) = thread_cache.lock() {
					cache.last_error = Some(error);
				}
			}
			for _ in 0..10 {
				if thread_stop.load(Ordering::Acquire) {
					return;
				}
				std::thread::sleep(Duration::from_millis(50));
			}
		}
	});
	(cache, stop)
}

fn read_runtime_telemetry_stream(
	base_key: &str,
	_renderer_id: u32,
	_manifest_path: &str,
	cache: &Arc<Mutex<RendererRuntimeTelemetryCache>>,
	stop: &AtomicBool,
) -> Result<(), String> {
	use un_link_session::Wait as _;
	let diagnose = env::var_os("UN_AVATAR_RUNTIME_BUS_DIAGNOSTICS").is_some();
	if diagnose {
		eprintln!("runtime-bus review open begin: {base_key}");
	}
	// Share the process's peer session with control traffic. Per-renderer sessions
	// create redundant discovery meshes even though their subscriptions are distinct.
	let session = runtime_control_session()?;
	if diagnose {
		eprintln!("runtime-bus review open ready: {base_key}");
	}
	let status_key = format!("{base_key}/status");
	let subscriber = session
		.declare_subscriber(&status_key)
		.wait()
		.map_err(|e| format!("subscribe runtime status {status_key}: {e}"))?;
	if diagnose {
		eprintln!("runtime-bus review subscribed: {status_key}");
	}
	let mut received_first = false;
	let mut last_activation_seq = cache
		.lock()
		.ok()
		.and_then(|cache| cache.telemetry.as_ref().map(|telemetry| telemetry.window_activation_seq))
		.unwrap_or(0);
	loop {
		if stop.load(Ordering::Acquire) {
			return Ok(());
		}
		let Some(sample) = subscriber
			.recv_timeout(Duration::from_millis(250))
			.map_err(|e| format!("read runtime status {status_key}: {e}"))?
		else {
			continue;
		};
		if diagnose && !received_first {
			eprintln!("runtime-bus review first sample: {status_key}");
			received_first = true;
		}
		let telemetry = serde_json::from_slice::<RendererRuntimeTelemetry>(&sample.payload().to_bytes())
			.map_err(|e| format!("parse runtime status {status_key}: {e}"))?;
		if telemetry.window_focused && telemetry.window_activation_seq > last_activation_seq {
			last_activation_seq = telemetry.window_activation_seq;
		}
		let mut cache = cache.lock().map_err(|_| "runtime status cache poisoned".to_string())?;
		cache.telemetry = Some(telemetry);
		cache.updated_at = Some(Instant::now());
		cache.last_error = None;
	}
}

fn send_managed_renderer_control(renderer: &ManagedRenderer, command: &RendererControlCommand) -> Result<(), String> {
	send_renderer_control_bus(&renderer.runtime_bus_key, command)
}

fn send_managed_renderer_shutdown(renderer: &ManagedRenderer) -> Result<(), String> {
	let runtime_bus_key = renderer.runtime_bus_key.clone();
	std::thread::Builder::new()
		.name("un-avatar-renderer-shutdown-publish".into())
		.spawn(move || {
			let _ = send_renderer_control_bus_one_way(&runtime_bus_key, &RendererControlCommand::Shutdown);
		})
		.map(|_| ())
		.map_err(|e| format!("spawn renderer shutdown publisher: {e}"))
}

fn renderer_bone_collider_config(setting: &RendererDynamicsSetting) -> RendererBoneColliderConfig {
	RendererBoneColliderConfig {
		enabled: setting.bone_colliders_enabled,
		radius_mm: RendererBoneColliderRadiiMm {
			head: setting.bone_collider_head,
			neck_chest: setting.bone_collider_neck_chest,
			torso: setting.bone_collider_torso,
			upper_arms: setting.bone_collider_upper_arms,
			lower_arms: setting.bone_collider_lower_arms,
			hands: setting.bone_collider_hands,
		},
	}
}

fn renderer_dynamics_setting_from_avatar_setting(setting: &AvatarSetting) -> RendererDynamicsSetting {
	RendererDynamicsSetting {
		dynamics_enabled: setting.dynamics_enabled,
		dynamics_physics_configured: setting.dynamics_physics_configured,
		dynamics_simulation_hz: setting.dynamics_simulation_hz,
		dynamics_substeps: setting.dynamics_substeps,
		dynamics_surface_constraints_enabled: setting.dynamics_surface_constraints_enabled,
		dynamics_surface_constraint_topology_max_edge_distance_m: setting.dynamics_surface_constraint_topology_max_edge_distance_m,
		dynamics_surface_constraint_topology_max_mean_edge_distance_m: setting
			.dynamics_surface_constraint_topology_max_mean_edge_distance_m,
		dynamics_surface_constraint_spatial_max_distance_m: setting.dynamics_surface_constraint_spatial_max_distance_m,
		dynamics_surface_constraint_topology_stiffness: setting.dynamics_surface_constraint_topology_stiffness,
		dynamics_surface_constraint_spatial_stiffness: setting.dynamics_surface_constraint_spatial_stiffness,
		dynamics_surface_constraint_min_edge_count: setting.dynamics_surface_constraint_min_edge_count,
		dynamics_mesh_cloth_assist: setting.dynamics_mesh_cloth_assist.clone(),
		dynamics_category_overrides: setting.dynamics_category_overrides.clone(),
		dynamics_match_overrides: setting.dynamics_match_overrides.clone(),
		dynamics_collider_augment_overrides: setting.dynamics_collider_augment_overrides.clone(),
		dynamics_group_overrides: setting.dynamics_group_overrides.clone(),
		bone_colliders_enabled: setting.bone_colliders_enabled,
		bone_collider_head: setting.bone_collider_head,
		bone_collider_neck_chest: setting.bone_collider_neck_chest,
		bone_collider_torso: setting.bone_collider_torso,
		bone_collider_upper_arms: setting.bone_collider_upper_arms,
		bone_collider_lower_arms: setting.bone_collider_lower_arms,
		bone_collider_hands: setting.bone_collider_hands,
	}
}

fn finite_or(value: f32, fallback: f32) -> f32 {
	if value.is_finite() { value } else { fallback }
}

fn default_dynamics_surface_constraints_enabled_setting() -> bool {
	false
}

fn default_dynamics_surface_constraint_topology_max_edge_distance_m_setting() -> f32 {
	0.06
}

fn default_dynamics_surface_constraint_topology_max_mean_edge_distance_m_setting() -> f32 {
	0.03
}

fn default_dynamics_surface_constraint_spatial_max_distance_m_setting() -> f32 {
	0.012
}

fn default_dynamics_surface_constraint_topology_stiffness_setting() -> f32 {
	0.35
}

fn default_dynamics_surface_constraint_spatial_stiffness_setting() -> f32 {
	0.9
}

fn default_dynamics_surface_constraint_min_edge_count_setting() -> u32 {
	3
}

fn renderer_dynamics_physics_config(setting: &RendererDynamicsSetting) -> Option<RendererDynamicsPhysicsConfig> {
	if !setting.dynamics_physics_configured {
		return None;
	}
	let overrides: Vec<_> = setting
		.dynamics_category_overrides
		.iter()
		.filter_map(renderer_dynamics_category_override)
		.collect();
	Some(RendererDynamicsPhysicsConfig {
		time_mode: "time_based".to_string(),
		simulation_hz: setting.dynamics_simulation_hz.clamp(30.0, 240.0),
		substeps: setting.dynamics_substeps.clamp(1, 8),
		surface_constraints_enabled: setting.dynamics_surface_constraints_enabled,
		surface_constraint_topology_max_edge_distance_m: finite_or(
			setting.dynamics_surface_constraint_topology_max_edge_distance_m,
			default_dynamics_surface_constraint_topology_max_edge_distance_m_setting(),
		)
		.clamp(0.001, 0.2),
		surface_constraint_topology_max_mean_edge_distance_m: finite_or(
			setting.dynamics_surface_constraint_topology_max_mean_edge_distance_m,
			default_dynamics_surface_constraint_topology_max_mean_edge_distance_m_setting(),
		)
		.clamp(0.001, 0.2),
		surface_constraint_spatial_max_distance_m: finite_or(
			setting.dynamics_surface_constraint_spatial_max_distance_m,
			default_dynamics_surface_constraint_spatial_max_distance_m_setting(),
		)
		.clamp(0.001, 0.1),
		surface_constraint_topology_stiffness: finite_or(
			setting.dynamics_surface_constraint_topology_stiffness,
			default_dynamics_surface_constraint_topology_stiffness_setting(),
		)
		.clamp(0.0, 1.0),
		surface_constraint_spatial_stiffness: finite_or(
			setting.dynamics_surface_constraint_spatial_stiffness,
			default_dynamics_surface_constraint_spatial_stiffness_setting(),
		)
		.clamp(0.0, 1.0),
		surface_constraint_min_edge_count: setting.dynamics_surface_constraint_min_edge_count.clamp(1, 64),
		mesh_cloth_assist: setting.dynamics_mesh_cloth_assist.clone().map(normalize_mesh_cloth_assist_config),
		overrides,
		match_overrides: setting.dynamics_match_overrides.clone(),
		collider_augment_overrides: setting.dynamics_collider_augment_overrides.clone(),
		group_overrides: setting.dynamics_group_overrides.clone(),
	})
}

fn normalize_mesh_cloth_assist_config(config: RendererDynamicsMeshClothAssistConfig) -> RendererDynamicsMeshClothAssistConfig {
	RendererDynamicsMeshClothAssistConfig {
		enabled: config.enabled,
		body_dominance_threshold: config.body_dominance_threshold.clamp(0.05, 0.99),
		min_existing_dynamic_weight: config.min_existing_dynamic_weight.clamp(0.0, 0.95),
		seed_missing_dynamic_influence: config.seed_missing_dynamic_influence,
		max_assist_weight: config.max_assist_weight.clamp(0.0, 0.95),
		mesh_path_contains: config
			.mesh_path_contains
			.into_iter()
			.map(|value| value.trim().to_string())
			.filter(|value| !value.is_empty())
			.collect(),
	}
}

fn renderer_dynamics_category_override(override_setting: &DynamicsCategoryOverrideSetting) -> Option<RendererDynamicsCategoryOverride> {
	if override_setting.mode == "authored" {
		return None;
	}
	let solver = normalize_dynamics_solver(&override_setting.solver).unwrap_or_else(|| "verlet".to_string());
	Some(RendererDynamicsCategoryOverride {
		category: normalize_dynamics_category_id(&override_setting.category),
		params: RendererDynamicsPhysicsParams {
			solver: Some(solver),
			damping_half_life_ms: override_setting
				.damping_configured
				.then_some(override_setting.damping_half_life_ms.clamp(1.0, 10_000.0)),
			rest_response: override_setting
				.rest_response_configured
				.then_some(override_setting.rest_response.clamp(0.0, 1.0)),
			stiffness_hz: None,
			shape_preservation: override_setting
				.shape_preservation_configured
				.then_some(override_setting.shape_preservation.clamp(0.0, 1.0)),
			bounce_scale: override_setting
				.bounce_configured
				.then_some(override_setting.bounce_scale.clamp(0.0, 4.0)),
			stretch_range_scale: override_setting
				.stretch_range_configured
				.then_some(override_setting.stretch_range_scale.clamp(0.0, 4.0)),
			stretch_motion: override_setting
				.stretch_motion_configured
				.then_some(override_setting.stretch_motion.clamp(0.0, 1.0)),
			motion_coupling: override_setting
				.motion_coupling_configured
				.then_some(override_setting.motion_coupling.clamp(0.0, 1.0)),
			xpbd_compliance: override_setting
				.xpbd_compliance_configured
				.then_some(override_setting.xpbd_compliance.clamp(0.0, 10.0)),
			gravity_scale: None,
			drag_scale: None,
			constraint_iterations: override_setting
				.constraint_iterations_configured
				.then_some(override_setting.constraint_iterations.clamp(1, 32)),
		},
	})
}

fn renderer_dynamics_params_from_manifest_group_override(
	override_item: &ManifestDynamicsSolverGroupOverride,
) -> RendererDynamicsPhysicsParams {
	RendererDynamicsPhysicsParams {
		solver: override_item.solver.as_deref().and_then(normalize_dynamics_solver),
		damping_half_life_ms: override_item
			.damping_half_life_ms
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(1.0, 10_000.0)),
		rest_response: manifest_rest_response_override(override_item.rest_response, override_item.stiffness_hz),
		stiffness_hz: None,
		shape_preservation: override_item
			.shape_preservation
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 1.0)),
		bounce_scale: override_item
			.bounce_scale
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 4.0)),
		stretch_range_scale: override_item
			.stretch_range_scale
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 4.0)),
		stretch_motion: override_item
			.stretch_motion
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 1.0)),
		motion_coupling: override_item
			.motion_coupling
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 1.0)),
		xpbd_compliance: override_item
			.xpbd_compliance
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 10.0)),
		gravity_scale: None,
		drag_scale: override_item
			.drag_scale
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 10.0)),
		constraint_iterations: override_item.constraint_iterations.map(|value| value.clamp(1, 32)),
	}
}

fn renderer_dynamics_params_from_manifest_match_override(
	override_item: &ManifestDynamicsSolverMatchOverride,
) -> RendererDynamicsPhysicsParams {
	RendererDynamicsPhysicsParams {
		solver: override_item.solver.as_deref().and_then(normalize_dynamics_solver),
		damping_half_life_ms: override_item
			.damping_half_life_ms
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(1.0, 10_000.0)),
		rest_response: manifest_rest_response_override(override_item.rest_response, override_item.stiffness_hz),
		stiffness_hz: None,
		shape_preservation: override_item
			.shape_preservation
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 1.0)),
		bounce_scale: override_item
			.bounce_scale
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 4.0)),
		stretch_range_scale: override_item
			.stretch_range_scale
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 4.0)),
		stretch_motion: override_item
			.stretch_motion
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 1.0)),
		motion_coupling: override_item
			.motion_coupling
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 1.0)),
		xpbd_compliance: override_item
			.xpbd_compliance
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 10.0)),
		gravity_scale: None,
		drag_scale: override_item
			.drag_scale
			.filter(|value| value.is_finite())
			.map(|value| value.clamp(0.0, 10.0)),
		constraint_iterations: override_item.constraint_iterations.map(|value| value.clamp(1, 32)),
	}
}

fn manifest_path_key(path: &str) -> String {
	path.replace('\\', "/").to_ascii_lowercase()
}

fn renderer_matches_profile(renderer: &RendererInstance, profile_id: &str, manifest: &str) -> bool {
	match renderer.profile_id.as_deref() {
		Some(id) => id == profile_id,
		None => same_manifest_path(renderer.manifest_path.as_deref(), manifest),
	}
}

fn same_manifest_path(left: Option<&str>, right: &str) -> bool {
	left.map(|left| manifest_path_key(left) == manifest_path_key(right))
		.unwrap_or(false)
}

fn send_renderer_command_to_matching_renderers(
	setting: &AvatarSetting,
	state: &Mutex<SupervisorState>,
	command: &RendererControlCommand,
) -> Result<usize, String> {
	let state = state.lock().map_err(|_| "supervisor state poisoned".to_string())?;
	let mut applied = 0;
	let mut failures = Vec::new();
	for renderer in state.renderers.values().filter(|renderer| {
		!matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed)
			&& renderer_matches_profile(&renderer.info, &setting.id, &setting.manifest_path)
	}) {
		match send_managed_renderer_control(renderer, command) {
			Ok(()) => applied += 1,
			Err(error) => failures.push(format!("{}: {error}", renderer.info.name)),
		}
	}
	if applied == 0 && !failures.is_empty() {
		return Err(failures.join("; "));
	}
	Ok(applied)
}

fn apply_avatar_outline_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetAvatarOutline {
			policy: Some(setting.outline_policy.clone()),
			r#type: Some(setting.outline_type.clone()),
			width: setting.outline_width,
			color: setting.outline_color,
			lighting_mix: setting.outline_lighting_mix,
			roundness: setting.outline_roundness,
		},
	)
}

fn apply_lighting_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetLighting {
			environment_enabled: Some(setting.lighting_environment_enabled),
			environment_color: Some(setting.lighting_environment_color),
			environment_intensity: Some(setting.lighting_environment_intensity),
			directional_enabled: Some(setting.lighting_directional_enabled),
			directional_color: Some(setting.lighting_directional_color),
			directional_intensity: Some(setting.lighting_directional_intensity),
			directional_azimuth_deg: Some(setting.lighting_directional_azimuth_deg),
			directional_elevation_deg: Some(setting.lighting_directional_elevation_deg),
			directional_follow_camera_yaw: Some(setting.lighting_directional_follow_camera_yaw),
			directional_follow_camera_pitch: Some(setting.lighting_directional_follow_camera_pitch),
		},
	)
}

fn apply_environment_color_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetEnvironmentColor {
			exposure: Some(setting.color_exposure),
			contrast: Some(setting.color_contrast),
			saturation: Some(setting.color_saturation),
			look: Some(setting.color_look.clone()),
			intensity: Some(setting.color_look_intensity),
			temperature: Some(setting.color_temperature),
			tint: Some(setting.color_tint),
		},
	)
}

fn apply_bloom_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetBloom {
			enabled: Some(setting.bloom_enabled),
			strength: Some(setting.bloom_strength),
			threshold: Some(setting.bloom_threshold),
			radius: Some(setting.bloom_radius),
			quality: Some(setting.bloom_quality.clone()),
		},
	)
}

fn apply_ssao_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetSsao {
			enabled: Some(setting.ssao_enabled),
			strength: Some(setting.ssao_strength),
			radius: Some(setting.ssao_radius),
			bias: Some(setting.ssao_bias),
			range: Some(setting.ssao_range),
		},
	)
}

fn apply_contact_shadow_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetContactShadow {
			enabled: Some(setting.contact_shadow_enabled),
			strength: Some(setting.contact_shadow_strength),
			radius: Some(setting.contact_shadow_radius),
			softness: Some(setting.contact_shadow_softness),
			height: Some(setting.contact_shadow_height),
		},
	)
}

fn apply_animator_profile_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetAnimatorProfile {
			actions: setting.animator_actions.clone(),
			bindings: setting.animator_bindings.clone(),
		},
	)
}

fn apply_input_bindings_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetInputBindings {
			wardrobe_bindings: setting.wardrobe_bindings.clone(),
			animator_bindings: setting.animator_bindings.clone(),
		},
	)
}

fn apply_wardrobe_transition_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetWardrobeTransition {
			billboard_anchor: setting.wardrobe_billboard_anchor.clone(),
			billboard_y_offset_mm: setting.wardrobe_billboard_y_offset_mm,
		},
	)
}

fn apply_dynamics_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	let dynamics_setting = renderer_dynamics_setting_from_avatar_setting(setting);
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetDynamics {
			enabled: dynamics_setting.dynamics_enabled,
			bone_colliders: renderer_bone_collider_config(&dynamics_setting),
			physics_config: renderer_dynamics_physics_config(&dynamics_setting),
		},
	)
}

fn apply_spout_output_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetSpoutOutput {
			enabled: setting.spout_enabled,
			name: setting.spout_name.clone(),
			width: setting.spout_width,
			height: setting.spout_height,
		},
	)
}

fn apply_target_fps_to_matching_renderers(setting: &AvatarSetting, state: &Mutex<SupervisorState>) -> Result<usize, String> {
	send_renderer_command_to_matching_renderers(
		setting,
		state,
		&RendererControlCommand::SetTargetFps {
			target_fps: clamp_target_fps(setting.target_fps),
		},
	)
}

fn drop_renderer_control_session(renderer: &ManagedRenderer) {
	let _ = renderer;
}

#[derive(Serialize)]
struct RuntimeBusControlRequest {
	request_id: String,
	command: serde_json::Value,
}

#[derive(Deserialize)]
struct RuntimeBusControlResponse {
	request_id: String,
	ok: bool,
	error: Option<String>,
}

fn runtime_control_request(command: &RendererControlCommand) -> Result<RuntimeBusControlRequest, String> {
	let request_id = format!(
		"{}-{}",
		std::process::id(),
		SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map(|duration| duration.as_nanos())
			.unwrap_or_default()
	);
	Ok(RuntimeBusControlRequest {
		request_id,
		command: serde_json::to_value(command).map_err(|e| format!("serialize renderer control command: {e}"))?,
	})
}

// Unit tests must not advertise peers on the LAN or discover live renderers.
// The separate transport probe exercises discovery explicitly.

fn runtime_control_session() -> Result<un_link_session::Session, String> {
	if review_environment::ENABLED && !review_environment::RUNTIME_ENABLED {
		return Err("Renderer bus disabled in isolated UI review".into());
	}
	let cell = RUNTIME_CONTROL_SESSION.get_or_init(|| Mutex::new(None));
	// Serialize first initialization too: concurrent status/prewarm callers must
	// not open several transient peer sessions before keeping only one.
	let mut session = cell.lock().map_err(|_| "runtime control session poisoned".to_string())?;
	if let Some(session) = session.as_ref() {
		return Ok(session.clone());
	}
	#[cfg(not(test))]
	let opened = un_avatar_zenoh::open_sender();
	#[cfg(test)]
	let opened = un_link_session::isolated();
	let opened = opened.map_err(|e| format!("open renderer control bus: {e}"))?;
	*session = Some(opened.clone());
	Ok(opened)
}

fn prewarm_runtime_control_session() {
	if review_environment::ENABLED && !review_environment::RUNTIME_ENABLED {
		return;
	}
	let _ = std::thread::Builder::new()
		.name("un-avatar-runtime-control-prewarm".into())
		.spawn(|| {
			let _ = runtime_control_session();
		});
}

fn publish_runtime_control_request(base_key: &str, request: &RuntimeBusControlRequest) -> Result<(), String> {
	let control_key = format!("{base_key}/control");
	let session = runtime_control_session()?;
	let request_json = serde_json::to_string(request).map_err(|e| format!("serialize renderer control request: {e}"))?;
	publish_ready_runtime_control(&session, &control_key, request_json)
}

fn publish_ready_runtime_control(session: &un_link_session::Session, control_key: &str, request_json: String) -> Result<(), String> {
	use un_link_session::Wait as _;
	let publisher = session
		.declare_publisher(control_key)
		.wait()
		.map_err(|e| format!("declare renderer control {control_key}: {e}"))?;
	let deadline = Instant::now() + Duration::from_secs(10);
	loop {
		if publisher
			.matching_status()
			.wait()
			.map_err(|e| format!("check renderer control subscriber {control_key}: {e}"))?
			.matching()
		{
			break;
		}
		if Instant::now() >= deadline {
			return Err(format!("renderer control subscriber not ready on {control_key}; request not sent"));
		}
		std::thread::sleep(Duration::from_millis(20));
	}
	// A publish accepted by the local session is not proof of a remote recipient.
	// Wait before the first send; never blindly replay potentially non-idempotent actions.
	publisher
		.put(request_json)
		.wait()
		.map_err(|e| format!("publish renderer control {control_key}: {e}"))
}

fn send_renderer_control_bus_one_way(base_key: &str, command: &RendererControlCommand) -> Result<(), String> {
	let request = runtime_control_request(command)?;
	publish_runtime_control_request(base_key, &request)
}

fn send_renderer_control_bus(base_key: &str, command: &RendererControlCommand) -> Result<(), String> {
	use un_link_session::Wait as _;
	let request = runtime_control_request(command)?;
	let response_key = format!("{base_key}/control/response/{}", request.request_id);
	let session = runtime_control_session()?;
	let response_subscriber = session
		.declare_subscriber(&response_key)
		.wait()
		.map_err(|e| format!("subscribe renderer control response {response_key}: {e}"))?;
	let control_key = format!("{base_key}/control");
	let request_json = serde_json::to_string(&request).map_err(|e| format!("serialize renderer control request: {e}"))?;
	publish_ready_runtime_control(&session, &control_key, request_json)?;
	let Some(sample) = response_subscriber
		.recv_timeout(Duration::from_secs(10))
		.map_err(|e| format!("read renderer control response {response_key}: {e}"))?
	else {
		return Err(format!("renderer control response timeout on {response_key}"));
	};
	let response = serde_json::from_slice::<RuntimeBusControlResponse>(&sample.payload().to_bytes())
		.map_err(|e| format!("parse renderer control response {response_key}: {e}"))?;
	if response.request_id != request.request_id {
		return Err(format!("renderer control response id mismatch: {}", response.request_id));
	}
	if response.ok {
		Ok(())
	} else {
		Err(response.error.unwrap_or_else(|| "renderer control failed".to_string()))
	}
}

#[cfg(test)]
fn send_renderer_control_session(
	session: &Arc<Mutex<Option<std::net::TcpStream>>>,
	address: SocketAddr,
	command: &RendererControlCommand,
) -> Result<(), String> {
	let command = serde_json::to_string(command).map_err(|e| format!("serialize renderer control command: {e}"))?;
	let mut session = session.lock().map_err(|_| "renderer control session poisoned".to_string())?;
	if let Some(stream) = session.as_mut() {
		match send_renderer_control_on_stream(address, stream, &command) {
			Ok(()) => return Ok(()),
			Err(_) => {
				let _ = stream.shutdown(std::net::Shutdown::Both);
				*session = None;
			}
		}
	}
	let mut stream = connect_renderer_control_stream(address)?;
	send_renderer_control_on_stream(address, &mut stream, &command)?;
	*session = Some(stream);
	Ok(())
}

#[cfg(test)]
fn send_renderer_control(address: SocketAddr, command: &RendererControlCommand) -> Result<(), String> {
	let mut stream = connect_renderer_control_stream(address)?;
	let command = serde_json::to_string(command).map_err(|e| format!("serialize renderer control command: {e}"))?;
	send_renderer_control_on_stream(address, &mut stream, &command)
}

#[cfg(test)]
fn connect_renderer_control_stream(address: SocketAddr) -> Result<std::net::TcpStream, String> {
	let stream = std::net::TcpStream::connect_timeout(&address, Duration::from_millis(120))
		.map_err(|e| format!("connect renderer control {address}: {e}"))?;
	stream
		.set_read_timeout(Some(Duration::from_millis(150)))
		.map_err(|e| format!("renderer control timeout: {e}"))?;
	stream
		.set_write_timeout(Some(Duration::from_millis(150)))
		.map_err(|e| format!("renderer control timeout: {e}"))?;
	Ok(stream)
}

#[cfg(test)]
fn send_renderer_control_on_stream(address: SocketAddr, stream: &mut std::net::TcpStream, command: &str) -> Result<(), String> {
	use std::io::Write as _;
	stream
		.write_all(format!("{command}\n").as_bytes())
		.map_err(|e| format!("write renderer control {address}: {e}"))?;
	stream.flush().map_err(|e| format!("flush renderer control {address}: {e}"))?;
	let reader = stream.try_clone().map_err(|e| format!("clone renderer control {address}: {e}"))?;
	let mut response = String::new();
	let bytes = BufReader::new(reader)
		.read_line(&mut response)
		.map_err(|e| format!("read renderer control {address}: {e}"))?;
	if bytes == 0 {
		return Err(format!("renderer control {address}: connection closed"));
	}
	if response.trim() == "ok" {
		Ok(())
	} else {
		Err(format!("renderer control {address}: {}", response.trim()))
	}
}

fn supervisor_build_info() -> SupervisorBuildInfo {
	SupervisorBuildInfo {
		supervisor_version: env!("CARGO_PKG_VERSION"),
		frontend_version: supervisor_frontend_version(),
		git_head: current_git_head(),
		current_exe: std::env::current_exe().ok().map(|path| path.display().to_string()),
		renderer_exe: renderer_executable_path().display().to_string(),
	}
}

fn supervisor_frontend_version() -> Option<String> {
	let text = fs::read_to_string(repo_root().join("apps").join("un-avatar-supervisor").join("package.json")).ok()?;
	let package: serde_json::Value = serde_json::from_str(&text).ok()?;
	package.get("version")?.as_str().map(str::to_string)
}

fn current_git_head() -> Option<String> {
	let git_dir = repo_root().join(".git");
	let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
	let head = head.trim();
	let Some(ref_name) = head.strip_prefix("ref: ") else {
		return Some(head.to_string());
	};
	fs::read_to_string(git_dir.join(ref_name)).ok().map(|sha| sha.trim().to_string())
}

fn refresh_renderer_states(state: &mut SupervisorState, crash_notifications: bool, app: Option<&tauri::AppHandle>) {
	let mut notifications = Vec::new();
	for renderer in state.renderers.values_mut() {
		renderer.info.uptime_secs = renderer.started_at.elapsed().as_secs();
		refresh_renderer_stderr(renderer);
		if matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed) {
			continue;
		}
		let Some(child) = renderer.child.as_mut() else {
			if renderer
				.attached_process_exit
				.as_ref()
				.is_some_and(|observer| observer.wait_until(Instant::now()).is_ok())
			{
				renderer.runtime_status_stream_stop.store(true, Ordering::Release);
				renderer.info.pid = None;
				renderer.info.state = RendererState::Exited;
			} else if !matches!(renderer.info.state, RendererState::Stopping) {
				renderer.info.state = RendererState::Running;
			}
			continue;
		};
		match child.try_wait() {
			Ok(Some(status)) => {
				renderer.runtime_status_stream_stop.store(true, Ordering::Release);
				renderer.info.exit_code = status.code();
				renderer.info.pid = None;
				renderer.info.state = if status.success() {
					RendererState::Exited
				} else {
					if crash_notifications && !renderer.crash_notified {
						renderer.crash_notified = true;
						notifications.push((renderer.info.name.clone(), status.code(), renderer.info.last_stderr.clone()));
					}
					RendererState::Crashed
				};
			}
			Ok(None) if matches!(renderer.info.state, RendererState::Stopping) => {}
			Ok(None) => renderer.info.state = RendererState::Running,
			Err(e) => {
				renderer.info.last_stderr = Some(e.to_string());
				renderer.info.state = RendererState::Degraded;
			}
		}
	}
	for (name, code, last_stderr) in notifications {
		let title = t!("notifications.renderer_crashed.title", name = &name).to_string();
		let body = last_stderr.unwrap_or_else(|| match code {
			Some(code) => t!("notifications.renderer_crashed.exit_code", code = code).to_string(),
			None => t!("notifications.renderer_crashed.no_exit_code").to_string(),
		});
		push_notification(state, NotificationLevel::Error, title.clone(), body.clone());
		if let Some(app) = app {
			show_native_notification(app, &title, &body);
		}
	}
	prune_stopped_renderer_history(state);
}

fn prune_stopped_renderer_history(state: &mut SupervisorState) {
	let stopped: Vec<u32> = state
		.renderers
		.iter()
		.filter_map(|(id, renderer)| matches!(renderer.info.state, RendererState::Exited | RendererState::Crashed).then_some(*id))
		.collect();
	let overflow = stopped.len().saturating_sub(MAX_STOPPED_RENDERER_HISTORY);
	for id in stopped.into_iter().take(overflow) {
		state.renderers.remove(&id);
	}
}

fn show_native_notification(app: &tauri::AppHandle, title: &str, body: &str) {
	if shell_integration::disabled() {
		return;
	}
	if let Err(error) = app.notification().builder().title(title).body(body).show() {
		eprintln!("un-avatar-supervisor: failed to show native notification: {error}");
	}
}

fn permission_state_label(state: PermissionState) -> &'static str {
	match state {
		PermissionState::Granted => "granted",
		PermissionState::Denied => "denied",
		PermissionState::Prompt => "prompt",
		PermissionState::PromptWithRationale => "prompt_with_rationale",
	}
}

fn push_notification(state: &mut SupervisorState, level: NotificationLevel, title: String, body: String) {
	state.next_notification_id = state.next_notification_id.saturating_add(1);
	state.notifications.push(AppNotification {
		id: state.next_notification_id,
		level,
		title,
		body,
		created_at_secs: current_unix_secs(),
	});
	let overflow = state.notifications.len().saturating_sub(40);
	if overflow > 0 {
		state.notifications.drain(0..overflow);
	}
}

fn current_unix_secs() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|duration| duration.as_secs())
		.unwrap_or_default()
}

fn spawn_stderr_tail(stderr: Option<ChildStderr>) -> Arc<Mutex<Vec<String>>> {
	let tail = Arc::new(Mutex::new(Vec::new()));
	let Some(stderr) = stderr else {
		return tail;
	};
	let thread_tail = Arc::clone(&tail);
	std::thread::spawn(move || {
		for line in BufReader::new(stderr).lines().map_while(Result::ok) {
			let Ok(mut tail) = thread_tail.lock() else {
				return;
			};
			tail.push(line);
			let overflow = tail.len().saturating_sub(MAX_RENDERER_LOG_LINES);
			if overflow > 0 {
				tail.drain(0..overflow);
			}
		}
	});
	tail
}

fn refresh_renderer_stderr(renderer: &mut ManagedRenderer) {
	let Ok(tail) = renderer.stderr_tail.lock() else {
		return;
	};
	renderer.info.stderr_tail = tail.clone();
	renderer.info.last_stderr = tail.last().cloned();
}

fn read_avatar_setting(path: &Path, storage: ProfileStorage) -> Result<AvatarSetting, String> {
	read_avatar_setting_inner(path, storage, true)
}

fn read_avatar_setting_summary(path: &Path, storage: ProfileStorage) -> Result<AvatarSetting, String> {
	read_avatar_setting_inner(path, storage, false)
}

fn read_avatar_setting_inner(path: &Path, storage: ProfileStorage, include_model_metadata: bool) -> Result<AvatarSetting, String> {
	let metadata = fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
	let modified_nanos = metadata
		.modified()
		.ok()
		.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
		.map(|duration| duration.as_nanos())
		.unwrap_or_default();
	let cache_key = format!(
		"{}|{:?}|{}",
		manifest_path_key(&path.display().to_string()),
		storage,
		if include_model_metadata { "detail" } else { "summary" }
	);
	if let Some(cached) = AVATAR_SETTING_CACHE
		.get_or_init(|| Mutex::new(BTreeMap::new()))
		.lock()
		.ok()
		.and_then(|cache| cache.get(&cache_key).cloned())
		.filter(|(size, modified, _)| *size == metadata.len() && *modified == modified_nanos)
		.map(|(_, _, setting)| setting)
	{
		return Ok(cached);
	}
	let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
	let manifest_value: toml::Value = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))?;
	let scene_cache_fingerprint = scene_cache_manifest_fingerprint_for_path(&manifest_value, path);
	let manifest: AvatarManifestSummary = toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))?;
	let background_color = manifest_background_color(&manifest);
	let animator_actions = manifest_animator_action_settings(manifest.animator.as_ref());
	let animator_bindings = manifest_animator_binding_settings(manifest.animator.as_ref());
	let wardrobe_shortcuts = manifest_wardrobe_shortcut_settings(manifest.wardrobe.as_ref());
	let wardrobe_bindings = manifest_wardrobe_binding_settings(manifest.wardrobe.as_ref());
	let wardrobe_billboard_anchor = manifest_wardrobe_billboard_anchor(manifest.wardrobe.as_ref());
	let wardrobe_billboard_y_offset_mm = manifest_wardrobe_billboard_y_offset_mm(manifest.wardrobe.as_ref());
	let profile = manifest.profile.unwrap_or_default();
	let scene_cache = profile.scene_cache.as_ref();
	let file_stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("avatar");
	let motion = motion_settings(manifest.motion.unwrap_or_default(), manifest.vmc_address, manifest.vmc_port);
	let pose = manifest.arm_pose.unwrap_or_default();
	let lip_sync = manifest.lip_sync.unwrap_or_default();
	let audio_link = audio_link_settings(manifest.audio_link.unwrap_or_default());
	let output = output_settings(manifest.output, manifest.spout);
	let target_fps = runtime_target_fps(manifest.runtime);
	let avatar_path_for_dynamics = manifest.avatar_path.clone();
	let window = window_settings(
		manifest.window.unwrap_or_default(),
		manifest.icon_path,
		manifest.transparent,
		manifest.input_passthrough,
		manifest.decorations,
	);
	let render_quality = render_quality_settings(manifest.render_quality.unwrap_or_default(), manifest.aa);
	let environment = manifest.environment.unwrap_or_default();
	let color_adjustment = color_adjustment_settings(environment.color.unwrap_or_default());
	let lighting = lighting_settings(environment.lighting.unwrap_or_default());
	let debug = debug_settings(manifest.debug.as_ref());
	let physics = physics_settings(
		manifest.physics.as_ref(),
		include_model_metadata.then_some(avatar_path_for_dynamics.as_ref()).flatten(),
		path,
	);
	let effects = manifest.effects.unwrap_or_default();
	let avatar_effects = avatar_effect_settings(effects.avatar);
	let post_effects = post_effect_settings(effects.post);
	let camera = camera_settings(manifest.camera.as_ref());
	let setting = AvatarSetting {
		revision: profile_write::revision(text.as_bytes()),
		id: profile.id.unwrap_or_else(|| path.display().to_string()),
		name: profile.display_name.or(manifest.title).unwrap_or_else(|| file_stem.to_string()),
		created_at: normalize_created_at(profile.created_at.as_deref().unwrap_or_default(), path),
		sort_order: profile.sort_order.unwrap_or(u32::MAX),
		storage,
		manifest_path: path.display().to_string(),
		avatar_path: manifest
			.avatar_path
			.map(|avatar_path| avatar_path_for_manifest_value(&avatar_path.display().to_string(), path)),
		wardrobe_set: manifest.wardrobe_set.and_then(|set| {
			let set = set.trim().to_string();
			(!set.is_empty()).then_some(set)
		}),
		wardrobe_billboard_anchor,
		wardrobe_billboard_y_offset_mm,
		wardrobe_shortcuts,
		wardrobe_bindings,
		animator_actions,
		animator_bindings,
		vmc_address: motion.vmc_address,
		vmc_port: motion.vmc_port,
		motion_vmc_enabled: motion.motion_vmc_enabled,
		motion_unmotion_enabled: motion.motion_unmotion_enabled,
		unmotion_zenoh_key: motion.unmotion_zenoh_key,
		unmotion_zenoh_connect: motion.unmotion_zenoh_connect,
		unmotion_zenoh_subscriptions: motion.unmotion_zenoh_subscriptions,
		arm_pose_mode: pose.mode,
		arm_pose_height: pose.height.clamp(-20., 20.),
		arm_pose_depth: pose.depth.clamp(-20., 20.),
		arm_pose_elbow: pose.elbow.clamp(-20., 20.),
		arm_pose_roll: pose.roll.clamp(-20., 20.),
		arm_pose_pitch: pose.pitch.clamp(-20., 20.),
		arm_pose_width: pose.width.clamp(-20., 20.),
		lip_sync_enabled: lip_sync.enabled,
		lip_sync_device: lip_sync.device,
		lip_sync_gain: lip_sync.gain.filter(|v| v.is_finite()).unwrap_or(1.).clamp(0.1, 4.),
		audio_link_source: audio_link.source,
		audio_link_input_device_id: audio_link.input_device_id,
		audio_link_input_device_name_hint: audio_link.input_device_name_hint,
		look_at_enabled: motion.look_at_enabled,
		look_at_clamp_deg: motion.look_at_clamp_deg,
		primary_motion_source: motion.primary_motion_source,
		dynamics_enabled: physics.dynamics_enabled.unwrap_or(true),
		contact_parameter_emission: physics.contact_parameter_emission,
		dynamics_physics_configured: physics.dynamics_physics_configured,
		dynamics_simulation_hz: physics.dynamics_simulation_hz,
		dynamics_substeps: physics.dynamics_substeps,
		dynamics_surface_constraints_enabled: physics.dynamics_surface_constraints_enabled,
		dynamics_surface_constraint_topology_max_edge_distance_m: physics.dynamics_surface_constraint_topology_max_edge_distance_m,
		dynamics_surface_constraint_topology_max_mean_edge_distance_m: physics
			.dynamics_surface_constraint_topology_max_mean_edge_distance_m,
		dynamics_surface_constraint_spatial_max_distance_m: physics.dynamics_surface_constraint_spatial_max_distance_m,
		dynamics_surface_constraint_topology_stiffness: physics.dynamics_surface_constraint_topology_stiffness,
		dynamics_surface_constraint_spatial_stiffness: physics.dynamics_surface_constraint_spatial_stiffness,
		dynamics_surface_constraint_min_edge_count: physics.dynamics_surface_constraint_min_edge_count,
		dynamics_mesh_cloth_assist: physics.dynamics_mesh_cloth_assist,
		dynamics_category_overrides: physics.dynamics_category_overrides,
		dynamics_match_overrides: physics.dynamics_match_overrides,
		dynamics_collider_augment_overrides: physics.dynamics_collider_augment_overrides,
		dynamics_group_overrides: physics.dynamics_group_overrides,
		apply_vmc_root_translation: motion.apply_vmc_root_translation,
		spout_enabled: output.spout_enabled,
		spout_name: output.spout_name,
		spout_width: output.spout_width,
		spout_height: output.spout_height,
		target_fps,
		aa: render_quality.aa,
		texture_resolution_limit: render_quality.texture_resolution_limit,
		texture_compression: render_quality.texture_compression,
		mipmap_filter: render_quality.mipmap_filter,
		render_backend: render_quality.render_backend,
		block_compression_encoder: render_quality.block_compression_encoder,
		block_compression_cpu_threads: render_quality.block_compression_cpu_threads,
		texture_compression_advanced: render_quality.texture_compression_advanced,
		processed_texture_cache: render_quality.processed_texture_cache,
		skin_tone_matching: render_quality.skin_tone_matching,
		background_color,
		transparent: window.transparent,
		input_passthrough: window.input_passthrough,
		decorations: window.decorations,
		always_on_top: window.always_on_top,
		minimized: window.minimized,
		show_axes: debug.show_axes,
		show_bone_colliders: debug.show_bone_colliders,
		bone_colliders_enabled: physics.bone_colliders_enabled,
		bone_collider_head: physics.bone_collider_head,
		bone_collider_neck_chest: physics.bone_collider_neck_chest,
		bone_collider_torso: physics.bone_collider_torso,
		bone_collider_upper_arms: physics.bone_collider_upper_arms,
		bone_collider_lower_arms: physics.bone_collider_lower_arms,
		bone_collider_hands: physics.bone_collider_hands,
		debug_disable_mtoon_outlines: debug.disable_mtoon_outlines,
		debug_disable_rim_lighting: debug.disable_rim_lighting,
		debug_force_shading_shift_zero: debug.force_shading_shift_zero,
		debug_disable_matcap: debug.disable_matcap,
		debug_disable_emissive: debug.disable_emissive,
		debug_disable_shade_color: debug.disable_shade_color,
		debug_disable_normal_map: debug.disable_normal_map,
		debug_base_texture_only: debug.base_texture_only,
		debug_zero_morphs: debug.zero_morphs,
		debug_vertex_pick_diagnostics: debug.vertex_pick_diagnostics,
		outline_policy: avatar_effects.outline_policy,
		outline_type: avatar_effects.outline_type,
		outline_width: avatar_effects.outline_width,
		outline_color: avatar_effects.outline_color,
		outline_lighting_mix: avatar_effects.outline_lighting_mix,
		outline_roundness: avatar_effects.outline_roundness,
		rim_policy: avatar_effects.rim_policy,
		rim_color: avatar_effects.rim_color,
		rim_intensity: avatar_effects.rim_intensity,
		rim_lighting_mix: avatar_effects.rim_lighting_mix,
		rim_fresnel_power: avatar_effects.rim_fresnel_power,
		rim_lift: avatar_effects.rim_lift,
		matcap_scale: avatar_effects.matcap_scale,
		specular_enabled: avatar_effects.specular_enabled,
		specular_intensity: avatar_effects.specular_intensity,
		specular_power: avatar_effects.specular_power,
		ambient_occlusion_strength: avatar_effects.ambient_occlusion_strength,
		lighting_environment_enabled: lighting.lighting_environment_enabled,
		lighting_environment_color: lighting.lighting_environment_color,
		lighting_environment_intensity: lighting.lighting_environment_intensity,
		lighting_directional_enabled: lighting.lighting_directional_enabled,
		lighting_directional_color: lighting.lighting_directional_color,
		lighting_directional_intensity: lighting.lighting_directional_intensity,
		lighting_directional_azimuth_deg: lighting.lighting_directional_azimuth_deg,
		lighting_directional_elevation_deg: lighting.lighting_directional_elevation_deg,
		lighting_directional_follow_camera_yaw: lighting.lighting_directional_follow_camera_yaw,
		lighting_directional_follow_camera_pitch: lighting.lighting_directional_follow_camera_pitch,
		color_exposure: color_adjustment.color_exposure,
		color_contrast: color_adjustment.color_contrast,
		color_saturation: color_adjustment.color_saturation,
		color_look: color_adjustment.color_look,
		color_look_intensity: color_adjustment.color_look_intensity,
		color_temperature: color_adjustment.color_temperature,
		color_tint: color_adjustment.color_tint,
		bloom_enabled: post_effects.bloom_enabled,
		bloom_strength: post_effects.bloom_strength,
		bloom_threshold: post_effects.bloom_threshold,
		bloom_radius: post_effects.bloom_radius,
		bloom_quality: post_effects.bloom_quality,
		ssao_enabled: post_effects.ssao_enabled,
		ssao_strength: post_effects.ssao_strength,
		ssao_radius: post_effects.ssao_radius,
		ssao_bias: post_effects.ssao_bias,
		ssao_range: post_effects.ssao_range,
		contact_shadow_enabled: avatar_effects.contact_shadow_enabled,
		contact_shadow_strength: avatar_effects.contact_shadow_strength,
		contact_shadow_radius: avatar_effects.contact_shadow_radius,
		contact_shadow_softness: avatar_effects.contact_shadow_softness,
		contact_shadow_height: avatar_effects.contact_shadow_height,
		camera_locked: camera.locked,
		window_x: window.x,
		window_y: window.y,
		camera_target: camera.target,
		camera_longitude_deg: camera.longitude_deg,
		camera_latitude_deg: camera.latitude_deg,
		camera_radius: camera.radius,
		camera_diagonal_fov_deg: camera.diagonal_fov_deg,
		window_width: window.width,
		window_height: window.height,
		icon_path: window.icon_path,
		allow_multiple_renderers: profile.allow_multiple_renderers.unwrap_or(false),
		gpu_adapter: normalize_gpu_adapter_profile_value(profile.gpu_adapter.as_deref()),
		notes: profile.notes,
		group: profile.group.unwrap_or_default().trim().to_string(),
		scene_cache_fingerprint,
		scene_cache_prewarmed_fingerprint: scene_cache.and_then(|cache| cache.fingerprint.clone()),
		scene_cache_prewarmed_at: scene_cache.and_then(|cache| cache.prewarmed_at.clone()),
	};
	if let Ok(mut cache) = AVATAR_SETTING_CACHE.get_or_init(|| Mutex::new(BTreeMap::new())).lock() {
		cache.insert(cache_key, (metadata.len(), modified_nanos, setting.clone()));
	}
	Ok(setting)
}

fn resolve_avatar_setting(setting_id: &str) -> Result<AvatarSetting, String> {
	for setting in list_avatar_settings()? {
		if setting.id == setting_id || setting.manifest_path == setting_id {
			return Ok(setting);
		}
	}
	Err(format!("avatar setting not found: {setting_id}"))
}

#[tauri::command]
fn list_gpu_adapters() -> Result<Vec<GpuAdapterOption>, String> {
	let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
	descriptor.backends = wgpu::Backends::all();
	let instance = wgpu::Instance::new(descriptor);
	let mut devices = BTreeMap::<String, GpuAdapterOption>::new();
	for adapter in pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all())) {
		let info = adapter.get_info();
		if !gpu_adapter_visible_in_profile_ui(&info) {
			continue;
		}
		let device_type = format!("{:?}", info.device_type);
		let value = gpu_device_selector_from_info(&info);
		let label = format!(
			"{} ({}, vendor {:04x}, device {:04x})",
			info.name, device_type, info.vendor, info.device
		);
		devices.entry(value.clone()).or_insert(GpuAdapterOption {
			value,
			label,
			name: info.name,
			device_type,
			vendor: info.vendor,
			device: info.device,
		});
	}
	let mut options = devices.into_values().collect::<Vec<_>>();
	options.sort_by(|a, b| {
		gpu_device_type_sort_key(&a.device_type)
			.cmp(&gpu_device_type_sort_key(&b.device_type))
			.then_with(|| a.name.cmp(&b.name))
			.then_with(|| a.value.cmp(&b.value))
	});
	Ok(options)
}

fn normalize_gpu_adapter_profile_value(value: Option<&str>) -> String {
	let value = value.unwrap_or_default().trim();
	if value.is_empty() || value.eq_ignore_ascii_case("auto") {
		"auto".to_string()
	} else {
		value.to_string()
	}
}

fn gpu_adapter_visible_in_profile_ui(info: &wgpu::AdapterInfo) -> bool {
	!matches!(info.backend, wgpu::Backend::Noop | wgpu::Backend::Gl | wgpu::Backend::BrowserWebGpu)
		&& !matches!(info.device_type, wgpu::DeviceType::Cpu)
}

fn gpu_device_type_sort_key(device_type: &str) -> u8 {
	match device_type {
		"DiscreteGpu" => 0,
		"IntegratedGpu" => 1,
		"VirtualGpu" => 2,
		"Other" => 3,
		_ => 4,
	}
}

fn gpu_device_selector_from_info(info: &wgpu::AdapterInfo) -> String {
	format!("gpu:{:04x}:{:04x}:{}", info.vendor, info.device, info.name)
}

fn resolve_avatar_setting_direct(setting_id: &str) -> Result<AvatarSetting, String> {
	let mut matched: Option<(PathBuf, ProfileStorage)> = None;
	for (storage, dir) in profile_dirs() {
		if !dir.is_dir() {
			continue;
		}
		let entries = fs::read_dir(&dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
		for entry in entries.flatten() {
			let path = entry.path();
			if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
				continue;
			}
			let path_text = path.display().to_string();
			if manifest_path_key(&path_text) == manifest_path_key(setting_id) {
				return read_avatar_setting(&path, storage);
			}
			let Ok(text) = fs::read_to_string(&path) else {
				continue;
			};
			let Ok(manifest) = parse_manifest_value(&text, &path) else {
				continue;
			};
			let id = manifest
				.get("profile")
				.and_then(|profile| profile.get("id"))
				.and_then(toml::Value::as_str);
			if id == Some(setting_id) {
				matched = Some((path, storage));
			}
		}
	}
	if let Some((path, storage)) = matched {
		return read_avatar_setting(&path, storage);
	}
	Err(format!("avatar setting not found: {setting_id}"))
}

fn renderer_command(
	manifest_path: &Path,
	runtime_bus_key: &str,
	close_hotkey: &str,
	icon_path: Option<&Path>,
	app_user_model_id: Option<&str>,
	unaa_z_instance_id: Option<&str>,
) -> Result<Command, String> {
	let repo = repo_root();
	let exe = renderer_executable_path();
	if exe.is_file() {
		let mut command = Command::new(exe);
		command
			.arg("--manifest")
			.arg(manifest_path)
			.arg("--runtime-bus-key")
			.arg(runtime_bus_key)
			.arg("--close-hotkey")
			.arg(close_hotkey);
		if let Some(icon_path) = icon_path {
			command.arg("--icon").arg(icon_path);
		}
		if let Some(app_user_model_id) = app_user_model_id {
			command.arg("--app-user-model-id").arg(app_user_model_id);
		}
		if let Some(instance_id) = unaa_z_instance_id {
			command.arg("--unaa-z-instance-id").arg(instance_id);
		}
		prepend_spout2_runtime_path(&mut command);
		return Ok(command);
	}
	if !cfg!(debug_assertions) {
		return Err(format!(
			"Rendererが見つかりません（{}）。配布ZIP全体を展開し、un-avatar-renderer.exeをSupervisorと同じフォルダーへ戻してください。",
			exe.display()
		));
	}
	let mut command = Command::new("cargo");
	command
		.current_dir(repo)
		.args(["run", "-q", "-p", "un-avatar-render-wgpu", "--bin", "un-avatar-renderer", "--"])
		.arg("--manifest")
		.arg(manifest_path)
		.arg("--runtime-bus-key")
		.arg(runtime_bus_key)
		.arg("--close-hotkey")
		.arg(close_hotkey);
	if let Some(icon_path) = icon_path {
		command.arg("--icon").arg(icon_path);
	}
	if let Some(app_user_model_id) = app_user_model_id {
		command.arg("--app-user-model-id").arg(app_user_model_id);
	}
	if let Some(instance_id) = unaa_z_instance_id {
		command.arg("--unaa-z-instance-id").arg(instance_id);
	}
	prepend_spout2_runtime_path(&mut command);
	Ok(command)
}

fn renderer_scene_cache_prewarm_command(manifest_path: &Path) -> Result<Command, String> {
	if review_environment::ENABLED {
		return Err("Renderer launch disabled in isolated UI review".into());
	}
	let repo = repo_root();
	let exe = renderer_executable_path();
	if exe.is_file() {
		let mut command = Command::new(exe);
		command.arg("--manifest").arg(manifest_path).arg("--prewarm-scene-cache");
		prepend_spout2_runtime_path(&mut command);
		return Ok(command);
	}
	if !cfg!(debug_assertions) {
		return Err(format!(
			"Rendererが見つかりません（{}）。配布ZIP全体を展開し、un-avatar-renderer.exeをSupervisorと同じフォルダーへ戻してください。",
			exe.display()
		));
	}
	let mut command = Command::new("cargo");
	command
		.current_dir(repo)
		.args(["run", "-q", "-p", "un-avatar-render-wgpu", "--bin", "un-avatar-renderer", "--"])
		.arg("--manifest")
		.arg(manifest_path)
		.arg("--prewarm-scene-cache");
	prepend_spout2_runtime_path(&mut command);
	Ok(command)
}

fn resolve_renderer_window_icon_path(setting: &AvatarSetting) -> Option<PathBuf> {
	setting
		.icon_path
		.as_deref()
		.and_then(|path| resolve_manifest_asset_path(path, Path::new(&setting.manifest_path)))
		.or_else(|| {
			let fallback = application_asset_root()
				.join("assets")
				.join("brand")
				.join("un-avatar-artwork-renderer.png");
			fallback.is_file().then_some(fallback)
		})
}

fn run_startup_proxy_command() -> Result<bool, String> {
	run_startup_proxy_args(env::args_os().skip(1))
}

fn run_startup_proxy_args<I, S>(args: I) -> Result<bool, String>
where
	I: IntoIterator<Item = S>,
	S: AsRef<OsStr>,
{
	if let Some(manifest_path) = startup_proxy_manifest_arg(args)? {
		spawn_standalone_renderer_manifest(&manifest_path)?;
		return Ok(true);
	}
	Ok(false)
}

fn launch_renderer_manifest_in_existing_app(app: &tauri::AppHandle, manifest_path: &Path) -> Result<RendererInstance, String> {
	let state = app.state::<Mutex<SupervisorState>>();
	let settings = app.state::<Mutex<AppRuntimeSettings>>();
	let settings = settings
		.inner()
		.lock()
		.map(|settings| settings.clone())
		.map_err(|_| "app settings state poisoned".to_string())?;
	let renderer = launch_renderer_in_state(&manifest_path.display().to_string(), state.inner(), &settings)?;
	if let Some(pid) = renderer.pid {
		let _ = activate_process_window(pid);
	}
	Ok(renderer)
}

fn request_open_profile_manifest_in_existing_app(app: &tauri::AppHandle, manifest_path: &Path) -> Result<(), String> {
	let setting = read_avatar_setting(manifest_path, ProfileStorage::User)?;
	if let Some(state) = app.try_state::<Mutex<AppRuntimeSettings>>() {
		let mut state = state.lock().map_err(|_| "app settings state poisoned".to_string())?;
		state.last_selected_setting_id = Some(setting.id.clone());
	}
	if let Some(state) = app.try_state::<Mutex<SupervisorState>>() {
		let _ = attach_standalone_renderer_manifest_in_state(manifest_path, state.inner());
	}
	app.emit("profile-open-requested", setting.id)
		.map_err(|error| format!("emit profile-open-requested: {error}"))
}

fn startup_proxy_manifest_arg<I, S>(args: I) -> Result<Option<PathBuf>, String>
where
	I: IntoIterator<Item = S>,
	S: AsRef<OsStr>,
{
	startup_path_arg(args, SUPERVISOR_LAUNCH_RENDERER_MANIFEST_ARG)
}

fn startup_open_profile_manifest_arg<I, S>(args: I) -> Result<Option<PathBuf>, String>
where
	I: IntoIterator<Item = S>,
	S: AsRef<OsStr>,
{
	startup_path_arg(args, SUPERVISOR_OPEN_PROFILE_MANIFEST_ARG)
}

fn startup_path_arg<I, S>(args: I, flag: &str) -> Result<Option<PathBuf>, String>
where
	I: IntoIterator<Item = S>,
	S: AsRef<OsStr>,
{
	let mut args = args.into_iter();
	while let Some(arg) = args.next() {
		if arg.as_ref() != OsStr::new(flag) {
			continue;
		}
		let manifest_path = args
			.next()
			.map(|path| PathBuf::from(path.as_ref()))
			.ok_or_else(|| format!("{flag} requires a manifest path"))?;
		return Ok(Some(manifest_path));
	}
	Ok(None)
}

fn spawn_standalone_renderer_manifest(manifest_path: &Path) -> Result<(), String> {
	if review_environment::ENABLED {
		return Err("Renderer launch disabled in isolated UI review".into());
	}
	let exe = renderer_executable_path();
	if !exe.is_file() {
		return Err(format!("renderer executable not found: {}", exe.display()));
	}
	let mut command = Command::new(&exe);
	command.arg("--manifest").arg(manifest_path);
	if let Ok(setting) = read_avatar_setting(manifest_path, ProfileStorage::User) {
		if let Some(icon_path) = resolve_renderer_window_icon_path(&setting) {
			command.arg("--icon").arg(icon_path);
		}
		command
			.arg("--app-user-model-id")
			.arg(renderer_profile_app_user_model_id(&setting.id));
	}
	if let Some(parent) = exe.parent() {
		command.current_dir(parent);
	}
	prepend_spout2_runtime_path(&mut command);
	configure_hidden_child(&mut command);
	command
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.map_err(|e| format!("launch renderer from supervisor proxy: {e}"))?;
	Ok(())
}

fn supervisor_executable_path() -> Result<PathBuf, String> {
	let exe = env::current_exe().map_err(|e| format!("current supervisor executable: {e}"))?;
	if exe.is_file() {
		Ok(exe)
	} else {
		Err(format!("supervisor executable not found: {}", exe.display()))
	}
}

fn start_menu_un_avatar_dir() -> Result<PathBuf, String> {
	let appdata = env::var_os("APPDATA").ok_or_else(|| "APPDATA is not set".to_string())?;
	Ok(PathBuf::from(appdata)
		.join("Microsoft")
		.join("Windows")
		.join("Start Menu")
		.join("Programs")
		.join("UN Avatar"))
}

fn shortcut_icon_path_for_creation(setting: &AvatarSetting, renderer_exe: &Path) -> Option<PathBuf> {
	if let Some(icon_path) = resolve_renderer_window_icon_path(setting) {
		if icon_path
			.extension()
			.and_then(|ext| ext.to_str())
			.is_some_and(|ext| ext.eq_ignore_ascii_case("ico"))
		{
			return Some(icon_path);
		}
		if let Some(generated) = generate_shortcut_ico(setting, &icon_path) {
			return Some(generated);
		}
	}
	renderer_exe.is_file().then_some(renderer_exe.to_path_buf())
}

fn generate_shortcut_ico(setting: &AvatarSetting, source_path: &Path) -> Option<PathBuf> {
	let bytes = fs::read(source_path).ok()?;
	let output = encode_shortcut_ico(&bytes).ok()?;
	let cache_dir = user_profiles_dir().join("assets").join("shortcut-icons");
	fs::create_dir_all(&cache_dir).ok()?;
	let path = cache_dir.join(format!("{}-shortcut.ico", unique_profile_id(&setting.id)));
	fs::write(&path, output).ok()?;
	Some(path)
}

fn encode_shortcut_ico(bytes: &[u8]) -> Result<Vec<u8>, String> {
	let image = image::load_from_memory(bytes).map_err(|e| format!("decode shortcut icon: {e}"))?;
	let image = image.resize(256, 256, image::imageops::FilterType::Lanczos3).to_rgba8();
	let mut output = Vec::new();
	image::codecs::ico::IcoEncoder::new(&mut output)
		.write_image(image.as_raw(), image.width(), image.height(), image::ExtendedColorType::Rgba8)
		.map_err(|e| format!("encode shortcut icon ICO: {e}"))?;
	Ok(output)
}

fn sanitize_shortcut_file_stem(name: &str) -> String {
	let mut out = String::new();
	for ch in name.trim().chars() {
		let replacement = match ch {
			'<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
			ch if ch.is_control() => '_',
			ch => ch,
		};
		out.push(replacement);
	}
	let out = out.trim().trim_matches('.').to_string();
	if out.is_empty() { "UN Avatar Renderer".to_string() } else { out }
}

fn quote_windows_arg(path: &Path) -> String {
	let raw = path.display().to_string();
	format!("\"{}\"", raw.replace('"', "\\\""))
}

fn renderer_profile_app_user_model_id(profile_id: &str) -> String {
	let mut slug = String::new();
	let mut last_dash = false;
	for ch in profile_id.trim().chars() {
		let replacement = if ch.is_ascii_alphanumeric() {
			Some(ch.to_ascii_lowercase())
		} else if matches!(ch, '.' | '-') {
			Some(ch)
		} else if matches!(ch, '_' | ' ' | '\t' | '\n' | '\r') {
			Some('-')
		} else {
			None
		};
		let Some(ch) = replacement else {
			continue;
		};
		if ch == '-' {
			if last_dash {
				continue;
			}
			last_dash = true;
		} else {
			last_dash = false;
		}
		slug.push(ch);
	}
	let slug = slug.trim_matches(['.', '-']).to_string();
	let slug = if slug.is_empty() { unique_profile_id(profile_id) } else { slug };
	let prefix = "UsagiNetwork.UNAvatar.Renderer.Profile.";
	let max_slug_len = 128usize.saturating_sub(prefix.len());
	let slug = if slug.len() > max_slug_len {
		slug.chars().take(max_slug_len).collect::<String>()
	} else {
		slug
	};
	format!("{prefix}{slug}")
}

#[cfg(windows)]
fn create_windows_shortcut(
	shortcut_path: &Path,
	target_path: &Path,
	arguments: &str,
	working_dir: &Path,
	icon_path: Option<&Path>,
	app_id: Option<&str>,
) -> Result<(), String> {
	windows_integration::create_shortcut(shortcut_path, target_path, arguments, working_dir, icon_path, app_id)
		.map_err(|e| format!("create shortcut {}: {e}", shortcut_path.display()))
}

#[cfg(not(windows))]
fn create_windows_shortcut(
	_shortcut_path: &Path,
	_target_path: &Path,
	_arguments: &str,
	_working_dir: &Path,
	_icon_path: Option<&Path>,
	_app_id: Option<&str>,
) -> Result<(), String> {
	Err("shortcut creation is currently implemented for Windows only".to_string())
}

#[cfg(windows)]
fn set_process_app_user_model_id() -> Result<(), String> {
	if shell_integration::disabled() {
		return Ok(());
	}
	windows_integration::set_process_app_user_model_id(UN_AVATAR_LAUNCHER_APP_ID)
}

#[cfg(not(windows))]
fn set_process_app_user_model_id() -> Result<(), String> {
	Ok(())
}

#[cfg(windows)]
fn update_windows_jump_lists(
	supervisor_exe: &Path,
	working_dir: &Path,
	visible_settings: &[AvatarSetting],
	pinned_settings: &[AvatarSetting],
) -> Result<(), String> {
	let profiles = pinned_settings
		.iter()
		.map(|setting| LauncherTaskProfile {
			name: setting.name.clone(),
			manifest_path: PathBuf::from(&setting.manifest_path),
			icon: shortcut_icon_path_for_creation(setting, supervisor_exe),
		})
		.collect::<Vec<_>>();
	let tasks = build_launcher_task_specs(supervisor_exe, working_dir, &profiles);
	let tasks = tasks
		.into_iter()
		.map(|task| windows_integration::JumpListTask {
			title: task.title,
			target: task.target,
			arguments: task.arguments,
			working_dir: task.working_dir,
			icon: task.icon,
		})
		.collect::<Vec<_>>();
	let renderer_app_ids = renderer_profile_app_user_model_ids(visible_settings);
	let active_app_ids = std::iter::once(UN_AVATAR_LAUNCHER_APP_ID.to_string())
		.chain(renderer_app_ids.iter().cloned())
		.collect::<Vec<_>>();
	windows_integration::replace_jump_lists(&active_app_ids, &tasks)
}

#[cfg(not(windows))]
fn update_windows_jump_lists(
	_supervisor_exe: &Path,
	_working_dir: &Path,
	_visible_settings: &[AvatarSetting],
	_pinned_settings: &[AvatarSetting],
) -> Result<(), String> {
	Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LauncherTaskProfile {
	name: String,
	manifest_path: PathBuf,
	icon: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LauncherTaskSpec {
	title: String,
	target: PathBuf,
	arguments: String,
	working_dir: PathBuf,
	icon: Option<PathBuf>,
}

fn build_launcher_task_specs(supervisor_exe: &Path, working_dir: &Path, profiles: &[LauncherTaskProfile]) -> Vec<LauncherTaskSpec> {
	let mut tasks = Vec::with_capacity(profiles.len() + 1);
	tasks.push(LauncherTaskSpec {
		title: "Open Supervisor".to_string(),
		target: supervisor_exe.to_path_buf(),
		arguments: String::new(),
		working_dir: working_dir.to_path_buf(),
		icon: Some(supervisor_exe.to_path_buf()),
	});
	for profile in profiles {
		tasks.push(LauncherTaskSpec {
			title: format!("Launch {}", profile.name),
			target: supervisor_exe.to_path_buf(),
			arguments: format!(
				"{} {}",
				SUPERVISOR_LAUNCH_RENDERER_MANIFEST_ARG,
				quote_windows_arg(&profile.manifest_path)
			),
			working_dir: working_dir.to_path_buf(),
			icon: profile.icon.clone().or_else(|| Some(supervisor_exe.to_path_buf())),
		});
	}
	tasks
}

fn resolve_manifest_asset_path(path: &str, manifest_path: &Path) -> Option<PathBuf> {
	let trimmed = path.trim();
	if trimmed.is_empty() {
		return None;
	}
	let path = PathBuf::from(trimmed);
	if path.is_absolute() {
		return path.is_file().then_some(path);
	}
	let manifest_relative = manifest_path.parent().map(|parent| parent.join(&path));
	if let Some(candidate) = manifest_relative.filter(|candidate| candidate.is_file()) {
		return Some(candidate);
	}
	let repo_relative = application_asset_root().join(&path);
	repo_relative.is_file().then_some(repo_relative)
}

fn renderer_executable_path() -> PathBuf {
	if let Some(path) = review_environment::renderer_path() {
		return path;
	}
	renderer_executable_candidates()
		.into_iter()
		.find(|path| path.is_file())
		.unwrap_or_else(|| {
			std::env::current_exe()
				.ok()
				.and_then(|p| p.parent().map(Path::to_path_buf))
				.unwrap_or_default()
				.join(exe_name("un-avatar-renderer"))
		})
}

fn renderer_executable_candidates() -> Vec<PathBuf> {
	let current = std::env::current_exe().ok();
	let development = cfg!(debug_assertions).then(repo_root);
	renderer_candidates_for(current.as_deref(), development.as_deref())
}

fn renderer_candidates_for(current: Option<&Path>, development: Option<&Path>) -> Vec<PathBuf> {
	let mut candidates = Vec::new();
	if let Some(dir) = current.and_then(Path::parent) {
		candidates.push(dir.join(exe_name("un-avatar-renderer")));
		candidates.push(dir.join("runtimes").join(exe_name("un-avatar-renderer")));
	}
	if let Some(repo) = development {
		candidates.push(repo.join("target").join("release").join(exe_name("un-avatar-renderer")));
		candidates.push(repo.join("target").join("debug").join(exe_name("un-avatar-renderer")));
	}
	candidates
}

fn prepend_spout2_runtime_path(command: &mut Command) {
	let Some(runtime_dir) = spout2_runtime_dir() else {
		return;
	};
	let old_path = env::var_os("PATH").unwrap_or_default();
	let mut paths = vec![runtime_dir];
	paths.extend(env::split_paths(&old_path));
	if let Ok(path_value) = env::join_paths(paths) {
		command.env("PATH", path_value);
	}
}

fn spout2_runtime_dir() -> Option<PathBuf> {
	spout2_runtime_candidates().into_iter().find(|dir| dir.join("Spout.dll").is_file())
}

fn renderer_shortcut_working_dir(renderer_exe: &Path) -> PathBuf {
	if renderer_exe.parent().is_some_and(|dir| dir.join("Spout.dll").is_file()) {
		return renderer_exe.parent().map(Path::to_path_buf).unwrap_or_else(repo_root);
	}
	spout2_runtime_dir()
		.or_else(|| renderer_exe.parent().map(Path::to_path_buf))
		.unwrap_or_else(repo_root)
}

fn spout2_runtime_candidates() -> Vec<PathBuf> {
	let mut candidates = Vec::new();
	if let Ok(current) = std::env::current_exe() {
		if let Some(dir) = current.parent() {
			candidates.push(dir.to_path_buf());
			candidates.push(dir.join("runtimes").join("spout2"));
			candidates.push(dir.join("spout2"));
		}
	}
	if cfg!(debug_assertions) {
		candidates.push(repo_root().join("target").join("package").join("un-avatar"));
	}
	candidates
}

fn profiles_dir() -> PathBuf {
	if let Some(root) = review_environment::root() {
		return root.join("seeds");
	}
	let current = std::env::current_exe().ok();
	let development = cfg!(debug_assertions).then(repo_root);
	bundled_profiles_dir_for(current.as_deref(), development.as_deref())
}

fn bundled_profiles_dir_for(current: Option<&Path>, development: Option<&Path>) -> PathBuf {
	// Keep source templates for development; distributed builds use only their own package.
	if let Some(repo) = development {
		return repo.join("profiles");
	}
	current.and_then(Path::parent).unwrap_or_else(|| Path::new(".")).join("profiles")
}

fn lock_user_profile_store() -> Result<fs::File, String> {
	let directory = user_profiles_dir();
	profile_write::lock_store(&directory).map_err(|e| format!("lock profile store: {e}"))
}

fn user_profiles_dir() -> PathBuf {
	app_config_dir().join("profiles")
}

fn profile_dirs() -> [(ProfileStorage, PathBuf); 2] {
	[(ProfileStorage::Seed, profiles_dir()), (ProfileStorage::User, user_profiles_dir())]
}

/// Phase E settings policy (UN Motion と統一): UN Avatar も "Seed 廃止 +
/// bundled templates + 初回コピー" 方式へ寄せる第一歩。
///
/// 起動時に `user_profiles_dir()` が空 (= `*.toml` 0 件) の場合に限り、
/// 同梱の `profiles_dir()` (配布版は `<exe_dir>/profiles/`、開発版は workspace 内) を **テンプレート**
/// として user dir へ全部コピーする。これにより:
///
/// * 新規ユーザー: user dir に最初から個別 `*.toml` が並ぶ。`list_avatar_settings`
///   は両 dir を walk して `BTreeMap` で id 衝突を後勝ち (= User 優先) に解消する
///   ので、Seed dir のオリジナルは事実上見えなくなる。すべての profile が
///   `ProfileStorage::User` として扱われ、編集時の lazy-copy も不要になる。
/// * 既存ユーザー: user dir は既に空ではないので no-op。`hidden_seed_profiles.json`
///   + Seed/User 二重ソースの旧挙動が完全に維持される (user 決定 2 の主旨)。
///
/// 失敗してもアプリ起動を止めない (warn ログのみ) — `list_avatar_settings` は
/// Seed dir もまだ読むので、コピー失敗時はそのまま Seed が見える形に degrade する。
fn ensure_user_profiles_seeded() {
	let user_dir = user_profiles_dir();
	let template_dir = profiles_dir();
	match seed_user_profiles_from(&template_dir, &user_dir) {
		Ok(0) => {}
		Ok(copied) => eprintln!("un-avatar-supervisor: seeded {copied} bundled profiles into {}", user_dir.display()),
		Err(error) => eprintln!("un-avatar-supervisor: initial profile copy failed: {error}; bundled profiles remain available"),
	}
}

fn seed_user_profiles_from(template_dir: &Path, user_dir: &Path) -> Result<usize, String> {
	if !template_dir.is_dir() {
		return Ok(0);
	}
	let _transaction = profile_write::lock_store(user_dir).map_err(|e| format!("lock initial profile copy: {e}"))?;
	// Check under the same lock used by creation/restoration and ordinary saves.
	if has_any_toml_file(user_dir) {
		return Ok(0);
	}
	let entries = fs::read_dir(template_dir).map_err(|e| format!("read bundled profiles: {e}"))?;
	let mut copied = 0;
	for entry in entries {
		let entry = entry.map_err(|e| format!("read bundled profile entry: {e}"))?;
		let path = entry.path();
		if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
			continue;
		}
		let Some(file_name) = path.file_name() else { continue };
		let destination = user_dir.join(file_name);
		let result = fs::read(&path).and_then(|bytes| profile_write::create(&destination, &bytes));
		match result {
			Ok(()) => copied += 1,
			Err(error) => eprintln!(
				"un-avatar-supervisor: copy {} to {} failed: {error}; bundled profile remains available",
				path.display(),
				destination.display()
			),
		}
	}
	Ok(copied)
}

/// `dir/*.toml` が 1 件以上あるかどうかを軽量にチェックする。`dir` 自体が
/// 無い / 読めない場合は `false`。`ensure_user_profiles_seeded` の早期 return 用。
fn has_any_toml_file(dir: &Path) -> bool {
	let Ok(entries) = fs::read_dir(dir) else {
		return false;
	};
	for entry in entries.flatten() {
		let path = entry.path();
		if path.extension().and_then(|ext| ext.to_str()) == Some("toml") {
			return true;
		}
	}
	false
}

fn app_config_dir() -> PathBuf {
	if let Some(root) = review_environment::root() {
		return root.join("config");
	}
	if let Some(path) = env::var_os("APPDATA") {
		return PathBuf::from(path).join("UN Avatar");
	}
	if let Some(path) = env::var_os("XDG_CONFIG_HOME") {
		return PathBuf::from(path).join("un-avatar");
	}
	if let Some(path) = env::var_os("HOME") {
		return PathBuf::from(path).join(".config").join("un-avatar");
	}
	repo_root().join("target").join("tmp").join("un-avatar-config")
}

fn app_settings_path() -> PathBuf {
	app_config_dir().join("settings.toml")
}

fn hidden_seed_profiles_path() -> PathBuf {
	app_config_dir().join("hidden_seed_profiles.json")
}

fn read_hidden_seed_profile_ids() -> Result<Vec<String>, String> {
	profile_archive::hidden_seed_ids(&hidden_seed_profiles_path()).map_err(|e| format!("read hidden seed profiles: {e}"))
}

fn hide_seed_avatar_setting(setting_id: &str) -> Result<(), String> {
	profile_archive::set_seed_hidden(&hidden_seed_profiles_path(), setting_id, true).map_err(|e| format!("save hidden seed profiles: {e}"))
}

fn seed_avatar_setting_exists(setting_id: &str) -> bool {
	let dir = profiles_dir();
	let Ok(entries) = fs::read_dir(dir) else {
		return false;
	};
	for entry in entries.flatten() {
		let path = entry.path();
		if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
			continue;
		}
		if read_avatar_setting(&path, ProfileStorage::Seed)
			.map(|setting| setting.id == setting_id)
			.unwrap_or(false)
		{
			return true;
		}
	}
	false
}

fn editable_avatar_setting_path(setting: &AvatarSetting) -> Result<PathBuf, String> {
	editable_avatar_setting_path_in(setting, &user_profiles_dir(), None)
}

// Caller holds the user-store lock through materialization and subsequent save.
fn editable_avatar_setting_path_in(setting: &AvatarSetting, user_dir: &Path, expected_revision: Option<&str>) -> Result<PathBuf, String> {
	let source_path = PathBuf::from(&setting.manifest_path);
	if setting.storage == ProfileStorage::User {
		return Ok(source_path);
	}
	let file_name = source_path.file_name().and_then(|name| name.to_str()).unwrap_or("avatar.toml");
	let target_path = user_dir.join(file_name);
	if target_path.exists() {
		let existing = read_avatar_setting_inner(&target_path, ProfileStorage::User, false)?;
		if existing.id != setting.id {
			return Err(format!(
				"profile_conflict: destination belongs to another profile: {}",
				target_path.display()
			));
		}
		return Ok(target_path);
	}
	if let Some(dir) = target_path.parent() {
		fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
	}
	let contents = fs::read(&source_path).map_err(|e| format!("read {}: {e}", source_path.display()))?;
	profile_write::check_revision(&contents, expected_revision)?;
	profile_write::create(&target_path, &contents)
		.map_err(|e| format!("copy {} to {}: {e}", source_path.display(), target_path.display()))?;
	Ok(target_path)
}

fn ensure_avatar_profile_metadata(manifest: &mut toml::Value, path: &Path, sort_order: Option<u32>) -> Result<(), String> {
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	let profile = table
		.entry("profile".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "profile must be a table".to_string())?;
	let created_at = profile
		.get("created_at")
		.and_then(toml::Value::as_str)
		.filter(|value| is_compact_timestamp(value))
		.map(ToString::to_string)
		.unwrap_or_else(|| normalize_created_at("", path));
	profile.insert("created_at".to_string(), toml::Value::String(created_at));
	let order = sort_order
		.or_else(|| {
			profile
				.get("sort_order")
				.and_then(toml::Value::as_integer)
				.and_then(|value| u32::try_from(value).ok())
		})
		.unwrap_or(u32::MAX);
	profile.insert("sort_order".to_string(), toml::Value::Integer(order as i64));
	Ok(())
}

#[cfg(test)]
fn scene_cache_manifest_fingerprint(manifest: &toml::Value) -> String {
	scene_cache_manifest_fingerprint_inner(manifest, None)
}

fn scene_cache_manifest_fingerprint_for_path(manifest: &toml::Value, manifest_path: &Path) -> String {
	scene_cache_manifest_fingerprint_inner(manifest, Some(manifest_path))
}

fn scene_cache_manifest_fingerprint_inner(manifest: &toml::Value, manifest_path: Option<&Path>) -> String {
	let normalized = scene_cache_manifest_inputs(manifest);
	let serialized = toml::to_string(&normalized).unwrap_or_else(|_| normalized.to_string());
	let mut input = serialized.into_bytes();
	input.extend_from_slice(b"\n# scene-cache-prewarm-schema\n");
	input.extend_from_slice(SCENE_CACHE_PREWARM_SCHEMA_VERSION.to_string().as_bytes());
	if let Some(manifest_path) = manifest_path {
		if let Some(avatar_fingerprint) = scene_cache_avatar_file_fingerprint(manifest, manifest_path) {
			input.extend_from_slice(b"\n# avatar-file\n");
			input.extend_from_slice(avatar_fingerprint.as_bytes());
		}
	}
	format!("{:016x}", fnv1a64(&input))
}

fn scene_cache_manifest_inputs(manifest: &toml::Value) -> toml::Value {
	let Some(root) = manifest.as_table() else {
		return toml::Value::Table(toml::map::Map::new());
	};
	let mut inputs = toml::map::Map::new();
	copy_manifest_key(root, &mut inputs, "avatar_path");
	copy_manifest_key(root, &mut inputs, "avatarPath");

	copy_manifest_table_keys(
		root,
		&mut inputs,
		"render_quality",
		&[
			"texture_resolution_limit",
			"texture_compression",
			"mipmap_filter",
			"block_compression_encoder",
			"processed_texture_cache",
			"skin_tone_matching",
			"texture_compression_advanced",
		],
	);
	copy_manifest_table_keys(root, &mut inputs, "animator", &["action_ids", "actions"]);
	copy_manifest_key(root, &mut inputs, "debug");

	let auto_texture_limit = root
		.get("render_quality")
		.and_then(toml::Value::as_table)
		.and_then(|quality| quality.get("texture_resolution_limit"))
		.and_then(toml::Value::as_str)
		.is_some_and(|value| value.eq_ignore_ascii_case("auto"));
	if auto_texture_limit {
		copy_manifest_table_keys(root, &mut inputs, "window", &["width", "height"]);
		copy_manifest_table_keys(root, &mut inputs, "output", &["spout2"]);
		copy_manifest_key(root, &mut inputs, "spout");
	}
	toml::Value::Table(inputs)
}

fn copy_manifest_key(source: &toml::map::Map<String, toml::Value>, target: &mut toml::map::Map<String, toml::Value>, key: &str) {
	if let Some(value) = source.get(key) {
		target.insert(key.to_string(), value.clone());
	}
}

fn copy_manifest_table_keys(
	source: &toml::map::Map<String, toml::Value>,
	target: &mut toml::map::Map<String, toml::Value>,
	table_key: &str,
	keys: &[&str],
) {
	let Some(source_table) = source.get(table_key).and_then(toml::Value::as_table) else {
		return;
	};
	let mut selected = toml::map::Map::new();
	for key in keys {
		copy_manifest_key(source_table, &mut selected, key);
	}
	if !selected.is_empty() {
		target.insert(table_key.to_string(), toml::Value::Table(selected));
	}
}

fn scene_cache_avatar_file_fingerprint(manifest: &toml::Value, manifest_path: &Path) -> Option<String> {
	let avatar_path = manifest
		.as_table()
		.and_then(|table| table.get("avatar_path").or_else(|| table.get("avatarPath")))
		.and_then(toml::Value::as_str)
		.map(str::trim)
		.filter(|path| !path.is_empty())?;
	let resolved = PathBuf::from(avatar_path_for_manifest_value(avatar_path, manifest_path));
	let metadata = fs::metadata(&resolved).ok()?;
	let modified_nanos = metadata
		.modified()
		.ok()
		.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
		.map(|duration| duration.as_nanos())
		.unwrap_or_default();
	Some(format!(
		"path={};size={};modified_nanos={}",
		resolved.display(),
		metadata.len(),
		modified_nanos
	))
}

fn fnv1a64(bytes: &[u8]) -> u64 {
	let mut hash = 0xcbf29ce484222325u64;
	for byte in bytes {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(0x100000001b3);
	}
	hash
}

fn mark_scene_cache_prewarmed(manifest_path: &Path, fingerprint: &str) -> Result<(), String> {
	let _transaction = profile_write::lock_directory(manifest_path).map_err(|e| format!("lock profile transaction: {e}"))?;
	let mut manifest = read_manifest_value(manifest_path)?;
	let profile = manifest
		.as_table_mut()
		.ok_or_else(|| "manifest root must be a table".to_string())?
		.entry("profile".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "profile must be a table".to_string())?;
	let scene_cache = profile
		.entry("scene_cache".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "profile.scene_cache must be a table".to_string())?;
	scene_cache.insert("fingerprint".to_string(), toml::Value::String(fingerprint.to_string()));
	scene_cache.insert("prewarmed_at".to_string(), toml::Value::String(current_timestamp_compact()));
	write_manifest_value(manifest_path, &manifest)
}

fn rename_avatar_setting_file_if_needed(path: &Path, setting: &AvatarSetting) -> Result<PathBuf, String> {
	if setting.storage != ProfileStorage::User && !path.starts_with(user_profiles_dir()) {
		return Ok(path.to_path_buf());
	}
	let target = unique_user_profile_path_except(&profile_file_stem(&setting.created_at, &setting.name), path);
	if target == path {
		return Ok(path.to_path_buf());
	}
	if let Some(dir) = target.parent() {
		fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
	}
	fs::rename(path, &target).map_err(|e| format!("rename {} to {}: {e}", path.display(), target.display()))?;
	Ok(target)
}

fn configure_hidden_child(command: &mut Command) {
	#[cfg(windows)]
	{
		command.creation_flags(CREATE_NO_WINDOW);
	}
}

fn configure_cache_prewarm_child(command: &mut Command) {
	#[cfg(windows)]
	{
		command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
	}
}

fn unique_user_profile_path(stem: &str) -> PathBuf {
	unique_user_profile_path_except(stem, Path::new(""))
}

fn unique_user_profile_path_except(stem: &str, current: &Path) -> PathBuf {
	let dir = user_profiles_dir();
	let mut index = 1;
	loop {
		let suffix = if index == 1 { String::new() } else { format!("-{index}") };
		let path = dir.join(format!("{stem}{suffix}.toml"));
		if path == current || !path.exists() {
			return path;
		}
		index += 1;
	}
}

fn profile_file_stem(created_at: &str, name: &str) -> String {
	format!(
		"{}-{}",
		normalize_created_at(created_at, Path::new("")),
		sanitize_profile_file_label(name)
	)
}

fn manifest_profile_name(manifest: &toml::Value) -> Option<String> {
	manifest
		.get("profile")
		.and_then(|profile| profile.get("display_name"))
		.and_then(toml::Value::as_str)
		.or_else(|| manifest.get("title").and_then(toml::Value::as_str))
		.map(ToString::to_string)
}

fn next_avatar_sort_order() -> Result<u32, String> {
	Ok(list_avatar_settings()?
		.iter()
		.map(|setting| setting.sort_order)
		.filter(|value| *value != u32::MAX)
		.max()
		.unwrap_or(0)
		.saturating_add(1000))
}

fn normalize_created_at(value: &str, path: &Path) -> String {
	let file_time = fs::metadata(path)
		.ok()
		.and_then(|metadata| metadata.created().or_else(|_| metadata.modified()).ok());
	normalize_created_at_with_file_time(value, path, file_time)
}

fn normalize_created_at_with_file_time(value: &str, path: &Path, file_time: Option<SystemTime>) -> String {
	let trimmed = value.trim();
	if is_compact_timestamp(trimmed) {
		return trimmed.to_string();
	}
	if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
		let prefix = stem.split('-').next().unwrap_or_default();
		if is_compact_timestamp(prefix) {
			return prefix.to_string();
		}
	}
	file_time.map(timestamp_compact).unwrap_or_else(current_timestamp_compact)
}

fn is_compact_timestamp(value: &str) -> bool {
	value.len() == 16
		&& value.as_bytes().get(8) == Some(&b'T')
		&& value.as_bytes().get(15) == Some(&b'Z')
		&& value
			.chars()
			.enumerate()
			.all(|(index, ch)| matches!(index, 8 | 15) || ch.is_ascii_digit())
}

fn sanitize_profile_file_label(name: &str) -> String {
	let mut out = String::new();
	let mut prev_dash = false;
	for lower in name.trim().chars().flat_map(char::to_lowercase) {
		let invalid = matches!(lower, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || lower.is_control();
		let ch = if invalid || lower.is_whitespace() { '-' } else { lower };
		if ch == '-' {
			if !prev_dash {
				out.push('-');
			}
			prev_dash = true;
		} else {
			out.push(ch);
			prev_dash = false;
		}
		if out.len() >= 96 {
			break;
		}
	}
	let trimmed = out.trim_matches(|ch| matches!(ch, '-' | '.' | ' ')).to_string();
	let label = if trimmed.is_empty() { "profile".to_string() } else { trimmed };
	let upper = label.to_ascii_uppercase();
	let reserved = matches!(
		upper.as_str(),
		"CON"
			| "PRN"
			| "AUX"
			| "NUL"
			| "COM1"
			| "COM2"
			| "COM3"
			| "COM4"
			| "COM5"
			| "COM6"
			| "COM7"
			| "COM8"
			| "COM9"
			| "LPT1"
			| "LPT2"
			| "LPT3"
			| "LPT4"
			| "LPT5"
			| "LPT6"
			| "LPT7"
			| "LPT8"
			| "LPT9"
	);
	if reserved { format!("{label}-profile") } else { label }
}

fn current_timestamp_compact() -> String {
	timestamp_compact(SystemTime::now())
}

fn timestamp_compact(time: SystemTime) -> String {
	let secs = time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
	let (year, month, day, hour, minute, second) = unix_seconds_to_utc(secs);
	format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

fn unix_seconds_to_utc(secs: i64) -> (i32, u32, u32, u32, u32, u32) {
	let days = secs.div_euclid(86_400);
	let rem = secs.rem_euclid(86_400);
	let (year, month, day) = civil_from_days(days);
	(
		year,
		month,
		day,
		(rem / 3_600) as u32,
		((rem % 3_600) / 60) as u32,
		(rem % 60) as u32,
	)
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
	let z = days + 719_468;
	let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
	let doe = z - era * 146_097;
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = yoe + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = doy - (153 * mp + 2) / 5 + 1;
	let m = mp + if mp < 10 { 3 } else { -9 };
	let year = y + if m <= 2 { 1 } else { 0 };
	(year as i32, m as u32, d as u32)
}

fn unique_profile_name(base: &str) -> Result<String, String> {
	let existing = list_avatar_settings()?;
	if !existing.iter().any(|setting| setting.name == base) {
		return Ok(base.to_string());
	}
	let mut index = 2;
	loop {
		let name = format!("{base} {index}");
		if !existing.iter().any(|setting| setting.name == name) {
			return Ok(name);
		}
		index += 1;
	}
}

fn unique_profile_id_for_name(name: &str) -> Result<String, String> {
	let base = unique_profile_id(name);
	let existing = list_avatar_settings()?;
	if !existing.iter().any(|setting| setting.id == base) {
		return Ok(base);
	}
	let mut index = 2;
	loop {
		let id = format!("{base}-{index}");
		if !existing.iter().any(|setting| setting.id == id) {
			return Ok(id);
		}
		index += 1;
	}
}

fn unique_profile_id(name: &str) -> String {
	let mut slug = String::new();
	for ch in name.chars() {
		if ch.is_ascii_alphanumeric() {
			slug.push(ch.to_ascii_lowercase());
		} else if !slug.ends_with('-') {
			slug.push('-');
		}
	}
	let slug = slug.trim_matches('-');
	if slug.is_empty() {
		"avatar-copy".to_string()
	} else {
		slug.to_string()
	}
}

fn json_bool(value: &serde_json::Value, field: &str) -> Result<bool, String> {
	value.as_bool().ok_or_else(|| format!("{field} must be a boolean"))
}

fn json_string(value: &serde_json::Value, field: &str) -> Result<String, String> {
	value
		.as_str()
		.map(str::to_string)
		.ok_or_else(|| format!("{field} must be a string"))
}

fn json_socket_addr_string(value: &serde_json::Value, field: &str) -> Result<String, String> {
	let address = json_string(value, field)?.trim().to_string();
	address
		.parse::<SocketAddr>()
		.map(|_| address)
		.map_err(|_| format!("{field} must be an IP:port address"))
}

fn json_optional_zenoh_connect_address(value: &serde_json::Value, field: &str) -> Result<Option<String>, String> {
	if value.is_null() {
		return Ok(None);
	}
	let address = json_string(value, field)?.trim().to_string();
	if address.is_empty() {
		return Ok(None);
	}
	address
		.parse::<SocketAddr>()
		.map(|_| Some(address))
		.map_err(|_| format!("{field} must be an IP:port address"))
}

fn json_lowercase_choice(value: &serde_json::Value, field: &str, choices: &[&str]) -> Result<String, String> {
	let choice = json_string(value, field)?.trim().to_ascii_lowercase();
	if choices.contains(&choice.as_str()) {
		Ok(choice)
	} else {
		Err(format!("{field} must be one of {}", choices.join(", ")))
	}
}

fn json_lowercase_slug_choice(value: &serde_json::Value, field: &str, choices: &[&str]) -> Result<String, String> {
	let choice = json_string(value, field)?.trim().to_ascii_lowercase().replace('-', "_");
	if choices.contains(&choice.as_str()) {
		Ok(choice)
	} else {
		Err(format!("{field} must be one of {}", choices.join(", ")))
	}
}

fn json_aa_mode(value: &serde_json::Value, field: &str) -> Result<String, String> {
	json_lowercase_choice(value, field, &["off", "fxaa", "smaa", "msaa"])
}

fn json_texture_resolution_limit(value: &serde_json::Value, field: &str) -> Result<String, String> {
	json_lowercase_choice(value, field, &["off", "auto", "8k", "4k", "2k", "1k"])
}

fn json_texture_compression_preference(value: &serde_json::Value, field: &str) -> Result<String, String> {
	let preference = json_string(value, field)?.trim().to_ascii_lowercase().replace('-', "_");
	match preference.as_str() {
		"source" | "auto" | "high_quality" | "small" | "gpu_native" => Ok(preference),
		_ => Err(format!("{field} must be one of source, auto, high_quality, small, gpu_native")),
	}
}

fn json_texture_compression_mode(value: &serde_json::Value, field: &str) -> Result<String, String> {
	let mode = json_string(value, field)?;
	normalize_texture_compression_mode(&mode).ok_or_else(|| format!("{field} must be one of source, balanced, memory, compat"))
}

fn normalize_texture_compression_mode(value: &str) -> Option<String> {
	match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"auto" | "advanced" => Some("balanced".to_string()),
		"source" | "balanced" | "memory" | "compat" => Some(value.trim().to_ascii_lowercase().replace('-', "_")),
		_ => None,
	}
}

fn json_mipmap_filter(value: &serde_json::Value, field: &str) -> Result<String, String> {
	json_lowercase_slug_choice(
		value,
		field,
		&["box2x2", "bilinear", "bicubic", "catmull_rom", "lanczos3", "mitchell"],
	)
}

fn json_render_backend(value: &serde_json::Value, field: &str) -> Result<String, String> {
	json_lowercase_choice(value, field, &["vulkan", "dx12", "auto"])
}

fn json_gpu_adapter(value: &serde_json::Value, field: &str) -> Result<String, String> {
	let value = json_string(value, field)?.trim().to_string();
	if value.is_empty() {
		return Ok("auto".to_string());
	}
	if value.chars().any(|ch| ch == '\n' || ch == '\r' || ch == '\0') {
		return Err(format!("{field} must not contain control separators"));
	}
	Ok(value)
}

fn json_block_compression_encoder(value: &serde_json::Value, field: &str) -> Result<String, String> {
	json_lowercase_choice(value, field, &["gpu", "cpu"])
}

fn normalize_outline_policy(value: &str) -> Option<String> {
	match value.trim().to_ascii_lowercase().as_str() {
		// v1/v2-dev used `authored` for a broad material-outline override mode.
		// v2 Supervisor profile outline is the independent UN Avatar silhouette
		// post effect, so the legacy value migrates to "not using silhouette".
		"authored" => Some("off".to_string()),
		"off" | "none" | "disabled" => Some("off".to_string()),
		"override" | "custom" => Some("override".to_string()),
		_ => None,
	}
}

fn normalize_outline_type(value: &str) -> Option<String> {
	match value.trim().to_ascii_lowercase().as_str() {
		"silhouette" | "screen" | "mtoon" | "geometry" => Some("silhouette".to_string()),
		"ink" => Some("ink".to_string()),
		"brush" | "hake" | "fude" => Some("brush".to_string()),
		"double" | "double_outline" => Some("double".to_string()),
		_ => None,
	}
}

fn normalize_rim_policy(value: &str) -> Option<String> {
	match value.trim().to_ascii_lowercase().as_str() {
		"authored" => Some("authored".to_string()),
		"off" | "none" | "disabled" => Some("off".to_string()),
		"override" | "custom" => Some("override".to_string()),
		_ => None,
	}
}

fn normalize_color_look(value: &str) -> Option<String> {
	match value.trim().to_ascii_lowercase().as_str() {
		"neutral" | "off" | "none" => Some("neutral".to_string()),
		"warm" => Some("warm".to_string()),
		"cool" => Some("cool".to_string()),
		"film" | "cinematic" => Some("film".to_string()),
		"soft" => Some("soft".to_string()),
		"pop" | "vivid" => Some("pop".to_string()),
		_ => None,
	}
}

fn validate_color_look(value: &str) -> Result<String, String> {
	normalize_color_look(value).ok_or_else(|| "color look must be one of neutral, warm, cool, film, soft, pop".to_string())
}

fn normalize_light_reference(value: &str) -> Option<&'static str> {
	match value.trim().to_ascii_lowercase().as_str() {
		"world" => Some("world"),
		"camera" => Some("camera"),
		"model" => Some("model"),
		_ => None,
	}
}

fn normalize_dynamics_solver(value: &str) -> Option<String> {
	match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"verlet" | "balanced" | "compat_univrm" | "compat_euler" | "compat" | "univrm" | "euler" => Some("verlet".to_string()),
		"xpbd" | "quality" => Some("xpbd".to_string()),
		_ => None,
	}
}

fn validate_dynamics_solver(value: &str) -> Result<String, String> {
	normalize_dynamics_solver(value).ok_or_else(|| "UNPhysics solver must be one of verlet, xpbd".to_string())
}

fn normalize_dynamics_category_id(value: &str) -> String {
	let normalized = value.trim().to_ascii_lowercase().replace([' ', '-'], "_");
	if normalized.is_empty() { "other".to_string() } else { normalized }
}

fn normalize_dynamics_match_text(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	let mut prev_was_separator = true;
	let mut prev_was_lower_or_digit = false;
	for ch in value.trim().chars() {
		if ch == '_' || !ch.is_alphanumeric() {
			if !prev_was_separator && !out.is_empty() {
				out.push('_');
			}
			prev_was_separator = true;
			prev_was_lower_or_digit = false;
			continue;
		}
		let is_upper = ch.is_uppercase();
		if is_upper && prev_was_lower_or_digit && !prev_was_separator {
			out.push('_');
		}
		for lower in ch.to_lowercase() {
			out.push(lower);
		}
		prev_was_separator = false;
		prev_was_lower_or_digit = ch.is_lowercase() || ch.is_numeric();
	}
	while out.ends_with('_') {
		out.pop();
	}
	out
}

fn builtin_dynamics_categories() -> &'static [(&'static str, &'static str)] {
	&[
		("hair", "Hair"),
		("ears", "Ears"),
		("tail", "Tail"),
		("cloth", "Cloth"),
		("accessory", "Accessory"),
		("soft_body", "Soft Body"),
		("other", "Other"),
	]
}

fn dynamics_category_override_settings(
	physics: Option<&ManifestDynamicsSolverPhysics>,
	avatar_path: Option<&PathBuf>,
	manifest_path: &Path,
) -> Vec<DynamicsCategoryOverrideSetting> {
	let authored_by_category = avatar_path
		.and_then(|path| model_dynamics_category_authored_params(path, manifest_path))
		.unwrap_or_default();
	let category_ids: Vec<String> = if authored_by_category.is_empty() {
		builtin_dynamics_categories()
			.iter()
			.map(|(category, _)| (*category).to_string())
			.collect()
	} else {
		builtin_dynamics_categories()
			.iter()
			.filter(|(category, _)| authored_by_category.contains_key(*category))
			.map(|(category, _)| (*category).to_string())
			.collect()
	};
	let mut settings: Vec<DynamicsCategoryOverrideSetting> = category_ids
		.iter()
		.map(|category| {
			let authored = authored_by_category.get(category.as_str()).copied().unwrap_or_default();
			dynamics_category_setting(category, category_label_from_id(category), authored)
		})
		.collect();
	let Some(overrides) = physics.and_then(|physics| physics.overrides.as_ref()) else {
		return settings;
	};
	for override_item in overrides {
		let category = normalize_dynamics_category_id(&override_item.category);
		let index = settings.iter().position(|setting| setting.category == category).unwrap_or_else(|| {
			let authored = authored_by_category.get(category.as_str()).copied().unwrap_or_default();
			settings.push(dynamics_category_setting(&category, category_label_from_id(&category), authored));
			settings.len() - 1
		});
		let setting = &mut settings[index];
		if let Some(solver) = override_item.solver.as_deref().and_then(normalize_dynamics_solver) {
			setting.mode = if solver == "xpbd" {
				"override_xpbd".to_string()
			} else {
				"override_verlet".to_string()
			};
			setting.solver = solver;
		}
		if let Some(value) = override_item.damping_half_life_ms.filter(|value| value.is_finite()) {
			setting.damping_configured = true;
			setting.damping_half_life_ms = value.clamp(1.0, 10_000.0);
		}
		if let Some(value) = manifest_rest_response_override(override_item.rest_response, override_item.stiffness_hz) {
			setting.rest_response_configured = true;
			setting.rest_response = value;
		}
		if let Some(value) = override_item.shape_preservation.filter(|value| value.is_finite()) {
			setting.shape_preservation_configured = true;
			setting.shape_preservation = value.clamp(0.0, 1.0);
		}
		if let Some(value) = override_item.bounce_scale.filter(|value| value.is_finite()) {
			setting.bounce_configured = true;
			setting.bounce_scale = value.clamp(0.0, 4.0);
		}
		if let Some(value) = override_item.stretch_range_scale.filter(|value| value.is_finite()) {
			setting.stretch_range_configured = true;
			setting.stretch_range_scale = value.clamp(0.0, 4.0);
		}
		if let Some(value) = override_item.stretch_motion.filter(|value| value.is_finite()) {
			setting.stretch_motion_configured = true;
			setting.stretch_motion = value.clamp(0.0, 1.0);
		}
		if let Some(value) = override_item.motion_coupling.filter(|value| value.is_finite()) {
			setting.motion_coupling_configured = true;
			setting.motion_coupling = value.clamp(0.0, 1.0);
		}
		if let Some(value) = override_item.xpbd_compliance.filter(|value| value.is_finite()) {
			setting.xpbd_compliance_configured = true;
			setting.xpbd_compliance = value.clamp(0.0, 10.0);
		}
		if let Some(value) = override_item.constraint_iterations {
			setting.constraint_iterations_configured = true;
			setting.constraint_iterations = value.clamp(1, 32);
		}
		if setting.mode == "authored"
			&& (setting.damping_configured
				|| setting.rest_response_configured
				|| setting.shape_preservation_configured
				|| setting.bounce_configured
				|| setting.stretch_range_configured
				|| setting.stretch_motion_configured
				|| setting.motion_coupling_configured
				|| setting.xpbd_compliance_configured
				|| setting.constraint_iterations_configured)
		{
			setting.mode = if setting.xpbd_compliance_configured || setting.constraint_iterations_configured {
				"override_xpbd".to_string()
			} else {
				"override_verlet".to_string()
			};
			setting.solver = if setting.mode == "override_xpbd" {
				"xpbd".to_string()
			} else {
				"verlet".to_string()
			};
		}
	}
	settings
}

fn dynamics_group_override_settings(physics: Option<&ManifestDynamicsSolverPhysics>) -> Vec<RendererDynamicsGroupOverride> {
	let Some(group_overrides) = physics.and_then(|physics| physics.group_overrides.as_ref()) else {
		return Vec::new();
	};
	group_overrides
		.iter()
		.filter_map(|override_item| {
			let source_id = override_item.source_id.trim();
			let source_id = if source_id.is_empty() {
				override_item.source.as_deref().unwrap_or("").trim()
			} else {
				source_id
			};
			if source_id.is_empty() {
				return None;
			}
			Some(RendererDynamicsGroupOverride {
				source_id: source_id.to_string(),
				params: renderer_dynamics_params_from_manifest_group_override(override_item),
			})
		})
		.collect()
}

fn dynamics_match_override_settings(physics: Option<&ManifestDynamicsSolverPhysics>) -> Vec<RendererDynamicsMatchOverride> {
	let Some(match_overrides) = physics.and_then(|physics| physics.match_overrides.as_ref()) else {
		return Vec::new();
	};
	match_overrides
		.iter()
		.filter_map(|override_item| {
			let source_id = override_item.source_id.as_deref().unwrap_or_default().trim().to_string();
			let source_id = if source_id.is_empty() {
				override_item.source.as_deref().unwrap_or_default().trim().to_string()
			} else {
				source_id
			};
			let source_id_contains: Vec<_> = override_item
				.source_id_contains
				.as_deref()
				.unwrap_or_default()
				.iter()
				.map(|value| value.trim().to_string())
				.filter(|value| !value.is_empty())
				.collect();
			let source_id_regex: Vec<_> = override_item
				.source_id_regex
				.as_deref()
				.unwrap_or_default()
				.iter()
				.map(|value| value.trim().to_string())
				.filter(|value| !value.is_empty())
				.collect();
			let name = override_item.name.as_deref().unwrap_or_default().trim().to_string();
			if source_id.is_empty() && source_id_contains.is_empty() && source_id_regex.is_empty() {
				return None;
			}
			Some(RendererDynamicsMatchOverride {
				name,
				source_id,
				source_id_contains,
				source_id_regex,
				params: renderer_dynamics_params_from_manifest_match_override(override_item),
			})
		})
		.collect()
}

fn dynamics_collider_augment_override_settings(
	physics: Option<&ManifestDynamicsSolverPhysics>,
) -> Vec<RendererDynamicsColliderAugmentOverride> {
	let Some(overrides) = physics.and_then(|physics| physics.collider_augment_overrides.as_ref()) else {
		return Vec::new();
	};
	overrides
		.iter()
		.filter_map(|override_item| {
			let source_id_contains: Vec<_> = override_item
				.source_id_contains
				.as_deref()
				.unwrap_or_default()
				.iter()
				.map(|value| value.trim().to_string())
				.filter(|value| !value.is_empty())
				.collect();
			let collider_path_contains: Vec<_> = override_item
				.collider_path_contains
				.as_deref()
				.unwrap_or_default()
				.iter()
				.map(|value| value.trim().to_string())
				.filter(|value| !value.is_empty())
				.collect();
			if source_id_contains.is_empty() || collider_path_contains.is_empty() {
				return None;
			}
			Some(RendererDynamicsColliderAugmentOverride {
				name: override_item.name.as_deref().unwrap_or_default().trim().to_string(),
				source_id_contains,
				collider_path_contains,
			})
		})
		.collect()
}

fn dynamics_category_setting(category: &str, name: String, authored: DynamicsCategoryAuthoredParams) -> DynamicsCategoryOverrideSetting {
	DynamicsCategoryOverrideSetting {
		category: category.to_string(),
		name,
		mode: "authored".to_string(),
		dynamics_group_count: authored.count,
		solver: "verlet".to_string(),
		damping_configured: false,
		damping_half_life_ms: 120.0,
		rest_response_configured: false,
		rest_response: authored.rest_response,
		shape_preservation_configured: false,
		shape_preservation: authored.shape_preservation.clamp(0.0, 1.0),
		bounce_configured: false,
		bounce_scale: 1.0,
		stretch_range_configured: false,
		stretch_range_scale: 1.0,
		stretch_motion_configured: false,
		stretch_motion: 1.0,
		motion_coupling_configured: false,
		motion_coupling: 0.5,
		xpbd_compliance_configured: false,
		xpbd_compliance: authored.xpbd_compliance,
		constraint_iterations_configured: false,
		constraint_iterations: 4,
		authored_rest_response: authored.rest_response,
		authored_shape_preservation: authored.shape_preservation,
		authored_xpbd_compliance: authored.xpbd_compliance,
	}
}

fn category_label_from_id(category: &str) -> String {
	let mut out = String::with_capacity(category.len());
	let mut upper_next = true;
	for ch in category.chars() {
		if ch == '_' {
			out.push(' ');
			upper_next = true;
		} else if upper_next {
			out.extend(ch.to_uppercase());
			upper_next = false;
		} else {
			out.push(ch);
		}
	}
	out
}

#[derive(Clone, Copy)]
struct DynamicsCategoryAuthoredParams {
	count: usize,
	rest_response: f32,
	shape_preservation: f32,
	xpbd_compliance: f32,
}

impl Default for DynamicsCategoryAuthoredParams {
	fn default() -> Self {
		Self {
			count: 0,
			rest_response: 0.1,
			shape_preservation: 0.1,
			xpbd_compliance: xpbd_compliance_from_rest_response(0.1),
		}
	}
}

fn model_dynamics_category_authored_params(avatar_path: &Path, manifest_path: &Path) -> Option<DynamicsAuthoredParamsByCategory> {
	let resolved = resolve_avatar_metadata_path(&avatar_path.display().to_string(), Some(&manifest_path.display().to_string()));
	let ext = resolved.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
	if !matches!(ext.to_ascii_lowercase().as_str(), "vrm" | "glb" | "unavatar") {
		return None;
	}
	let cache_key = dynamics_authored_params_cache_key(&resolved)?;
	if let Some(cached) = DYNAMICS_AUTHORED_PARAMS_CACHE
		.get_or_init(|| Mutex::new(BTreeMap::new()))
		.lock()
		.ok()
		.and_then(|cache| cache.get(&cache_key).cloned())
	{
		return Some(cached);
	}
	if ext.eq_ignore_ascii_case("unavatar") {
		let (root, _) = read_gltf_metadata_root_and_source(&resolved).ok()?;
		let out = unavatar_dynamics_category_authored_params(&root);
		if let Ok(mut cache) = DYNAMICS_AUTHORED_PARAMS_CACHE.get_or_init(|| Mutex::new(BTreeMap::new())).lock() {
			cache.insert(cache_key, out.clone());
		}
		return Some(out);
	}
	let root = un_avatar_io_vrm::gltf_root_json_from_path(&resolved).ok()?;
	let out = vrm_dynamics_category_authored_params(&root);
	if let Ok(mut cache) = DYNAMICS_AUTHORED_PARAMS_CACHE.get_or_init(|| Mutex::new(BTreeMap::new())).lock() {
		cache.insert(cache_key, out.clone());
	}
	Some(out)
}

fn vrm_dynamics_category_authored_params(root: &serde_json::Value) -> DynamicsAuthoredParamsByCategory {
	let nodes = root.get("nodes").and_then(serde_json::Value::as_array);
	let mut sums = BTreeMap::<String, (f32, f32, usize)>::new();
	if let Some(groups) = root
		.pointer("/extensions/VRM/secondaryAnimation/boneGroups")
		.and_then(serde_json::Value::as_array)
	{
		for group in groups {
			let stiffness = group
				.get("stiffiness")
				.or_else(|| group.get("stiffness"))
				.and_then(serde_json::Value::as_f64)
				.unwrap_or(1.0) as f32;
			let comment = group.get("comment").and_then(serde_json::Value::as_str).unwrap_or_default();
			for root_index in group
				.get("bones")
				.and_then(serde_json::Value::as_array)
				.into_iter()
				.flatten()
				.filter_map(serde_json::Value::as_u64)
			{
				let Some(chain_names) = nodes.and_then(|nodes| vrm0_chain_names(nodes, root_index as usize)) else {
					continue;
				};
				let text = normalize_dynamics_match_text(&format!("{comment} {chain_names}"));
				let category = classify_dynamics_category_from_text(&text).unwrap_or_else(|| "other".to_string());
				let entry = sums.entry(category).or_insert((0.0, 0.0, 0));
				entry.0 += stiffness.max(0.0);
				entry.2 += 1;
			}
		}
	}
	if let Some(springs) = root
		.pointer("/extensions/VRMC_springBone/springs")
		.and_then(serde_json::Value::as_array)
	{
		for spring in springs {
			let Some(joints) = spring.get("joints").and_then(serde_json::Value::as_array) else {
				continue;
			};
			if joints.len() < 2 {
				continue;
			}
			let Some(first_joint) = joints.first() else {
				continue;
			};
			let stiffness = first_joint.get("stiffness").and_then(serde_json::Value::as_f64).unwrap_or(1.0) as f32;
			let mut text = spring
				.get("name")
				.and_then(serde_json::Value::as_str)
				.unwrap_or_default()
				.to_string();
			for node_index in joints
				.iter()
				.filter_map(|joint| joint.get("node").and_then(serde_json::Value::as_u64))
			{
				if let Some(name) = nodes
					.and_then(|nodes| nodes.get(node_index as usize))
					.and_then(|node| node.get("name"))
					.and_then(serde_json::Value::as_str)
				{
					text.push(' ');
					text.push_str(name);
				}
			}
			let category =
				classify_dynamics_category_from_text(&normalize_dynamics_match_text(&text)).unwrap_or_else(|| "other".to_string());
			let entry = sums.entry(category).or_insert((0.0, 0.0, 0));
			entry.0 += stiffness.max(0.0);
			entry.2 += 1;
		}
	}
	dynamics_authored_params_from_sums(sums)
}

fn vrm0_chain_names(nodes: &[serde_json::Value], root_index: usize) -> Option<String> {
	let mut current = root_index;
	let mut visited = BTreeSet::new();
	let mut names = Vec::new();
	loop {
		if !visited.insert(current) {
			break;
		}
		let node = nodes.get(current)?;
		if let Some(name) = node.get("name").and_then(serde_json::Value::as_str) {
			names.push(name);
		}
		let Some(next) = node
			.get("children")
			.and_then(serde_json::Value::as_array)
			.and_then(|children| children.first())
			.and_then(serde_json::Value::as_u64)
		else {
			break;
		};
		current = next as usize;
	}
	(visited.len() >= 2).then(|| names.join(" "))
}

fn unavatar_dynamics_category_authored_params(root: &serde_json::Value) -> DynamicsAuthoredParamsByCategory {
	let Some(dynamics) = root
		.get("extensions")
		.and_then(|extensions| extensions.get("UN_avatar"))
		.and_then(|unavatar| unavatar.get("dynamics"))
	else {
		return BTreeMap::new();
	};
	let groups = dynamics
		.as_array()
		.or_else(|| dynamics.get("groups").and_then(serde_json::Value::as_array));
	let Some(groups) = groups else {
		return BTreeMap::new();
	};
	let mut sums = BTreeMap::<String, (f32, f32, usize)>::new();
	for group in groups {
		let explicit = group
			.get("category")
			.and_then(serde_json::Value::as_str)
			.map(normalize_dynamics_category_id)
			.unwrap_or_else(|| "other".to_string());
		let category = if explicit != "other" {
			explicit
		} else {
			let text = [
				group.get("id").and_then(serde_json::Value::as_str),
				group.get("name").and_then(serde_json::Value::as_str),
				group.get("comment").and_then(serde_json::Value::as_str),
				group.pointer("/component/path").and_then(serde_json::Value::as_str),
			]
			.into_iter()
			.flatten()
			.map(normalize_dynamics_match_text)
			.collect::<Vec<_>>()
			.join(" ");
			classify_dynamics_category_from_text(&text).unwrap_or_else(|| "other".to_string())
		};
		let pull = group.get("pull").and_then(serde_json::Value::as_f64).unwrap_or_default() as f32;
		let stiffness = group.get("stiffness").and_then(serde_json::Value::as_f64).unwrap_or_default() as f32;
		let authored_pull = if pull.is_finite() && pull > 0.0 { pull } else { stiffness };
		let entry = sums.entry(category).or_insert((0.0, 0.0, 0));
		entry.0 += authored_pull.max(0.0);
		entry.1 += stiffness.max(0.0);
		entry.2 += 1;
	}
	dynamics_authored_params_from_sums(sums)
}

fn dynamics_authored_params_from_sums(sums: BTreeMap<String, (f32, f32, usize)>) -> DynamicsAuthoredParamsByCategory {
	let mut out = BTreeMap::new();
	for (category, (pull_sum, shape_sum, count)) in sums {
		if count == 0 {
			continue;
		}
		let rest_response = (pull_sum / count as f32).clamp(0.0, 1.0);
		let shape_preservation = (shape_sum / count as f32).clamp(0.0, 1.0);
		out.insert(
			category,
			DynamicsCategoryAuthoredParams {
				count,
				rest_response,
				shape_preservation,
				xpbd_compliance: xpbd_compliance_from_rest_response(rest_response),
			},
		);
	}
	out
}

fn dynamics_authored_params_cache_key(path: &Path) -> Option<String> {
	let metadata = fs::metadata(path).ok()?;
	let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
	Some(format!(
		"{}|{}|{}|{}",
		path.display(),
		metadata.len(),
		modified.as_secs(),
		modified.subsec_nanos()
	))
}

fn classify_dynamics_category_from_text(haystack: &str) -> Option<String> {
	let mut best: Option<(&str, usize)> = None;
	for (category, _) in builtin_dynamics_categories() {
		if *category == "other" {
			continue;
		}
		if dynamics_token_filter_matches(haystack, category) {
			best = Some((category, category.chars().count()));
		}
	}
	for (category, aliases) in [
		(
			"hair",
			["hair", "bangs", "side_hair", "back_hair", "髪", "前髪", "横髪", "後ろ髪"].as_slice(),
		),
		(
			"ears",
			["ears", "ear", "animal_ear", "long_ear", "耳", "ミミ", "けもみみ"].as_slice(),
		),
		("tail", ["tail", "尻尾", "しっぽ"].as_slice()),
		(
			"cloth",
			[
				"cloth",
				"skirt",
				"sleeve",
				"cape",
				"shirt",
				"sweater",
				"blouse",
				"dress",
				"coat",
				"frill",
				"frills",
				"stocking",
				"stockings",
				"布",
				"スカート",
				"袖",
				"ケープ",
				"シャツ",
				"セーター",
				"ブラウス",
				"ドレス",
				"コート",
				"フリル",
				"靴下",
				"ストッキング",
			]
			.as_slice(),
		),
		(
			"accessory",
			[
				"accessory",
				"ornament",
				"chain",
				"cord",
				"ribbon",
				"accessories",
				"bag",
				"bookbag",
				"earring",
				"earrings",
				"earringroot",
				"shoe",
				"shoes",
				"maryjane",
				"mary_jane",
				"footwear",
				"boot",
				"boots",
				"watch",
				"pocket_watch",
				"brooch",
				"broach",
				"hat",
				"hatroot",
				"tie",
				"tieroot",
				"bowroot",
				"bow_tie",
				"bowties",
				"necklace",
				"potion",
				"bottle",
				"cable",
				"nervecable",
				"strings",
				"装飾",
				"飾り",
				"鞄",
				"バッグ",
				"時計",
				"ブローチ",
				"靴",
				"ブーツ",
				"帽子",
				"ネクタイ",
				"蝶ネクタイ",
				"首飾り",
				"ネックレス",
				"瓶",
				"ボトル",
				"ケーブル",
				"紐",
			]
			.as_slice(),
		),
		(
			"soft_body",
			["breast", "bust", "butt", "cheek", "胸", "尻", "お尻", "頬"].as_slice(),
		),
	] {
		if let Some(alias_len) = aliases
			.iter()
			.filter(|alias| dynamics_token_filter_matches(haystack, alias))
			.map(|alias| alias.chars().count())
			.max()
		{
			match best {
				Some((_, best_len)) if best_len >= alias_len => {}
				_ => best = Some((category, alias_len)),
			}
		}
	}
	best.map(|(category, _)| category.to_string())
}

fn xpbd_compliance_from_rest_response(rest_response: f32) -> f32 {
	if !rest_response.is_finite() || rest_response <= f32::EPSILON {
		return 10.0;
	}
	let effective_hz = (rest_response * 10.0).clamp(0.1, 32.0);
	let omega = std::f32::consts::TAU * effective_hz;
	(1.0 / (omega * omega)).clamp(0.0, 10.0)
}

fn normalize_bloom_quality(value: &str) -> Option<String> {
	match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"compact" | "standard" | "fast" => Some("compact".to_string()),
		"high_quality" | "quality" | "hq" => Some("high_quality".to_string()),
		_ => None,
	}
}

fn collider_radius_mm_value(value: Option<f32>, default: f32) -> f32 {
	value.unwrap_or(default).clamp(0.0, 1000.0)
}

fn clamped_f32_or(value: Option<f32>, default: f32, min: f32, max: f32) -> f32 {
	value.unwrap_or(default).clamp(min, max)
}

fn color_adjustment_settings(color: ManifestEnvironmentColor) -> ColorAdjustmentSettings {
	let color_look = color
		.look
		.as_deref()
		.and_then(normalize_color_look)
		.unwrap_or_else(|| "neutral".to_string());
	let mut color_look_intensity = clamped_f32_or(color.intensity, 0.0, 0.0, 1.0);
	if color_look == "neutral" {
		color_look_intensity = 0.0;
	}
	ColorAdjustmentSettings {
		color_exposure: clamped_f32_or(color.exposure, 0.0, -4.0, 4.0),
		color_contrast: clamped_f32_or(color.contrast, 1.0, 0.0, 4.0),
		color_saturation: clamped_f32_or(color.saturation, 1.0, 0.0, 4.0),
		color_look,
		color_look_intensity,
		color_temperature: clamped_f32_or(color.temperature, 0.0, -1.0, 1.0),
		color_tint: clamped_f32_or(color.tint, 0.0, -1.0, 1.0),
	}
}

fn lighting_settings(lighting: ManifestLighting) -> LightingSettings {
	let environment = lighting.environment.unwrap_or_default();
	let directional = lighting.directional.unwrap_or_default();
	let legacy_follow_camera_yaw = directional
		.legacy_reference
		.as_deref()
		.and_then(normalize_light_reference)
		.map(|reference| reference == "camera");
	LightingSettings {
		lighting_environment_enabled: environment.enabled.unwrap_or(true),
		lighting_environment_color: environment.color.map(clamp_rgb).unwrap_or([1.0, 1.0, 1.0]),
		lighting_environment_intensity: clamped_f32_or(environment.intensity, 0.35, 0.0, 2.0),
		lighting_directional_enabled: directional.enabled.unwrap_or(true),
		lighting_directional_color: directional.color.map(clamp_rgb).unwrap_or([1.0, 1.0, 1.0]),
		lighting_directional_intensity: clamped_f32_or(directional.intensity, 1.0, 0.0, 4.0),
		lighting_directional_azimuth_deg: clamped_f32_or(directional.azimuth_deg, 0.0, -360.0, 360.0),
		lighting_directional_elevation_deg: clamped_f32_or(directional.elevation_deg, 33.84, -89.0, 89.0),
		lighting_directional_follow_camera_yaw: directional.follow_camera_yaw.or(legacy_follow_camera_yaw).unwrap_or(true),
		lighting_directional_follow_camera_pitch: directional.follow_camera_pitch.unwrap_or(false),
	}
}

fn debug_settings(debug: Option<&ManifestDebug>) -> DebugSettings {
	DebugSettings {
		show_axes: debug.and_then(|d| d.show_axes).unwrap_or(false),
		show_bone_colliders: debug.and_then(|d| d.show_bone_colliders).unwrap_or(false),
		disable_mtoon_outlines: debug.and_then(|d| d.disable_mtoon_outlines).unwrap_or(false),
		disable_rim_lighting: debug.and_then(|d| d.disable_rim_lighting).unwrap_or(false),
		force_shading_shift_zero: debug.and_then(|d| d.force_shading_shift_zero).unwrap_or(false),
		disable_matcap: debug.and_then(|d| d.disable_matcap).unwrap_or(false),
		disable_emissive: debug.and_then(|d| d.disable_emissive).unwrap_or(false),
		disable_shade_color: debug.and_then(|d| d.disable_shade_color).unwrap_or(false),
		disable_normal_map: debug.and_then(|d| d.disable_normal_map).unwrap_or(false),
		base_texture_only: debug.and_then(|d| d.base_texture_only).unwrap_or(false),
		zero_morphs: debug.and_then(|d| d.zero_morphs).unwrap_or(false),
		vertex_pick_diagnostics: debug.and_then(|d| d.vertex_pick_diagnostics).unwrap_or(false),
	}
}

fn physics_settings(physics: Option<&ManifestPhysics>, avatar_path: Option<&PathBuf>, manifest_path: &Path) -> PhysicsSettings {
	let bone_colliders = physics.and_then(|physics| physics.bone_colliders.as_ref());
	let contacts = physics.and_then(|physics| physics.contacts.as_ref());
	let dynamics = physics.and_then(|physics| physics.dynamics.as_ref());
	let dynamics_solver = dynamics
		.and_then(|dynamics| dynamics.solver.as_ref())
		.or_else(|| physics.and_then(|physics| physics.spring_bone.as_ref()));
	let bone_collider_radius_mm = bone_colliders.and_then(|bone_colliders| bone_colliders.radius_mm.as_ref());
	PhysicsSettings {
		dynamics_enabled: dynamics.and_then(|dynamics| dynamics.enabled),
		contact_parameter_emission: contacts
			.and_then(|contacts| contacts.parameter_emission.or(contacts.parameter_emission_enabled))
			.unwrap_or(false),
		dynamics_physics_configured: dynamics_solver.is_some(),
		dynamics_simulation_hz: dynamics_solver
			.and_then(|physics| physics.simulation_hz)
			.filter(|value| value.is_finite())
			.unwrap_or(60.0)
			.clamp(30.0, 240.0),
		dynamics_substeps: dynamics_solver.and_then(|physics| physics.substeps).unwrap_or(1).clamp(1, 8),
		dynamics_surface_constraints_enabled: dynamics_solver
			.and_then(|physics| physics.surface_constraints.as_ref())
			.and_then(|surface| surface.enabled)
			.unwrap_or_else(default_dynamics_surface_constraints_enabled_setting),
		dynamics_surface_constraint_topology_max_edge_distance_m: dynamics_solver
			.and_then(|physics| physics.surface_constraints.as_ref())
			.and_then(|surface| surface.topology_max_edge_distance_m)
			.filter(|value| value.is_finite())
			.unwrap_or_else(default_dynamics_surface_constraint_topology_max_edge_distance_m_setting)
			.clamp(0.001, 0.2),
		dynamics_surface_constraint_topology_max_mean_edge_distance_m: dynamics_solver
			.and_then(|physics| physics.surface_constraints.as_ref())
			.and_then(|surface| surface.topology_max_mean_edge_distance_m)
			.filter(|value| value.is_finite())
			.unwrap_or_else(default_dynamics_surface_constraint_topology_max_mean_edge_distance_m_setting)
			.clamp(0.001, 0.2),
		dynamics_surface_constraint_spatial_max_distance_m: dynamics_solver
			.and_then(|physics| physics.surface_constraints.as_ref())
			.and_then(|surface| surface.spatial_max_distance_m)
			.filter(|value| value.is_finite())
			.unwrap_or_else(default_dynamics_surface_constraint_spatial_max_distance_m_setting)
			.clamp(0.001, 0.1),
		dynamics_surface_constraint_topology_stiffness: dynamics_solver
			.and_then(|physics| physics.surface_constraints.as_ref())
			.and_then(|surface| surface.topology_stiffness)
			.filter(|value| value.is_finite())
			.unwrap_or_else(default_dynamics_surface_constraint_topology_stiffness_setting)
			.clamp(0.0, 1.0),
		dynamics_surface_constraint_spatial_stiffness: dynamics_solver
			.and_then(|physics| physics.surface_constraints.as_ref())
			.and_then(|surface| surface.spatial_stiffness)
			.filter(|value| value.is_finite())
			.unwrap_or_else(default_dynamics_surface_constraint_spatial_stiffness_setting)
			.clamp(0.0, 1.0),
		dynamics_surface_constraint_min_edge_count: dynamics_solver
			.and_then(|physics| physics.surface_constraints.as_ref())
			.and_then(|surface| surface.min_edge_count)
			.unwrap_or_else(default_dynamics_surface_constraint_min_edge_count_setting)
			.clamp(1, 64),
		dynamics_mesh_cloth_assist: dynamics_solver
			.and_then(|physics| physics.mesh_cloth_assist.as_ref())
			.map(mesh_cloth_assist_setting),
		dynamics_category_overrides: dynamics_category_override_settings(dynamics_solver, avatar_path, manifest_path),
		dynamics_match_overrides: dynamics_match_override_settings(dynamics_solver),
		dynamics_collider_augment_overrides: dynamics_collider_augment_override_settings(dynamics_solver),
		dynamics_group_overrides: dynamics_group_override_settings(dynamics_solver),
		bone_colliders_enabled: bone_colliders.and_then(|bone_colliders| bone_colliders.enabled).unwrap_or(false),
		bone_collider_head: collider_radius_mm_value(bone_collider_radius_mm.and_then(|parts| parts.head), 120.0),
		bone_collider_neck_chest: collider_radius_mm_value(bone_collider_radius_mm.and_then(|parts| parts.neck_chest), 80.0),
		bone_collider_torso: collider_radius_mm_value(bone_collider_radius_mm.and_then(|parts| parts.torso), 140.0),
		bone_collider_upper_arms: collider_radius_mm_value(bone_collider_radius_mm.and_then(|parts| parts.upper_arms), 55.0),
		bone_collider_lower_arms: collider_radius_mm_value(bone_collider_radius_mm.and_then(|parts| parts.lower_arms), 45.0),
		bone_collider_hands: collider_radius_mm_value(bone_collider_radius_mm.and_then(|parts| parts.hands), 50.0),
	}
}

fn mesh_cloth_assist_setting(mesh_cloth_assist: &ManifestDynamicsMeshClothAssist) -> RendererDynamicsMeshClothAssistConfig {
	RendererDynamicsMeshClothAssistConfig {
		enabled: mesh_cloth_assist.enabled.unwrap_or(false),
		body_dominance_threshold: mesh_cloth_assist
			.body_dominance_threshold
			.filter(|value| value.is_finite())
			.unwrap_or(0.55)
			.clamp(0.05, 0.99),
		min_existing_dynamic_weight: mesh_cloth_assist
			.min_existing_dynamic_weight
			.filter(|value| value.is_finite())
			.unwrap_or(0.05)
			.clamp(0.0, 0.95),
		seed_missing_dynamic_influence: mesh_cloth_assist.seed_missing_dynamic_influence.unwrap_or(true),
		max_assist_weight: mesh_cloth_assist
			.max_assist_weight
			.filter(|value| value.is_finite())
			.unwrap_or(0.35)
			.clamp(0.0, 0.95),
		mesh_path_contains: mesh_cloth_assist
			.mesh_path_contains
			.clone()
			.unwrap_or_default()
			.into_iter()
			.map(|value| value.trim().to_string())
			.filter(|value| !value.is_empty())
			.collect(),
	}
}

fn render_quality_settings(render_quality: ManifestRenderQuality, legacy_aa: Option<String>) -> RenderQualitySettings {
	RenderQualitySettings {
		aa: render_quality.aa.or(legacy_aa).unwrap_or_else(|| "off".to_string()),
		texture_resolution_limit: render_quality.texture_resolution_limit.unwrap_or_else(|| "off".to_string()),
		texture_compression: render_quality
			.texture_compression
			.as_deref()
			.and_then(normalize_texture_compression_mode)
			.unwrap_or_else(|| "balanced".to_string()),
		mipmap_filter: render_quality.mipmap_filter.unwrap_or_else(|| "mitchell".to_string()),
		render_backend: render_quality.render_backend.unwrap_or_else(|| "vulkan".to_string()),
		block_compression_encoder: render_quality.block_compression_encoder.unwrap_or_else(|| "gpu".to_string()),
		block_compression_cpu_threads: render_quality.block_compression_cpu_threads.unwrap_or(4).max(1),
		texture_compression_advanced: TextureCompressionAdvancedSetting::from_manifest(render_quality.texture_compression_advanced),
		processed_texture_cache: render_quality.processed_texture_cache.unwrap_or(true),
		skin_tone_matching: render_quality.skin_tone_matching.unwrap_or(false),
	}
}

fn clamp_target_fps(value: f32) -> f32 {
	if value.is_finite() { value.clamp(30.0, 300.0) } else { 60.0 }
}

fn runtime_target_fps(runtime: Option<ManifestRuntime>) -> f32 {
	runtime.and_then(|runtime| runtime.target_fps).map(clamp_target_fps).unwrap_or(60.0)
}

fn motion_settings(motion: ManifestMotion, legacy_vmc_address: Option<String>, legacy_vmc_port: Option<u16>) -> MotionSettings {
	let vmc_udp = motion.vmc_udp.unwrap_or_default();
	let unmotion_zenoh = motion.unmotion_zenoh.unwrap_or_default();
	let legacy_key = unmotion_zenoh.key.clone();
	let legacy_connect = unmotion_zenoh
		.connect
		.as_deref()
		.map(str::trim)
		.filter(|address| !address.is_empty())
		.map(str::to_string);
	let unmotion_zenoh_subscriptions = if unmotion_zenoh.subscriptions.is_empty() {
		vec![subscription_from_legacy(legacy_key.as_deref(), legacy_connect.as_deref())]
	} else {
		unmotion_zenoh
			.subscriptions
			.into_iter()
			.map(|subscription| UnmotionZenohSubscriptionSetting {
				id: subscription
					.id
					.map(|id| id.trim().to_string())
					.filter(|id| !id.is_empty())
					.unwrap_or_else(|| "un-motion/frame".to_string()),
				lan_enabled: subscription.lan_enabled.unwrap_or(false),
				host: subscription
					.host
					.map(|host| host.trim().to_string())
					.filter(|host| !host.is_empty()),
				port: subscription.port.filter(|port| *port > 0).unwrap_or(DEFAULT_UNMFZ_TCP_PORT),
			})
			.collect()
	};
	let look_at = motion.look_at.unwrap_or_default();
	let vmc_port = vmc_udp.port.or(legacy_vmc_port);
	let vmc_address = vmc_udp
		.address
		.or(legacy_vmc_address)
		.or_else(|| vmc_port.map(vmc_address_from_port));
	let primary_motion_source = match motion
		.primary_source
		.as_deref()
		.map(str::trim)
		.map(str::to_ascii_lowercase)
		.as_deref()
	{
		Some("unmotion_zenoh") => "unmotion_zenoh".to_string(),
		Some("vmc") => "vmc".to_string(),
		_ => "vmc".to_string(),
	};
	MotionSettings {
		motion_vmc_enabled: vmc_udp.enabled.unwrap_or(vmc_address.is_some()),
		vmc_address,
		vmc_port,
		motion_unmotion_enabled: unmotion_zenoh.enabled.unwrap_or(false),
		unmotion_zenoh_key: legacy_key,
		unmotion_zenoh_connect: legacy_connect,
		unmotion_zenoh_subscriptions,
		look_at_enabled: look_at.enabled.unwrap_or(false),
		look_at_clamp_deg: Some(clamped_f32_or(look_at.clamp_deg, 30.0, 0.0, 90.0)),
		apply_vmc_root_translation: motion.apply_vmc_root_translation.unwrap_or(false),
		primary_motion_source,
	}
}

fn subscription_from_legacy(key: Option<&str>, connect: Option<&str>) -> UnmotionZenohSubscriptionSetting {
	let mut subscription = UnmotionZenohSubscriptionSetting {
		id: key
			.map(str::trim)
			.filter(|id| !id.is_empty())
			.unwrap_or("un-motion/frame")
			.to_string(),
		..Default::default()
	};
	if let Some((host, port)) = connect.and_then(|address| address.rsplit_once(':')) {
		if let Ok(port) = port.parse::<u16>() {
			subscription.lan_enabled = true;
			subscription.host = Some(host.to_string());
			subscription.port = port;
		}
	}
	subscription
}

fn audio_link_settings(audio_link: ManifestAudioLink) -> AudioLinkSettings {
	let source = match audio_link.source.as_deref().map(str::trim).map(str::to_ascii_lowercase).as_deref() {
		Some("input_device") => "input_device".to_string(),
		_ => "none".to_string(),
	};
	AudioLinkSettings {
		source,
		input_device_id: audio_link
			.input_device_id
			.and_then(|value| (!value.trim().is_empty()).then(|| value.trim().to_string())),
		input_device_name_hint: audio_link
			.input_device_name_hint
			.and_then(|value| (!value.trim().is_empty()).then(|| value.trim().to_string())),
	}
}

fn window_settings(
	window: ManifestWindow,
	legacy_icon_path: Option<PathBuf>,
	legacy_transparent: Option<bool>,
	legacy_input_passthrough: Option<bool>,
	legacy_decorations: Option<bool>,
) -> WindowSettings {
	let transparent = window.transparent.or(legacy_transparent).unwrap_or(false);
	WindowSettings {
		icon_path: window.icon_path.or(legacy_icon_path).map(|path| path.display().to_string()),
		transparent,
		input_passthrough: transparent && window.input_passthrough.or(legacy_input_passthrough).unwrap_or(false),
		decorations: window.decorations.or(legacy_decorations).unwrap_or(true),
		always_on_top: window.always_on_top.unwrap_or(false),
		minimized: window.minimized.unwrap_or(false),
		x: window.x,
		y: window.y,
		width: window.width.unwrap_or(800),
		height: window.height.unwrap_or(600),
	}
}

fn camera_settings(camera: Option<&ManifestCameraSetting>) -> CameraSettings {
	CameraSettings {
		locked: camera.and_then(|camera| camera.locked).unwrap_or(false),
		target: camera.and_then(|camera| camera.target),
		longitude_deg: camera.and_then(|camera| camera.longitude_deg),
		latitude_deg: camera.and_then(|camera| camera.latitude_deg),
		radius: camera.and_then(|camera| camera.radius),
		diagonal_fov_deg: camera.and_then(|camera| camera.diagonal_fov_deg),
	}
}

fn output_settings(output: Option<ManifestOutput>, legacy_spout: Option<ManifestSpout>) -> OutputSettings {
	let spout = output.and_then(|output| output.spout2).or(legacy_spout).unwrap_or_default();
	OutputSettings {
		spout_enabled: spout.enabled.unwrap_or(false),
		spout_name: spout.name,
		spout_width: spout.width,
		spout_height: spout.height,
	}
}

fn post_effect_settings(post: Option<ManifestPostEffects>) -> PostEffectSettings {
	let mut settings = PostEffectSettings {
		bloom_enabled: false,
		bloom_strength: 0.35,
		bloom_threshold: 0.65,
		bloom_radius: 8.0,
		bloom_quality: "compact".to_string(),
		ssao_enabled: false,
		ssao_strength: 0.25,
		ssao_radius: 4.0,
		ssao_bias: 0.0015,
		ssao_range: 0.03,
	};
	let Some(post) = post else {
		return settings;
	};
	if let Some(bloom) = post.bloom {
		settings.bloom_enabled = bloom.enabled.unwrap_or(false);
		settings.bloom_strength = clamped_f32_or(bloom.strength, 0.35, 0.0, 2.0);
		settings.bloom_threshold = clamped_f32_or(bloom.threshold, 0.65, 0.0, 2.0);
		settings.bloom_radius = clamped_f32_or(bloom.radius, 8.0, 0.0, 32.0);
		settings.bloom_quality = bloom
			.quality
			.as_deref()
			.and_then(normalize_bloom_quality)
			.unwrap_or_else(|| "compact".to_string());
	}
	if let Some(ssao) = post.ssao {
		settings.ssao_enabled = ssao.enabled.unwrap_or(false);
		if let Some(strength) = ssao.strength {
			settings.ssao_strength = strength.clamp(0.0, 1.0);
		}
		if let Some(radius) = ssao.radius {
			settings.ssao_radius = radius.clamp(1.0, 24.0);
		}
		if let Some(bias) = ssao.bias {
			settings.ssao_bias = bias.clamp(0.0, 0.02);
		}
		if let Some(range) = ssao.range {
			settings.ssao_range = range.clamp(0.001, 0.2);
		}
	}
	settings
}

fn avatar_effect_settings(avatar_effects: Option<ManifestAvatarEffects>) -> AvatarEffectSettings {
	let mut settings = AvatarEffectSettings {
		outline_policy: "off".to_string(),
		outline_type: "silhouette".to_string(),
		outline_width: None,
		outline_color: None,
		outline_lighting_mix: None,
		outline_roundness: None,
		rim_policy: "authored".to_string(),
		rim_color: None,
		rim_intensity: None,
		rim_lighting_mix: None,
		rim_fresnel_power: None,
		rim_lift: None,
		matcap_scale: 1.0,
		specular_enabled: false,
		specular_intensity: 0.25,
		specular_power: 24.0,
		ambient_occlusion_strength: 1.0,
		contact_shadow_enabled: false,
		contact_shadow_strength: 0.35,
		contact_shadow_radius: 0.55,
		contact_shadow_softness: 1.8,
		contact_shadow_height: 0.0,
	};
	let Some(avatar_effects) = avatar_effects else {
		return settings;
	};
	if let Some(policy) = avatar_effects.outline_policy.as_deref().and_then(normalize_outline_policy) {
		settings.outline_policy = policy;
	}
	if let Some(kind) = avatar_effects.outline_type.as_deref().and_then(normalize_outline_type) {
		settings.outline_type = kind;
	}
	if let Some(width) = avatar_effects.outline_width {
		settings.outline_width = Some(width.max(0.0));
	}
	if let Some(color) = avatar_effects.outline_color {
		settings.outline_color = Some(clamp_rgb(color));
	}
	if let Some(lighting_mix) = avatar_effects.outline_lighting_mix {
		settings.outline_lighting_mix = Some(lighting_mix.clamp(0.0, 1.0));
	}
	if let Some(roundness) = avatar_effects.outline_roundness {
		settings.outline_roundness = Some(roundness.clamp(0.0, 1.0));
	}
	if let Some(outline) = avatar_effects.outline {
		if let Some(policy) = outline.policy.as_deref().and_then(normalize_outline_policy) {
			settings.outline_policy = policy;
		}
		if let Some(kind) = outline.r#type.as_deref().and_then(normalize_outline_type) {
			settings.outline_type = kind;
		}
		if let Some(width) = outline.width {
			settings.outline_width = Some(width.max(0.0));
		}
		if let Some(color) = outline.color {
			settings.outline_color = Some(clamp_rgb(color));
		}
		if let Some(lighting_mix) = outline.lighting_mix {
			settings.outline_lighting_mix = Some(lighting_mix.clamp(0.0, 1.0));
		}
		if let Some(roundness) = outline.roundness {
			settings.outline_roundness = Some(roundness.clamp(0.0, 1.0));
		}
	}
	if let Some(rim) = avatar_effects.rim {
		if let Some(policy) = rim.policy.as_deref().and_then(normalize_rim_policy) {
			settings.rim_policy = policy;
		}
		if let Some(color) = rim.color {
			settings.rim_color = Some(clamp_rgb(color));
		}
		if let Some(intensity) = rim.intensity {
			settings.rim_intensity = Some(intensity.clamp(0.0, 4.0));
		}
		if let Some(lighting_mix) = rim.lighting_mix {
			settings.rim_lighting_mix = Some(lighting_mix.clamp(0.0, 1.0));
		}
		if let Some(power) = rim.fresnel_power {
			settings.rim_fresnel_power = Some(power.max(0.00001));
		}
		if let Some(lift) = rim.lift {
			settings.rim_lift = Some(lift.clamp(-1.0, 1.0));
		}
	}
	if let Some(matcap) = avatar_effects.matcap {
		if let Some(scale) = matcap.scale {
			settings.matcap_scale = scale.clamp(0.0, 2.0);
		}
	}
	if let Some(specular) = avatar_effects.specular {
		settings.specular_enabled = specular.enabled.unwrap_or(false);
		if let Some(intensity) = specular.intensity {
			settings.specular_intensity = intensity.clamp(0.0, 2.0);
		}
		if let Some(power) = specular.power {
			settings.specular_power = power.clamp(1.0, 128.0);
		}
	}
	if let Some(ambient_occlusion) = avatar_effects.ambient_occlusion {
		if let Some(strength) = ambient_occlusion.strength {
			settings.ambient_occlusion_strength = strength.clamp(0.0, 2.0);
		}
	}
	if let Some(contact_shadow) = avatar_effects.contact_shadow {
		settings.contact_shadow_enabled = contact_shadow.enabled.unwrap_or(false);
		if let Some(strength) = contact_shadow.strength {
			settings.contact_shadow_strength = strength.clamp(0.0, 1.0);
		}
		if let Some(radius) = contact_shadow.radius {
			settings.contact_shadow_radius = radius.clamp(0.05, 3.0);
		}
		if let Some(softness) = contact_shadow.softness {
			settings.contact_shadow_softness = softness.clamp(0.1, 8.0);
		}
		if let Some(height) = contact_shadow.height {
			settings.contact_shadow_height = height.clamp(-1.0, 1.0);
		}
	}
	settings
}

fn validate_bloom_quality(value: &str) -> Result<String, String> {
	normalize_bloom_quality(value).ok_or_else(|| "bloom quality must be compact or high_quality".to_string())
}

fn json_outline_policy(value: &serde_json::Value, field: &str) -> Result<String, String> {
	let raw = json_string(value, field)?;
	normalize_outline_policy(&raw).ok_or_else(|| format!("{field} must be off or override"))
}

fn json_outline_type(value: &serde_json::Value, field: &str) -> Result<String, String> {
	let raw = json_string(value, field)?;
	normalize_outline_type(&raw).ok_or_else(|| format!("{field} must be one of silhouette, ink, brush, double"))
}

fn clamp_rgb(rgb: [f32; 3]) -> [f32; 3] {
	[rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)]
}

fn json_rgb(value: &serde_json::Value, field: &str) -> Result<[f32; 3], String> {
	let values = value.as_array().ok_or_else(|| format!("{field} must be an RGB array"))?;
	if values.len() != 3 {
		return Err(format!("{field} must have exactly 3 components"));
	}
	let mut rgb = [0.0_f32; 3];
	for (i, slot) in rgb.iter_mut().enumerate() {
		*slot = values[i]
			.as_f64()
			.map(|v| v as f32)
			.ok_or_else(|| format!("{field}[{i}] must be a number"))?;
	}
	Ok(clamp_rgb(rgb))
}

fn default_vmc_address() -> String {
	"0.0.0.0:39539".to_string()
}

fn vmc_address_from_port(port: u16) -> String {
	format!("0.0.0.0:{port}")
}

fn json_u32(value: &serde_json::Value, field: &str) -> Result<u32, String> {
	let value = value.as_u64().ok_or_else(|| format!("{field} must be a number"))?;
	u32::try_from(value).map_err(|_| format!("{field} must fit in u32"))
}

fn json_usize(value: &serde_json::Value, field: &str) -> Result<usize, String> {
	let value = value.as_u64().ok_or_else(|| format!("{field} must be a number"))?;
	usize::try_from(value).map_err(|_| format!("{field} must fit in usize"))
}

/// Camera/物理量で使う f32 入力。`as_f64` を経由するので JSON 上は整数でも float でも受け付ける。
fn json_f32(value: &serde_json::Value, field: &str) -> Result<f32, String> {
	value.as_f64().map(|v| v as f32).ok_or_else(|| format!("{field} must be a number"))
}

fn json_optional_i16_px(value: &serde_json::Value, field: &str) -> Result<Option<i64>, String> {
	if value.is_null() {
		return Ok(None);
	}
	let value = value.as_i64().ok_or_else(|| format!("{field} must be an integer or null"))?;
	if !(-32768..=32767).contains(&value) {
		return Err(format!("{field} must fit in i16 px (-32768..=32767)"));
	}
	Ok(Some(value))
}

fn parse_manifest_value(text: &str, path: &Path) -> Result<toml::Value, String> {
	let table = toml::from_str::<toml::Table>(text).map_err(|e| format!("parse {}: {e}", path.display()))?;
	Ok(toml::Value::Table(table))
}

fn read_manifest_value(path: &Path) -> Result<toml::Value, String> {
	let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
	parse_manifest_value(&text, path)
}

fn write_manifest_value(path: &Path, manifest: &toml::Value) -> Result<(), String> {
	let text = toml::to_string_pretty(manifest).map_err(|e| format!("serialize manifest: {e}"))?;
	profile_write::replace(path, text.as_bytes()).map_err(|e| format!("write {}: {e}", path.display()))
}

fn create_manifest_value(path: &Path, manifest: &toml::Value) -> Result<(), String> {
	let text = toml::to_string_pretty(manifest).map_err(|e| format!("serialize manifest: {e}"))?;
	profile_write::create(path, text.as_bytes()).map_err(|e| format!("create {}: {e}", path.display()))
}

fn manifest_has_nested_key(manifest: &toml::Value, path: &[&str]) -> bool {
	let Some((leaf, parents)) = path.split_last() else {
		return false;
	};
	let mut table = match manifest.as_table() {
		Some(table) => table,
		None => return false,
	};
	for parent in parents {
		let Some(next) = table.get(*parent) else {
			return false;
		};
		table = match next.as_table() {
			Some(table) => table,
			None => return false,
		};
	}
	table.contains_key(*leaf)
}

fn migrate_root_key_to_nested_if_missing(manifest: &mut toml::Value, root_key: &str, nested_path: &[&str]) -> Result<(), String> {
	let value = manifest.as_table().and_then(|table| table.get(root_key)).cloned();
	if let Some(value) = value {
		if !manifest_has_nested_key(manifest, nested_path) {
			set_nested_value(manifest, nested_path, value)?;
		}
		remove_root_key(manifest, root_key)?;
	}
	Ok(())
}

fn migrate_avatar_manifest_to_v2(manifest: &mut toml::Value) -> Result<(), String> {
	migrate_root_key_to_nested_if_missing(manifest, "aa", &["render_quality", "aa"])?;
	migrate_root_key_to_nested_if_missing(manifest, "icon_path", &["window", "icon_path"])?;
	migrate_root_key_to_nested_if_missing(manifest, "transparent", &["window", "transparent"])?;
	migrate_root_key_to_nested_if_missing(manifest, "input_passthrough", &["window", "input_passthrough"])?;
	migrate_root_key_to_nested_if_missing(manifest, "decorations", &["window", "decorations"])?;
	migrate_root_key_to_nested_if_missing(manifest, "vmc_address", &["motion", "vmc_udp", "address"])?;
	migrate_root_key_to_nested_if_missing(manifest, "vmc_port", &["motion", "vmc_udp", "port"])?;
	migrate_root_key_to_nested_if_missing(manifest, "spout", &["output", "spout2"])?;
	migrate_root_key_to_nested_if_missing(manifest, "spring_bones", &["physics", "dynamics", "enabled"])?;
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	Ok(())
}

fn migrate_legacy_spring_bone_solver_to_v2(manifest: &mut toml::Value) -> Result<(), String> {
	let legacy = manifest.get("physics").and_then(|physics| physics.get("spring_bone")).cloned();
	let Some(legacy) = legacy else {
		return Ok(());
	};
	if !manifest_has_nested_key(manifest, &["physics", "dynamics", "solver"]) {
		set_nested_value(manifest, &["physics", "dynamics", "solver"], legacy)?;
	}
	remove_nested_key(manifest, &["physics", "spring_bone"])
}

fn remove_root_key(manifest: &mut toml::Value, key: &str) -> Result<(), String> {
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	table.remove(key);
	Ok(())
}

fn set_optional_root_string(manifest: &mut toml::Value, key: &str, value: String) -> Result<(), String> {
	if value.trim().is_empty() {
		remove_root_key(manifest, key)
	} else {
		set_root_string(manifest, key, value)
	}
}

fn set_root_string(manifest: &mut toml::Value, key: &str, value: String) -> Result<(), String> {
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	table.insert(key.to_string(), toml::Value::String(value));
	Ok(())
}

fn set_profile_value(manifest: &mut toml::Value, key: &str, value: toml::Value) -> Result<(), String> {
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	let profile = table
		.entry("profile".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "profile must be a table".to_string())?;
	profile.insert(key.to_string(), value);
	Ok(())
}

fn set_root_array(manifest: &mut toml::Value, key: &str, value: Vec<toml::Value>) -> Result<(), String> {
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	table.insert(key.to_string(), toml::Value::Array(value));
	Ok(())
}

fn set_root_rgb_array(manifest: &mut toml::Value, key: &str, color: [f32; 3]) -> Result<(), String> {
	set_root_array(manifest, key, toml_rgb_array(color))
}

fn set_nested_bool(manifest: &mut toml::Value, path: &[&str], value: bool) -> Result<(), String> {
	set_nested_value(manifest, path, toml::Value::Boolean(value))
}

fn set_nested_json_bool(manifest: &mut toml::Value, path: &[&str], value: &serde_json::Value, field: &str) -> Result<(), String> {
	set_nested_bool(manifest, path, json_bool(value, field)?)
}

fn set_nested_integer(manifest: &mut toml::Value, path: &[&str], value: i64) -> Result<(), String> {
	set_nested_value(manifest, path, toml::Value::Integer(value))
}

fn set_nested_string(manifest: &mut toml::Value, path: &[&str], value: String) -> Result<(), String> {
	set_nested_value(manifest, path, toml::Value::String(value))
}

fn set_nested_json_string(manifest: &mut toml::Value, path: &[&str], value: &serde_json::Value, field: &str) -> Result<(), String> {
	set_nested_string(manifest, path, json_string(value, field)?)
}

fn set_nested_float(manifest: &mut toml::Value, path: &[&str], value: f32) -> Result<(), String> {
	set_nested_value(manifest, path, toml::Value::Float(f64::from(value)))
}

fn set_nested_rgb_array(manifest: &mut toml::Value, path: &[&str], color: [f32; 3]) -> Result<(), String> {
	set_nested_value(manifest, path, toml::Value::Array(toml_rgb_array(color)))
}

fn toml_rgb_array(color: [f32; 3]) -> Vec<toml::Value> {
	color.into_iter().map(|v| toml::Value::Float(f64::from(v))).collect()
}

fn set_nested_ranged_float(
	manifest: &mut toml::Value,
	path: &[&str],
	value: &serde_json::Value,
	field: &str,
	range: std::ops::RangeInclusive<f32>,
	range_label: &str,
) -> Result<(), String> {
	let value = json_f32(value, field)?;
	if !range.contains(&value) {
		return Err(format!("{field} must be in {range_label}"));
	}
	set_nested_float(manifest, path, value)
}

fn ranged_float_toml_value(
	value: &serde_json::Value,
	field: &str,
	range: std::ops::RangeInclusive<f32>,
	range_label: &str,
) -> Result<toml::Value, String> {
	let value = json_f32(value, field)?;
	if !range.contains(&value) {
		return Err(format!("{field} must be in {range_label}"));
	}
	Ok(toml::Value::Float(f64::from(value)))
}

fn set_nested_ranged_u32(
	manifest: &mut toml::Value,
	path: &[&str],
	value: &serde_json::Value,
	field: &str,
	range: std::ops::RangeInclusive<u32>,
	range_label: &str,
) -> Result<(), String> {
	let value = ranged_u32(value, field, range, range_label)?;
	set_nested_integer(manifest, path, i64::from(value))
}

fn ranged_u32_toml_value(
	value: &serde_json::Value,
	field: &str,
	range: std::ops::RangeInclusive<u32>,
	range_label: &str,
) -> Result<toml::Value, String> {
	let value = ranged_u32(value, field, range, range_label)?;
	Ok(toml::Value::Integer(i64::from(value)))
}

fn ranged_u32(value: &serde_json::Value, field: &str, range: std::ops::RangeInclusive<u32>, range_label: &str) -> Result<u32, String> {
	let value = json_u32(value, field)?;
	if !range.contains(&value) {
		return Err(format!("{field} must be in {range_label}"));
	}
	Ok(value)
}

fn set_collider_part_radius_mm(manifest: &mut toml::Value, part: &str, value: f32) -> Result<(), String> {
	if !value.is_finite() || !(0.0..=1000.0).contains(&value) {
		return Err(format!("physics.bone_colliders.radius_mm.{part} must be in [0.0, 1000.0]"));
	}
	let _ = remove_nested_key(manifest, &["physics", "bone_colliders", "parts"]);
	set_nested_float(manifest, &["physics", "bone_colliders", "radius_mm", part], value)
}

fn apply_dynamics_category_override_value(
	manifest: &mut toml::Value,
	setting: &AvatarSetting,
	field: &str,
	value: serde_json::Value,
) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let rest = field
		.strip_prefix("physics.dynamics.solver.overrides.")
		.or_else(|| field.strip_prefix("physics.spring_bone.overrides."))
		.ok_or_else(|| format!("invalid UNPhysics override field: {field}"))?;
	let (category, key) = rest
		.split_once('.')
		.ok_or_else(|| format!("invalid UNPhysics override field: {field}"))?;
	let category = normalize_dynamics_category_id(category);
	let authored = dynamics_authored_params_for_setting(setting, &category);
	if key == "mode" {
		let mode = validate_dynamics_override_mode(json_string(&value, field)?.as_str())?;
		set_dynamics_category_mode(manifest, &category, &mode, authored)?;
		return Ok(());
	}
	if key == "reset" {
		let mode = setting
			.dynamics_category_overrides
			.iter()
			.find(|item| item.category == category)
			.map(|item| item.mode.as_str())
			.unwrap_or("authored")
			.to_string();
		set_dynamics_category_mode(manifest, &category, &mode, authored)?;
		return Ok(());
	}
	if key == "preset" {
		let preset = json_string(&value, field)?;
		let solver = dynamics_category_override_solver(manifest, &category).unwrap_or_else(|| "verlet".to_string());
		set_dynamics_category_recommended_preset(manifest, &category, &solver, &preset)?;
		return Ok(());
	}
	let (toml_key, toml_value) = match key {
		"solver" => (
			"solver",
			toml::Value::String(validate_dynamics_solver(json_string(&value, field)?.as_str())?),
		),
		"damping_half_life_ms" => (
			"damping_half_life_ms",
			ranged_float_toml_value(&value, field, 1.0..=10_000.0, "[1, 10000]")?,
		),
		"rest_response" => ("rest_response", ranged_float_toml_value(&value, field, 0.0..=1.0, "[0, 1]")?),
		"stiffness_hz" => ("rest_response", ranged_float_toml_value(&value, field, 0.0..=1.0, "[0, 1]")?),
		"shape_preservation" => ("shape_preservation", ranged_float_toml_value(&value, field, 0.0..=1.0, "[0, 1]")?),
		"bounce_scale" => ("bounce_scale", ranged_float_toml_value(&value, field, 0.0..=4.0, "[0, 4]")?),
		"stretch_range_scale" => ("stretch_range_scale", ranged_float_toml_value(&value, field, 0.0..=4.0, "[0, 4]")?),
		"stretch_motion" => ("stretch_motion", ranged_float_toml_value(&value, field, 0.0..=1.0, "[0, 1]")?),
		"motion_coupling" => ("motion_coupling", ranged_float_toml_value(&value, field, 0.0..=1.0, "[0, 1]")?),
		"xpbd_compliance" => ("xpbd_compliance", ranged_float_toml_value(&value, field, 0.0..=10.0, "[0, 10]")?),
		"constraint_iterations" => ("constraint_iterations", ranged_u32_toml_value(&value, field, 1..=32, "[1, 32]")?),
		_ => return Err(format!("unknown UNPhysics override field: {field}")),
	};
	set_dynamics_category_override_value(manifest, &category, toml_key, toml_value)
}

fn apply_dynamics_group_overrides_value(manifest: &mut toml::Value, value: serde_json::Value) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let items = value
		.as_array()
		.ok_or_else(|| "physics.dynamics.solver.group_overrides must be an array".to_string())?;
	let mut overrides = Vec::new();
	for (index, item) in items.iter().enumerate() {
		let table = item
			.as_object()
			.ok_or_else(|| format!("physics.dynamics.solver.group_overrides[{index}] must be an object"))?;
		let source_id = table
			.get("source_id")
			.or_else(|| table.get("sourceId"))
			.or_else(|| table.get("source"))
			.and_then(serde_json::Value::as_str)
			.unwrap_or("")
			.trim();
		if source_id.is_empty() {
			continue;
		}
		let mut toml_table = toml::map::Map::new();
		toml_table.insert("source_id".to_string(), toml::Value::String(source_id.to_string()));
		for (key, raw_value) in table {
			match key.as_str() {
				"source_id" | "sourceId" | "source" => {}
				"solver" => {
					toml_table.insert(
						"solver".to_string(),
						toml::Value::String(validate_dynamics_solver(json_string(raw_value, key)?.as_str())?),
					);
				}
				"damping_half_life_ms" => {
					toml_table.insert(
						"damping_half_life_ms".to_string(),
						ranged_float_toml_value(raw_value, key, 1.0..=10_000.0, "[1, 10000]")?,
					);
				}
				"rest_response" | "stiffness_hz" => {
					toml_table.insert(
						"rest_response".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"shape_preservation" => {
					toml_table.insert(
						"shape_preservation".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"bounce_scale" => {
					toml_table.insert(
						"bounce_scale".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=4.0, "[0, 4]")?,
					);
				}
				"stretch_range_scale" => {
					toml_table.insert(
						"stretch_range_scale".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=4.0, "[0, 4]")?,
					);
				}
				"stretch_motion" => {
					toml_table.insert(
						"stretch_motion".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"motion_coupling" => {
					toml_table.insert(
						"motion_coupling".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"drag_scale" => {
					toml_table.insert(
						"drag_scale".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=10.0, "[0, 10]")?,
					);
				}
				"xpbd_compliance" => {
					toml_table.insert(
						"xpbd_compliance".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=10.0, "[0, 10]")?,
					);
				}
				"constraint_iterations" => {
					toml_table.insert(
						"constraint_iterations".to_string(),
						ranged_u32_toml_value(raw_value, key, 1..=32, "[1, 32]")?,
					);
				}
				_ => return Err(format!("unknown UNPhysics group override field: {key}")),
			}
		}
		overrides.push(toml::Value::Table(toml_table));
	}
	if overrides.is_empty() {
		remove_nested_key(manifest, &["physics", "dynamics", "solver", "group_overrides"])
	} else {
		set_nested_value(
			manifest,
			&["physics", "dynamics", "solver", "group_overrides"],
			toml::Value::Array(overrides),
		)
	}
}

fn string_list_values(value: &serde_json::Value, field: &str) -> Result<Vec<String>, String> {
	let array = value.as_array().ok_or_else(|| format!("{field} must be an array"))?;
	let items = array
		.iter()
		.map(|item| json_string(item, field).map(|value| value.trim().to_string()))
		.collect::<Result<Vec<_>, _>>()?
		.into_iter()
		.filter(|value| !value.is_empty())
		.collect();
	Ok(items)
}

fn string_list_toml_value(value: &serde_json::Value, field: &str) -> Result<Option<toml::Value>, String> {
	let items: Vec<_> = string_list_values(value, field)?.into_iter().map(toml::Value::String).collect();
	Ok((!items.is_empty()).then_some(toml::Value::Array(items)))
}

fn apply_dynamics_collider_augment_overrides_value(manifest: &mut toml::Value, value: serde_json::Value) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let items = value
		.as_array()
		.ok_or_else(|| "physics.dynamics.solver.collider_augment_overrides must be an array".to_string())?;
	let mut overrides = Vec::new();
	for (index, item) in items.iter().enumerate() {
		let table = item
			.as_object()
			.ok_or_else(|| format!("physics.dynamics.solver.collider_augment_overrides[{index}] must be an object"))?;
		let mut toml_table = toml::map::Map::new();
		for (key, raw_value) in table {
			match key.as_str() {
				"name" => {
					let value = json_string(raw_value, key)?.trim().to_string();
					if !value.is_empty() {
						toml_table.insert("name".to_string(), toml::Value::String(value));
					}
				}
				"source_id_contains" | "sourceIdContains" | "source_contains" | "contains" => {
					if let Some(value) = string_list_toml_value(raw_value, key)? {
						toml_table.insert("source_id_contains".to_string(), value);
					}
				}
				"collider_path_contains" | "colliderPathContains" | "collider_contains" => {
					if let Some(value) = string_list_toml_value(raw_value, key)? {
						toml_table.insert("collider_path_contains".to_string(), value);
					}
				}
				_ => return Err(format!("unknown UNPhysics collider augment override field: {key}")),
			}
		}
		let has_source = toml_table
			.get("source_id_contains")
			.and_then(toml::Value::as_array)
			.map(|values| !values.is_empty())
			.unwrap_or(false);
		let has_collider = toml_table
			.get("collider_path_contains")
			.and_then(toml::Value::as_array)
			.map(|values| !values.is_empty())
			.unwrap_or(false);
		if !has_source || !has_collider {
			return Err(format!(
				"physics.dynamics.solver.collider_augment_overrides[{index}] requires non-empty source_id_contains and collider_path_contains"
			));
		}
		overrides.push(toml::Value::Table(toml_table));
	}
	if overrides.is_empty() {
		remove_nested_key(manifest, &["physics", "dynamics", "solver", "collider_augment_overrides"])
	} else {
		set_nested_value(
			manifest,
			&["physics", "dynamics", "solver", "collider_augment_overrides"],
			toml::Value::Array(overrides),
		)
	}
}

fn validate_dynamics_match_regexes(values: &[String], field: &str) -> Result<(), String> {
	for pattern in values {
		regex::Regex::new(pattern).map_err(|error| format!("{field} contains invalid regular expression {pattern:?}: {error}"))?;
	}
	Ok(())
}

fn apply_dynamics_match_overrides_value(manifest: &mut toml::Value, value: serde_json::Value) -> Result<(), String> {
	migrate_legacy_spring_bone_solver_to_v2(manifest)?;
	let items = value
		.as_array()
		.ok_or_else(|| "physics.dynamics.solver.match_overrides must be an array".to_string())?;
	let mut overrides = Vec::new();
	for (index, item) in items.iter().enumerate() {
		let table = item
			.as_object()
			.ok_or_else(|| format!("physics.dynamics.solver.match_overrides[{index}] must be an object"))?;
		let mut toml_table = toml::map::Map::new();
		for (key, raw_value) in table {
			match key.as_str() {
				"name" => {
					let value = json_string(raw_value, key)?.trim().to_string();
					if !value.is_empty() {
						toml_table.insert("name".to_string(), toml::Value::String(value));
					}
				}
				"source_id" | "sourceId" | "source" => {
					let value = json_string(raw_value, key)?.trim().to_string();
					if !value.is_empty() {
						toml_table.insert("source_id".to_string(), toml::Value::String(value));
					}
				}
				"source_id_contains" | "sourceIdContains" | "source_contains" | "contains" => {
					if let Some(value) = string_list_toml_value(raw_value, key)? {
						toml_table.insert("source_id_contains".to_string(), value);
					}
				}
				"source_id_regex" | "sourceIdRegex" | "source_regex" | "regex" => {
					let values = string_list_values(raw_value, key)?;
					validate_dynamics_match_regexes(&values, key)?;
					if !values.is_empty() {
						toml_table.insert(
							"source_id_regex".to_string(),
							toml::Value::Array(values.into_iter().map(toml::Value::String).collect()),
						);
					}
				}
				"solver" => {
					toml_table.insert(
						"solver".to_string(),
						toml::Value::String(validate_dynamics_solver(json_string(raw_value, key)?.as_str())?),
					);
				}
				"damping_half_life_ms" => {
					toml_table.insert(
						"damping_half_life_ms".to_string(),
						ranged_float_toml_value(raw_value, key, 1.0..=10_000.0, "[1, 10000]")?,
					);
				}
				"rest_response" | "stiffness_hz" => {
					toml_table.insert(
						"rest_response".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"shape_preservation" => {
					toml_table.insert(
						"shape_preservation".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"bounce_scale" => {
					toml_table.insert(
						"bounce_scale".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=4.0, "[0, 4]")?,
					);
				}
				"stretch_range_scale" => {
					toml_table.insert(
						"stretch_range_scale".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=4.0, "[0, 4]")?,
					);
				}
				"stretch_motion" => {
					toml_table.insert(
						"stretch_motion".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"motion_coupling" => {
					toml_table.insert(
						"motion_coupling".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=1.0, "[0, 1]")?,
					);
				}
				"drag_scale" => {
					toml_table.insert(
						"drag_scale".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=10.0, "[0, 10]")?,
					);
				}
				"xpbd_compliance" => {
					toml_table.insert(
						"xpbd_compliance".to_string(),
						ranged_float_toml_value(raw_value, key, 0.0..=10.0, "[0, 10]")?,
					);
				}
				"constraint_iterations" => {
					toml_table.insert(
						"constraint_iterations".to_string(),
						ranged_u32_toml_value(raw_value, key, 1..=32, "[1, 32]")?,
					);
				}
				_ => return Err(format!("unknown UNPhysics match override field: {key}")),
			}
		}
		let has_matcher = toml_table
			.get("source_id")
			.and_then(toml::Value::as_str)
			.map(|value| !value.trim().is_empty())
			.unwrap_or(false)
			|| toml_table
				.get("source_id_contains")
				.and_then(toml::Value::as_array)
				.map(|values| !values.is_empty())
				.unwrap_or(false)
			|| toml_table
				.get("source_id_regex")
				.and_then(toml::Value::as_array)
				.map(|values| !values.is_empty())
				.unwrap_or(false);
		if !has_matcher {
			return Err(format!(
				"physics.dynamics.solver.match_overrides[{index}] requires a source_id, source_id_contains or source_id_regex condition; use explicit removal to delete the rule"
			));
		}
		overrides.push(toml::Value::Table(toml_table));
	}
	if overrides.is_empty() {
		remove_nested_key(manifest, &["physics", "dynamics", "solver", "match_overrides"])
	} else {
		set_nested_value(
			manifest,
			&["physics", "dynamics", "solver", "match_overrides"],
			toml::Value::Array(overrides),
		)
	}
}

fn dynamics_category_override_solver(manifest: &toml::Value, category: &str) -> Option<String> {
	dynamics_solver_table(manifest)
		.or_else(|| manifest.get("physics")?.get("spring_bone"))?
		.get("overrides")?
		.as_array()?
		.iter()
		.find(|item| {
			item.get("category")
				.and_then(toml::Value::as_str)
				.map(normalize_dynamics_category_id)
				.as_deref()
				== Some(category)
		})?
		.get("solver")?
		.as_str()
		.and_then(normalize_dynamics_solver)
}

fn dynamics_authored_params_for_setting(setting: &AvatarSetting, category: &str) -> DynamicsCategoryAuthoredParams {
	setting
		.dynamics_category_overrides
		.iter()
		.find(|item| normalize_dynamics_category_id(&item.category) == category)
		.map(|item| DynamicsCategoryAuthoredParams {
			count: item.dynamics_group_count,
			rest_response: item.authored_rest_response,
			shape_preservation: item.authored_shape_preservation,
			xpbd_compliance: item.authored_xpbd_compliance,
		})
		.unwrap_or_default()
}

fn validate_dynamics_override_mode(value: &str) -> Result<String, String> {
	match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"authored" | "authored_verlet" => Ok("authored".to_string()),
		"override_verlet" | "verlet" => Ok("override_verlet".to_string()),
		"override_xpbd" | "xpbd" => Ok("override_xpbd".to_string()),
		_ => Err("UNPhysics override mode must be authored, override_verlet, or override_xpbd".to_string()),
	}
}

#[derive(Clone, Copy)]
struct DynamicsCategoryModeSeed {
	rest_response: f32,
	shape_preservation: f32,
	motion_coupling: f32,
	damping_half_life_ms: f32,
	bounce_scale: f32,
	xpbd_compliance: f32,
	constraint_iterations: u32,
}

fn dynamics_category_mode_seed(category: &str, authored: DynamicsCategoryAuthoredParams) -> DynamicsCategoryModeSeed {
	if let Some(preset) = dynamics_recommended_preset(category, "natural") {
		return DynamicsCategoryModeSeed {
			rest_response: preset.rest_response,
			shape_preservation: preset.shape_preservation,
			motion_coupling: preset.motion_coupling,
			damping_half_life_ms: preset.damping_half_life_ms,
			bounce_scale: preset.bounce_scale,
			xpbd_compliance: preset.xpbd_compliance,
			constraint_iterations: preset.constraint_iterations,
		};
	}
	let authored_response = authored.rest_response.clamp(0.0, 1.0);
	let authored_shape = authored.shape_preservation.clamp(0.0, 1.0);
	let (pull_scale, shape_scale, motion_coupling_scale) = match normalize_dynamics_category_id(category).as_str() {
		"hair" => (0.70_f32, 0.25_f32, 0.80_f32),
		"ears" => (0.75_f32, 0.50_f32, 0.80_f32),
		"tail" => (0.60_f32, 0.45_f32, 0.70_f32),
		"cloth" => (0.55_f32, 0.40_f32, 0.45_f32),
		"accessory" => (0.75_f32, 0.50_f32, 0.85_f32),
		"soft_body" => (0.65_f32, 0.35_f32, 0.68_f32),
		_ => (0.85_f32, 0.55_f32, 0.90_f32),
	};
	DynamicsCategoryModeSeed {
		rest_response: (authored_response * pull_scale).clamp(0.0, 1.0),
		shape_preservation: (authored_shape * shape_scale).clamp(0.0, 1.0),
		motion_coupling: (0.5_f32 * motion_coupling_scale).clamp(0.0, 1.0),
		damping_half_life_ms: 130.0,
		bounce_scale: 0.75,
		xpbd_compliance: authored.xpbd_compliance.clamp(0.0, 10.0),
		constraint_iterations: 4,
	}
}

fn set_dynamics_category_mode(
	manifest: &mut toml::Value,
	category: &str,
	mode: &str,
	authored: DynamicsCategoryAuthoredParams,
) -> Result<(), String> {
	let seed = dynamics_category_mode_seed(category, authored);
	match mode {
		"authored" => remove_dynamics_category_override(manifest, category),
		"override_verlet" => replace_dynamics_category_override(
			manifest,
			category,
			[
				("solver".to_string(), toml::Value::String("verlet".to_string())),
				("rest_response".to_string(), toml::Value::Float(f64::from(seed.rest_response))),
				(
					"shape_preservation".to_string(),
					toml::Value::Float(f64::from(seed.shape_preservation)),
				),
				("motion_coupling".to_string(), toml::Value::Float(f64::from(seed.motion_coupling))),
				(
					"damping_half_life_ms".to_string(),
					toml::Value::Float(f64::from(seed.damping_half_life_ms)),
				),
				("bounce_scale".to_string(), toml::Value::Float(f64::from(seed.bounce_scale))),
			],
		),
		"override_xpbd" => replace_dynamics_category_override(
			manifest,
			category,
			[
				("solver".to_string(), toml::Value::String("xpbd".to_string())),
				("rest_response".to_string(), toml::Value::Float(f64::from(seed.rest_response))),
				("xpbd_compliance".to_string(), toml::Value::Float(f64::from(seed.xpbd_compliance))),
				(
					"shape_preservation".to_string(),
					toml::Value::Float(f64::from(seed.shape_preservation)),
				),
				("motion_coupling".to_string(), toml::Value::Float(f64::from(seed.motion_coupling))),
				(
					"damping_half_life_ms".to_string(),
					toml::Value::Float(f64::from(seed.damping_half_life_ms)),
				),
				("bounce_scale".to_string(), toml::Value::Float(f64::from(seed.bounce_scale))),
				(
					"constraint_iterations".to_string(),
					toml::Value::Integer(i64::from(seed.constraint_iterations)),
				),
			],
		),
		_ => Err("UNPhysics override mode must be authored, override_verlet, or override_xpbd".to_string()),
	}
}

fn set_dynamics_category_recommended_preset(manifest: &mut toml::Value, category: &str, solver: &str, preset: &str) -> Result<(), String> {
	let preset = dynamics_recommended_preset(category, preset)
		.ok_or_else(|| format!("unknown UNPhysics recommended preset: {category}.{preset}"))?;
	match validate_dynamics_solver(solver)?.as_str() {
		"xpbd" => replace_dynamics_category_override(
			manifest,
			category,
			[
				("solver".to_string(), toml::Value::String("xpbd".to_string())),
				("rest_response".to_string(), toml::Value::Float(f64::from(preset.rest_response))),
				(
					"shape_preservation".to_string(),
					toml::Value::Float(f64::from(preset.shape_preservation)),
				),
				("motion_coupling".to_string(), toml::Value::Float(f64::from(preset.motion_coupling))),
				(
					"damping_half_life_ms".to_string(),
					toml::Value::Float(f64::from(preset.damping_half_life_ms)),
				),
				("bounce_scale".to_string(), toml::Value::Float(f64::from(preset.bounce_scale))),
				("xpbd_compliance".to_string(), toml::Value::Float(f64::from(preset.xpbd_compliance))),
				(
					"constraint_iterations".to_string(),
					toml::Value::Integer(i64::from(preset.constraint_iterations)),
				),
			],
		),
		_ => replace_dynamics_category_override(
			manifest,
			category,
			[
				("solver".to_string(), toml::Value::String("verlet".to_string())),
				("rest_response".to_string(), toml::Value::Float(f64::from(preset.rest_response))),
				(
					"shape_preservation".to_string(),
					toml::Value::Float(f64::from(preset.shape_preservation)),
				),
				("motion_coupling".to_string(), toml::Value::Float(f64::from(preset.motion_coupling))),
				(
					"damping_half_life_ms".to_string(),
					toml::Value::Float(f64::from(preset.damping_half_life_ms)),
				),
				("bounce_scale".to_string(), toml::Value::Float(f64::from(preset.bounce_scale))),
			],
		),
	}
}

#[derive(Clone, Copy)]
struct DynamicsRecommendedPreset {
	rest_response: f32,
	shape_preservation: f32,
	motion_coupling: f32,
	damping_half_life_ms: f32,
	bounce_scale: f32,
	xpbd_compliance: f32,
	constraint_iterations: u32,
}

fn dynamics_recommended_preset(category: &str, preset: &str) -> Option<DynamicsRecommendedPreset> {
	let preset = preset.trim().to_ascii_lowercase().replace('-', "_");
	match (category, preset.as_str()) {
		("hair", "soft") => Some(DynamicsRecommendedPreset {
			rest_response: 0.04,
			shape_preservation: 0.025,
			motion_coupling: 0.35,
			damping_half_life_ms: 190.0,
			bounce_scale: 0.65,
			xpbd_compliance: 0.018,
			constraint_iterations: 5,
		}),
		("hair", "natural") => Some(DynamicsRecommendedPreset {
			rest_response: 0.10,
			shape_preservation: 0.08,
			motion_coupling: 0.50,
			damping_half_life_ms: 130.0,
			bounce_scale: 0.85,
			xpbd_compliance: 0.009,
			constraint_iterations: 6,
		}),
		("hair", "snappy") => Some(DynamicsRecommendedPreset {
			rest_response: 0.20,
			shape_preservation: 0.18,
			motion_coupling: 0.70,
			damping_half_life_ms: 80.0,
			bounce_scale: 0.55,
			xpbd_compliance: 0.0045,
			constraint_iterations: 6,
		}),
		("ears", "soft") => Some(DynamicsRecommendedPreset {
			rest_response: 0.02,
			shape_preservation: 0.015,
			motion_coupling: 0.30,
			damping_half_life_ms: 160.0,
			bounce_scale: 0.45,
			xpbd_compliance: 0.012,
			constraint_iterations: 5,
		}),
		("ears", "natural") => Some(DynamicsRecommendedPreset {
			rest_response: 0.08,
			shape_preservation: 0.06,
			motion_coupling: 0.50,
			damping_half_life_ms: 95.0,
			bounce_scale: 0.70,
			xpbd_compliance: 0.004,
			constraint_iterations: 6,
		}),
		("ears", "snappy") => Some(DynamicsRecommendedPreset {
			rest_response: 0.18,
			shape_preservation: 0.15,
			motion_coupling: 0.75,
			damping_half_life_ms: 55.0,
			bounce_scale: 0.50,
			xpbd_compliance: 0.0018,
			constraint_iterations: 7,
		}),
		("tail", "soft") => Some(DynamicsRecommendedPreset {
			rest_response: 0.025,
			shape_preservation: 0.018,
			motion_coupling: 0.25,
			damping_half_life_ms: 260.0,
			bounce_scale: 0.85,
			xpbd_compliance: 0.028,
			constraint_iterations: 5,
		}),
		("tail", "natural") => Some(DynamicsRecommendedPreset {
			rest_response: 0.07,
			shape_preservation: 0.055,
			motion_coupling: 0.40,
			damping_half_life_ms: 180.0,
			bounce_scale: 0.95,
			xpbd_compliance: 0.014,
			constraint_iterations: 6,
		}),
		("tail", "heavy") => Some(DynamicsRecommendedPreset {
			rest_response: 0.14,
			shape_preservation: 0.11,
			motion_coupling: 0.55,
			damping_half_life_ms: 320.0,
			bounce_scale: 0.70,
			xpbd_compliance: 0.006,
			constraint_iterations: 8,
		}),
		("cloth", "light") => Some(DynamicsRecommendedPreset {
			rest_response: 0.035,
			shape_preservation: 0.02,
			motion_coupling: 0.30,
			damping_half_life_ms: 150.0,
			bounce_scale: 0.35,
			xpbd_compliance: 0.018,
			constraint_iterations: 5,
		}),
		("cloth", "natural") => Some(DynamicsRecommendedPreset {
			rest_response: 0.08,
			shape_preservation: 0.05,
			motion_coupling: 0.45,
			damping_half_life_ms: 110.0,
			bounce_scale: 0.45,
			xpbd_compliance: 0.007,
			constraint_iterations: 6,
		}),
		("cloth", "firm") => Some(DynamicsRecommendedPreset {
			rest_response: 0.16,
			shape_preservation: 0.12,
			motion_coupling: 0.70,
			damping_half_life_ms: 70.0,
			bounce_scale: 0.25,
			xpbd_compliance: 0.0025,
			constraint_iterations: 8,
		}),
		("soft_body", "subtle") => Some(DynamicsRecommendedPreset {
			rest_response: 0.055,
			shape_preservation: 0.025,
			motion_coupling: 0.68,
			damping_half_life_ms: 90.0,
			bounce_scale: 0.35,
			xpbd_compliance: 0.006,
			constraint_iterations: 5,
		}),
		("soft_body", "natural") => Some(DynamicsRecommendedPreset {
			rest_response: 0.035,
			shape_preservation: 0.018,
			motion_coupling: 0.52,
			damping_half_life_ms: 140.0,
			bounce_scale: 0.55,
			xpbd_compliance: 0.012,
			constraint_iterations: 5,
		}),
		("soft_body", "lively") => Some(DynamicsRecommendedPreset {
			rest_response: 0.025,
			shape_preservation: 0.012,
			motion_coupling: 0.42,
			damping_half_life_ms: 180.0,
			bounce_scale: 0.75,
			xpbd_compliance: 0.018,
			constraint_iterations: 6,
		}),
		_ => None,
	}
}

fn replace_dynamics_category_override<const N: usize>(
	manifest: &mut toml::Value,
	category: &str,
	values: [(String, toml::Value); N],
) -> Result<(), String> {
	remove_dynamics_category_override(manifest, category)?;
	let solver = dynamics_solver_table_mut(manifest)?;
	let overrides = solver
		.entry("overrides".to_string())
		.or_insert_with(|| toml::Value::Array(Vec::new()))
		.as_array_mut()
		.ok_or_else(|| "physics.dynamics.solver.overrides must be an array".to_string())?;
	let mut table = toml::map::Map::new();
	table.insert("category".to_string(), toml::Value::String(category.to_string()));
	for (key, value) in values {
		table.insert(key, value);
	}
	overrides.push(toml::Value::Table(table));
	Ok(())
}

fn set_dynamics_category_override_value(manifest: &mut toml::Value, category: &str, key: &str, value: toml::Value) -> Result<(), String> {
	let solver = dynamics_solver_table_mut(manifest)?;
	let overrides = solver
		.entry("overrides".to_string())
		.or_insert_with(|| toml::Value::Array(Vec::new()))
		.as_array_mut()
		.ok_or_else(|| "physics.dynamics.solver.overrides must be an array".to_string())?;
	let index = overrides
		.iter()
		.position(|item| {
			item.get("category")
				.and_then(toml::Value::as_str)
				.map(normalize_dynamics_category_id)
				.as_deref()
				== Some(category)
		})
		.unwrap_or_else(|| {
			let mut table = toml::map::Map::new();
			table.insert("category".to_string(), toml::Value::String(category.to_string()));
			overrides.push(toml::Value::Table(table));
			overrides.len() - 1
		});
	let table = overrides[index]
		.as_table_mut()
		.ok_or_else(|| "physics.dynamics.solver.overrides item must be a table".to_string())?;
	table.insert(key.to_string(), value);
	Ok(())
}

fn remove_dynamics_category_override(manifest: &mut toml::Value, category: &str) -> Result<(), String> {
	let solver = dynamics_solver_table_mut(manifest)?;
	let Some(overrides) = solver.get_mut("overrides").and_then(toml::Value::as_array_mut) else {
		return Ok(());
	};
	overrides.retain(|item| {
		item.get("category")
			.and_then(toml::Value::as_str)
			.map(normalize_dynamics_category_id)
			.as_deref()
			!= Some(category)
	});
	Ok(())
}

fn dynamics_solver_table(manifest: &toml::Value) -> Option<&toml::Value> {
	manifest.get("physics")?.get("dynamics")?.get("solver")
}

fn dynamics_solver_table_mut(manifest: &mut toml::Value) -> Result<&mut toml::map::Map<String, toml::Value>, String> {
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	let physics = table
		.entry("physics".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "physics must be a table".to_string())?;
	let dynamics = physics
		.entry("dynamics".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "physics.dynamics must be a table".to_string())?;
	dynamics
		.entry("solver".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "physics.dynamics.solver must be a table".to_string())
}

/// `[camera] target = [x, y, z]` の特定軸だけを更新する。
/// target が存在しなければ `[0.0, 0.0, 0.0]` で初期化してから書き換える。
fn update_camera_target_axis(manifest: &mut toml::Value, axis: usize, value: f32) -> Result<(), String> {
	if axis >= 3 {
		return Err(format!("camera target axis must be 0..=2, got {axis}"));
	}
	let table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	let camera_table = table
		.entry("camera".to_string())
		.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
		.as_table_mut()
		.ok_or_else(|| "manifest [camera] must be a table".to_string())?;
	let mut target = camera_table
		.get("target")
		.and_then(|v| v.as_array())
		.map(|a| {
			let mut t = [0.0f32; 3];
			for (i, slot) in t.iter_mut().enumerate() {
				// TOML はスカラ float/int を別型として持つので両方拾う。
				*slot = a
					.get(i)
					.and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
					.map(|x| x as f32)
					.unwrap_or(0.0);
			}
			t
		})
		.unwrap_or([0.0, 0.0, 0.0]);
	target[axis] = value;
	camera_table.insert(
		"target".to_string(),
		toml::Value::Array(target.iter().map(|v| toml::Value::Float(f64::from(*v))).collect()),
	);
	Ok(())
}

fn set_optional_nested_string(manifest: &mut toml::Value, path: &[&str], value: String) -> Result<(), String> {
	if value.trim().is_empty() {
		remove_nested_key(manifest, path)
	} else {
		set_nested_string(manifest, path, value)
	}
}

fn set_nested_value(manifest: &mut toml::Value, path: &[&str], value: toml::Value) -> Result<(), String> {
	let (leaf, parents) = path.split_last().ok_or_else(|| "setting path must not be empty".to_string())?;
	let mut table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	for parent in parents {
		table = table
			.entry((*parent).to_string())
			.or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
			.as_table_mut()
			.ok_or_else(|| format!("{parent} must be a table"))?;
	}
	table.insert((*leaf).to_string(), value);
	Ok(())
}

fn remove_nested_key(manifest: &mut toml::Value, path: &[&str]) -> Result<(), String> {
	let (leaf, parents) = path.split_last().ok_or_else(|| "setting path must not be empty".to_string())?;
	let mut table = manifest.as_table_mut().ok_or_else(|| "manifest root must be a table".to_string())?;
	for parent in parents {
		let Some(next) = table.get_mut(*parent) else {
			return Ok(());
		};
		table = next.as_table_mut().ok_or_else(|| format!("{parent} must be a table"))?;
	}
	table.remove(*leaf);
	Ok(())
}

// Development assets live in the checkout; shipped builds must never use its baked-in path.
fn application_asset_root() -> PathBuf {
	let current = env::current_exe().ok();
	// Unit tests use the checked-in seed assets even when compiled with --release.
	let development = cfg!(any(debug_assertions, test)).then(repo_root);
	application_asset_root_for(current.as_deref(), development.as_deref())
}

fn application_asset_root_for(executable: Option<&Path>, development: Option<&Path>) -> PathBuf {
	if let Some(root) = development {
		return root.to_path_buf();
	}
	executable
		.and_then(Path::parent)
		.map(Path::to_path_buf)
		.unwrap_or_else(app_config_dir)
}

fn resolve_repo_path(path: &str) -> PathBuf {
	let path = PathBuf::from(path);
	if path.is_absolute() {
		path
	} else {
		application_asset_root().join(path)
	}
}

fn path_for_manifest(path: &Path) -> String {
	path.to_string_lossy().trim().to_string()
}

fn avatar_path_for_manifest_value(path: &str, manifest_path: &Path) -> String {
	let trimmed = path.trim();
	if trimmed.is_empty() {
		return String::new();
	}
	resolve_avatar_metadata_path(trimmed, Some(&manifest_path.display().to_string()))
		.display()
		.to_string()
}

fn diagnostics_dir() -> PathBuf {
	let development = (cfg!(debug_assertions) && !review_environment::ENABLED).then(repo_root);
	diagnostics_dir_for(&app_config_dir(), development.as_deref())
}

fn diagnostics_dir_for(config: &Path, development: Option<&Path>) -> PathBuf {
	development
		.map(|repo| repo.join("target/tmp/diagnostics"))
		.unwrap_or_else(|| config.join("diagnostics"))
}

fn diagnostics_generated_at_secs(path: &Path) -> Option<u64> {
	let stem = path.file_stem()?.to_str()?;
	stem.strip_prefix("un-avatar-supervisor-")?.parse().ok()
}

fn system_time_secs(time: SystemTime) -> Option<u64> {
	time.duration_since(UNIX_EPOCH).ok().map(|duration| duration.as_secs())
}

fn diagnostics_archive_path(path: &Path) -> PathBuf {
	let mut archive_path = path.to_path_buf();
	archive_path.set_extension("zip");
	archive_path
}

fn compress_file_to_zip(path: &Path, archive_path: &Path) -> Result<(), String> {
	// Do not pass user paths through a shell; spaces and Unicode are ordinary paths.
	let name = path
		.file_name()
		.and_then(|name| name.to_str())
		.ok_or("invalid diagnostic filename")?;
	let mut source = fs::File::open(path).map_err(|e| format!("read diagnostics: {e}"))?;
	let parent = archive_path
		.parent()
		.filter(|p| !p.as_os_str().is_empty())
		.unwrap_or(Path::new("."));
	let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("create diagnostic archive: {e}"))?;
	let output = temporary.reopen().map_err(|e| format!("open diagnostic archive: {e}"))?;
	let mut writer = zip::ZipWriter::new(output);
	writer
		.start_file(
			name,
			zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
		)
		.map_err(|e| format!("start diagnostic archive: {e}"))?;
	std::io::copy(&mut source, &mut writer).map_err(|e| format!("compress diagnostics: {e}"))?;
	let output = writer.finish().map_err(|e| format!("finish diagnostic archive: {e}"))?;
	output.sync_all().map_err(|e| format!("sync diagnostic archive: {e}"))?;
	drop(output);
	temporary
		.persist(archive_path)
		.map_err(|e| format!("publish diagnostic archive: {}", e.error))?;
	Ok(())
}

#[allow(clippy::needless_return)]
fn open_path_in_file_manager(path: &Path) -> Result<(), String> {
	#[cfg(windows)]
	{
		let mut command = Command::new("explorer.exe");
		if path.is_file() {
			command.arg(format!("/select,{}", path.display()));
		} else {
			command.arg(path);
		}
		command.spawn().map_err(|e| format!("open explorer: {e}"))?;
		return Ok(());
	}

	#[cfg(target_os = "macos")]
	{
		let mut command = Command::new("open");
		if path.is_file() {
			command.arg("-R").arg(path);
		} else {
			command.arg(path);
		}
		command.spawn().map_err(|e| format!("open finder: {e}"))?;
		return Ok(());
	}

	#[cfg(all(unix, not(target_os = "macos")))]
	{
		let target = if path.is_file() { path.parent().unwrap_or(path) } else { path };
		Command::new("xdg-open")
			.arg(target)
			.spawn()
			.map_err(|e| format!("open file manager: {e}"))?;
		return Ok(());
	}
}

#[cfg(windows)]
fn activate_process_window(pid: u32) -> Result<(), String> {
	let script = r#"
param([int]$RendererPid)
$process = Get-Process -Id $RendererPid -ErrorAction Stop
$handle = $process.MainWindowHandle
if ($handle -eq 0) { throw "renderer window not found for pid $RendererPid" }
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WindowActivation {
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")]
    public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
}
"@
[WindowActivation]::ShowWindowAsync($handle, 9) | Out-Null
if (-not [WindowActivation]::SetForegroundWindow($handle)) { throw "activate renderer window for pid $RendererPid failed" }
"#;
	let mut command = Command::new("powershell.exe");
	configure_hidden_child(&mut command);
	let status = command
		.args([
			"-NoProfile",
			"-ExecutionPolicy",
			"Bypass",
			"-Command",
			script,
			"-RendererPid",
			&pid.to_string(),
		])
		.status()
		.map_err(|e| format!("activate renderer window: {e}"))?;
	if !status.success() {
		return Err(format!("activate renderer window for pid {pid} failed"));
	}
	Ok(())
}

#[cfg(not(windows))]
fn activate_process_window(_pid: u32) -> Result<(), String> {
	Err("renderer window activation is only implemented on Windows".to_string())
}

fn repo_root() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.and_then(Path::parent)
		.and_then(Path::parent)
		.expect("src-tauri is under apps/un-avatar-supervisor/src-tauri")
		.to_path_buf()
}

fn exe_name(name: &str) -> String {
	if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

#[cfg(windows)]
#[allow(unsafe_code)]
// Windows Shell COM bindings require unsafe calls; keep that exception at this OS boundary.
mod windows_integration {
	use std::path::{Path, PathBuf};

	use windows::{
		Win32::{
			Foundation::RPC_E_CHANGED_MODE,
			Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Title},
			System::Com::StructuredStorage::PROPVARIANT,
			System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile},
			UI::Shell::{
				Common::{IObjectArray, IObjectCollection},
				DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
				PropertiesSystem::IPropertyStore,
				SetCurrentProcessExplicitAppUserModelID, ShellLink,
			},
		},
		core::{Interface, PCWSTR},
	};

	pub(crate) struct JumpListTask {
		pub(crate) title: String,
		pub(crate) target: PathBuf,
		pub(crate) arguments: String,
		pub(crate) working_dir: PathBuf,
		pub(crate) icon: Option<PathBuf>,
	}

	pub(crate) fn set_process_app_user_model_id(app_id: &str) -> Result<(), String> {
		let app_id = WideString::new(app_id);
		unsafe { SetCurrentProcessExplicitAppUserModelID(app_id.as_pcwstr()) }.map_err(format_windows_error)
	}

	pub(crate) fn create_shortcut(
		shortcut_path: &Path,
		target_path: &Path,
		arguments: &str,
		working_dir: &Path,
		icon_path: Option<&Path>,
		app_id: Option<&str>,
	) -> Result<(), String> {
		ensure_com_initialized()?;
		unsafe {
			let link = create_shell_link(target_path, arguments, working_dir, icon_path, app_id, None)?;
			let persist: IPersistFile = link.cast().map_err(format_windows_error)?;
			let shortcut = WideString::from_path(shortcut_path);
			persist.Save(shortcut.as_pcwstr(), true).map_err(format_windows_error)?;
		}
		Ok(())
	}

	pub(crate) fn replace_jump_lists(active_app_ids: &[String], tasks: &[JumpListTask]) -> Result<(), String> {
		ensure_com_initialized()?;
		unsafe {
			// BeginList/CommitList replaces each list. Deleting first loses the
			// existing tasks if constructing the replacement fails.
			for app_id in active_app_ids {
				write_jump_list(app_id, tasks)?;
			}
		}
		Ok(())
	}

	unsafe fn write_jump_list(app_id: &str, tasks: &[JumpListTask]) -> Result<(), String> {
		unsafe {
			let list: ICustomDestinationList =
				CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER).map_err(format_windows_error)?;
			let app_id_wide = WideString::new(app_id);
			list.SetAppID(app_id_wide.as_pcwstr()).map_err(format_windows_error)?;
			let mut min_slots = 0;
			let _removed: IObjectArray = list.BeginList(&mut min_slots).map_err(format_windows_error)?;
			let mut pending = PendingJumpList(Some(list.clone()));
			let collection: IObjectCollection =
				CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER).map_err(format_windows_error)?;
			for task in tasks {
				let link = create_shell_link(
					&task.target,
					&task.arguments,
					&task.working_dir,
					task.icon.as_deref(),
					Some(app_id),
					Some(&task.title),
				)?;
				collection.AddObject(&link).map_err(format_windows_error)?;
			}
			let array: IObjectArray = collection.cast().map_err(format_windows_error)?;
			list.AddUserTasks(&array).map_err(format_windows_error)?;
			list.CommitList().map_err(format_windows_error)?;
			pending.0 = None;
			Ok(())
		}
	}

	// A begun list must be explicitly abandoned on any construction or commit
	// failure. This does not roll back lists already committed for other IDs.
	struct PendingJumpList(Option<ICustomDestinationList>);
	impl Drop for PendingJumpList {
		fn drop(&mut self) {
			if let Some(list) = self.0.take() {
				unsafe {
					let _ = list.AbortList();
				}
			}
		}
	}

	unsafe fn create_shell_link(
		target_path: &Path,
		arguments: &str,
		working_dir: &Path,
		icon_path: Option<&Path>,
		app_id: Option<&str>,
		title: Option<&str>,
	) -> Result<IShellLinkW, String> {
		unsafe {
			let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(format_windows_error)?;
			let target = WideString::from_path(target_path);
			link.SetPath(target.as_pcwstr()).map_err(format_windows_error)?;
			if !arguments.is_empty() {
				let arguments = WideString::new(arguments);
				link.SetArguments(arguments.as_pcwstr()).map_err(format_windows_error)?;
			}
			let working_dir = WideString::from_path(working_dir);
			link.SetWorkingDirectory(working_dir.as_pcwstr()).map_err(format_windows_error)?;
			if let Some(icon_path) = icon_path {
				let icon = WideString::from_path(icon_path);
				link.SetIconLocation(icon.as_pcwstr(), 0).map_err(format_windows_error)?;
			}
			let properties: IPropertyStore = link.cast().map_err(format_windows_error)?;
			if let Some(app_id) = app_id {
				let app_id_prop = PROPVARIANT::from(app_id);
				properties
					.SetValue(&PKEY_AppUserModel_ID, &app_id_prop)
					.map_err(format_windows_error)?;
			}
			if let Some(title) = title {
				let title_prop = PROPVARIANT::from(title);
				properties.SetValue(&PKEY_Title, &title_prop).map_err(format_windows_error)?;
			}
			properties.Commit().map_err(format_windows_error)?;
			Ok(link)
		}
	}

	fn ensure_com_initialized() -> Result<(), String> {
		let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
		if hr.is_ok() || hr == RPC_E_CHANGED_MODE {
			Ok(())
		} else {
			Err(format_windows_error(hr.into()))
		}
	}

	fn format_windows_error(error: windows::core::Error) -> String {
		error.message().to_string()
	}

	struct WideString {
		inner: Vec<u16>,
	}

	impl WideString {
		fn new(value: &str) -> Self {
			let mut inner: Vec<u16> = value.encode_utf16().collect();
			inner.push(0);
			Self { inner }
		}

		fn from_path(path: &Path) -> Self {
			Self::new(&path.display().to_string())
		}

		fn as_pcwstr(&self) -> PCWSTR {
			PCWSTR(self.inner.as_ptr())
		}
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn legacy_profile_created_at_uses_file_time_without_overriding_saved_metadata() {
		let old = Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(946684800));
		let plain = std::path::Path::new("legacy-avatar.toml");
		assert_eq!(super::normalize_created_at_with_file_time("", plain, old), "20000101T000000Z");
		assert_eq!(
			super::normalize_created_at_with_file_time("invalid", plain, old),
			"20000101T000000Z"
		);
		assert_eq!(
			super::normalize_created_at_with_file_time(" 20250102T030405Z ", plain, old),
			"20250102T030405Z"
		);
		assert_eq!(
			super::normalize_created_at_with_file_time("", std::path::Path::new("20240102T030405Z-avatar.toml"), old),
			"20240102T030405Z"
		);
	}

	#[test]
	fn diagnostic_zip_handles_unicode_spaces_and_preserves_previous_on_failure() {
		let root = tempfile::tempdir().unwrap();
		let dir = root.path().join("UN Avatar 日本語 ' $ marker");
		std::fs::create_dir(&dir).unwrap();
		let source = dir.join("診断 report.json");
		let archive = dir.join("診断 report.zip");
		let bytes = "{\"message\":\"検証\"}".as_bytes();
		std::fs::write(&source, bytes).unwrap();
		super::compress_file_to_zip(&source, &archive).unwrap();
		let original = std::fs::read(&archive).unwrap();
		let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&original)).unwrap();
		assert_eq!(zip.len(), 1);
		let mut entry = zip.by_index(0).unwrap();
		assert_eq!(entry.name(), "診断 report.json");
		let mut restored = Vec::new();
		std::io::Read::read_to_end(&mut entry, &mut restored).unwrap();
		assert_eq!(restored, bytes);
		std::fs::remove_file(&source).unwrap();
		assert!(super::compress_file_to_zip(&source, &archive).is_err());
		assert_eq!(std::fs::read(&archive).unwrap(), original);
	}

	#[test]
	fn distributed_diagnostics_use_user_storage() {
		let config = std::path::Path::new("user/settings");
		assert_eq!(super::supervisor_logs_dir_for(config, None), config.join("logs"));
		assert_eq!(super::diagnostics_dir_for(config, None), config.join("diagnostics"));
		assert_eq!(
			super::supervisor_logs_dir_for(config, Some(std::path::Path::new("workspace"))),
			std::path::Path::new("workspace/target/tmp/supervisor-logs")
		);
		assert_eq!(super::screenshot_dir_for(None, config), config.join("screenshots"));
		assert_eq!(
			super::screenshot_dir_for(Some(std::path::Path::new("pictures")), config),
			std::path::Path::new("pictures/un-avatar")
		);
	}

	#[test]
	fn distributed_asset_root_follows_moved_executable() {
		let source = Path::new("developer-checkout");
		for root in ["original-package", "moved-package 日本語"] {
			let executable = Path::new(root).join("un-avatar-supervisor.exe");
			assert_eq!(super::application_asset_root_for(Some(&executable), None), Path::new(root));
			assert_eq!(super::application_asset_root_for(Some(&executable), Some(source)), source);
		}
	}

	#[test]
	fn distributed_templates_are_package_local() {
		let current = std::path::Path::new("package").join("supervisor.exe");
		assert_eq!(
			super::bundled_profiles_dir_for(Some(&current), None),
			std::path::Path::new("package").join("profiles")
		);
		assert_eq!(
			super::bundled_profiles_dir_for(Some(&current), Some(std::path::Path::new("workspace"))),
			std::path::Path::new("workspace").join("profiles")
		);
	}

	#[test]
	fn distributed_renderer_candidates_stay_inside_package() {
		let current = std::path::Path::new("package").join("supervisor.exe");
		let packaged = super::renderer_candidates_for(Some(&current), None);
		assert_eq!(
			packaged,
			vec![
				std::path::Path::new("package").join(super::exe_name("un-avatar-renderer")),
				std::path::Path::new("package/runtimes").join(super::exe_name("un-avatar-renderer")),
			]
		);
		let development = super::renderer_candidates_for(Some(&current), Some(std::path::Path::new("workspace")));
		assert_eq!(development.len(), 4);
		assert_eq!(&development[..2], &packaged);
		assert!(super::renderer_candidates_for(None, None).is_empty());
	}

	#[test]
	fn app_settings_taskbar_update_requires_persisted_settings() {
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("settings.toml");
		let mut state = super::AppRuntimeSettings::default();
		state.pinned_taskbar_profile_ids = vec!["old".into()];
		super::write_app_settings_at(&path, &state).unwrap();
		let mut next = state.clone();
		next.pinned_taskbar_profile_ids = vec!["new".into()];
		assert!(
			super::persist_taskbar_profile_settings(
				&mut state,
				next.clone(),
				|_| Err("disk failure".into()),
				|_| panic!("must not update Windows before persistence")
			)
			.is_err()
		);
		assert_eq!(state.pinned_taskbar_profile_ids, ["old"]);
		assert_eq!(super::load_app_settings_at(&path).pinned_taskbar_profile_ids, ["old"]);
		let error = super::persist_taskbar_profile_settings(
			&mut state,
			next.clone(),
			|value| super::write_app_settings_at(&path, value),
			|value| {
				assert_eq!(value.pinned_taskbar_profile_ids, ["new"]);
				assert_eq!(super::load_app_settings_at(&path).pinned_taskbar_profile_ids, ["new"]);
				Err("shell unavailable".into())
			},
		)
		.unwrap_err();
		assert!(error.contains("設定は保存済み"));
		assert_eq!(state.pinned_taskbar_profile_ids, ["new"]);
		assert_eq!(
			super::persist_taskbar_profile_settings(
				&mut state,
				next,
				|value| super::write_app_settings_at(&path, value),
				|_| Ok("updated".into())
			)
			.unwrap(),
			"updated"
		);
		std::fs::write(&path, "theme_mode = [broken").unwrap();
		let mut unread = super::load_app_settings_at(&path);
		assert!(
			super::persist_taskbar_profile_settings(
				&mut unread,
				super::AppRuntimeSettings::default(),
				|_| panic!("must not save fallback"),
				|_| panic!("must not apply fallback")
			)
			.is_err()
		);
		assert!(
			super::update_taskbar_launcher_profile_tasks(&unread)
				.unwrap_err()
				.contains("再起動")
		);
	}
	#[test]
	fn app_settings_startup_error_requires_repair_and_fresh_load() {
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("settings.toml");
		assert!(super::ensure_app_settings_loaded(&super::load_app_settings_at(&path)).is_ok());
		std::fs::write(&path, "theme_mode = [broken").unwrap();
		let mut loaded = super::load_app_settings_at(&path);
		assert!(super::ensure_app_settings_loaded(&loaded).unwrap_err().contains("再起動"));
		let incoming = serde_json::from_value(serde_json::to_value(super::AppRuntimeSettings::default()).unwrap()).unwrap();
		assert!(super::persist_general_app_settings(&mut loaded, incoming, |_| panic!("must not save startup fallback")).is_err());
		std::fs::write(&path, "theme_mode = 'light'\n").unwrap();
		assert!(super::write_app_settings_at(&path, &loaded).is_err());
		assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme_mode = 'light'\n");
		let fresh = super::load_app_settings_at(&path);
		assert!(super::ensure_app_settings_loaded(&fresh).is_ok());
		assert_eq!(fresh.theme_mode, "light");
		assert!(serde_json::to_value(fresh).unwrap().get("startup_read_error").is_none());
	}
	#[test]
	fn app_settings_invalid_file_is_preserved_until_repaired() {
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("settings.toml");
		let mut current = super::AppRuntimeSettings::default();
		current.last_selected_setting_id = Some("current-profile".into());
		let before = serde_json::to_value(&current).unwrap();
		let mut next = current.clone();
		next.locale = "en-US".into();
		next.last_selected_setting_id = Some("stale-profile".into());
		for bytes in [b"locale = [broken".as_slice(), b"locale = 123", &[0xff, 0xfe]] {
			std::fs::write(&path, bytes).unwrap();
			assert!(
				super::persist_general_app_settings(&mut current, next.clone(), |value| super::write_app_settings_at(&path, value))
					.is_err()
			);
			assert_eq!(std::fs::read(&path).unwrap(), bytes);
			assert_eq!(serde_json::to_value(&current).unwrap(), before);
		}
		std::fs::write(&path, "locale = 'ja-JP'\n").unwrap();
		super::persist_general_app_settings(&mut current, next, |value| super::write_app_settings_at(&path, value)).unwrap();
		let saved: super::AppRuntimeSettings = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
		assert_eq!(saved.locale, "en-US");
		assert_eq!(saved.last_selected_setting_id.as_deref(), Some("current-profile"));
	}
	#[cfg(windows)]
	#[test]
	fn app_settings_real_file_locked_save_retry_and_readback() {
		use std::os::windows::fs::OpenOptionsExt;
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("isolated/settings.toml");
		let other = temp.path().join("other/settings.toml");
		let mut current = super::AppRuntimeSettings::default();
		current.last_selected_setting_id = Some("current-profile".into());
		super::write_app_settings_at(&path, &current).unwrap();
		super::write_app_settings_at(&other, &current).unwrap();
		let original = std::fs::read(&path).unwrap();
		let before = serde_json::to_value(&current).unwrap();
		let mut next = current.clone();
		next.theme_mode = "dark".into();
		next.last_selected_setting_id = Some("stale-profile".into());
		// Allow readers but prevent replacement/deletion of this real Windows file.
		let locked = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
		let failed = super::persist_general_app_settings(&mut current, next.clone(), |saved| super::write_app_settings_at(&path, saved));
		assert!(failed.is_err());
		assert_eq!(serde_json::to_value(&current).unwrap(), before);
		assert_eq!(std::fs::read(&path).unwrap(), original);
		drop(locked);
		super::persist_general_app_settings(&mut current, next, |saved| super::write_app_settings_at(&path, saved)).unwrap();
		let reopened: super::AppRuntimeSettings = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
		assert_eq!(reopened.theme_mode, "dark");
		assert_eq!(reopened.last_selected_setting_id.as_deref(), Some("current-profile"));
		assert_eq!(serde_json::to_value(&reopened).unwrap(), serde_json::to_value(&current).unwrap());
		assert_eq!(std::fs::read(&other).unwrap(), original);
	}
	#[test]
	fn app_settings_side_effects_follow_persistence_and_rollback() {
		use std::cell::RefCell;
		let events = RefCell::new(Vec::new());
		let mut current = super::AppRuntimeSettings::default();
		let before = serde_json::to_value(&current).unwrap();
		let mut next = current.clone();
		next.locale = "en-US".into();
		let result = super::save_app_settings_with_effects(
			&mut current,
			next.clone(),
			|_| {
				events.borrow_mut().push("write");
				Err("locked".into())
			},
			|_, _| {
				events.borrow_mut().push("prepare");
				Ok(true)
			},
			|created| {
				assert!(created);
				events.borrow_mut().push("rollback");
			},
			|_, _| panic!("failed save must not change locale or remove existing tray"),
		);
		assert_eq!(result.unwrap_err(), "locked");
		assert_eq!(serde_json::to_value(&current).unwrap(), before);
		assert_eq!(*events.borrow(), vec!["prepare", "write", "rollback"]);
		events.borrow_mut().clear();
		super::save_app_settings_with_effects(
			&mut current,
			next.clone(),
			|_| {
				events.borrow_mut().push("write");
				Ok(())
			},
			|_, _| {
				events.borrow_mut().push("prepare");
				Ok(false)
			},
			|_| panic!("successful save must not roll back"),
			|old, saved| {
				assert_ne!(old.locale, saved.locale);
				events.borrow_mut().push("apply");
			},
		)
		.unwrap();
		assert_eq!(*events.borrow(), vec!["prepare", "write", "apply"]);
		assert_eq!(current.locale, "en-US");
		assert!(
			super::save_app_settings_with_effects(
				&mut current,
				next,
				|_| panic!("tray setup failure must not write"),
				|_, _| Err("tray failed".into()),
				|_| panic!("nothing prepared"),
				|_, _| panic!("setup failed")
			)
			.is_err()
		);
	}

	#[test]
	fn general_settings_save_preserves_newer_editor_selection() {
		let mut current = super::AppRuntimeSettings::default();
		current.last_selected_setting_id = Some("new-selection".into());
		let mut incoming = current.clone();
		incoming.last_selected_setting_id = Some("stale-selection".into());
		incoming.minimize_to_tray = !current.minimize_to_tray;
		let before = serde_json::to_value(&current).unwrap();
		assert!(super::persist_general_app_settings(&mut current, incoming.clone(), |_| Err("write failed".into())).is_err());
		assert_eq!(serde_json::to_value(&current).unwrap(), before);
		let mut saved = None;
		super::persist_general_app_settings(&mut current, incoming.clone(), |candidate| {
			saved = Some(serde_json::to_value(candidate).unwrap());
			Ok(())
		})
		.unwrap();
		assert_eq!(current.last_selected_setting_id.as_deref(), Some("new-selection"));
		assert_eq!(current.minimize_to_tray, incoming.minimize_to_tray);
		assert_eq!(saved, Some(serde_json::to_value(&current).unwrap()));
	}

	#[test]
	fn last_selection_failure_preserves_state_and_retry_writes_again() {
		let mut settings = super::AppRuntimeSettings::default();
		settings.last_selected_setting_id = Some("main".into());
		let before = serde_json::to_value(&settings).unwrap();
		let result = super::persist_last_selection(&mut settings, Some(" debug ".into()), |candidate| {
			assert_eq!(candidate.last_selected_setting_id.as_deref(), Some("debug"));
			Err("fixture destination locked".into())
		});
		assert!(result.is_err());
		assert_eq!(serde_json::to_value(&settings).unwrap(), before);
		let mut written = None;
		super::persist_last_selection(&mut settings, Some(" debug ".into()), |candidate| {
			written = Some(serde_json::to_value(candidate).unwrap());
			Ok(())
		})
		.unwrap();
		assert_eq!(written, Some(serde_json::to_value(&settings).unwrap()));
		assert_eq!(settings.last_selected_setting_id.as_deref(), Some("debug"));
		super::persist_last_selection(&mut settings, Some("debug".into()), |_| {
			panic!("unchanged selection must not write")
		})
		.unwrap();
		super::persist_last_selection(&mut settings, Some("  ".into()), |_| Ok(())).unwrap();
		assert!(settings.last_selected_setting_id.is_none());
	}

	use base64::Engine;
	use std::{
		collections::{BTreeMap, BTreeSet},
		fs,
		io::{BufRead, BufReader, Cursor, Write},
		net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
		path::{Path, PathBuf},
		sync::{
			Arc, Mutex,
			atomic::{AtomicBool, Ordering},
		},
		thread,
		time::{Duration, Instant},
	};
	use un_avatar_skeleton::dynamics_token_filter_matches;

	#[test]
	fn unmfz_connect_address_accepts_ip_port_and_preserves_auto_default() {
		assert_eq!(
			super::json_optional_zenoh_connect_address(&serde_json::Value::Null, "connect").unwrap(),
			None
		);
		assert_eq!(
			super::json_optional_zenoh_connect_address(&serde_json::json!("192.168.1.20:47447"), "connect").unwrap(),
			Some("192.168.1.20:47447".to_string())
		);
		assert!(super::json_optional_zenoh_connect_address(&serde_json::json!("192.168.1.20"), "connect").is_err());
	}

	#[test]
	fn unmfz_subscriptions_replace_legacy_connection_fields() {
		let mut manifest: toml::Value = toml::from_str(
			r#"
[motion.unmotion_zenoh]
enabled = true
key = "legacy/frame"
connect = "192.0.2.1:47447"
"#,
		)
		.unwrap();
		super::apply_unmotion_zenoh_subscriptions_value(
			&mut manifest,
			serde_json::json!([
				{"id":"un-motion/frame","lan_enabled":true,"host":"192.0.2.10","port":47447},
				{"id":"un-motion/frame","lan_enabled":true,"host":"192.0.2.11","port":47448}
			]),
		)
		.unwrap();

		let table = manifest
			.get("motion")
			.and_then(|value| value.get("unmotion_zenoh"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert!(!table.contains_key("key"));
		assert!(!table.contains_key("connect"));
		let subscriptions = table.get("subscriptions").and_then(toml::Value::as_array).unwrap();
		assert_eq!(subscriptions.len(), 2);
		assert_eq!(subscriptions[0].get("port").and_then(toml::Value::as_integer), Some(47_447));
		assert_eq!(subscriptions[1].get("port").and_then(toml::Value::as_integer), Some(47_448));
	}

	#[test]
	fn unmfz_subscription_allows_lan_draft_without_host() {
		let mut manifest: toml::Value = toml::from_str(
			r#"
[motion.unmotion_zenoh]
enabled = true
"#,
		)
		.unwrap();

		super::apply_unmotion_zenoh_subscriptions_value(
			&mut manifest,
			serde_json::json!([{"id":"un-motion/frame","lan_enabled":true,"host":null,"port":47447}]),
		)
		.unwrap();

		let subscription = manifest
			.get("motion")
			.and_then(|value| value.get("unmotion_zenoh"))
			.and_then(|value| value.get("subscriptions"))
			.and_then(toml::Value::as_array)
			.and_then(|items| items.first())
			.unwrap();
		assert_eq!(subscription.get("lan_enabled").and_then(toml::Value::as_bool), Some(true));
		assert!(subscription.get("host").is_none());
		assert!(
			super::apply_unmotion_zenoh_subscriptions_value(
				&mut manifest,
				serde_json::json!([{"id":"un-motion/frame","lan_enabled":true,"host":"not-an-ip","port":47447}]),
			)
			.is_err()
		);
	}

	use super::{
		AvatarManifestSummary, AvatarSetting, AvatarSettingFieldDomain, LauncherTaskProfile, ManagedRenderer, ManifestBoneColliders,
		ManifestPhysics, PROFILE_ICON_THUMBNAIL_MAX_DIMENSION, ProfileIconCropRequest, ProfileStorage, RendererControlCommand,
		RendererDynamicsSetting, RendererInstance, RendererRuntimeTelemetry, RendererRuntimeTelemetryCache, RendererSpoutProfileState,
		RendererState, RuntimeCountEntry, SupervisorState, TextureRuntimeSummary, apply_avatar_setting_value,
		attach_standalone_renderer_manifest_in_state, avatar_model_picker_parent, avatar_setting_field_domain, build_launcher_task_specs,
		classify_dynamics_category_from_text, data_image_base64_parts, diagnostics_archive_path, diagnostics_generated_at_secs,
		encode_profile_icon_crop_webp, encode_profile_icon_thumbnail_webp, manifest_wardrobe_shortcut_settings, midi_note_on_event,
		migrate_avatar_manifest_to_v2, model_dynamics_category_authored_params, parse_manifest_value, path_for_manifest,
		percent_decode_utf8, perfect_sync_hit_count, physics_settings, read_avatar_setting, read_runtime_telemetry,
		read_unavatar_wardrobe_options, read_vrm_metadata, renderer_dynamics_physics_config, repo_root, resolve_renderer_window_icon_path,
		resolve_screenshot_path, runtime_status_from_renderer, screenshot_profile_filename_stem, send_renderer_control,
		send_renderer_control_session, spawn_runtime_status_stream, spout_runtime_note, standalone_renderer_runtime_bus_key,
		startup_open_profile_manifest_arg, startup_proxy_manifest_arg, texture_runtime_note, thumbnail_protocol_file_name,
		unique_profile_id, validate_spout_dimension, vrm_expression_is_user_action_candidate, vrm0_expression_action_candidates,
		write_spout_state_to_manifest,
	};

	#[test]
	fn physics_settings_default_bone_colliders_disabled() {
		let manifest_path = Path::new("target/tmp/profile.toml");
		let settings = physics_settings(None, None, manifest_path);
		assert!(!settings.bone_colliders_enabled);
	}

	#[test]
	fn physics_settings_preserves_explicit_bone_colliders_enabled() {
		let manifest_path = Path::new("target/tmp/profile.toml");
		let physics = ManifestPhysics {
			bone_colliders: Some(ManifestBoneColliders {
				enabled: Some(true),
				..ManifestBoneColliders::default()
			}),
			..ManifestPhysics::default()
		};
		let settings = physics_settings(Some(&physics), None, manifest_path);
		assert!(settings.bone_colliders_enabled);
	}

	fn runtime_telemetry_fixture() -> RendererRuntimeTelemetry {
		RendererRuntimeTelemetry {
			connected: true,
			pid: Some(std::process::id()),
			protocol: Some("local-tcp-json-v2".to_string()),
			control_capabilities: Vec::new(),
			scene_state: "avatar_scene".to_string(),
			uptime_secs: 1,
			fps: Some(60.0),
			target_fps: Some(60.0),
			frame_target_ms: Some(16.666_666),
			cpu_ms: Some(1.0),
			frame_wall_ms: Some(16.6),
			frame_wall_max_recent_ms: Some(16.9),
			frame_wall_spike_count_recent: Some(1),
			frame_cpu_total_ms: Some(1.4),
			frame_motion_apply_ms: None,
			frame_dynamics_step_ms: Some(0.2),
			frame_globals_ms: None,
			frame_surface_acquire_ms: None,
			frame_target_prepare_ms: None,
			frame_draw_state_refresh_ms: None,
			frame_scene_world_ms: None,
			frame_draw_skin_palette_ms: None,
			frame_draw_skin_palette_write_ms: None,
			frame_draw_fur_source_vertices_ms: None,
			frame_draw_expression_values_ms: None,
			frame_draw_morph_weights_ms: None,
			frame_draw_transform_loop_ms: None,
			frame_bone_collider_debug_ms: None,
			frame_command_encode_ms: None,
			frame_submit_present_ms: None,
			frame_spout_cpu_ms: None,
			frame_contact_eval_ms: Some(0.1),
			frame_runtime_action_eval_ms: Some(0.1),
			gpu_ms: Some(2.0),
			ram_mb: None,
			surface_width: Some(1280),
			surface_height: Some(720),
			window_position: Some([120, 80]),
			window_inner_size: Some([1280, 720]),
			aa: Some("fxaa".to_string()),
			texture_resolution_limit: Some("off".to_string()),
			texture_compression: Some("source".to_string()),
			mipmap_filter: Some("mitchell".to_string()),
			processed_texture_cache: Some(true),
			texture_summary: Some(TextureRuntimeSummary {
				image_count: 2,
				uploaded_mip_bytes: 2048,
				..TextureRuntimeSummary::default()
			}),
			wardrobe_asset_upload: None,
			active_wardrobe_set: None,
			spout_available: true,
			spout_enabled: true,
			spout_name: Some("UN Avatar Spout".to_string()),
			spout_width: Some(1280),
			spout_height: Some(720),
			spout_frames_attempted: 0,
			spout_frames_sent: 0,
			spout_frame_failures: 0,
			spout_consecutive_failures: 0,
			spout_last_send_ok: None,
			spout_last_readback_ms: None,
			spout_last_send_ms: None,
			spout_last_total_ms: None,
			spout_sender_initialized: Some(true),
			spout_sender_width: Some(1280),
			spout_sender_height: Some(720),
			expression_presets: Vec::new(),
			look_at_enabled: true,
			look_at_clamp_deg: Some(30.0),
			apply_vmc_root_translation: false,
			unmotion_zenoh_enabled: false,
			unmotion_zenoh_key: String::new(),
			unmotion_zenoh_received_frames: 0,
			motion_applied_frames: 0,
			audio_link_texture_needed: false,
			lip_sync_status: None,
			primary_motion_source: "vmc".to_string(),
			show_axes: false,
			show_bone_colliders: false,
			bone_collider_count: 0,
			bone_collider_source: "off".to_string(),
			dynamics_group_count: 0,
			dynamics_enabled_group_count: 0,
			dynamics_source_enabled_group_count: 0,
			dynamics_enabled_override_count: 0,
			dynamics_vrm_spring_bone_group_count: 0,
			dynamics_vrc_physbone_group_count: 0,
			dynamics_unknown_group_count: 0,
			dynamics_limit_group_count: 0,
			dynamics_angle_limit_group_count: 0,
			dynamics_stretch_limit_group_count: 0,
			dynamics_rotation_translation_writeback_group_count: 0,
			dynamics_translation_writeback_candidate_count: 0,
			dynamics_translation_writeback_target_count: 0,
			dynamics_stretch_translation_writeback_group_count: 0,
			dynamics_stretch_translation_writeback_target_group_count: 0,
			dynamics_grabbing_enabled_group_count: 0,
			dynamics_posing_enabled_group_count: 0,
			dynamics_collider_count: 0,
			dynamics_vrm_spring_bone_collider_count: 0,
			dynamics_vrc_physbone_collider_count: 0,
			dynamics_unknown_collider_count: 0,
			dynamics_surface_constraint_count: 0,
			dynamics_collision_projection_count: 0,
			dynamics_collision_projection_source_ids: Vec::new(),
			dynamics_collision_projection_collider_paths: Vec::new(),
			dynamics_collision_projection_collider_path_counts: Vec::new(),
			dynamics_collision_projection_top_collider_path: None,
			dynamics_collision_projection_top_collider_count: None,
			dynamics_contact_count: 0,
			dynamics_vrc_contact_sender_count: 0,
			dynamics_vrc_contact_receiver_count: 0,
			dynamics_contact_parameter_declaration_count: 0,
			dynamics_contact_probe_count: 0,
			dynamics_contact_probe_would_emit_count: 0,
			dynamics_contact_parameter_emission_count: 0,
			dynamics_contact_parameter_emitted_count: 0,
			dynamics_contact_parameter_reset_to_zero_count: 0,
			dynamics_constraint_ref_count: 0,
			dynamics_vrc_constraint_ref_count: 0,
			runtime_parameter_definitions: Vec::new(),
			runtime_parameter_conflicts: Vec::new(),
			runtime_actions: Vec::new(),
			runtime_action_target_write_collisions: Vec::new(),
			runtime_action_restore_readiness: Vec::new(),
			runtime_action_restore_baseline_candidates: Vec::new(),
			runtime_action_restore_baseline_capture_plan: Vec::new(),
			runtime_action_restore_apply_plan: Vec::new(),
			menu_action_candidates: Vec::new(),
			menu_wardrobe_candidates: Vec::new(),
			contact_parameter_declarations: Vec::new(),
			contact_parameter_emission_enabled: false,
			contact_parameter_emissions: Vec::new(),
			contact_probes: Vec::new(),
			dynamics_response_categories: Vec::new(),
			dynamics_response_groups: Vec::new(),
			dynamics_groups: Vec::new(),
			dynamics_interaction_hooks: Vec::new(),
			dynamics_colliders: Vec::new(),
			dynamics_constraint_refs: Vec::new(),
			dynamics_warnings: Vec::new(),
			camera_locked: false,
			window_focused: false,
			window_activation_seq: 0,
			minimized: false,
			camera: None,
			clear_color: [0.02, 0.025, 0.035, 1.0],
			transparent_window: false,
			input_passthrough: false,
			startup_phase: None,
			startup_progress: None,
			startup_message: None,
			note: None,
		}
	}

	fn managed_renderer_with_telemetry(telemetry: RendererRuntimeTelemetry) -> ManagedRenderer {
		ManagedRenderer {
			info: RendererInstance {
				id: 1,
				profile_id: None,
				name: "test".to_string(),
				state: RendererState::Running,
				pid: None,
				uptime_secs: 0,
				avatar_path: None,
				manifest_path: Some("target/tmp/test.toml".to_string()),
				vmc_address: None,
				vmc_port: None,
				motion_vmc_enabled: false,
				motion_unmotion_enabled: false,
				unmotion_zenoh_key: None,
				primary_motion_source: "vmc".to_string(),
				spout_enabled: false,
				spout_name: None,
				spout_width: None,
				spout_height: None,
				transparent: false,
				input_passthrough: false,
				decorations: true,
				always_on_top: false,
				window_width: 800,
				window_height: 600,
				last_stderr: None,
				stderr_tail: Vec::new(),
				exit_code: None,
			},
			child: None,
			attached_process_exit: None,
			started_at: Instant::now(),
			runtime_bus_key: "test/runtime".to_string(),
			runtime_status_cache: Arc::new(Mutex::new(RendererRuntimeTelemetryCache {
				telemetry: Some(telemetry),
				updated_at: Some(Instant::now()),
				last_error: None,
			})),
			runtime_status_stream_stop: Arc::new(AtomicBool::new(false)),
			stderr_tail: Arc::new(Mutex::new(Vec::new())),
			crash_notified: false,
		}
	}

	#[cfg(windows)]
	#[test]
	fn attached_exit_timeout_remains_stopping_after_refresh() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.pid = Some(std::process::id());
		let mut renderer = managed_renderer_with_telemetry(telemetry);
		super::prepare_attached_renderer_exit(&mut renderer).unwrap();
		renderer.info.state = RendererState::Stopping;
		let id = renderer.info.id;
		let mut state = SupervisorState::default();
		state.renderers.insert(id, renderer);
		super::refresh_renderer_states(&mut state, false, None);
		let renderer = state.renderers.get(&id).unwrap();
		assert!(matches!(renderer.info.state, RendererState::Stopping));
		assert!(renderer.attached_process_exit.is_some());
		assert!(!renderer.runtime_status_stream_stop.load(Ordering::Acquire));
	}

	#[cfg(windows)]
	#[test]
	fn attached_exit_observation_requires_fresh_identity_and_keeps_status_stream() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.pid = Some(std::process::id());
		let mut renderer = managed_renderer_with_telemetry(telemetry);
		renderer.runtime_status_cache.lock().unwrap().updated_at = Some(Instant::now() - Duration::from_secs(3));
		assert!(super::prepare_attached_renderer_exit(&mut renderer).is_err());
		renderer.runtime_status_cache.lock().unwrap().updated_at = Some(Instant::now());
		super::prepare_attached_renderer_exit(&mut renderer).unwrap();
		assert!(renderer.attached_process_exit.as_ref().unwrap().wait_until(Instant::now()).is_err());
		assert!(!renderer.runtime_status_stream_stop.load(Ordering::Acquire));
		// A timeout may be followed by process exit and loss of telemetry. Keep the
		// original handle so retry still observes that process, not a recycled PID.
		renderer.runtime_status_cache.lock().unwrap().updated_at = Some(Instant::now() - Duration::from_secs(3));
		super::prepare_attached_renderer_exit(&mut renderer).unwrap();
		assert!(!renderer.runtime_status_stream_stop.load(Ordering::Acquire));
		renderer.attached_process_exit = None;
		let mut cache = renderer.runtime_status_cache.lock().unwrap();
		cache.updated_at = Some(Instant::now());
		cache.telemetry.as_mut().unwrap().pid = None;
		drop(cache);
		assert!(super::prepare_attached_renderer_exit(&mut renderer).is_err());
	}

	#[test]
	fn dynamics_profile_category_matching_uses_token_boundaries() {
		assert!(dynamics_token_filter_matches("Avatar/LongCoat", "longcoat"));
		assert!(dynamics_token_filter_matches("Avatar/LongCoat", "long_coat"));
		assert!(dynamics_token_filter_matches("Avatar/Long_Coat", "longcoat"));
		assert!(dynamics_token_filter_matches("Avatar/Hair1_L", "hair"));
		assert!(!dynamics_token_filter_matches("Avatar/ChairBack", "hair"));
		assert!(!dynamics_token_filter_matches("Avatar/Earring_L", "ear"));
		assert_eq!(
			classify_dynamics_category_from_text("physbone:Avatar/Earring_L"),
			Some("accessory".to_string())
		);
		assert_ne!(
			classify_dynamics_category_from_text("physbone:Avatar/ChairBack"),
			Some("hair".to_string())
		);
	}

	fn collect_static_i18n_keys_from_source_dir(dir: &Path, out: &mut BTreeSet<String>) {
		let Ok(entries) = fs::read_dir(dir) else { return };
		for entry in entries.flatten() {
			let path = entry.path();
			if path.is_dir() {
				collect_static_i18n_keys_from_source_dir(&path, out);
				continue;
			}
			let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
				continue;
			};
			if !matches!(ext, "svelte" | "ts") {
				continue;
			}
			let Ok(text) = fs::read_to_string(&path) else {
				continue;
			};
			collect_static_i18n_keys_from_text(&text, out);
		}
	}

	fn collect_static_i18n_keys_from_text(text: &str, out: &mut BTreeSet<String>) {
		for marker in ["$_(\"", "translate(\"", "labelKey: \"", "hintKey: \""] {
			let mut rest = text;
			while let Some(pos) = rest.find(marker) {
				let key_start = pos + marker.len();
				let after = &rest[key_start..];
				let Some(key_end) = after.find('"') else { break };
				let key = &after[..key_end];
				if key.contains("${") || key.ends_with('.') {
					rest = &after[key_end + 1..];
					continue;
				}
				out.insert(key.to_string());
				rest = &after[key_end + 1..];
			}
		}

		let mut rest = text;
		while let Some(pos) = rest.find("\"profiles.") {
			let after = &rest[pos + 1..];
			let Some(key_end) = after.find('"') else { break };
			let key = &after[..key_end];
			if !key.contains("${") && !key.ends_with('.') {
				out.insert(key.to_string());
			}
			rest = &after[key_end + 1..];
		}
	}

	fn collect_literal_frontend_invokes_from_source_dir(dir: &Path, out: &mut BTreeSet<String>) {
		let Ok(entries) = fs::read_dir(dir) else { return };
		for entry in entries.flatten() {
			let path = entry.path();
			if path.is_dir() {
				collect_literal_frontend_invokes_from_source_dir(&path, out);
				continue;
			}
			let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
				continue;
			};
			if !matches!(ext, "svelte" | "ts") {
				continue;
			}
			let Ok(text) = fs::read_to_string(&path) else {
				continue;
			};
			collect_literal_frontend_invokes_from_text(&text, out);
		}
	}

	fn collect_literal_frontend_invokes_from_text(text: &str, out: &mut BTreeSet<String>) {
		// Include typed calls such as invoke<Result>("command", args).
		static CALL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
		let call = CALL.get_or_init(|| regex::Regex::new(r#"\binvoke(?:<[^;()]+>)?\s*\(\s*["'](\w+)["']"#).unwrap());
		out.extend(call.captures_iter(text).map(|capture| capture[1].to_owned()));
	}

	fn collect_dev_ipc_mock_cases_from_text(text: &str) -> BTreeSet<String> {
		let mut cases = BTreeSet::new();
		for marker in ["case \"", "case '"] {
			let quote = marker.as_bytes()[marker.len() - 1] as char;
			let mut rest = text;
			while let Some(pos) = rest.find(marker) {
				let command_start = pos + marker.len();
				let after = &rest[command_start..];
				let Some(command_end) = after.find(quote) else { break };
				let command = &after[..command_end];
				if !command.is_empty() {
					cases.insert(command.to_string());
				}
				rest = &after[command_end + quote.len_utf8()..];
			}
		}
		cases
	}

	#[test]
	fn screenshot_profile_filename_stem_removes_separators() {
		assert_eq!(screenshot_profile_filename_stem(" model:1 / capture?. "), "model-1-capture");
		assert_eq!(screenshot_profile_filename_stem(""), "renderer");
	}

	#[test]
	fn screenshot_path_preserves_explicit_request() {
		let path = resolve_screenshot_path(Some("C:/tmp/custom-shot.png".to_string()), "model1").unwrap();
		assert_eq!(path, Path::new("C:/tmp/custom-shot.png"));
	}

	#[test]
	fn avatar_model_picker_parent_uses_selected_file_directory() {
		assert_eq!(
			avatar_model_picker_parent(Path::new("C:/Users/example/Documents/models/avatar.vrm")).as_deref(),
			Some("C:/Users/example/Documents/models")
		);
	}

	#[test]
	fn picked_avatar_path_preserves_absolute_path_for_portable_packages() {
		let path = Path::new("C:/Users/example/Documents/models/avatar.vrm");
		assert_eq!(path_for_manifest(path), "C:/Users/example/Documents/models/avatar.vrm");
	}

	#[test]
	fn profile_id_slug_is_stable_for_copied_settings() {
		assert_eq!(unique_profile_id("Main Avatar Copy"), "main-avatar-copy");
		assert_eq!(unique_profile_id("  Debug/View Copy!  "), "debug-view-copy");
	}

	#[test]
	fn launcher_task_specs_include_every_profile_without_app_cap() {
		let supervisor = Path::new(r"C:\Program Files\UN Avatar\un-avatar-supervisor.exe");
		let working_dir = Path::new(r"C:\Program Files\UN Avatar");
		let profiles = (0..16)
			.map(|index| LauncherTaskProfile {
				name: format!("Profile {index}"),
				manifest_path: Path::new("target")
					.join("tmp")
					.join("profiles with spaces")
					.join(format!("profile {index}.toml")),
				icon: None,
			})
			.collect::<Vec<_>>();

		let tasks = build_launcher_task_specs(supervisor, working_dir, &profiles);

		assert_eq!(tasks.len(), profiles.len() + 1);
		assert_eq!(tasks[0].title, "Open Supervisor");
		assert_eq!(tasks[1].title, "Launch Profile 0");
		assert_eq!(tasks[16].title, "Launch Profile 15");
		assert_eq!(tasks[16].target, supervisor);
		assert_eq!(tasks[16].working_dir, working_dir);
		assert!(tasks[16].arguments.starts_with("--launch-renderer-manifest "));
		assert_eq!(
			tasks[16].arguments,
			format!("--launch-renderer-manifest \"{}\"", profiles[15].manifest_path.display())
		);
	}

	#[test]
	fn launcher_task_specs_keep_profile_icons_when_available() {
		let supervisor = Path::new(r"C:\UN Avatar\un-avatar-supervisor.exe");
		let working_dir = Path::new(r"C:\UN Avatar");
		let icon = Path::new(r"C:\Users\example\Pictures\profile.ico").to_path_buf();
		let profiles = vec![LauncherTaskProfile {
			name: "Usagi".to_string(),
			manifest_path: PathBuf::from(r"C:\Users\example\Profiles\usagi.toml"),
			icon: Some(icon.clone()),
		}];

		let tasks = build_launcher_task_specs(supervisor, working_dir, &profiles);

		assert_eq!(tasks[1].icon.as_ref(), Some(&icon));
		assert_eq!(
			tasks[1].arguments,
			r#"--launch-renderer-manifest "C:\Users\example\Profiles\usagi.toml""#
		);
	}

	#[test]
	fn renderer_profile_app_user_model_id_is_profile_scoped() {
		assert_eq!(
			crate::renderer_profile_app_user_model_id("mizuki-copy"),
			"UsagiNetwork.UNAvatar.Renderer.Profile.mizuki-copy"
		);
		assert_eq!(
			crate::renderer_profile_app_user_model_id("Model 1_Copy"),
			"UsagiNetwork.UNAvatar.Renderer.Profile.model-1-copy"
		);
	}

	#[test]
	fn legacy_profile_launcher_shortcuts_are_removed_without_touching_main_launcher() {
		let dir = std::env::temp_dir().join(format!(
			"un-avatar-launcher-test-{}",
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir_all(&dir).unwrap();
		let main = dir.join("UN Avatar.lnk");
		let profile = dir.join("UN Avatar - usagi.lnk");
		let unrelated = dir.join("Other.lnk");
		std::fs::write(&main, b"main").unwrap();
		std::fs::write(&profile, b"profile").unwrap();
		std::fs::write(&unrelated, b"other").unwrap();

		crate::remove_legacy_profile_launcher_shortcuts(&dir);

		assert!(main.exists());
		assert!(!profile.exists());
		assert!(unrelated.exists());
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn startup_proxy_manifest_arg_accepts_single_instance_argv_shape() {
		let args = [
			r"C:\UN Avatar\un-avatar-supervisor.exe",
			"--launch-renderer-manifest",
			r"C:\Users\example\Profiles\usagi.toml",
		];

		let manifest = startup_proxy_manifest_arg(args).unwrap().unwrap();

		assert_eq!(manifest, PathBuf::from(r"C:\Users\example\Profiles\usagi.toml"));
	}

	#[test]
	fn startup_proxy_manifest_arg_requires_manifest_path() {
		let error = startup_proxy_manifest_arg(["--launch-renderer-manifest"]).unwrap_err();

		assert!(error.contains("--launch-renderer-manifest requires a manifest path"));
	}

	#[test]
	fn startup_open_profile_manifest_arg_accepts_renderer_tray_argv_shape() {
		let args = [
			r"C:\UN Avatar\un-avatar-supervisor.exe",
			"--open-profile-manifest",
			r"C:\Users\example\Profiles\avatar-split.toml",
		];

		let manifest = startup_open_profile_manifest_arg(args).unwrap().unwrap();

		assert_eq!(manifest, PathBuf::from(r"C:\Users\example\Profiles\avatar-split.toml"));
	}

	#[test]
	fn open_profile_manifest_registers_standalone_renderer_without_child_process() {
		let dir = std::env::temp_dir().join(format!("un-avatar-attach-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).unwrap();
		let manifest = dir.join("mizuki.toml");
		std::fs::write(
			&manifest,
			r#"
title = "Mizuki"
avatar_path = "mizuki.unavatar"

[profile]
id = "mizuki"
display_name = "Mizuki"
"#,
		)
		.unwrap();
		let state = Mutex::new(SupervisorState::default());

		let info = attach_standalone_renderer_manifest_in_state(&manifest, &state).unwrap();

		assert_eq!(info.name, "Mizuki");
		assert_eq!(info.pid, None);
		let mut state = state.lock().unwrap();
		assert_eq!(state.renderers.len(), 1);
		let renderer = state.renderers.values_mut().next().unwrap();
		assert!(renderer.child.is_none());
		assert_eq!(renderer.runtime_bus_key, standalone_renderer_runtime_bus_key(&manifest));
		renderer.runtime_status_stream_stop.store(true, Ordering::Release);
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn runtime_telemetry_reads_json_snapshot() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			writeln!(
				stream,
				r#"{{"connected":true,"uptime_secs":7,"fps":59.5,"cpu_ms":1.25,"gpu_ms":2.5,"ram_mb":null,"surface_width":800,"surface_height":600,"aa":"smaa","texture_resolution_limit":"4k","texture_compression":"auto","processed_texture_cache":true,"texture_summary":{{"image_count":3,"resized_count":1,"compression_mode":"auto","compression_bc_supported":true,"compression_astc_supported":false,"compression_etc2_supported":false,"compressed_count":2,"compression_fallback_count":1,"compressed_mip_bytes":1024,"cache_enabled":true,"cache_hits":1,"cache_misses":2,"cache_writes":2,"compressed_cache_hits":0,"compressed_cache_misses":2,"compressed_cache_writes":1,"source_bytes":4096,"uploaded_mip_bytes":2048,"max_source_dimension":2048,"max_uploaded_dimension":1024,"limit_max_dimension":4096}},"active_wardrobe_set":"field_drape","wardrobe_asset_upload":{{"mode":"scoped","active_asset_groups":["","outfit:field_drape"],"resident_mesh_primitive_count":80,"resident_material_count":23,"resident_image_count":58,"resident_dynamics_count":76,"last_mesh_buffer_scoped_load_count":4,"last_mesh_buffer_scoped_unload_count":2,"last_image_texture_scoped_load_count":6,"last_image_texture_scoped_unload_count":3,"last_material_slot_scoped_upload_count":5,"scoped_upload_supported":true,"all_resident":false}},"spout_enabled":false,"spout_name":null,"spout_width":null,"spout_height":null,"dynamics_group_count":9,"dynamics_limit_group_count":8,"dynamics_angle_limit_group_count":7,"dynamics_stretch_limit_group_count":6,"dynamics_rotation_translation_writeback_group_count":2,"dynamics_translation_writeback_candidate_count":3,"dynamics_translation_writeback_target_count":2,"dynamics_stretch_translation_writeback_group_count":1,"dynamics_stretch_translation_writeback_target_group_count":1,"dynamics_grabbing_enabled_group_count":5,"dynamics_posing_enabled_group_count":4,"dynamics_surface_constraint_count":11,"dynamics_contact_count":3,"dynamics_contact_parameter_declaration_count":2,"dynamics_contact_probe_count":1,"dynamics_contact_probe_would_emit_count":1,"dynamics_contact_parameter_emission_count":1,"dynamics_contact_parameter_emitted_count":1,"dynamics_contact_parameter_reset_to_zero_count":0,"dynamics_constraint_ref_count":2,"runtime_parameter_definitions":[{{"name":"Hat","owner_keys":["action:hat:on"],"source_kinds":["action_condition"],"value_samples":[1.0],"current_value":1.0}}],"runtime_parameter_conflicts":[{{"name":"Hat","reason":"contact_transient_overlaps_action_parameter","owner_keys":["action:hat:on","contact:hand"],"source_kinds":["action_condition","contact_receiver"],"value_samples":[0.0,1.0]}}],"runtime_actions":[{{"action_id":"hat:on","condition_parameter_names":["Hat"],"current_condition_state":"active"}}],"runtime_action_target_write_collisions":[{{"target_kind":"node_visibility","target_key":"Root/Hat","owner_keys":["action:hat:on","action:hat:off"],"action_ids":["hat:on","hat:off"],"writes":[]}}],"runtime_action_restore_readiness":[{{"owner_key":"action:hat:on","action_id":"hat:on","effect_kind":"node_visibility","target_kind":"node_visibility","target_key":"Root/Hat","restore_target":true,"current_value_available":true,"current_value":true,"baseline_required":true,"ready":false,"reason":"baseline_not_captured"}}],"runtime_action_restore_baseline_candidates":[{{"owner_key":"action:hat:on","action_id":"hat:on","effect_kind":"node_visibility","target_kind":"node_visibility","target_key":"Root/Hat","baseline_value":true}}],"runtime_action_restore_baseline_capture_plan":[{{"owner_key":"action:hat:on","target_kind":"node_visibility","target_key":"Root/Hat","baseline_value":true,"source_action_ids":["hat:on"],"source_effect_kinds":["node_visibility"]}}],"runtime_action_restore_apply_plan":[{{"owner_key":"action:hat:on","action_id":"hat:on","condition_state":"inactive","target_kind":"node_visibility","target_key":"Root/Hat","baseline_value":true,"current_value_available":true,"current_value":false,"ready":true,"reason":"ready"}}],"menu_wardrobe_candidates":[{{"menu_path":["Wardrobe"],"menu_label":"Wardrobe","action_id":"wardrobe:field_drape","wardrobe_set_id":"field_drape","match_kind":"condition","inverted":false}}],"contact_parameter_declarations":[{{"owner_key":"contact:hand","node":1,"parameter":"ContactHand"}}],"contact_parameter_emission_enabled":true,"contact_parameter_emissions":[{{"owner_key":"contact:hand","receiver_index":0,"receiver_node":1,"parameter":"ContactHand","value":1.0,"emitted":true,"sender_source_ids":["contact:sender"]}}],"contact_probes":[{{"index":0,"would_emit":true}}],"dynamics_groups":[{{"index":0,"source_id":"physbone:hair"}}],"dynamics_interaction_hooks":[{{"group_index":0,"source_id":"physbone:hair","parameter":"HairPB","suffix_parameters":["HairPB_IsGrabbed"],"metadata_only":true}}],"dynamics_colliders":[{{"index":0,"node_path":"root/collider"}}],"dynamics_constraint_refs":[{{"index":0,"source_id":"constraint:parent"}}],"dynamics_warnings":["6 dynamics groups carry stretch limits; targetless stretch groups use simulation stretch without translation writeback"],"note":null}}"#
			)
			.unwrap();
		});

		let telemetry = read_runtime_telemetry(address).unwrap();
		server.join().unwrap();

		assert!(telemetry.connected);
		assert_eq!(telemetry.uptime_secs, 7);
		assert_eq!(telemetry.surface_width, Some(800));
		assert_eq!(telemetry.surface_height, Some(600));
		assert_eq!(telemetry.aa.as_deref(), Some("smaa"));
		assert_eq!(telemetry.texture_resolution_limit.as_deref(), Some("4k"));
		assert_eq!(telemetry.texture_compression.as_deref(), Some("auto"));
		assert_eq!(telemetry.processed_texture_cache, Some(true));
		assert_eq!(telemetry.texture_summary.as_ref().map(|summary| summary.image_count), Some(3));
		assert_eq!(telemetry.active_wardrobe_set.as_deref(), Some("field_drape"));
		let wardrobe_upload = telemetry.wardrobe_asset_upload.as_ref().expect("wardrobe asset upload");
		assert_eq!(wardrobe_upload.get("mode").and_then(serde_json::Value::as_str), Some("scoped"));
		assert_eq!(
			wardrobe_upload
				.get("last_image_texture_scoped_load_count")
				.and_then(serde_json::Value::as_u64),
			Some(6)
		);
		assert_eq!(
			wardrobe_upload.get("scoped_upload_supported").and_then(serde_json::Value::as_bool),
			Some(true)
		);
		assert_eq!(telemetry.fps, Some(59.5));
		assert_eq!(telemetry.dynamics_group_count, 9);
		assert_eq!(telemetry.dynamics_limit_group_count, 8);
		assert_eq!(telemetry.dynamics_angle_limit_group_count, 7);
		assert_eq!(telemetry.dynamics_stretch_limit_group_count, 6);
		assert_eq!(telemetry.dynamics_rotation_translation_writeback_group_count, 2);
		assert_eq!(telemetry.dynamics_translation_writeback_candidate_count, 3);
		assert_eq!(telemetry.dynamics_translation_writeback_target_count, 2);
		assert_eq!(telemetry.dynamics_stretch_translation_writeback_group_count, 1);
		assert_eq!(telemetry.dynamics_stretch_translation_writeback_target_group_count, 1);
		assert_eq!(telemetry.dynamics_grabbing_enabled_group_count, 5);
		assert_eq!(telemetry.dynamics_posing_enabled_group_count, 4);
		assert_eq!(telemetry.dynamics_surface_constraint_count, 11);
		assert_eq!(telemetry.dynamics_contact_count, 3);
		assert_eq!(telemetry.dynamics_contact_parameter_declaration_count, 2);
		assert_eq!(telemetry.dynamics_contact_probe_count, 1);
		assert_eq!(telemetry.dynamics_contact_probe_would_emit_count, 1);
		assert_eq!(telemetry.dynamics_contact_parameter_emission_count, 1);
		assert_eq!(telemetry.dynamics_contact_parameter_emitted_count, 1);
		assert_eq!(telemetry.dynamics_contact_parameter_reset_to_zero_count, 0);
		assert_eq!(telemetry.dynamics_constraint_ref_count, 2);
		assert_eq!(
			telemetry
				.runtime_parameter_definitions
				.first()
				.and_then(|value| value.get("name"))
				.and_then(serde_json::Value::as_str),
			Some("Hat")
		);
		assert_eq!(
			telemetry
				.runtime_parameter_conflicts
				.first()
				.and_then(|value| value.get("reason"))
				.and_then(serde_json::Value::as_str),
			Some("contact_transient_overlaps_action_parameter")
		);
		assert_eq!(
			telemetry
				.runtime_actions
				.first()
				.and_then(|value| value.get("current_condition_state"))
				.and_then(serde_json::Value::as_str),
			Some("active")
		);
		assert_eq!(
			telemetry
				.runtime_action_target_write_collisions
				.first()
				.and_then(|value| value.get("target_key"))
				.and_then(serde_json::Value::as_str),
			Some("Root/Hat")
		);
		assert_eq!(
			telemetry
				.runtime_action_restore_readiness
				.first()
				.and_then(|value| value.get("reason"))
				.and_then(serde_json::Value::as_str),
			Some("baseline_not_captured")
		);
		assert_eq!(
			telemetry
				.runtime_action_restore_baseline_candidates
				.first()
				.and_then(|value| value.get("baseline_value"))
				.and_then(serde_json::Value::as_bool),
			Some(true)
		);
		assert_eq!(
			telemetry
				.runtime_action_restore_baseline_capture_plan
				.first()
				.and_then(|value| value.get("target_key"))
				.and_then(serde_json::Value::as_str),
			Some("Root/Hat")
		);
		assert_eq!(
			telemetry
				.runtime_action_restore_apply_plan
				.first()
				.and_then(|value| value.get("ready"))
				.and_then(serde_json::Value::as_bool),
			Some(true)
		);
		assert_eq!(
			telemetry
				.menu_wardrobe_candidates
				.first()
				.and_then(|value| value.get("wardrobe_set_id"))
				.and_then(serde_json::Value::as_str),
			Some("field_drape")
		);
		assert_eq!(
			telemetry
				.contact_parameter_declarations
				.first()
				.and_then(|value| value.get("parameter"))
				.and_then(serde_json::Value::as_str),
			Some("ContactHand")
		);
		assert!(telemetry.contact_parameter_emission_enabled);
		assert_eq!(
			telemetry
				.contact_parameter_emissions
				.first()
				.and_then(|value| value.get("value"))
				.and_then(serde_json::Value::as_f64),
			Some(1.0)
		);
		assert_eq!(
			telemetry
				.dynamics_interaction_hooks
				.first()
				.and_then(|value| value.get("parameter"))
				.and_then(serde_json::Value::as_str),
			Some("HairPB")
		);
		assert_eq!(
			telemetry
				.dynamics_colliders
				.first()
				.and_then(|value| value.get("node_path"))
				.and_then(serde_json::Value::as_str),
			Some("root/collider")
		);
		assert_eq!(
			telemetry.dynamics_warnings.first().map(String::as_str),
			Some("6 dynamics groups carry stretch limits; targetless stretch groups use simulation stretch without translation writeback")
		);
	}

	#[test]
	fn runtime_telemetry_reads_dynamics_projection_path_counts() {
		let telemetry: RendererRuntimeTelemetry = serde_json::from_str(
			r#"{
				"connected": true,
				"uptime_secs": 7,
				"fps": 60.0,
				"cpu_ms": 1.0,
				"gpu_ms": 1.0,
				"ram_mb": null,
				"surface_width": 800,
				"surface_height": 600,
				"spout_enabled": false,
				"spout_name": null,
				"spout_width": null,
				"spout_height": null,
				"dynamics_collision_projection_count": 11,
				"dynamics_collision_projection_source_ids": ["physbone:cloth", "physbone:hair"],
				"dynamics_collision_projection_collider_paths": ["Body/Upper", "Body/Lower"],
				"dynamics_collision_projection_collider_path_counts": [
					{"key": "Body/Upper", "count": 7},
					{"key": "Body/Lower", "count": 4}
				],
				"dynamics_collision_projection_top_collider_path": "Body/Upper",
				"dynamics_collision_projection_top_collider_count": 7,
				"note": null
			}"#,
		)
		.unwrap();
		assert_eq!(telemetry.dynamics_collision_projection_count, 11);
		assert_eq!(
			telemetry.dynamics_collision_projection_source_ids,
			["physbone:cloth", "physbone:hair"]
		);
		assert_eq!(telemetry.dynamics_collision_projection_collider_paths, ["Body/Upper", "Body/Lower"]);
		assert_eq!(telemetry.dynamics_collision_projection_collider_path_counts.len(), 2);
		assert_eq!(telemetry.dynamics_collision_projection_collider_path_counts[0].key, "Body/Upper");
		assert_eq!(telemetry.dynamics_collision_projection_collider_path_counts[0].count, 7);
		assert_eq!(
			telemetry.dynamics_collision_projection_top_collider_path.as_deref(),
			Some("Body/Upper")
		);
		assert_eq!(telemetry.dynamics_collision_projection_top_collider_count, Some(7));
	}

	#[test]
	fn runtime_status_note_distinguishes_healthy_missing_and_stale() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.note = None;
		let renderer = managed_renderer_with_telemetry(telemetry);
		let healthy = runtime_status_from_renderer(&renderer);
		assert!(!healthy.note.as_deref().unwrap_or("").contains("runtime status unavailable"));
		{
			let mut cache = renderer.runtime_status_cache.lock().unwrap();
			cache.updated_at = Some(Instant::now() - Duration::from_secs(3));
		}
		assert!(runtime_status_from_renderer(&renderer).note.unwrap().contains("stale"));
		{
			let mut cache = renderer.runtime_status_cache.lock().unwrap();
			cache.telemetry = None;
			cache.updated_at = None;
		}
		assert!(
			runtime_status_from_renderer(&renderer)
				.note
				.unwrap()
				.contains("runtime status unavailable")
		);
	}

	#[test]
	fn runtime_status_keeps_dynamics_projection_samples() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.dynamics_surface_constraint_count = 13;
		telemetry.dynamics_collision_projection_count = 11;
		telemetry.dynamics_collision_projection_source_ids = vec!["physbone:cloth".to_string(), "physbone:hair".to_string()];
		telemetry.dynamics_collision_projection_collider_paths = vec!["Body/Upper".to_string(), "Body/Lower".to_string()];
		telemetry.dynamics_collision_projection_collider_path_counts = vec![
			RuntimeCountEntry {
				key: "Body/Upper".to_string(),
				count: 7,
			},
			RuntimeCountEntry {
				key: "Body/Lower".to_string(),
				count: 4,
			},
		];
		telemetry.dynamics_collision_projection_top_collider_path = Some("Body/Upper".to_string());
		telemetry.dynamics_collision_projection_top_collider_count = Some(7);
		let renderer = managed_renderer_with_telemetry(telemetry);

		let status = runtime_status_from_renderer(&renderer);

		assert_eq!(status.dynamics_collision_projection_count, 11);
		assert_eq!(status.dynamics_surface_constraint_count, 13);
		assert_eq!(status.dynamics_collision_projection_source_ids, ["physbone:cloth", "physbone:hair"]);
		assert_eq!(status.dynamics_collision_projection_collider_paths, ["Body/Upper", "Body/Lower"]);
		assert_eq!(status.dynamics_collision_projection_collider_path_counts.len(), 2);
		assert_eq!(status.dynamics_collision_projection_collider_path_counts[0].key, "Body/Upper");
		assert_eq!(status.dynamics_collision_projection_collider_path_counts[0].count, 7);
		assert_eq!(
			status.dynamics_collision_projection_top_collider_path.as_deref(),
			Some("Body/Upper")
		);
		assert_eq!(status.dynamics_collision_projection_top_collider_count, Some(7));
	}

	#[test]
	fn vrm_metadata_reads_vrm1_usage_terms() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-vrm-meta-test-{}-{}.gltf",
			std::process::id(),
			Instant::now().elapsed().as_nanos()
		));
		fs::write(
			&path,
			r#"{
  "asset": { "version": "2.0" },
  "extensions": {
    "VRMC_vrm": {
      "specVersion": "1.0",
      "meta": {
        "name": "Metadata Test Avatar",
        "version": "1.2.3",
        "thumbnailImage": 0,
        "authors": ["Author A", "Author B"],
        "copyrightInformation": "Copyright Test",
        "contactInformation": "contact@example.invalid",
        "references": ["https://example.invalid/ref"],
        "thirdPartyLicenses": "Third party license text",
        "avatarPermission": "OnlyAuthor",
        "commercialUsage": "PersonalNonProfit",
        "allowRedistribution": false,
        "otherLicenseUrl": "https://example.invalid/license",
        "otherPermissionUrl": "https://example.invalid/permission"
      },
      "blendShapeMaster": {
        "blendShapeGroups": [
          { "name": "EyeBlink_L", "presetName": "unknown" },
          { "name": "EyeBlink_R", "presetName": "unknown" },
          { "name": "Joy", "presetName": "joy" }
        ]
      }
    }
  },
  "images": [
    {
      "mimeType": "image/png",
      "uri": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII="
    }
  ]
}"#,
		)
		.unwrap();
		let metadata = read_vrm_metadata(path.display().to_string(), None).unwrap().unwrap();
		let _ = fs::remove_file(&path);
		assert_eq!(metadata.title.as_deref(), Some("Metadata Test Avatar"));
		assert_eq!(metadata.vrm_format, "VRM 1.0");
		assert_eq!(metadata.spec_version, "1.0");
		assert_eq!(metadata.authors, vec!["Author A".to_string(), "Author B".to_string()]);
		assert_eq!(metadata.third_party_licenses.as_deref(), Some("Third party license text"));
		assert_eq!(metadata.other_permission_url.as_deref(), Some("https://example.invalid/permission"));
		assert!(
			metadata
				.thumbnail_data_url
				.as_deref()
				.is_some_and(|value| value.starts_with("data:image/png;base64,"))
		);
		assert!(
			metadata
				.technical_stats
				.iter()
				.any(|field| field.label == "Texture RAM" && field.value == "4 B RGBA")
		);
		assert!(
			metadata
				.technical_stats
				.iter()
				.any(|field| field.label == "Expressions" && field.value == "3")
		);
		assert!(
			metadata
				.technical_stats
				.iter()
				.any(|field| field.label == "PerfectSync" && field.value == "partial (2/52)")
		);
		assert!(
			metadata
				.permissions
				.iter()
				.any(|field| field.label == "Redistribution" && field.value == "false")
		);
	}

	#[test]
	fn thumbnail_data_uri_parser_accepts_supported_lossless_cache_inputs() {
		let (mime, encoded) = data_image_base64_parts("data:image/webp;name=thumb;base64,AAAA").unwrap();
		assert_eq!(mime, "image/webp");
		assert_eq!(encoded, "AAAA");
		assert!(data_image_base64_parts("data:image/svg+xml;base64,AAAA").is_none());
		assert!(data_image_base64_parts("data:image/png,AAAA").is_none());
	}

	#[test]
	fn gltf_image_metadata_skips_oversized_data_uri_before_decode() {
		let encoded_len = ((crate::MAX_UNAVATAR_PREVIEW_IMAGE_BYTES as usize + 1) * 4).div_ceil(3);
		let image = serde_json::json!({
			"uri": format!("data:image/png;base64,{}", "A".repeat(encoded_len))
		});
		let source = crate::GltfMetadataSource::Json {
			path: std::env::temp_dir().join("un-avatar-oversized-data-uri.gltf"),
			bytes: Vec::new(),
		};

		assert!(crate::gltf_image_bytes_from_metadata_source(&image, &serde_json::json!({}), &source).is_none());
	}

	#[test]
	fn gltf_image_metadata_skips_oversized_external_preview_file() {
		let dir = std::env::temp_dir().join(format!(
			"un-avatar-oversized-external-preview-{}-{}",
			std::process::id(),
			crate::current_unix_secs()
		));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		let gltf_path = dir.join("avatar.gltf");
		let preview_path = dir.join("preview.png");
		fs::File::create(&preview_path)
			.unwrap()
			.set_len(crate::MAX_UNAVATAR_PREVIEW_IMAGE_BYTES + 1)
			.unwrap();
		let image = serde_json::json!({ "uri": "preview.png" });
		let source = crate::GltfMetadataSource::Json {
			path: gltf_path,
			bytes: Vec::new(),
		};

		assert!(crate::gltf_image_bytes_from_metadata_source(&image, &serde_json::json!({}), &source).is_none());
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn gltf_external_preview_uri_stays_under_source_directory() {
		let source_path = PathBuf::from("C:/avatars/model/avatar.gltf");

		let safe = crate::safe_gltf_external_uri_path(&source_path, "textures/preview.png").unwrap();
		assert!(safe.ends_with(Path::new("textures/preview.png")));

		assert!(crate::safe_gltf_external_uri_path(&source_path, "../preview.png").is_none());
		assert!(crate::safe_gltf_external_uri_path(&source_path, "/preview.png").is_none());
		assert!(crate::safe_gltf_external_uri_path(&source_path, "C:/preview.png").is_none());
	}

	#[test]
	fn gltf_image_bytes_rejects_external_traversal_and_oversized_data_uri() {
		let source_path = PathBuf::from("C:/avatars/model/avatar.gltf");
		let traversal = serde_json::json!({ "uri": "../preview.png" });
		assert!(crate::gltf_image_bytes(&traversal, &serde_json::json!({}), &[], &source_path).is_none());

		let encoded_len = ((crate::MAX_METADATA_IMAGE_BYTES as usize + 1) * 4).div_ceil(3);
		let oversized = serde_json::json!({
			"uri": format!("data:image/png;base64,{}", "A".repeat(encoded_len))
		});
		assert!(crate::gltf_image_bytes(&oversized, &serde_json::json!({}), &[], &source_path).is_none());
	}

	#[test]
	fn read_unavatar_metadata_reads_summary_and_preview_image() {
		let path = std::env::temp_dir().join(format!("un-avatar-unavatar-metadata-{}.unavatar", crate::current_unix_secs()));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		write_glb_with_json_and_bin_bytes(
			&path,
			r#"{
  "asset": { "version": "2.0" },
  "buffers": [{ "byteLength": 68 }],
  "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 68 }],
  "extensions": {
    "UN_avatar": {
      "specVersion": "0.1-preview",
      "generator": "Unit Test Exporter",
      "manifest": {
        "name": "Metadata UNAvatar",
        "sourceType": "VRChat Avatar",
        "exportMode": "Split Wardrobe",
        "createdUtc": "2026-06-14T00:00:00Z"
      },
      "dynamics": [{}, {}],
      "contacts": [{}],
      "wardrobe": {
        "baseSet": "base",
        "sets": [
          { "id": "base" },
          {
            "id": "field",
            "previewImages": [
              {
                "id": "front",
                "view": "front",
                "width": 1024,
                "height": 1024,
                "mimeType": "image/png",
                "pixelFormat": "RGBA8",
                "colorSpace": "sRGB",
                "bufferView": 0
              }
            ]
          }
        ]
      },
      "modularAvatar": { "componentCount": 7 },
      "provenance": { "redistributionAllowed": false }
    }
  }
}"#,
			&preview_png,
		);
		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, Some("field".to_string()))
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);
		assert_eq!(metadata.name.as_deref(), Some("Metadata UNAvatar"));
		assert_eq!(metadata.spec_version.as_deref(), Some("0.1-preview"));
		assert_eq!(metadata.generator.as_deref(), Some("Unit Test Exporter"));
		assert_eq!(metadata.source_type.as_deref(), Some("VRChat Avatar"));
		assert_eq!(metadata.export_mode.as_deref(), Some("Split Wardrobe"));
		assert_eq!(metadata.wardrobe_set_count, 2);
		assert_eq!(metadata.dynamics_count, 2);
		assert_eq!(metadata.contact_count, 1);
		assert_eq!(metadata.modular_avatar_component_count, 7);
		assert_eq!(metadata.redistribution_allowed, Some(false));
		assert_eq!(metadata.preview_images.len(), 1);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert_eq!(metadata.preview_sets.len(), 1);
		assert_eq!(metadata.preview_sets[0].id, "field");
		assert_eq!(metadata.preview_sets[0].preview_images.len(), 1);
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_does_not_require_full_glb_bin_payload() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-sparse-bin-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		write_glb_with_declared_bin_len_and_prefix(
			&path,
			&format!(
				r#"{{
  "asset": {{ "version": "2.0" }},
  "buffers": [{{ "byteLength": {} }}],
  "bufferViews": [{{ "buffer": 0, "byteOffset": 0, "byteLength": {} }}],
  "extensions": {{
    "UN_avatar": {{
      "specVersion": "0.1-preview",
      "manifest": {{ "name": "Sparse BIN UNAvatar" }},
      "previewImages": [
        {{ "view": "front", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 0 }}
      ]
    }}
  }}
}}"#,
				crate::MAX_UNAVATAR_PREVIEW_IMAGE_BYTES * 4,
				preview_png.len()
			),
			crate::MAX_UNAVATAR_PREVIEW_IMAGE_BYTES * 4,
			&preview_png,
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.name.as_deref(), Some("Sparse BIN UNAvatar"));
		assert_eq!(metadata.preview_images.len(), 1);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_rejects_oversized_glb_json_chunk_before_allocation() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-huge-json-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		write_glb_with_declared_json_len(&path, crate::MAX_UNAVATAR_METADATA_JSON_BYTES + 1);

		let error = crate::read_unavatar_metadata(path.display().to_string(), None, None).unwrap_err();
		let _ = fs::remove_file(&path);

		assert!(error.contains("GLB JSON chunk is too large"), "{error}");
	}

	#[test]
	fn read_unavatar_metadata_rejects_oversized_json_gltf_before_allocation() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-huge-json-gltf-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		fs::File::create(&path)
			.unwrap()
			.set_len(crate::MAX_UNAVATAR_METADATA_JSON_BYTES + 1)
			.unwrap();

		let error = crate::read_unavatar_metadata(path.display().to_string(), None, None).unwrap_err();
		let _ = fs::remove_file(&path);

		assert!(error.contains("glTF JSON is too large"), "{error}");
	}

	#[test]
	fn read_unavatar_metadata_accepts_object_summary_counts() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-object-counts-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		write_glb_with_json_and_bin_bytes(
			&path,
			r#"{
  "asset": { "version": "2.0" },
  "buffers": [{ "byteLength": 0 }],
  "extensions": {
    "UN_avatar": {
      "specVersion": "0.1-preview",
      "manifest": { "name": "Object Count UNAvatar" },
      "wardrobe": {
        "setCount": 4
      },
      "dynamics": {
        "groupCount": 131
      },
      "contacts": {
        "contactCount": 7
      },
      "modularAvatar": {
        "components": [{}, {}, {}]
      }
    }
  }
}"#,
			&[],
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.wardrobe_set_count, 4);
		assert_eq!(metadata.dynamics_count, 131);
		assert_eq!(metadata.contact_count, 7);
		assert_eq!(metadata.modular_avatar_component_count, 3);
	}

	#[test]
	fn read_unavatar_metadata_uses_base_and_selected_wardrobe_previews() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-wardrobe-previews-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		let mut bin = Vec::new();
		bin.extend_from_slice(&preview_png);
		bin.extend_from_slice(&preview_png);
		bin.extend_from_slice(&preview_png);
		let len = preview_png.len();
		write_glb_with_json_and_bin_bytes(
			&path,
			&format!(
				r#"{{
  "asset": {{ "version": "2.0" }},
  "buffers": [{{ "byteLength": {} }}],
  "bufferViews": [
    {{ "buffer": 0, "byteOffset": 0, "byteLength": {} }},
    {{ "buffer": 0, "byteOffset": {}, "byteLength": {} }},
    {{ "buffer": 0, "byteOffset": {}, "byteLength": {} }}
  ],
  "extensions": {{
    "UN_avatar": {{
      "specVersion": "0.1-preview",
      "manifest": {{ "name": "Wardrobe Preview UNAvatar" }},
      "dynamics": [{{}}, {{}}],
      "contacts": [{{}}],
      "wardrobe": {{
        "baseSet": "base",
        "sets": [
          {{
            "id": "base",
            "displayName": "Base",
            "previewImages": [
              {{ "view": "front", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 0 }}
            ]
          }},
          {{
            "id": "field_drape",
            "displayName": "field_drape",
            "previewImages": [
              {{ "view": "front", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 1 }},
              {{ "view": "back", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 2 }}
            ]
          }}
        ]
      }},
      "modularAvatar": {{ "components": [{{}}, {{}}, {{}}] }}
    }}
  }}
}}"#,
				bin.len(),
				len,
				len,
				len,
				len * 2,
				len
			),
			&bin,
		);

		let base_metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let field_metadata = crate::read_unavatar_metadata(path.display().to_string(), None, Some("field_drape".to_string()))
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(base_metadata.wardrobe_set_count, 2);
		assert_eq!(base_metadata.dynamics_count, 2);
		assert_eq!(base_metadata.contact_count, 1);
		assert_eq!(base_metadata.modular_avatar_component_count, 3);
		assert_eq!(base_metadata.preview_images.len(), 1);
		assert_eq!(base_metadata.preview_images[0].view.as_deref(), Some("front"));
		assert_eq!(base_metadata.preview_images[0].width, Some(1));
		assert_eq!(base_metadata.preview_images[0].height, Some(1));
		assert_eq!(field_metadata.preview_sets.len(), 2);
		assert_eq!(field_metadata.preview_images.len(), 2);
		assert_eq!(field_metadata.preview_images[0].view.as_deref(), Some("front"));
		assert_eq!(field_metadata.preview_images[1].view.as_deref(), Some("back"));
		assert_eq!(field_metadata.preview_images[0].width, Some(1));
		assert_eq!(field_metadata.preview_images[0].height, Some(1));
		assert!(field_metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_reads_wardrobe_preview_image_indices() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-wardrobe-image-previews-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		let mut bin = Vec::new();
		bin.extend_from_slice(&preview_png);
		bin.extend_from_slice(&preview_png);
		let len = preview_png.len();
		write_glb_with_json_and_bin_bytes(
			&path,
			&format!(
				r#"{{
  "asset": {{ "version": "2.0" }},
  "buffers": [{{ "byteLength": {} }}],
  "bufferViews": [
    {{ "buffer": 0, "byteOffset": 0, "byteLength": {} }},
    {{ "buffer": 0, "byteOffset": {}, "byteLength": {} }}
  ],
  "images": [
    {{ "mimeType": "image/png", "bufferView": 0 }},
    {{ "mimeType": "image/png", "bufferView": 1 }}
  ],
  "extensions": {{
    "UN_avatar": {{
      "specVersion": "0.1-preview",
      "manifest": {{ "name": "Wardrobe Image Preview UNAvatar" }},
      "wardrobe": {{
        "baseSet": "base",
        "sets": [
          {{
            "id": "base",
            "displayName": "Base",
            "previewImages": [
              {{ "view": "front", "width": 1, "height": 1, "image": 0 }},
              {{ "view": "back", "width": 1, "height": 1, "imageIndex": 1 }}
            ]
          }}
        ]
      }}
    }}
  }}
}}"#,
				bin.len(),
				len,
				len,
				len
			),
			&bin,
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.preview_sets.len(), 1);
		assert_eq!(metadata.preview_sets[0].preview_images.len(), 2);
		assert_eq!(metadata.preview_images.len(), 2);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert_eq!(metadata.preview_images[1].view.as_deref(), Some("back"));
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
		assert!(metadata.preview_images[1].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_keeps_all_wardrobe_preview_images() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-many-wardrobe-previews-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		let preview_items = (0..8)
			.map(|index| format!(r#"{{ "view": "view{index}", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 0 }}"#))
			.collect::<Vec<_>>()
			.join(",\n              ");
		write_glb_with_json_and_bin_bytes(
			&path,
			&format!(
				r#"{{
  "asset": {{ "version": "2.0" }},
  "buffers": [{{ "byteLength": {} }}],
  "bufferViews": [
    {{ "buffer": 0, "byteOffset": 0, "byteLength": {} }}
  ],
  "extensions": {{
    "UN_avatar": {{
      "specVersion": "0.1-preview",
      "manifest": {{ "name": "Many Preview UNAvatar" }},
      "wardrobe": {{
        "baseSet": "base",
        "sets": [
          {{
            "id": "base",
            "displayName": "Base",
            "previewImages": [
              {}
            ]
          }}
        ]
      }}
    }}
  }}
}}"#,
				preview_png.len(),
				preview_png.len(),
				preview_items
			),
			&preview_png,
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.preview_sets.len(), 1);
		assert_eq!(metadata.preview_sets[0].preview_images.len(), 8);
		assert_eq!(metadata.preview_images.len(), 8);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("view0"));
		assert_eq!(metadata.preview_images[7].view.as_deref(), Some("view7"));
	}

	#[test]
	fn read_unavatar_metadata_skips_broken_preview_items_without_dropping_valid_samples() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-mixed-preview-validity-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		write_glb_with_json_and_bin_bytes(
			&path,
			&format!(
				r#"{{
  "asset": {{ "version": "2.0" }},
  "buffers": [{{ "byteLength": {} }}],
  "bufferViews": [
    {{ "buffer": 0, "byteOffset": 0, "byteLength": {} }}
  ],
  "extensions": {{
    "UN_avatar": {{
      "specVersion": "0.1-preview",
      "manifest": {{ "name": "Mixed Preview Validity UNAvatar" }},
      "wardrobe": {{
        "baseSet": "base",
        "sets": [
          {{
            "id": "base",
            "displayName": "Base",
            "previewImages": [
              {{ "view": "missing", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 99 }},
              {{ "view": "front", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 0 }},
              {{ "view": "unsupported", "width": 1, "height": 1, "mimeType": "image/svg+xml", "bufferView": 0 }}
            ]
          }}
        ]
      }}
    }}
  }}
}}"#,
				preview_png.len(),
				preview_png.len()
			),
			&preview_png,
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.preview_sets.len(), 1);
		assert_eq!(metadata.preview_sets[0].preview_images.len(), 1);
		assert_eq!(metadata.preview_images.len(), 1);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_reads_all_global_sample_screenshots() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-global-samples-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		let mut bin = Vec::new();
		bin.extend_from_slice(&preview_png);
		bin.extend_from_slice(&preview_png);
		let len = preview_png.len();
		write_glb_with_json_and_bin_bytes(
			&path,
			&format!(
				r#"{{
  "asset": {{ "version": "2.0" }},
  "buffers": [{{ "byteLength": {} }}],
  "bufferViews": [
    {{ "buffer": 0, "byteOffset": 0, "byteLength": {} }},
    {{ "buffer": 0, "byteOffset": {}, "byteLength": {} }}
  ],
  "images": [
    {{ "mimeType": "image/png", "bufferView": 0 }},
    {{ "mimeType": "image/png", "bufferView": 1 }}
  ],
  "extensions": {{
    "UN_avatar": {{
      "specVersion": "0.1-preview",
      "manifest": {{ "name": "Global Samples UNAvatar" }},
      "sampleScreenshots": [
        {{ "view": "front", "width": 800, "height": 800, "image": 0 }},
        {{ "view": "side", "width": 800, "height": 800, "image": 1 }}
      ]
    }}
  }}
}}"#,
				bin.len(),
				len,
				len,
				len
			),
			&bin,
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.preview_images.len(), 2);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert_eq!(metadata.preview_images[1].view.as_deref(), Some("side"));
		assert_eq!(metadata.preview_images[0].width, Some(800));
		assert_eq!(metadata.preview_images[1].height, Some(800));
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
		assert!(metadata.preview_images[1].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_reads_global_direct_preview_images() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-global-direct-previews-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		let mut bin = Vec::new();
		bin.extend_from_slice(&preview_png);
		bin.extend_from_slice(&preview_png);
		let len = preview_png.len();
		write_glb_with_json_and_bin_bytes(
			&path,
			&format!(
				r#"{{
  "asset": {{ "version": "2.0" }},
  "buffers": [{{ "byteLength": {} }}],
  "bufferViews": [
    {{ "buffer": 0, "byteOffset": 0, "byteLength": {} }},
    {{ "buffer": 0, "byteOffset": {}, "byteLength": {} }}
  ],
  "extensions": {{
    "UN_avatar": {{
      "specVersion": "0.1-preview",
      "manifest": {{ "name": "Direct Samples UNAvatar" }},
      "previewImages": [
        {{ "view": "front", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 0 }},
        {{ "view": "back", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 1 }}
      ]
    }}
  }}
}}"#,
				bin.len(),
				len,
				len,
				len
			),
			&bin,
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.preview_images.len(), 2);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert_eq!(metadata.preview_images[1].view.as_deref(), Some("back"));
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
		assert!(metadata.preview_images[1].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_keeps_empty_base_wardrobe_preview_set() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-empty-base-preview-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		write_glb_with_json_and_bin_bytes(
			&path,
			r#"{
  "asset": { "version": "2.0" },
  "buffers": [{ "byteLength": 68 }],
  "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 68 }],
  "extensions": {
    "UN_avatar": {
      "specVersion": "0.1-preview",
      "manifest": { "name": "Empty Base Preview UNAvatar" },
      "wardrobe": {
        "baseSet": "",
        "baseName": "Base",
        "sets": [
          {
            "id": "",
            "previewImages": [
              { "view": "front", "width": 1, "height": 1, "mimeType": "image/png", "bufferView": 0 }
            ]
          }
        ]
      }
    }
  }
}"#,
			&preview_png,
		);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.wardrobe_set_count, 1);
		assert_eq!(metadata.preview_sets.len(), 1);
		assert_eq!(metadata.preview_sets[0].id, "");
		assert_eq!(metadata.preview_sets[0].name, "Base");
		assert_eq!(metadata.preview_images.len(), 1);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_labels_named_base_set_with_base_label() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-named-base-label-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		fs::write(
			&path,
			r#"{
  "asset": { "version": "2.0" },
  "images": [
    {
      "mimeType": "image/png",
      "uri": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII="
    }
  ],
  "extensions": {
    "UN_avatar": {
      "specVersion": "0.1-preview",
      "manifest": { "name": "Named Base Preview UNAvatar" },
      "wardrobe": {
        "baseSet": "base",
        "baseName": "Base Costume",
        "sets": [
          {
            "id": "base",
            "previewImages": [
              { "view": "front", "width": 1, "height": 1, "mimeType": "image/png", "image": 0 }
            ]
          }
        ]
      }
    }
  }
}"#,
		)
		.unwrap();

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.wardrobe_set_count, 1);
		assert_eq!(metadata.preview_sets.len(), 1);
		assert_eq!(metadata.preview_sets[0].id, "base");
		assert_eq!(metadata.preview_sets[0].name, "Base Costume");
		assert_eq!(metadata.preview_images.len(), 1);
	}

	#[test]
	fn read_unavatar_metadata_reads_only_json_and_preview_buffer_view_ranges() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-partial-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		let json = r#"{
  "asset": { "version": "2.0" },
  "buffers": [{ "byteLength": 1073741824 }],
  "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 68 }],
  "extensions": {
    "UN_avatar": {
      "specVersion": "0.1-preview",
      "manifest": { "name": "Partial UNAvatar" },
      "wardrobe": {
        "sets": [
          {
            "id": "base",
            "previewImages": [
              { "id": "front", "view": "front", "mimeType": "image/png", "bufferView": 0 }
            ]
          }
        ]
      }
    }
  }
}"#;
		let mut json_bytes = json.as_bytes().to_vec();
		while !json_bytes.len().is_multiple_of(4) {
			json_bytes.push(b' ');
		}
		let declared_bin_len = 1024_u32 * 1024 * 1024;
		let total_len = 12_u32 + 8 + json_bytes.len() as u32 + 8 + declared_bin_len;
		let mut file = fs::File::create(&path).unwrap();
		file.write_all(&0x46546C67u32.to_le_bytes()).unwrap();
		file.write_all(&2u32.to_le_bytes()).unwrap();
		file.write_all(&total_len.to_le_bytes()).unwrap();
		file.write_all(&(json_bytes.len() as u32).to_le_bytes()).unwrap();
		file.write_all(&0x4E4F534Au32.to_le_bytes()).unwrap();
		file.write_all(&json_bytes).unwrap();
		file.write_all(&declared_bin_len.to_le_bytes()).unwrap();
		file.write_all(&0x004E4942u32.to_le_bytes()).unwrap();
		file.write_all(&preview_png).unwrap();
		drop(file);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.name.as_deref(), Some("Partial UNAvatar"));
		assert_eq!(metadata.wardrobe_set_count, 1);
		assert_eq!(metadata.preview_images.len(), 1);
		assert_eq!(metadata.preview_sets.len(), 1);
		assert_eq!(metadata.preview_images[0].view.as_deref(), Some("front"));
		assert!(metadata.preview_images[0].data_url.starts_with("data:image/png;base64,"));
	}

	#[test]
	fn read_unavatar_metadata_skips_preview_buffer_view_past_declared_buffer_length() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unavatar-metadata-oob-preview-{}-{}.unavatar",
			std::process::id(),
			crate::current_unix_secs()
		));
		let preview_png = crate::BASE64_STANDARD
			.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=")
			.unwrap();
		let json = r#"{
  "asset": { "version": "2.0" },
  "buffers": [{ "byteLength": 16 }],
  "bufferViews": [{ "buffer": 0, "byteOffset": 32, "byteLength": 68 }],
  "extensions": {
    "UN_avatar": {
      "specVersion": "0.1-preview",
      "manifest": { "name": "Out Of Range Preview UNAvatar" },
      "wardrobe": {
        "sets": [
          {
            "id": "base",
            "previewImages": [
              { "id": "front", "view": "front", "mimeType": "image/png", "bufferView": 0 }
            ]
          }
        ]
      }
    }
  }
}"#;
		let mut json_bytes = json.as_bytes().to_vec();
		while !json_bytes.len().is_multiple_of(4) {
			json_bytes.push(b' ');
		}
		let bin_len = 32_u32 + preview_png.len() as u32;
		let total_len = 12_u32 + 8 + json_bytes.len() as u32 + 8 + bin_len;
		let mut file = fs::File::create(&path).unwrap();
		file.write_all(&0x46546C67u32.to_le_bytes()).unwrap();
		file.write_all(&2u32.to_le_bytes()).unwrap();
		file.write_all(&total_len.to_le_bytes()).unwrap();
		file.write_all(&(json_bytes.len() as u32).to_le_bytes()).unwrap();
		file.write_all(&0x4E4F534Au32.to_le_bytes()).unwrap();
		file.write_all(&json_bytes).unwrap();
		file.write_all(&bin_len.to_le_bytes()).unwrap();
		file.write_all(&0x004E4942u32.to_le_bytes()).unwrap();
		file.write_all(&[0u8; 32]).unwrap();
		file.write_all(&preview_png).unwrap();
		drop(file);

		let metadata = crate::read_unavatar_metadata(path.display().to_string(), None, None)
			.unwrap()
			.unwrap();
		let _ = fs::remove_file(&path);

		assert_eq!(metadata.name.as_deref(), Some("Out Of Range Preview UNAvatar"));
		assert_eq!(metadata.wardrobe_set_count, 1);
		assert_eq!(metadata.preview_images.len(), 0);
		assert_eq!(metadata.preview_sets.len(), 0);
	}

	#[cfg(windows)]
	#[test]
	fn generated_icon_transaction_rejects_stale_and_recovers_after_locked_manifest() {
		use std::os::windows::fs::OpenOptionsExt;
		let root = tempfile::tempdir().unwrap();
		let path = root.path().join("target.toml");
		let other = root.path().join("other.toml");
		let icons = root.path().join("icons");
		fs::write(
			&path,
			"title = 'Target'\n[profile]\nid = 'icon-target'\n[custom]\nkeep = 'extension'\n",
		)
		.unwrap();
		fs::write(&other, "title = 'Other'\n").unwrap();
		let other_bytes = fs::read(&other).unwrap();
		let source = image::RgbaImage::from_pixel(16, 16, image::Rgba([96, 180, 255, 255]));
		let mut png = Vec::new();
		image::DynamicImage::ImageRgba8(source)
			.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
			.unwrap();
		let webp = encode_profile_icon_crop_webp(
			&png,
			ProfileIconCropRequest {
				zoom: 2.0,
				offset_x: 0.2,
				offset_y: -0.1,
			},
		)
		.unwrap();
		let initial = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let _transaction = super::profile_write::lock_directory(&path).unwrap();
		let save = |setting: &AvatarSetting| {
			super::update_avatar_setting_contents_locked(&path, setting, Some(&setting.revision), |_, manifest| {
				super::store_profile_icon_in_manifest(manifest, &icons, &webp)
			})
		};
		let first = save(&initial).unwrap();
		let saved_bytes = fs::read(&path).unwrap();
		let saved = super::read_manifest_value(&path).unwrap();
		let old_icon = PathBuf::from(saved["window"]["icon_path"].as_str().unwrap());
		assert_eq!(fs::read(&old_icon).unwrap(), webp);
		assert!(image::load_from_memory(&fs::read(&old_icon).unwrap()).is_ok());
		assert!(save(&initial).err().unwrap().contains("profile_conflict"));
		assert_eq!(fs::read_dir(&icons).unwrap().count(), 1, "stale save must not publish an icon");
		assert_eq!(fs::read(&path).unwrap(), saved_bytes);
		// Allow reads but deny replacement, simulating another app holding the file.
		let deny_replace = fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
		assert!(save(&first).is_err());
		drop(deny_replace);
		assert_eq!(fs::read(&path).unwrap(), saved_bytes);
		assert_eq!(fs::read(&old_icon).unwrap(), webp);
		// Assets are immutable; a failed manifest publication can leave an orphan.
		assert_eq!(fs::read_dir(&icons).unwrap().count(), 2);
		let retry = save(&first).unwrap();
		assert_eq!(retry.revision, super::profile_write::revision(&fs::read(&path).unwrap()));
		let current = super::read_manifest_value(&path).unwrap();
		assert_ne!(current["window"]["icon_path"], saved["window"]["icon_path"]);
		assert_eq!(current["custom"]["keep"].as_str(), Some("extension"));
		assert_eq!(fs::read(&other).unwrap(), other_bytes);
		assert_eq!(fs::read(&old_icon).unwrap(), webp);
	}

	#[test]
	fn legacy_path_save_preserves_empty_values_and_rejects_stale_revision() {
		let root = tempfile::tempdir().unwrap();
		let path = root.path().join("target.toml");
		fs::write(&path, "title = 'Target'\n[profile]\nid = 'legacy-target'\n[window]\nwidth = 640\n").unwrap();
		let initial = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let _guard = super::profile_write::lock_directory(&path).unwrap();
		let save = |setting: &AvatarSetting, field: &str, value: &str| {
			super::update_avatar_setting_contents_locked(&path, setting, Some(&setting.revision), |_, manifest| {
				super::apply_legacy_avatar_setting_path(manifest, &path, field, value)
			})
		};
		let icon = save(&initial, "icon_path", "").unwrap();
		let manifest = super::read_manifest_value(&path).unwrap();
		assert_eq!(manifest["window"]["icon_path"].as_str(), Some(""));
		assert_eq!(manifest["window"]["width"].as_integer(), Some(640));
		let bytes = fs::read(&path).unwrap();
		assert!(
			save(&initial, "avatar_path", "stale.vrm")
				.err()
				.unwrap()
				.contains("profile_conflict")
		);
		assert!(save(&icon, "unsupported", "x").is_err());
		assert_eq!(fs::read(&path).unwrap(), bytes);
		let avatar = save(&icon, "avatar_path", "avatar.vrm").unwrap();
		assert_ne!(avatar.revision, icon.revision);
		assert_eq!(
			PathBuf::from(super::read_manifest_value(&path).unwrap()["avatar_path"].as_str().unwrap()),
			repo_root().join("avatar.vrm")
		);
		fs::write(root.path().join("local.vrm"), b"fixture").unwrap();
		save(&avatar, "avatar_path", "local.vrm").unwrap();
		assert_eq!(
			PathBuf::from(super::read_manifest_value(&path).unwrap()["avatar_path"].as_str().unwrap()),
			root.path().join("local.vrm")
		);
	}

	#[test]
	fn initial_profile_copy_serializes_and_preserves_existing_user_content() {
		let root = tempfile::tempdir().unwrap();
		let templates = root.path().join("templates");
		let users = root.path().join("users");
		fs::create_dir_all(&templates).unwrap();
		fs::write(templates.join("first.toml"), b"title = 'First'\n").unwrap();
		fs::write(templates.join("second.toml"), b"title = 'Second'\n").unwrap();
		fs::write(templates.join("notes.txt"), b"not a profile").unwrap();
		let workers: Vec<_> = (0..2)
			.map(|_| {
				let templates = templates.clone();
				let users = users.clone();
				std::thread::spawn(move || super::seed_user_profiles_from(&templates, &users).unwrap())
			})
			.collect();
		let copied: usize = workers.into_iter().map(|worker| worker.join().unwrap()).sum();
		assert_eq!(copied, 2);
		assert_eq!(fs::read(users.join("first.toml")).unwrap(), b"title = 'First'\n");
		assert!(!users.join("notes.txt").exists());
		fs::write(users.join("first.toml"), b"title = 'User edited'\n").unwrap();
		fs::write(templates.join("third.toml"), b"title = 'Later template'\n").unwrap();
		assert_eq!(super::seed_user_profiles_from(&templates, &users).unwrap(), 0);
		assert_eq!(fs::read(users.join("first.toml")).unwrap(), b"title = 'User edited'\n");
		assert!(!users.join("third.toml").exists());
		assert_eq!(fs::read(templates.join("first.toml")).unwrap(), b"title = 'First'\n");
	}

	#[test]
	fn initial_profile_copy_failure_keeps_templates_and_avoids_partial_destination() {
		let root = tempfile::tempdir().unwrap();
		let templates = root.path().join("templates");
		fs::create_dir_all(&templates).unwrap();
		fs::write(templates.join("valid.toml"), b"title = 'Valid'\n").unwrap();
		fs::create_dir(templates.join("unreadable.toml")).unwrap();
		let blocked = root.path().join("blocked");
		fs::write(&blocked, b"existing file").unwrap();
		assert!(super::seed_user_profiles_from(&templates, &blocked).is_err());
		assert_eq!(fs::read(&blocked).unwrap(), b"existing file");
		let users = root.path().join("users");
		assert_eq!(super::seed_user_profiles_from(&templates, &users).unwrap(), 1);
		assert!(!users.join("unreadable.toml").exists());
		assert_eq!(fs::read(users.join("valid.toml")).unwrap(), b"title = 'Valid'\n");
		assert_eq!(fs::read(templates.join("valid.toml")).unwrap(), b"title = 'Valid'\n");
	}

	#[test]
	fn lazy_seed_copy_rejects_stale_revision_and_foreign_filename_without_publication() {
		let root = tempfile::tempdir().unwrap();
		let source = root.path().join("source");
		let users = root.path().join("users");
		fs::create_dir_all(&source).unwrap();
		let path = source.join("same.toml");
		let original = b"title = 'Seed'\n[profile]\nid = 'seed-a'\n";
		fs::write(&path, original).unwrap();
		let setting = read_avatar_setting(&path, ProfileStorage::Seed).unwrap();
		let _guard = super::profile_write::lock_store(&users).unwrap();
		fs::write(&path, b"title = 'Changed seed'\n[profile]\nid = 'seed-a'\n").unwrap();
		assert!(
			super::editable_avatar_setting_path_in(&setting, &users, Some(&setting.revision))
				.unwrap_err()
				.contains("profile_conflict")
		);
		assert!(!users.join("same.toml").exists());
		fs::write(&path, original).unwrap();
		let foreign = b"title = 'Other user profile'\n[profile]\nid = 'user-b'\n";
		fs::write(users.join("same.toml"), foreign).unwrap();
		assert!(
			super::editable_avatar_setting_path_in(&setting, &users, Some(&setting.revision))
				.unwrap_err()
				.contains("another profile")
		);
		assert_eq!(fs::read(users.join("same.toml")).unwrap(), foreign);
		let fresh_users = root.path().join("fresh-users");
		let _fresh_guard = super::profile_write::lock_store(&fresh_users).unwrap();
		let copied = super::editable_avatar_setting_path_in(&setting, &fresh_users, Some(&setting.revision)).unwrap();
		assert_eq!(fs::read(&copied).unwrap(), original);
		assert_eq!(fs::read(&path).unwrap(), original);
		assert_eq!(
			super::editable_avatar_setting_path_in(&setting, &fresh_users, Some(&setting.revision)).unwrap(),
			copied
		);
	}

	#[test]
	fn profile_icon_crop_encoder_outputs_square_webp() {
		let source = image::RgbaImage::from_pixel(320, 180, image::Rgba([96, 180, 255, 255]));
		let mut png = Vec::new();
		image::DynamicImage::ImageRgba8(source)
			.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
			.unwrap();
		let webp = encode_profile_icon_crop_webp(
			&png,
			ProfileIconCropRequest {
				zoom: 1.8,
				offset_x: 0.25,
				offset_y: -0.25,
			},
		)
		.unwrap();
		assert!(webp.starts_with(b"RIFF"));
		assert_eq!(&webp[8..12], b"WEBP");
		let decoded = image::load_from_memory(&webp).unwrap();
		assert_eq!(decoded.width(), PROFILE_ICON_THUMBNAIL_MAX_DIMENSION);
		assert_eq!(decoded.height(), PROFILE_ICON_THUMBNAIL_MAX_DIMENSION);
	}

	#[test]
	fn profile_icon_crop_encoder_reaches_landscape_edges() {
		let mut source = image::RgbaImage::new(320, 180);
		for (x, _, pixel) in source.enumerate_pixels_mut() {
			*pixel = if x < 160 {
				image::Rgba([240, 32, 24, 255])
			} else {
				image::Rgba([24, 48, 240, 255])
			};
		}
		let mut png = Vec::new();
		image::DynamicImage::ImageRgba8(source)
			.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
			.unwrap();
		let left = encode_profile_icon_crop_webp(
			&png,
			ProfileIconCropRequest {
				zoom: 1.0,
				offset_x: -1.0,
				offset_y: 0.0,
			},
		)
		.unwrap();
		let right = encode_profile_icon_crop_webp(
			&png,
			ProfileIconCropRequest {
				zoom: 1.0,
				offset_x: 1.0,
				offset_y: 0.0,
			},
		)
		.unwrap();
		let left = image::load_from_memory(&left).unwrap().to_rgba8();
		let right = image::load_from_memory(&right).unwrap().to_rgba8();
		let left_red: u64 = left.pixels().map(|pixel| pixel[0] as u64).sum();
		let left_blue: u64 = left.pixels().map(|pixel| pixel[2] as u64).sum();
		let right_red: u64 = right.pixels().map(|pixel| pixel[0] as u64).sum();
		let right_blue: u64 = right.pixels().map(|pixel| pixel[2] as u64).sum();
		assert!(left_red > left_blue, "left crop should favor the red side");
		assert!(right_blue > right_red, "right crop should favor the blue side");
	}

	#[test]
	fn profile_icon_crop_encoder_reaches_portrait_edges() {
		let mut source = image::RgbaImage::new(180, 320);
		for (_, y, pixel) in source.enumerate_pixels_mut() {
			*pixel = if y < 160 {
				image::Rgba([32, 220, 80, 255])
			} else {
				image::Rgba([220, 48, 210, 255])
			};
		}
		let mut png = Vec::new();
		image::DynamicImage::ImageRgba8(source)
			.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
			.unwrap();
		let top = encode_profile_icon_crop_webp(
			&png,
			ProfileIconCropRequest {
				zoom: 1.0,
				offset_x: 0.0,
				offset_y: -1.0,
			},
		)
		.unwrap();
		let bottom = encode_profile_icon_crop_webp(
			&png,
			ProfileIconCropRequest {
				zoom: 1.0,
				offset_x: 0.0,
				offset_y: 1.0,
			},
		)
		.unwrap();
		let top = image::load_from_memory(&top).unwrap().to_rgba8();
		let bottom = image::load_from_memory(&bottom).unwrap().to_rgba8();
		let top_green: u64 = top.pixels().map(|pixel| pixel[1] as u64).sum();
		let top_blue: u64 = top.pixels().map(|pixel| pixel[2] as u64).sum();
		let bottom_green: u64 = bottom.pixels().map(|pixel| pixel[1] as u64).sum();
		let bottom_blue: u64 = bottom.pixels().map(|pixel| pixel[2] as u64).sum();
		assert!(top_green > top_blue, "top crop should favor the green side");
		assert!(bottom_blue > bottom_green, "bottom crop should favor the magenta side");
	}

	#[test]
	fn profile_icon_thumbnail_cache_encodes_resized_webp() {
		let source = image::RgbaImage::from_pixel(512, 384, image::Rgba([255, 128, 96, 220]));
		let mut png = Vec::new();
		image::DynamicImage::ImageRgba8(source)
			.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
			.unwrap();
		let webp = encode_profile_icon_thumbnail_webp(&png).unwrap();
		assert!(webp.starts_with(b"RIFF"));
		assert_eq!(&webp[8..12], b"WEBP");
		let decoded = image::load_from_memory(&webp).unwrap();
		assert!(decoded.width() <= PROFILE_ICON_THUMBNAIL_MAX_DIMENSION);
		assert!(decoded.height() <= PROFILE_ICON_THUMBNAIL_MAX_DIMENSION);
	}

	#[test]
	fn shortcut_icon_encoder_outputs_ico() {
		let source = image::RgbaImage::from_pixel(128, 128, image::Rgba([96, 180, 255, 255]));
		let mut png = Vec::new();
		image::DynamicImage::ImageRgba8(source)
			.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
			.unwrap();
		let ico = crate::encode_shortcut_ico(&png).unwrap();
		assert_eq!(&ico[0..4], &[0, 0, 1, 0]);
		assert!(ico.len() > png.len() / 2);
	}

	#[test]
	fn thumbnail_protocol_accepts_only_cache_file_names() {
		assert_eq!(
			thumbnail_protocol_file_name("/new-avatar-avatar-thumbnail.webp").as_deref(),
			Some("new-avatar-avatar-thumbnail.webp")
		);
		assert_eq!(
			thumbnail_protocol_file_name("/model%201-avatar-thumbnail.webp").as_deref(),
			Some("model 1-avatar-thumbnail.webp")
		);
		assert_eq!(percent_decode_utf8("model%201.webp").as_deref(), Some("model 1.webp"));
		assert!(thumbnail_protocol_file_name("/../secret.webp").is_none());
		assert!(thumbnail_protocol_file_name("/nested%2Fsecret.webp").is_none());
		assert!(thumbnail_protocol_file_name("/icon.png").is_none());
	}

	#[test]
	fn parses_midi_note_on_for_binding_capture() {
		assert_eq!(midi_note_on_event(&[0x90, 60, 127]), Some((1, 60)));
		assert_eq!(midi_note_on_event(&[0x9F, 64, 1]), Some((16, 64)));
		assert_eq!(midi_note_on_event(&[0x90, 60, 0]), None);
		assert_eq!(midi_note_on_event(&[0x80, 60, 64]), None);
		assert_eq!(midi_note_on_event(&[0xB0, 1, 127]), None);
		assert_eq!(midi_note_on_event(&[0x90, 60]), None);
	}

	#[test]
	fn perfect_sync_detection_uses_arkit_52_names() {
		let names = [
			"browdownleft",
			"browdownright",
			"browinnerup",
			"browouterupleft",
			"browouterupright",
			"cheekpuff",
			"cheeksquintleft",
			"cheeksquintright",
			"eyeblinkleft",
			"eyeblinkright",
			"eyelookdownleft",
			"eyelookdownright",
			"eyelookinleft",
			"eyelookinright",
			"eyelookoutleft",
			"eyelookoutright",
			"eyelookupleft",
			"eyelookupright",
			"eyesquintleft",
			"eyesquintright",
			"eyewideleft",
			"eyewideright",
			"jawforward",
			"jawleft",
			"jawopen",
			"jawright",
			"mouthclose",
			"mouthdimpleleft",
			"mouthdimpleright",
			"mouthfrownleft",
			"mouthfrownright",
			"mouthfunnel",
			"mouthleft",
			"mouthlowerdownleft",
			"mouthlowerdownright",
			"mouthpressleft",
			"mouthpressright",
			"mouthpucker",
			"mouthright",
			"mouthrolllower",
			"mouthrollupper",
			"mouthshruglower",
			"mouthshrugupper",
			"mouthsmileleft",
			"mouthsmileright",
			"mouthstretchleft",
			"mouthstretchright",
			"mouthupperupleft",
			"mouthupperupright",
			"nosesneerleft",
			"nosesneerright",
			"tongueout",
		]
		.into_iter()
		.map(str::to_string)
		.collect();
		assert_eq!(perfect_sync_hit_count(&names), 52);
	}

	#[test]
	fn runtime_status_stream_updates_cache() {
		use un_link_session::Wait as _;
		let key = format!(
			"un-avatar/test/runtime-status/{}",
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		);
		let (cache, stop) = spawn_runtime_status_stream(key.clone(), 1, String::new());
		let session = super::runtime_control_session().unwrap();
		let started = Instant::now();
		loop {
			let _ = session.put(
				format!("{key}/status"),
				r#"{"connected":true,"protocol":"zenoh-json-v1","control_capabilities":["shutdown"],"uptime_secs":9,"fps":60.0,"cpu_ms":1.0,"gpu_ms":2.0,"ram_mb":null,"surface_width":640,"surface_height":360,"aa":"msaa","texture_resolution_limit":"off","texture_compression":"source","processed_texture_cache":true,"texture_summary":{"image_count":1,"uploaded_mip_bytes":512},"spout_available":true,"spout_enabled":false,"spout_name":null,"spout_width":null,"spout_height":null,"dynamics_response_categories":[{"category":"hair","group_count":2,"joint_count":5,"xpbd_group_count":1,"average_rest_response":0.2,"min_rest_response":0.1,"max_rest_response":0.3,"average_pull":0.2,"average_stiffness":0.3,"average_shape_preservation":0.25,"min_shape_preservation":0.12,"max_shape_preservation":0.31,"average_bounce_response":0.4,"min_bounce_response":0.2,"max_bounce_response":0.5,"average_spring":0.4,"average_drag_force":0.5,"average_damping_half_life_ms":140.0,"average_parent_motion_follow":0.6,"min_parent_motion_follow":0.4,"max_parent_motion_follow":0.7,"average_orientation_follow":0.15,"average_xpbd_compliance":0.01}],"dynamics_response_groups":[{"source_id":"physbone:hair","category":"hair","joint_count":5,"solver":"xpbd","average_rest_response":0.2,"min_rest_response":0.1,"max_rest_response":0.3,"average_pull":0.2,"average_stiffness":0.3,"average_shape_preservation":0.25,"min_shape_preservation":0.12,"max_shape_preservation":0.31,"average_bounce_response":0.4,"min_bounce_response":0.2,"max_bounce_response":0.5,"average_spring":0.4,"average_drag_force":0.5,"average_damping_half_life_ms":140.0,"average_parent_motion_follow":0.6,"min_parent_motion_follow":0.4,"max_parent_motion_follow":0.7,"average_orientation_follow":0.15,"xpbd_compliance":0.01}],"note":null}"#,
			).wait();
			if let Some(telemetry) = cache.lock().unwrap().telemetry.clone() {
				stop.store(true, Ordering::Release);
				assert_eq!(telemetry.uptime_secs, 9);
				assert_eq!(telemetry.surface_width, Some(640));
				assert_eq!(telemetry.protocol.as_deref(), Some("zenoh-json-v1"));
				assert_eq!(telemetry.aa.as_deref(), Some("msaa"));
				assert_eq!(
					telemetry.texture_summary.as_ref().map(|summary| summary.uploaded_mip_bytes),
					Some(512)
				);
				assert_eq!(telemetry.dynamics_response_categories.len(), 1);
				assert_eq!(
					telemetry.dynamics_response_categories[0]
						.get("category")
						.and_then(serde_json::Value::as_str),
					Some("hair")
				);
				assert_eq!(
					telemetry.dynamics_response_categories[0]
						.get("average_rest_response")
						.and_then(serde_json::Value::as_f64),
					Some(0.2)
				);
				assert_eq!(
					telemetry.dynamics_response_categories[0]
						.get("min_rest_response")
						.and_then(serde_json::Value::as_f64),
					Some(0.1)
				);
				assert_eq!(
					telemetry.dynamics_response_categories[0]
						.get("average_damping_half_life_ms")
						.and_then(serde_json::Value::as_f64),
					Some(140.0)
				);
				assert_eq!(telemetry.dynamics_response_groups.len(), 1);
				assert_eq!(
					telemetry.dynamics_response_groups[0]
						.get("source_id")
						.and_then(serde_json::Value::as_str),
					Some("physbone:hair")
				);
				assert_eq!(
					telemetry.dynamics_response_groups[0]
						.get("average_bounce_response")
						.and_then(serde_json::Value::as_f64),
					Some(0.4)
				);
				assert_eq!(
					telemetry.dynamics_response_groups[0]
						.get("max_bounce_response")
						.and_then(serde_json::Value::as_f64),
					Some(0.5)
				);
				assert_eq!(
					telemetry.dynamics_response_groups[0]
						.get("average_damping_half_life_ms")
						.and_then(serde_json::Value::as_f64),
					Some(140.0)
				);
				return;
			}
			if started.elapsed() >= Duration::from_secs(10) {
				stop.store(true, Ordering::Release);
				let last_error = cache.lock().ok().and_then(|cache| cache.last_error.clone());
				panic!("runtime status stream cache was not updated: {last_error:?}");
			}
			thread::sleep(Duration::from_millis(20));
		}
	}

	#[test]
	fn seed_profile_reports_seed_storage() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		assert_eq!(setting.id, "main-avatar");
		assert_eq!(setting.storage, ProfileStorage::Seed);
		assert_eq!(setting.icon_path.as_deref(), None);
		assert!(!setting.allow_multiple_renderers);
		assert_eq!(setting.aa, "off");
		assert_eq!(setting.texture_resolution_limit, "off");
		assert_eq!(setting.texture_compression, "source");
		assert_eq!(setting.mipmap_filter, "mitchell");
		assert_eq!(setting.render_backend, "dx12");
		assert_eq!(setting.block_compression_encoder, "gpu");
		assert_eq!(setting.block_compression_cpu_threads, 4);
		assert!(setting.processed_texture_cache);
		assert_eq!(setting.audio_link_source, "none");
		assert_eq!(setting.audio_link_input_device_id, None);
		assert_eq!(setting.audio_link_input_device_name_hint, None);
		assert!(setting.transparent);
		assert!(!setting.input_passthrough);
	}

	#[test]
	fn static_svelte_i18n_keys_exist_in_all_locales() {
		let mut keys = BTreeSet::new();
		collect_static_i18n_keys_from_source_dir(&repo_root().join("apps").join("un-avatar-supervisor").join("src"), &mut keys);
		assert!(!keys.is_empty(), "expected to find static svelte i18n keys");

		for locale in crate::i18n::UN_I18N_STORE.available_locales() {
			let messages = crate::i18n::UN_I18N_STORE
				.messages_for_locale(&locale)
				.unwrap_or_else(|| panic!("locale {locale} should be loaded"));
			let missing = keys
				.iter()
				.filter(|key| !messages.contains_key(key.as_str()))
				.cloned()
				.collect::<Vec<_>>();
			assert!(missing.is_empty(), "missing static i18n keys in {locale}: {missing:?}");
		}
	}

	#[test]
	fn static_spout_only_i18n_uses_hide_wording() {
		for locale in crate::i18n::UN_I18N_STORE.available_locales() {
			let messages = crate::i18n::UN_I18N_STORE
				.messages_for_locale(&locale)
				.unwrap_or_else(|| panic!("locale {locale} should be loaded"));
			for key in [
				"profiles.editor.output_mode_spout_only",
				"profiles.summary.output_spout_only",
				"renderers.controls.spout_only",
			] {
				let message = messages.get(key).unwrap_or_else(|| panic!("{locale} should define {key}"));
				assert!(
					message.contains("HIDE"),
					"{locale}:{key} should identify Spout2 Only as HIDE: {message}"
				);
				assert!(
					!message.to_ascii_lowercase().contains("minimized") && !message.contains("最小化"),
					"{locale}:{key} must use HIDE wording for the Spout2-only output mode: {message}"
				);
			}
		}
	}

	#[test]
	fn supervisor_permission_allows_avatar_file_review_flow() {
		let permissions = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src-tauri")
				.join("permissions")
				.join("supervisor-invoke.toml"),
		)
		.expect("supervisor invoke permission should be readable");
		for command in [
			"pick_file_path",
			"read_vrm_metadata",
			"read_unavatar_metadata",
			"read_unavatar_wardrobe_options",
			"read_unavatar_animator_action_page",
			"save_avatar_thumbnail_icon",
			"save_profile_icon_from_data_url",
			"update_avatar_setting_value",
		] {
			assert!(
				permissions.contains(&format!("\"{command}\"")),
				"supervisor permission must allow {command} for avatar file selection/review"
			);
		}
	}

	#[test]
	fn supervisor_permission_allows_profile_operation_workflow() {
		let permissions = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src-tauri")
				.join("permissions")
				.join("supervisor-invoke.toml"),
		)
		.expect("supervisor invoke permission should be readable");
		for command in [
			"prewarm_renderer_scene_cache",
			"create_renderer_desktop_shortcut",
			"create_taskbar_launcher_shortcuts",
			"set_taskbar_profile_pinned",
			"clear_taskbar_profile_pins",
			"launch_renderer",
			"activate_renderer_window",
			"capture_renderer_screenshot",
			"activate_renderer_runtime_action",
			"set_renderer_runtime_parameter",
			"set_renderer_dynamics",
		] {
			assert!(
				permissions.contains(&format!("\"{command}\"")),
				"supervisor permission must allow {command} for profile operation workflow"
			);
		}
	}

	#[test]
	fn supervisor_permission_allows_all_registered_invoke_commands() {
		let lib_rs = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src-tauri")
				.join("src")
				.join("lib.rs"),
		)
		.expect("lib.rs should be readable");
		let permissions = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src-tauri")
				.join("permissions")
				.join("supervisor-invoke.toml"),
		)
		.expect("supervisor invoke permission should be readable");
		let handler_start = lib_rs
			.find(".invoke_handler(tauri::generate_handler![")
			.expect("invoke handler should be registered");
		let handler_rest = &lib_rs[handler_start..];
		let handler_end = handler_rest.find("])").expect("invoke handler list should be closed");
		let registered = handler_rest[..handler_end]
			.lines()
			.skip(1)
			.filter_map(|line| {
				let command = line.trim().trim_end_matches(',').trim();
				if command.is_empty() || command.starts_with("//") {
					return None;
				}
				Some(command.rsplit("::").next().unwrap_or(command).to_string())
			})
			.collect::<BTreeSet<_>>();
		assert!(!registered.is_empty(), "expected registered invoke commands");

		let allowed = permissions
			.lines()
			.filter_map(|line| {
				let line = line.trim();
				if !line.starts_with('"') {
					return None;
				}
				let end = line[1..].find('"')?;
				Some(line[1..=end].to_string())
			})
			.collect::<BTreeSet<_>>();
		let missing = registered.difference(&allowed).cloned().collect::<Vec<_>>();
		assert!(
			missing.is_empty(),
			"supervisor-invoke permission must allow every registered invoke command: {missing:?}"
		);
	}

	#[test]
	fn dev_ipc_mock_covers_literal_frontend_invokes() {
		let supervisor_src = repo_root().join("apps").join("un-avatar-supervisor").join("src");
		let mut literal_invokes = BTreeSet::new();
		collect_literal_frontend_invokes_from_source_dir(&supervisor_src, &mut literal_invokes);
		assert!(!literal_invokes.is_empty(), "expected literal frontend invoke commands");

		let dev_ipc_mock = fs::read_to_string(supervisor_src.join("dev-ipc-mock.ts")).expect("dev-ipc-mock.ts should be readable");
		assert!(
			dev_ipc_mock.contains("unsupported command"),
			"dev IPC mock should keep an explicit unsupported-command failure path"
		);
		let mock_cases = collect_dev_ipc_mock_cases_from_text(&dev_ipc_mock);
		let missing = literal_invokes.difference(&mock_cases).cloned().collect::<Vec<_>>();
		assert!(
			missing.is_empty(),
			"dev IPC mock must cover every literal frontend invoke command: {missing:?}"
		);
	}

	#[test]
	fn static_renderer_output_buttons_keep_spout_window_ordering() {
		let source = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("RendererOutputActionButtons.svelte"),
		)
		.expect("RendererOutputActionButtons.svelte should be readable");
		let window_preview = source
			.split("async function setWindowPreview")
			.nth(1)
			.and_then(|rest| rest.split("async function setSpoutPreview").next())
			.expect("setWindowPreview function should exist");
		let spout_only = source
			.split("async function setSpoutOnly")
			.nth(1)
			.and_then(|rest| rest.split("</script>").next())
			.expect("setSpoutOnly function should exist");

		let window_restore = window_preview
			.find(r#"onSetWindow({ minimized: false }, "window preview")"#)
			.expect("Window Preview should restore preview window");
		let spout_disable = window_preview
			.find(r#"onSetSpoutOutput(false, null, "window preview")"#)
			.expect("Window Preview should disable Spout2");
		assert!(
			window_restore < spout_disable,
			"Window Preview must restore the preview before disabling Spout2"
		);

		let spout_enable = spout_only
			.find(r#"onSetSpoutOutput(true, null, "spout2 only")"#)
			.expect("Spout2 Only should enable Spout2");
		let window_minimize = spout_only
			.find(r#"onSetWindow({ minimized: true }, "spout2 only")"#)
			.expect("Spout2 Only should hide the preview window");
		assert!(
			spout_enable < window_minimize,
			"Spout2 Only must enable Spout2 before hiding the preview window"
		);
	}

	#[test]
	fn static_renderer_wardrobe_menu_resolves_base_active_state() {
		let source = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("RendererWardrobeMenuControls.svelte"),
		)
		.expect("RendererWardrobeMenuControls.svelte should be readable");
		assert!(
			source.contains("function wardrobeSetActive") && source.contains("runtimeStatus?.base_wardrobe_set?.trim()"),
			"Supervisor wardrobe menu should resolve the explicit base set id when deciding the active Base candidate"
		);
		assert!(
			source.contains(r#"setId === "" && baseSet !== "" && activeSet === baseSet"#),
			"Supervisor wardrobe menu Base candidate should be active when runtime active set resolves to the base set id"
		);
		assert!(
			source.contains("class:active={wardrobeSetActive(candidate)}"),
			"Supervisor wardrobe menu buttons should use the base-aware active-state helper"
		);
	}

	#[test]
	fn static_renderer_animator_actions_keep_wardrobe_and_parameter_boundaries() {
		let filter_source = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("rendererAnimator.ts"),
		)
		.expect("rendererAnimator.ts should be readable");
		assert!(
			filter_source.contains("candidate.wardrobe_set_ids?.length") && filter_source.contains("candidate.effect_count <= 0"),
			"Supervisor UNAnimator visibility must exclude wardrobe candidates and metadata-only candidates with no runtime effect"
		);
		assert!(
			filter_source.contains("Face_Tracking") && filter_source.contains("VRCFT") && filter_source.contains("candidate.menu_label"),
			"Supervisor UNAnimator visibility must keep VRCFT / tracking metadata out of the user action surface"
		);

		let source = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("RendererAnimatorActions.svelte"),
		)
		.expect("RendererAnimatorActions.svelte should be readable");
		assert!(
			source.contains("animatorCandidateVisible"),
			"UNAnimator actions should use the normalized candidate visibility filter"
		);
		assert!(
			source.contains("animatorFallbackActionVisible"),
			"UNAnimator fallback should use the normalized non-wardrobe action filter"
		);
		assert!(
			source.contains("candidateActive(candidate)")
				&& source.contains("animatorInactiveParameterValue(candidate.parameter_value")
				&& source.contains("onSetRuntimeParameter(rendererId, candidate.parameter_name, value"),
			"UNAnimator candidate activation should toggle active parameter actions through the parameter control path"
		);
		assert!(
			source.contains("action.current_condition_state === \"active\"")
				&& source.contains("animatorInactiveParameterValue(action.parameter_value")
				&& source.contains("onSetRuntimeParameter(rendererId, action.parameter_name, value"),
			"UNAnimator fallback parameter actions should also toggle active actions through the parameter control path"
		);
		assert!(
			!source.contains("MAX_RENDERED_ANIMATOR_ACTIONS")
				&& !source.contains("visibleCandidates")
				&& !source.contains("visibleFallbackActions")
				&& !source.contains("hidden_action_count"),
			"Renderer UNAnimator actions are a primary operation surface and must not hide filtered runtime actions behind an app-side fixed cap"
		);
	}

	#[test]
	fn static_wardrobe_transition_profile_updates_are_live_runtime_settings() {
		let app_svelte = fs::read_to_string(repo_root().join("apps").join("un-avatar-supervisor").join("src").join("App.svelte"))
			.expect("App.svelte should be readable");
		let field_rules = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("profileFieldRules.ts"),
		)
		.expect("profileFieldRules.ts should be readable");
		let profile_output = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("ProfileOutputSection.svelte"),
		)
		.expect("ProfileOutputSection.svelte should be readable");
		let backend = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src-tauri")
				.join("src")
				.join("lib.rs"),
		)
		.expect("supervisor lib.rs should be readable");

		assert!(
			field_rules.contains(r#"field.startsWith("wardrobe.transition.")"#)
				&& field_rules.contains(r#"field === "wardrobe.bindings""#)
				&& field_rules.contains(r#"field.startsWith("animator.")"#)
				&& field_rules.contains(r#"field.startsWith("output.spout2.")"#)
				&& field_rules.contains(r#"field.startsWith(DYNAMICS_OVERRIDE_FIELD_PREFIX)"#)
				&& field_rules.contains(r#"field.startsWith(DYNAMICS_BONE_COLLIDER_FIELD_PREFIX)"#)
				&& field_rules.contains("canApplyWithoutRestart"),
			"wardrobe transition, wardrobe bindings, UNAnimator, Spout2 output, and UNPhysics fields should be classified as live-applicable profile settings"
		);
		let launch_time_rules = field_rules
			.split("export function isLaunchTimeRendererField")
			.nth(1)
			.and_then(|rest| rest.split("export function isRuntimeWindowField").next())
			.expect("isLaunchTimeRendererField should be present");
		assert!(
			!launch_time_rules.contains(r#"field.startsWith("output.")"#),
			"Spout2 output settings are runtime-applicable and must not be classified as generic launch-time output settings"
		);
		assert!(
			app_svelte.contains("applyRuntimeProfileUpdates"),
			"profile updates should route through the runtime apply path"
		);
		let output_nav_item = app_svelte
			.split(r#"id: "output","#)
			.nth(1)
			.and_then(|rest| rest.split("},").next())
			.expect("profile output nav item should exist");
		assert!(
			output_nav_item.contains(r#"scopeKey: "profiles.editor.runtime""#),
			"profile section navigation should mark Output as runtime-applicable"
		);
		assert!(
			profile_output.contains(r#"profiles.editor.runtime"#) && !profile_output.contains(r#"profiles.editor.launch_time"#),
			"profile output settings should be presented as runtime-applicable after Spout2/window live apply support"
		);
		assert!(
			backend.contains(r#""wardrobe.transition.""#)
				&& backend.contains("apply_wardrobe_transition_to_matching_renderers")
				&& backend.contains(r#""wardrobe.bindings""#)
				&& backend.contains("apply_input_bindings_to_matching_renderers")
				&& backend.contains(r#""animator.""#)
				&& backend.contains("apply_animator_profile_to_matching_renderers")
				&& backend.contains(r#""output.spout2.""#)
				&& backend.contains("apply_spout_output_to_matching_renderers")
				&& backend.contains(r#""physics.dynamics.""#)
				&& backend.contains("apply_dynamics_to_matching_renderers")
				&& backend.contains("SetWardrobeTransition"),
			"saved live profile edits must be sent to matching running renderers instead of requiring restart"
		);
	}

	#[test]
	fn static_profile_setting_edits_are_coalesced_for_high_frequency_controls() {
		let supervisor_src = repo_root().join("apps").join("un-avatar-supervisor").join("src");
		let app_svelte = fs::read_to_string(supervisor_src.join("App.svelte")).expect("App.svelte should be readable");
		let range_field = fs::read_to_string(supervisor_src.join("lib").join("RangeNumberField.svelte"))
			.expect("RangeNumberField.svelte should be readable");

		assert!(
			app_svelte.contains("const profileSettingUpdateCoalesceMs = 80")
				&& app_svelte.contains("type PendingProfileSettingUpdate")
				&& app_svelte.contains("pendingProfileSettingUpdates")
				&& app_svelte.contains("scheduleCoalescedProfileSettingUpdate")
				&& app_svelte.contains("flushCoalescedProfileSettingUpdate"),
			"high-frequency profile setting edits should be coalesced before supervisor IPC"
		);
		assert!(
			app_svelte.contains("isCoalescibleProfileSettingValue(value)")
				&& app_svelte.contains("scheduleCoalescedProfileSettingUpdate(targetSetting, field, value)")
				&& app_svelte.contains("replaceAvatarSetting(setting, selectedSettingId === pending.settingId)"),
			"numeric/vector edits should use last-write-wins without stealing profile selection after delayed flush"
		);
		assert!(
			range_field.contains("const inputCoalesceMs = 80")
				&& range_field.contains("queueRangeInput")
				&& range_field.contains("flushRangeInput")
				&& range_field.contains("oninput={(event) => queueRangeInput(finiteNumberFromInput(event))}")
				&& range_field.contains("onchange={(event) => flushRangeInput(finiteNumberFromInput(event))}"),
			"range sliders should debounce drag input and flush the final value on change"
		);
	}

	#[test]
	fn static_supervisor_startup_is_separate_from_runtime_polling() {
		let app_svelte = fs::read_to_string(repo_root().join("apps").join("un-avatar-supervisor").join("src").join("App.svelte"))
			.expect("App.svelte should be readable");
		let mut startup_hooks = app_svelte
			.split("onMount(() => {")
			.skip(1)
			.map(|rest| rest.split("\n\t});").next().unwrap())
			.filter(|hook| hook.contains("await loadBackendAppSettings();") || hook.contains("await refreshAll();"));
		let startup = startup_hooks.next().expect("Supervisor startup onMount should exist");
		assert!(startup_hooks.next().is_none(), "only one startup hook should load initial data");
		let (_, after_settings) = startup
			.split_once("await loadBackendAppSettings();")
			.expect("load settings at startup");
		assert!(after_settings.contains("await refreshAll();"), "refresh after loading settings");

		let polling = app_svelte
			.split("let timer: number | null = null;")
			.nth(1)
			.and_then(|rest| rest.split("\n\t$effect(() => {").next())
			.expect("Supervisor runtime polling effect should exist");
		assert!(polling.contains("scheduleRuntimeRefresh"));
		assert!(
			!polling.contains("refreshAll()") && !polling.contains("loadBackendAppSettings()"),
			"reactive runtime polling must not repeat Supervisor startup initialization"
		);
	}

	#[test]
	fn static_unavatar_review_workflow_keeps_selected_wardrobe_and_icon_save_order() {
		let app_svelte = fs::read_to_string(repo_root().join("apps").join("un-avatar-supervisor").join("src").join("App.svelte"))
			.expect("App.svelte should be readable");
		let read_metadata = app_svelte
			.split("async function readUnavatarMetadataForPath")
			.nth(1)
			.and_then(|rest| rest.split("function firstUnavatarPreviewDataUrl").next())
			.expect("readUnavatarMetadataForPath function should exist");
		assert!(
			read_metadata.contains(r#"wardrobeSet: setting.wardrobe_set"#),
			".unavatar metadata review should request previews for the selected wardrobe set"
		);

		let accept_unavatar = app_svelte
			.split("async function acceptUnavatarMetadataAndUse")
			.nth(1)
			.and_then(|rest| rest.split("async function applySelectedAvatarThumbnail").next())
			.expect("acceptUnavatarMetadataAndUse function should exist");
		let save_avatar = accept_unavatar
			.find("saveAvatarPath(modal.pendingPath")
			.expect(".unavatar accept flow should save avatar path");
		let save_icon = accept_unavatar
			.find("saveUnavatarProfileIconCrop")
			.expect(".unavatar accept flow should optionally save selected profile icon");
		assert!(
			save_avatar < save_icon,
			".unavatar accept flow must save avatar_path before saving profile icon"
		);
		assert!(
			accept_unavatar.contains("const crop = { ...unavatarProfileIconCrop };")
				&& accept_unavatar.contains("crop.enabled && crop.imageDataUrl"),
			".unavatar accept flow should save a profile icon only when the preview crop is enabled"
		);
	}

	#[test]
	fn static_unanimator_profile_browser_does_not_invalidate_requests_reactively() {
		let source = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("ProfileAvatarSection.svelte"),
		)
		.expect("ProfileAvatarSection.svelte should be readable");
		assert!(
			source.contains("function setAnimatorPanelOpen(open: boolean)"),
			"UNAnimator profile browser should invalidate pending loads from explicit panel open/close handling"
		);
		assert!(
			!source.contains("$: if (!animatorPanelOpen)") && !source.contains("animatorRequestId +="),
			"UNAnimator profile browser must not update animatorRequestId from a self-dependent reactive statement"
		);
	}

	#[test]
	fn static_unanimator_search_submit_does_not_reload_loaded_candidates() {
		let source = fs::read_to_string(
			repo_root()
				.join("apps")
				.join("un-avatar-supervisor")
				.join("src")
				.join("lib")
				.join("ProfileAvatarSection.svelte"),
		)
		.expect("ProfileAvatarSection.svelte should be readable");
		let submit = source
			.split("function submitAnimatorSearch()")
			.nth(1)
			.and_then(|rest| rest.split("function filterAnimatorCandidates").next())
			.expect("submitAnimatorSearch function should exist");
		assert!(
			submit.contains("if (!animatorPage && !animatorBusy)") && submit.contains("void refreshAnimatorPage()"),
			"UNAnimator Enter search should load only before candidates exist"
		);
		assert!(
			source.contains("onsubmit={(event)") && source.contains("submitAnimatorSearch();"),
			"UNAnimator search form submit should route through local-search-aware submit handler"
		);
		assert!(
			source.contains(r#"type="button" class="field-button" disabled={busy || animatorBusy} onclick={() => refreshAnimatorPage()}"#),
			"UNAnimator load button should remain the explicit candidate reload action"
		);
	}

	#[test]
	fn static_profile_section_nav_and_body_order_match() {
		let app_svelte = fs::read_to_string(repo_root().join("apps").join("un-avatar-supervisor").join("src").join("App.svelte"))
			.expect("App.svelte should be readable");
		let expected = [
			"identity", "avatar", "quality", "lighting", "look", "motion", "physics", "camera", "window", "output",
		];
		let nav_positions = expected
			.iter()
			.map(|id| {
				app_svelte
					.find(&format!("id: \"{id}\""))
					.unwrap_or_else(|| panic!("profile nav section {id} should exist"))
			})
			.collect::<Vec<_>>();
		assert!(
			nav_positions.windows(2).all(|pair| pair[0] < pair[1]),
			"profile section nav order should match v2 profile workflow: {expected:?}"
		);

		let body_markers = [
			"ProfileIdentitySection",
			"ProfileAvatarSection",
			"ProfileQualitySection",
			"ProfileLightingSection",
			"ProfileLookSection",
			"ProfileMotionSection",
			"ProfilePhysicsSection",
			"ProfileCameraSection",
			"ProfileWindowSection",
			"ProfileOutputSection",
		];
		let body_positions = body_markers
			.iter()
			.map(|marker| {
				app_svelte
					.find(&format!("<{marker}"))
					.unwrap_or_else(|| panic!("profile body section {marker} should exist"))
			})
			.collect::<Vec<_>>();
		assert!(
			body_positions.windows(2).all(|pair| pair[0] < pair[1]),
			"profile section body order should match the profile nav order: {body_markers:?}"
		);

		let styles_css = fs::read_to_string(repo_root().join("apps").join("un-avatar-supervisor").join("src").join("styles.css"))
			.expect("styles.css should be readable")
			.replace("\r\n", "\n");
		let css_markers = [
			(".profile-identity-section", "order: 0"),
			(".profile-avatar-section", "order: 1"),
			(".render-quality-section", "order: 2"),
			(".lighting-section", "order: 3"),
			(".rendering-presentation-section", "order: 4"),
			(".profile-motion-section", "order: 5"),
			(".profile-physics-section", "order: 6"),
			(".profile-camera-section", "order: 7"),
			(".profile-window-section", "order: 8"),
			(".profile-output-section", "order: 9"),
		];
		for (selector, order) in css_markers {
			let marker = format!("{selector} {{\n\t{order};");
			assert!(
				styles_css.contains(&marker),
				"profile section CSS selector {selector} should contain {order}"
			);
		}
	}

	#[test]
	fn static_profile_stage_uses_fixed_desktop_height() {
		let styles_css = fs::read_to_string(repo_root().join("apps").join("un-avatar-supervisor").join("src").join("styles.css"))
			.expect("styles.css should be readable")
			.replace("\r\n", "\n");
		assert!(
			styles_css
				.contains(".profile-stage {\n\tgrid-template-columns: auto minmax(0, 1fr);\n\tmin-height: 134px;\n\talign-items: center;"),
			"profile stage should keep the same compact desktop rhythm as the renderer stage"
		);
		assert!(
			styles_css.contains(".profile-stage-title-row {\n\tgrid-template-columns: minmax(220px, 1fr) auto;\n\tgap: 12px;"),
			"profile stage title row should keep the renderer-style title plus actions layout"
		);
		assert!(
			styles_css
				.contains(".profile-stage-title-row .profile-stage-actions {\n\twidth: min(620px, 48vw);\n\tmax-width: min(620px, 48vw);"),
			"profile stage actions should use a stable rail width so profile-specific labels do not shift header columns"
		);
		assert!(
			styles_css.contains(
				".profile-stage-title-row .profile-stage-action-buttons {\n\tdisplay: grid;\n\tgrid-template-columns: minmax(96px, 1fr) repeat(4, 32px);"
			),
			"profile stage action buttons should reserve stable launch and icon slots"
		);
		assert!(
			styles_css.contains("@media (max-width: 960px) {")
				&& styles_css
					.contains(".profile-stage-title-row .profile-stage-action-buttons {\n\t\tdisplay: flex;\n\t\tflex-wrap: wrap;")
				&& styles_css.contains(".profile-cache-callout {\n\t\tgrid-template-columns: minmax(0, 1fr) auto;"),
			"narrow profile actions should keep the integrated cache control and wrap without clipping"
		);
		assert!(
			styles_css.contains(".profile-pending-action-slot {\n\tdisplay: none;")
				&& styles_css.contains(".profile-pending-action-slot-visible {\n\tdisplay: inline-flex;"),
			"hidden pending action slot should not consume flex gap and wrap the fixed profile action rail"
		);
		assert!(
			!styles_css
				.contains(".profile-stage-title-row .profile-stage-action-group {\n\tgrid-template-columns: minmax(320px, 1fr) auto;"),
			"profile stage actions should not be forced into a full-width second row"
		);
		assert!(
			styles_css.contains(".profile-summary-grid button {\n\theight: 46px;\n\tmin-height: 46px;"),
			"profile summary tiles should keep a stable fixed row height"
		);
		assert!(
			!styles_css.contains(".profile-cache-callout {\n\tdisplay: grid;\n\tgap: 4px;\n\tbox-sizing: border-box;\n\theight:"),
			"profile cache callout must not use a fixed height that clips localized help text"
		);
		assert!(
			!styles_css.contains("\tmax-height: 66px;\n\tmin-width: 0;\n\tmax-width: 100%;\n\toverflow: hidden;"),
			"profile stage action area must not hide wrapped action rows"
		);
		assert!(
			styles_css.contains("@media (max-width: 1180px)") && styles_css.contains("\t.profile-stage {\n\t\tmin-height: 172px;"),
			"profile stage should return to responsive auto height on narrow layouts"
		);
	}

	#[test]
	fn static_unity_exporter_gui_uses_contiguous_workflow_numbers() {
		let exporter_root = repo_root().join("unity").join("un-avatar-unity-exporter").join("Editor");
		let main_window =
			fs::read_to_string(exporter_root.join("UNAvatarExporterWindow.cs")).expect("UNAvatarExporterWindow.cs should be readable");
		let wardrobe_window = fs::read_to_string(exporter_root.join("UNAvatarExporterWindow.Wardrobe.cs"))
			.expect("UNAvatarExporterWindow.Wardrobe.cs should be readable");
		assert!(
			wardrobe_window.contains(r#"EditorGUILayout.LabelField("1. Base", EditorStyles.boldLabel);"#)
				&& wardrobe_window.contains(r#"EditorGUILayout.LabelField("2. Wardrobe Sets", EditorStyles.boldLabel);"#)
				&& main_window.contains(r#"EditorGUILayout.LabelField("3. Export", EditorStyles.boldLabel);"#),
			"Unity Exporter GUI workflow should be numbered 1. Base -> 2. Wardrobe Sets -> 3. Export"
		);
		assert!(
			!main_window.contains(r#"EditorGUILayout.LabelField("4. Export", EditorStyles.boldLabel);"#),
			"Unity Exporter GUI should not keep the removed third workflow step gap"
		);
	}

	#[test]
	fn static_profile_camera_and_window_sections_keep_runtime_capture_actions() {
		let supervisor_src = repo_root().join("apps").join("un-avatar-supervisor").join("src").join("lib");
		let camera =
			fs::read_to_string(supervisor_src.join("ProfileCameraSection.svelte")).expect("ProfileCameraSection.svelte should be readable");
		assert!(
			camera.contains("onCaptureRuntimeCamera"),
			"profile camera section must expose capture from the currently running Renderer"
		);
		assert!(
			camera.contains("disabled={busy || !runtimeCamera}"),
			"profile camera runtime capture should be disabled when no running Renderer camera snapshot is available"
		);
		assert!(
			camera.contains("profiles.editor.capture_runtime_camera"),
			"profile camera capture button should use the localized runtime capture label"
		);

		let window =
			fs::read_to_string(supervisor_src.join("ProfileWindowSection.svelte")).expect("ProfileWindowSection.svelte should be readable");
		assert!(
			window.contains("onCaptureRuntimeWindow"),
			"profile window section must expose capture from the currently running Renderer"
		);
		assert!(
			window.contains("disabled={busy || !runtimeWindowAvailable}"),
			"profile window runtime capture should be disabled when no running Renderer window snapshot is available"
		);
		assert!(
			window.contains("profiles.editor.capture_runtime_window"),
			"profile window capture button should use the localized runtime capture label"
		);
	}

	#[test]
	fn renderer_window_icon_falls_back_to_renderer_artwork() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		assert_eq!(
			resolve_renderer_window_icon_path(&setting),
			Some(repo_root().join("assets").join("brand").join("un-avatar-artwork-renderer.png"))
		);
	}

	#[test]
	fn renderer_window_icon_prefers_profile_icon() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("debug.toml"), ProfileStorage::Seed).unwrap();
		let icon = resolve_renderer_window_icon_path(&AvatarSetting {
			icon_path: Some("assets/brand/un-avatar-artwork-supervisor.png".to_string()),
			..setting
		});
		assert_eq!(
			icon,
			Some(repo_root().join("assets").join("brand").join("un-avatar-artwork-supervisor.png"))
		);
	}

	#[test]
	fn editable_manifest_parser_accepts_root_keys_before_tables() {
		let text = r#"clear_color = [
    0.12,
    0.14,
    0.18,
    1.0,
]
title = "New Avatar"

[profile]
id = "new-avatar"
display_name = "New Avatar"
"#;
		let manifest = parse_manifest_value(text, Path::new("new-avatar.toml")).unwrap();
		assert_eq!(manifest.get("title").and_then(toml::Value::as_str), Some("New Avatar"));
	}

	#[test]
	fn avatar_setting_field_domain_routes_specific_prefixes_before_general_ones() {
		assert_eq!(
			avatar_setting_field_domain("effects.avatar.contact_shadow.enabled"),
			Some(AvatarSettingFieldDomain::ContactShadow)
		);
		assert_eq!(
			avatar_setting_field_domain("effects.avatar.outline.width"),
			Some(AvatarSettingFieldDomain::AvatarEffect)
		);
		assert_eq!(
			avatar_setting_field_domain("physics.dynamics.solver.simulation_hz"),
			Some(AvatarSettingFieldDomain::Physics)
		);
		assert_eq!(avatar_setting_field_domain("spring_bones"), Some(AvatarSettingFieldDomain::Physics));
		assert_eq!(
			avatar_setting_field_domain("animator.actions"),
			Some(AvatarSettingFieldDomain::Animator)
		);
		assert_eq!(avatar_setting_field_domain("unknown.setting"), None);
	}

	#[test]
	fn animator_action_setting_writes_only_enabled_actions() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"

[animator]
action_ids = ["animator:old"]
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"animator.actions",
			serde_json::json!([
				{ "id": " animator:0:0:hat_off:0 ", "mode": "toggle" },
				{ "id": "animator:0:0:beam:0", "mode": "one-shot", "value": 0.45, "transition_curve": "ease-out", "transition_ms": 250 },
				{ "id": "animator:0:0:hidden:0", "mode": "off" },
				{ "id": "animator:0:0:hat_off:0", "mode": "toggle" }
			]),
		)
		.unwrap();

		let animator = manifest.get("animator").and_then(toml::Value::as_table).unwrap();
		assert!(animator.get("action_ids").is_none());
		let actions = animator.get("actions").and_then(toml::Value::as_array).unwrap();
		assert_eq!(actions.len(), 2);
		assert_eq!(
			actions[0]
				.as_table()
				.and_then(|table| table.get("id"))
				.and_then(toml::Value::as_str),
			Some("animator:0:0:hat_off:0")
		);
		assert_eq!(
			actions[1]
				.as_table()
				.and_then(|table| table.get("mode"))
				.and_then(toml::Value::as_str),
			Some("one_shot")
		);
		assert_eq!(
			actions[1]
				.as_table()
				.and_then(|table| table.get("value"))
				.and_then(toml::Value::as_float),
			Some(0.45)
		);
		assert_eq!(
			actions[1]
				.as_table()
				.and_then(|table| table.get("transition_curve"))
				.and_then(toml::Value::as_str),
			Some("ease_out")
		);
		assert_eq!(
			actions[1]
				.as_table()
				.and_then(|table| table.get("transition_ms"))
				.and_then(toml::Value::as_integer),
			Some(250)
		);
	}

	#[test]
	fn vrm_expression_candidates_skip_tracking_driven_presets() {
		assert!(vrm_expression_is_user_action_candidate("happy"));
		assert!(vrm_expression_is_user_action_candidate("Angry"));
		assert!(!vrm_expression_is_user_action_candidate("aa"));
		assert!(!vrm_expression_is_user_action_candidate("blink"));
		assert!(!vrm_expression_is_user_action_candidate("lookUp"));
		assert!(!vrm_expression_is_user_action_candidate("jawOpen"));

		let vrm = serde_json::json!({
			"blendShapeMaster": {
				"blendShapeGroups": [
					{ "name": "Joy", "presetName": "joy", "binds": [{ "mesh": 0 }] },
					{ "name": "Blink", "presetName": "blink", "binds": [{ "mesh": 0 }] },
					{ "name": "Aa", "presetName": "aa", "binds": [{ "mesh": 0 }] }
				]
			}
		});
		let mut selected = BTreeMap::new();
		selected.insert("expression:joy", "toggle");

		let candidates = vrm0_expression_action_candidates(&vrm, &selected);

		assert_eq!(candidates.len(), 1);
		assert_eq!(candidates[0].id, "expression:joy");
		assert_eq!(candidates[0].selected_mode, "toggle");
	}

	#[test]
	fn vrm0_expression_candidates_keep_unknown_preset_groups_unique() {
		let vrm = serde_json::json!({
			"blendShapeMaster": {
				"blendShapeGroups": [
					{ "presetName": "unknown", "name": "Joy", "binds": [{}] },
					{ "presetName": "unknown", "name": "Fun", "binds": [{}] },
					{ "presetName": "unknown", "name": "Angry", "binds": [{}] }
				]
			}
		});
		let selected_modes = BTreeMap::new();
		let candidates = vrm0_expression_action_candidates(&vrm, &selected_modes);
		let ids = candidates.iter().map(|candidate| candidate.id.as_str()).collect::<BTreeSet<_>>();

		assert_eq!(candidates.len(), 3);
		assert_eq!(ids.len(), candidates.len());
		assert!(ids.contains("expression:unknown_joy"));
		assert!(ids.contains("expression:unknown_fun"));
		assert!(ids.contains("expression:unknown_angry"));
		assert_eq!(
			candidates.iter().map(|candidate| candidate.label.as_str()).collect::<Vec<_>>(),
			vec!["Expression / Joy", "Expression / Fun", "Expression / Angry"]
		);
	}

	#[test]
	fn wardrobe_setting_writes_root_set_and_empty_removes_it() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"
wardrobe_set = "old"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "wardrobe_set", serde_json::json!("noble1")).unwrap();
		assert_eq!(manifest.get("wardrobe_set").and_then(toml::Value::as_str), Some("noble1"));

		apply_avatar_setting_value(&mut manifest, &setting, "wardrobe_set", serde_json::json!("")).unwrap();
		assert!(manifest.get("wardrobe_set").is_none());
	}

	#[test]
	fn wardrobe_transition_settings_write_billboard_anchor_and_offset() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"wardrobe.transition.billboard_anchor",
			serde_json::json!("spine"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"wardrobe.transition.billboard_y_offset_mm",
			serde_json::json!(42.0),
		)
		.unwrap();

		let transition = manifest
			.get("wardrobe")
			.and_then(toml::Value::as_table)
			.and_then(|wardrobe| wardrobe.get("transition"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(transition.get("billboard_anchor").and_then(toml::Value::as_str), Some("spine"));
		assert_eq!(transition.get("billboard_y_offset_mm").and_then(toml::Value::as_float), Some(42.0));
	}

	#[test]
	fn wardrobe_shortcuts_write_profile_bindings_and_empty_removes_them() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"wardrobe.shortcuts",
			serde_json::json!([
				{ "set_id": "", "shortcut": "Ctrl+Alt+B" },
				{ "set_id": "field_drape", "shortcut": "Ctrl+Alt+1" },
				{ "set_id": "field_drape", "shortcut": "Ctrl+Alt+2" },
				{ "set_id": "empty", "shortcut": "" }
			]),
		)
		.unwrap();

		let shortcuts = manifest
			.get("wardrobe")
			.and_then(toml::Value::as_table)
			.and_then(|wardrobe| wardrobe.get("shortcuts"))
			.and_then(toml::Value::as_array)
			.unwrap();
		assert_eq!(shortcuts.len(), 2);
		assert_eq!(
			shortcuts[0]
				.as_table()
				.and_then(|table| table.get("set_id"))
				.and_then(toml::Value::as_str),
			Some("")
		);
		assert_eq!(
			shortcuts[0]
				.as_table()
				.and_then(|table| table.get("shortcut"))
				.and_then(toml::Value::as_str),
			Some("Ctrl+Alt+B")
		);
		assert_eq!(
			shortcuts[1]
				.as_table()
				.and_then(|table| table.get("set_id"))
				.and_then(toml::Value::as_str),
			Some("field_drape")
		);

		let manifest_text = toml::to_string(&manifest).unwrap();
		let parsed: AvatarManifestSummary = toml::from_str(&manifest_text).unwrap();
		let settings = manifest_wardrobe_shortcut_settings(parsed.wardrobe.as_ref());
		assert_eq!(settings.len(), 2);
		assert_eq!(settings[0].set_id, "");
		assert_eq!(settings[0].shortcut, "Ctrl+Alt+B");

		apply_avatar_setting_value(&mut manifest, &setting, "wardrobe.shortcuts", serde_json::json!([])).unwrap();
		assert!(manifest.get("wardrobe").is_none());
	}

	#[test]
	fn wardrobe_bindings_write_keyboard_and_midi_note_entries() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"wardrobe.bindings",
			serde_json::json!([
				{ "set_id": "", "kind": "keyboard", "binding": "F12" },
				{ "set_id": "field_drape", "kind": "midi_note", "device": "Launchkey", "channel": 1, "note": 60 },
				{ "set_id": "broken", "kind": "midi_note", "channel": 17, "note": 60 }
			]),
		)
		.unwrap();

		let bindings = manifest
			.get("wardrobe")
			.and_then(toml::Value::as_table)
			.and_then(|wardrobe| wardrobe.get("bindings"))
			.and_then(toml::Value::as_array)
			.unwrap();
		assert_eq!(bindings.len(), 2);
		assert_eq!(
			bindings[0]
				.as_table()
				.and_then(|table| table.get("kind"))
				.and_then(toml::Value::as_str),
			Some("keyboard")
		);
		assert_eq!(
			bindings[0]
				.as_table()
				.and_then(|table| table.get("binding"))
				.and_then(toml::Value::as_str),
			Some("F12")
		);
		assert_eq!(
			bindings[1]
				.as_table()
				.and_then(|table| table.get("kind"))
				.and_then(toml::Value::as_str),
			Some("midi_note")
		);
		assert_eq!(
			bindings[1]
				.as_table()
				.and_then(|table| table.get("channel"))
				.and_then(toml::Value::as_integer),
			Some(1)
		);
		assert_eq!(
			bindings[1]
				.as_table()
				.and_then(|table| table.get("note"))
				.and_then(toml::Value::as_integer),
			Some(60)
		);
	}

	#[test]
	fn animator_bindings_write_keyboard_and_midi_note_entries() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"animator.bindings",
			serde_json::json!([
				{ "action_id": "expression:angry", "kind": "keyboard", "binding": "F8" },
				{ "action_id": "expression:joy", "kind": "midi_note", "device": "Launchkey", "channel": 1, "note": 61 },
				{ "action_id": "broken", "kind": "midi_note", "channel": 17, "note": 60 }
			]),
		)
		.unwrap();

		let bindings = manifest
			.get("animator")
			.and_then(toml::Value::as_table)
			.and_then(|animator| animator.get("bindings"))
			.and_then(toml::Value::as_array)
			.unwrap();
		assert_eq!(bindings.len(), 2);
		assert_eq!(
			bindings[0]
				.as_table()
				.and_then(|table| table.get("action_id"))
				.and_then(toml::Value::as_str),
			Some("expression:angry")
		);
		assert_eq!(
			bindings[0]
				.as_table()
				.and_then(|table| table.get("binding"))
				.and_then(toml::Value::as_str),
			Some("F8")
		);
		assert_eq!(
			bindings[1]
				.as_table()
				.and_then(|table| table.get("kind"))
				.and_then(toml::Value::as_str),
			Some("midi_note")
		);
		assert_eq!(
			bindings[1]
				.as_table()
				.and_then(|table| table.get("note"))
				.and_then(toml::Value::as_integer),
			Some(61)
		);
	}

	#[test]
	fn unphysics_enabled_setting_writes_v2_dynamics_manifest_value() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"
spring_bones = false

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		migrate_avatar_manifest_to_v2(&mut manifest).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "dynamics_enabled", serde_json::json!(true)).unwrap();
		assert_eq!(
			manifest
				.get("physics")
				.and_then(toml::Value::as_table)
				.and_then(|physics| physics.get("dynamics"))
				.and_then(toml::Value::as_table)
				.and_then(|dynamics| dynamics.get("enabled"))
				.and_then(toml::Value::as_bool),
			Some(true)
		);
		assert!(manifest.get("spring_bones").is_none());
	}

	#[test]
	fn migrate_avatar_manifest_to_v2_moves_legacy_root_keys_without_overwriting_v2() {
		let mut manifest = parse_manifest_value(
			r#"title = "Legacy"
aa = "fxaa"
icon_path = "legacy.ico"
transparent = true
input_passthrough = true
decorations = false
vmc_address = "127.0.0.1:39539"
vmc_port = 39540
spring_bones = false

[spout]
enabled = true
name = "LegacySpout"
width = 1280
height = 720

[render_quality]
aa = "smaa"

[window]
transparent = false

[motion.vmc_udp]
address = "127.0.0.1:39541"
"#,
			Path::new("legacy.toml"),
		)
		.unwrap();

		migrate_avatar_manifest_to_v2(&mut manifest).unwrap();
		let table = manifest.as_table().unwrap();
		for key in [
			"aa",
			"icon_path",
			"transparent",
			"input_passthrough",
			"decorations",
			"vmc_address",
			"vmc_port",
			"spring_bones",
			"spout",
		] {
			assert!(table.get(key).is_none(), "legacy root key should be removed: {key}");
		}
		let render_quality = table.get("render_quality").and_then(toml::Value::as_table).unwrap();
		assert_eq!(render_quality.get("aa").and_then(toml::Value::as_str), Some("smaa"));
		let window = table.get("window").and_then(toml::Value::as_table).unwrap();
		assert_eq!(window.get("transparent").and_then(toml::Value::as_bool), Some(false));
		assert_eq!(window.get("icon_path").and_then(toml::Value::as_str), Some("legacy.ico"));
		assert_eq!(window.get("input_passthrough").and_then(toml::Value::as_bool), Some(true));
		assert_eq!(window.get("decorations").and_then(toml::Value::as_bool), Some(false));
		let vmc_udp = table
			.get("motion")
			.and_then(toml::Value::as_table)
			.and_then(|motion| motion.get("vmc_udp"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(vmc_udp.get("address").and_then(toml::Value::as_str), Some("127.0.0.1:39541"));
		assert_eq!(vmc_udp.get("port").and_then(toml::Value::as_integer), Some(39540));
		let dynamics = table
			.get("physics")
			.and_then(toml::Value::as_table)
			.and_then(|physics| physics.get("dynamics"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(dynamics.get("enabled").and_then(toml::Value::as_bool), Some(false));
		let spout = table
			.get("output")
			.and_then(toml::Value::as_table)
			.and_then(|output| output.get("spout2"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(spout.get("enabled").and_then(toml::Value::as_bool), Some(true));
		assert_eq!(spout.get("name").and_then(toml::Value::as_str), Some("LegacySpout"));
		assert_eq!(spout.get("width").and_then(toml::Value::as_integer), Some(1280));
		assert_eq!(spout.get("height").and_then(toml::Value::as_integer), Some(720));
	}

	#[test]
	fn migrate_avatar_manifest_to_v2_does_not_overwrite_existing_v2_spout2() {
		let mut manifest = parse_manifest_value(
			r#"title = "Legacy Spout"

[spout]
enabled = true
name = "LegacySpout"
width = 1280
height = 720

[output.spout2]
enabled = false
name = "V2Spout"
width = 1920
height = 1080
"#,
			Path::new("legacy-spout.toml"),
		)
		.unwrap();

		migrate_avatar_manifest_to_v2(&mut manifest).unwrap();
		let table = manifest.as_table().unwrap();
		assert!(table.get("spout").is_none(), "legacy spout table should be removed after migration");
		let spout = table
			.get("output")
			.and_then(toml::Value::as_table)
			.and_then(|output| output.get("spout2"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(spout.get("enabled").and_then(toml::Value::as_bool), Some(false));
		assert_eq!(spout.get("name").and_then(toml::Value::as_str), Some("V2Spout"));
		assert_eq!(spout.get("width").and_then(toml::Value::as_integer), Some(1920));
		assert_eq!(spout.get("height").and_then(toml::Value::as_integer), Some(1080));
	}

	#[test]
	fn migrate_avatar_manifest_to_v2_moves_legacy_spring_bone_solver_without_overwriting_v2() {
		let mut manifest = parse_manifest_value(
			r#"title = "Legacy Solver"

[physics.spring_bone]
simulation_hz = 45.0
substeps = 2

[[physics.spring_bone.overrides]]
category = "Hair"
solver = "compat_univrm"

[physics.dynamics.solver]
simulation_hz = 90.0
"#,
			Path::new("legacy-solver.toml"),
		)
		.unwrap();

		migrate_avatar_manifest_to_v2(&mut manifest).unwrap();
		assert!(
			manifest
				.get("physics")
				.and_then(toml::Value::as_table)
				.and_then(|physics| physics.get("spring_bone"))
				.is_none()
		);
		let solver = manifest
			.get("physics")
			.and_then(toml::Value::as_table)
			.and_then(|physics| physics.get("dynamics"))
			.and_then(toml::Value::as_table)
			.and_then(|dynamics| dynamics.get("solver"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(solver.get("simulation_hz").and_then(toml::Value::as_float), Some(90.0));
		assert!(
			solver.get("substeps").is_none(),
			"existing v2 solver table should remain authoritative"
		);
	}

	#[test]
	fn spring_bone_solver_setting_migrates_legacy_table_to_v2_solver() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Legacy Solver"

[profile]
id = "test"

[physics.spring_bone]
simulation_hz = 45.0
substeps = 2

[physics.spring_bone.overrides.Hair]
stiffness = 0.35
"#,
			Path::new("legacy-solver.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.simulation_hz",
			serde_json::json!(90.0),
		)
		.unwrap();

		assert!(
			manifest
				.get("physics")
				.and_then(toml::Value::as_table)
				.and_then(|physics| physics.get("spring_bone"))
				.is_none()
		);
		let solver = manifest
			.get("physics")
			.and_then(toml::Value::as_table)
			.and_then(|physics| physics.get("dynamics"))
			.and_then(toml::Value::as_table)
			.and_then(|dynamics| dynamics.get("solver"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(solver.get("simulation_hz").and_then(toml::Value::as_float), Some(90.0));
		assert_eq!(solver.get("substeps").and_then(toml::Value::as_integer), Some(2));
		assert!(
			solver
				.get("overrides")
				.and_then(toml::Value::as_table)
				.and_then(|overrides| overrides.get("Hair"))
				.is_some()
		);
	}

	#[test]
	fn save_renderer_spout_profile_writes_only_spout_settings() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-supervisor-spout-profile-{}-{}.toml",
			std::process::id(),
			line!()
		));
		fs::write(
			&path,
			r#"title = "Test"

[window]
minimized = false
width = 640
height = 360
"#,
		)
		.unwrap();

		write_spout_state_to_manifest(
			&path,
			&RendererSpoutProfileState {
				spout_enabled: true,
				spout_name: Some("Live".to_string()),
				spout_width: Some(1920),
				spout_height: Some(1080),
			},
		)
		.unwrap();

		let saved = fs::read_to_string(&path).unwrap();
		let manifest: toml::Value = toml::from_str(&saved).unwrap();
		let spout2 = manifest
			.get("output")
			.and_then(|output| output.get("spout2"))
			.and_then(toml::Value::as_table)
			.unwrap();
		assert_eq!(spout2.get("enabled").and_then(toml::Value::as_bool), Some(true));
		assert_eq!(spout2.get("name").and_then(toml::Value::as_str), Some("Live"));
		assert_eq!(spout2.get("width").and_then(toml::Value::as_integer), Some(1920));
		assert_eq!(spout2.get("height").and_then(toml::Value::as_integer), Some(1080));
		let window = manifest.get("window").and_then(toml::Value::as_table).unwrap();
		assert_eq!(window.get("minimized").and_then(toml::Value::as_bool), Some(false));
		assert_eq!(window.get("width").and_then(toml::Value::as_integer), Some(640));
		assert_eq!(window.get("height").and_then(toml::Value::as_integer), Some(360));
		let _ = fs::remove_file(path);
	}

	#[test]
	fn spout_profile_save_waits_for_writer_and_preserves_latest_other_fields() {
		let root = tempfile::tempdir().unwrap();
		let path = root.path().join("target.toml");
		let other = root.path().join("other.toml");
		fs::write(&path, "title = 'Before'\n[window]\nwidth = 640\n").unwrap();
		fs::write(&other, "title = 'Other'\n").unwrap();
		let guard = super::profile_write::lock_directory(&path).unwrap();
		let worker_path = path.clone();
		let (started_tx, started_rx) = std::sync::mpsc::channel();
		let (done_tx, done_rx) = std::sync::mpsc::channel();
		let worker = std::thread::spawn(move || {
			started_tx.send(()).unwrap();
			let result = write_spout_state_to_manifest(
				&worker_path,
				&RendererSpoutProfileState {
					spout_enabled: true,
					spout_name: Some("Live".into()),
					spout_width: Some(1920),
					spout_height: Some(1080),
				},
			);
			done_tx.send(result).unwrap();
		});
		started_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
		let blocked = matches!(
			done_rx.recv_timeout(std::time::Duration::from_millis(150)),
			Err(std::sync::mpsc::RecvTimeoutError::Timeout)
		);
		fs::write(&path, "title = 'Latest'\n[window]\nwidth = 800\n[custom]\nkeep = 'extension'\n").unwrap();
		drop(guard);
		worker.join().unwrap();
		assert!(blocked, "Spout save bypassed the profile writer lock");
		done_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap();
		let saved = super::read_manifest_value(&path).unwrap();
		assert_eq!(saved["title"].as_str(), Some("Latest"));
		assert_eq!(saved["window"]["width"].as_integer(), Some(800));
		assert_eq!(saved["custom"]["keep"].as_str(), Some("extension"));
		assert_eq!(saved["output"]["spout2"]["name"].as_str(), Some("Live"));
		assert_eq!(fs::read_to_string(other).unwrap(), "title = 'Other'\n");
	}

	#[test]
	fn cache_marker_writers_preserve_concurrent_profile_edits() {
		for clear in [false, true] {
			let root = tempfile::tempdir().unwrap();
			let path = root.path().join("target.toml");
			fs::write(&path, "title = 'Before'\n").unwrap();
			let guard = super::profile_write::lock_directory(&path).unwrap();
			let target = path.clone();
			let (started_tx, started_rx) = std::sync::mpsc::channel();
			let (done_tx, done_rx) = std::sync::mpsc::channel();
			let worker = std::thread::spawn(move || {
				started_tx.send(()).unwrap();
				let result = if clear {
					super::invalidate_scene_cache_prewarm_record_file(&target)
				} else {
					super::mark_scene_cache_prewarmed(&target, "new-fingerprint")
				};
				done_tx.send(result).unwrap();
			});
			started_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
			let blocked = matches!(
				done_rx.recv_timeout(std::time::Duration::from_millis(150)),
				Err(std::sync::mpsc::RecvTimeoutError::Timeout)
			);
			fs::write(&path, "title = 'Latest'\n[custom]\nkeep = 'extension'\n[profile.scene_cache]\nfingerprint = 'old'\nprewarmed_at = 'old-date'\nkeep = 'cache-option'\n").unwrap();
			drop(guard);
			worker.join().unwrap();
			assert!(blocked, "cache marker writer bypassed profile lock");
			done_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap();
			let saved = super::read_manifest_value(&path).unwrap();
			assert_eq!(saved["title"].as_str(), Some("Latest"));
			assert_eq!(saved["custom"]["keep"].as_str(), Some("extension"));
			let cache = &saved["profile"]["scene_cache"];
			assert_eq!(cache["keep"].as_str(), Some("cache-option"));
			if clear {
				assert!(cache.get("fingerprint").is_none());
				assert!(cache.get("prewarmed_at").is_none());
			} else {
				assert_eq!(cache["fingerprint"].as_str(), Some("new-fingerprint"));
			}
		}
	}

	#[test]
	fn profile_contents_save_rejects_stale_revision_and_preserves_other_target() {
		let root = tempfile::tempdir().unwrap();
		let path = root.path().join("target.toml");
		let other = root.path().join("other.toml");
		fs::write(
			&path,
			"title = 'Target'\n[profile]\nid = 'isolated-target'\n[window]\nwidth = 640\n[custom]\nkeep = 'extension'\n",
		)
		.unwrap();
		fs::write(&other, "title = 'Other'\n").unwrap();
		let other_bytes = fs::read(&other).unwrap();
		let initial = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let _guard = super::profile_write::lock_directory(&path).unwrap();
		let saved = super::update_avatar_setting_contents_locked(&path, &initial, Some(&initial.revision), |setting, manifest| {
			apply_avatar_setting_value(manifest, setting, "window.width", serde_json::json!(800))
		})
		.unwrap();
		let saved_bytes = fs::read(&path).unwrap();
		let called = std::cell::Cell::new(false);
		let rejected = super::update_avatar_setting_contents_locked(&path, &initial, Some(&initial.revision), |_, _| {
			called.set(true);
			Ok(())
		});
		assert!(rejected.err().expect("must reject stale save").contains("profile_conflict"));
		assert!(!called.get(), "stale save must reject before applying edits");
		assert_eq!(fs::read(&path).unwrap(), saved_bytes);
		let updated = super::update_avatar_setting_contents_locked(&path, &saved, Some(&saved.revision), |setting, manifest| {
			apply_avatar_setting_value(manifest, setting, "window.width", serde_json::json!(1024))
		})
		.unwrap();
		let disk = super::read_manifest_value(&path).unwrap();
		assert_eq!(disk["window"]["width"].as_integer(), Some(1024));
		assert_eq!(disk["custom"]["keep"].as_str(), Some("extension"));
		assert_eq!(updated.revision, super::profile_write::revision(&fs::read(&path).unwrap()));
		assert_ne!(updated.revision, saved.revision);
		let with_icon = super::update_avatar_setting_contents_locked(&path, &updated, Some(&updated.revision), |setting, manifest| {
			apply_avatar_setting_value(manifest, setting, "icon_path", serde_json::json!("chosen-icon.png"))
		})
		.unwrap();
		let icon_disk = super::read_manifest_value(&path).unwrap();
		assert_eq!(icon_disk["window"]["icon_path"].as_str(), Some("chosen-icon.png"));
		assert_eq!(icon_disk["window"]["width"].as_integer(), Some(1024));
		assert_eq!(icon_disk["custom"]["keep"].as_str(), Some("extension"));
		let icon_bytes = fs::read(&path).unwrap();
		assert!(
			super::update_avatar_setting_contents_locked(&path, &with_icon, Some(&with_icon.revision), |setting, manifest| {
				apply_avatar_setting_value(manifest, setting, "icon_path", serde_json::json!(123))
			})
			.is_err()
		);
		assert_eq!(fs::read(&path).unwrap(), icon_bytes);
		assert_eq!(fs::read(&other).unwrap(), other_bytes);
	}

	#[test]
	fn reorder_plan_preserves_seed_and_allocates_distinct_names_before_writing() {
		let temp = tempfile::tempdir().unwrap();
		let root = temp.path().join("user");
		let seeds = temp.path().join("seed");
		fs::create_dir(&root).unwrap();
		fs::create_dir(&seeds).unwrap();
		let original = "title='Same'\n[profile]\nid='one'\ncreated_at='20260101-000000'\n[custom]\nkeep='extension'\n";
		let seed = original.replace("id='one'", "id='two'");
		let a = root.join("original.toml");
		let b = seeds.join("seed.toml");
		fs::write(&a, original).unwrap();
		fs::write(&b, &seed).unwrap();
		let settings = vec![
			read_avatar_setting(&a, ProfileStorage::User).unwrap(),
			read_avatar_setting(&b, ProfileStorage::Seed).unwrap(),
		];
		let changes = super::plan_avatar_settings_reorder(&settings, &root).unwrap();
		assert_eq!(fs::read_to_string(&a).unwrap(), original);
		assert_eq!(fs::read_to_string(&b).unwrap(), seed);
		assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
		let destinations = changes
			.iter()
			.filter(|c| c.after.is_some())
			.map(|c| c.name.clone())
			.collect::<Vec<_>>();
		assert_eq!(destinations.len(), 2);
		assert_ne!(destinations[0], destinations[1]);
		let _lock = super::profile_write::lock_store(&root).unwrap();
		let outcome = super::profile_batch::apply(&root, changes).unwrap();
		assert!(outcome.error.is_none());
		for (index, name) in destinations.iter().enumerate() {
			let value: toml::Value = toml::from_str(&fs::read_to_string(root.join(name)).unwrap()).unwrap();
			assert_eq!(value["custom"]["keep"].as_str(), Some("extension"));
			assert_eq!(value["profile"]["sort_order"].as_integer(), Some((index as i64 + 1) * 1000));
		}
		assert_eq!(fs::read_to_string(&b).unwrap(), seed);
		super::profile_batch::restore(&root, &outcome.journal).unwrap();
		assert_eq!(fs::read_to_string(&a).unwrap(), original);
		assert!(destinations.iter().all(|name| !root.join(name).exists()));
	}

	#[test]
	fn runtime_window_save_preserves_other_profile_and_unreported_fields() {
		use super::{read_manifest_value, write_window_state_to_manifest};
		let root = std::env::temp_dir().join(format!("una-window-save-{}-{}", std::process::id(), line!()));
		fs::create_dir_all(&root).unwrap();
		let target = root.join("target.toml");
		let other = root.join("other.toml");
		let original = "title = 'Target'\n[window]\nx = 1\ny = 2\nwidth = 640\nheight = 360\ntransparent = true\n[camera]\nradius = 2.5\n[custom]\nkeep = 'extension'\n";
		fs::write(&target, original).unwrap();
		fs::write(&other, "title = 'Other'\n").unwrap();
		let other_bytes = fs::read(&other).unwrap();
		write_window_state_to_manifest(&target, [-1920, 24], None).unwrap();
		let saved = read_manifest_value(&target).unwrap();
		let before: toml::Value = toml::from_str(original).unwrap();
		assert_eq!(saved["window"]["x"].as_integer(), Some(-1920));
		assert_eq!(saved["window"]["y"].as_integer(), Some(24));
		for key in ["width", "height", "transparent"] {
			assert_eq!(saved["window"][key], before["window"][key]);
		}
		for key in ["title", "camera", "custom"] {
			assert_eq!(saved[key], before[key]);
		}
		write_window_state_to_manifest(&target, [10, 20], Some([1280, 720])).unwrap();
		let resized = read_manifest_value(&target).unwrap();
		assert_eq!(resized["window"]["width"].as_integer(), Some(1280));
		assert_eq!(resized["window"]["height"].as_integer(), Some(720));
		assert_eq!(fs::read(&other).unwrap(), other_bytes);
		// A malformed section must reject the save without destroying the original file.
		let invalid = "title = 'Invalid'\nwindow = 'not a table'\n";
		fs::write(&target, invalid).unwrap();
		assert!(write_window_state_to_manifest(&target, [0, 0], None).is_err());
		assert_eq!(fs::read_to_string(&target).unwrap(), invalid);
		assert_eq!(fs::read(&other).unwrap(), other_bytes);
		fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn spout2_only_profile_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "output.spout2.enabled", serde_json::json!(true)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "output.spout2.width", serde_json::json!(1920)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "output.spout2.height", serde_json::json!(1080)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "window.width", serde_json::json!(640)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "window.height", serde_json::json!(360)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "window.minimized", serde_json::json!(true)).unwrap();

		let output = manifest.get("output").and_then(toml::Value::as_table).unwrap();
		let spout2 = output.get("spout2").and_then(toml::Value::as_table).unwrap();
		assert_eq!(spout2.get("enabled").and_then(toml::Value::as_bool), Some(true));
		assert_eq!(spout2.get("width").and_then(toml::Value::as_integer), Some(1920));
		assert_eq!(spout2.get("height").and_then(toml::Value::as_integer), Some(1080));

		let window = manifest.get("window").and_then(toml::Value::as_table).unwrap();
		assert_eq!(window.get("width").and_then(toml::Value::as_integer), Some(640));
		assert_eq!(window.get("height").and_then(toml::Value::as_integer), Some(360));
		assert_eq!(window.get("minimized").and_then(toml::Value::as_bool), Some(true));
	}

	#[test]
	fn window_setting_edits_write_v2_window_values_and_remove_legacy_roots() {
		let seed_setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let transparent_setting = AvatarSetting {
			transparent: true,
			..seed_setting
		};
		let mut manifest = parse_manifest_value(
			r#"title = "Test"
transparent = false
input_passthrough = false
decorations = true

[profile]
id = "test"

[window]
transparent = false
input_passthrough = false
decorations = true
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &transparent_setting, "window.transparent", serde_json::json!(true)).unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&transparent_setting,
			"window.input_passthrough",
			serde_json::json!(true),
		)
		.unwrap();
		apply_avatar_setting_value(&mut manifest, &transparent_setting, "window.decorations", serde_json::json!(false)).unwrap();

		let table = manifest.as_table().unwrap();
		assert!(table.get("transparent").is_none());
		assert!(table.get("input_passthrough").is_none());
		assert!(table.get("decorations").is_none());
		let window = table.get("window").and_then(toml::Value::as_table).unwrap();
		assert_eq!(window.get("transparent").and_then(toml::Value::as_bool), Some(true));
		assert_eq!(window.get("input_passthrough").and_then(toml::Value::as_bool), Some(true));
		assert_eq!(window.get("decorations").and_then(toml::Value::as_bool), Some(false));

		apply_avatar_setting_value(&mut manifest, &transparent_setting, "window.transparent", serde_json::json!(false)).unwrap();
		let table = manifest.as_table().unwrap();
		assert!(table.get("input_passthrough").is_none());
		let window = table.get("window").and_then(toml::Value::as_table).unwrap();
		assert_eq!(window.get("transparent").and_then(toml::Value::as_bool), Some(false));
		assert_eq!(window.get("input_passthrough").and_then(toml::Value::as_bool), Some(false));
	}

	#[test]
	fn window_setting_batch_can_enable_transparent_before_click_through() {
		let seed_setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let setting = AvatarSetting {
			transparent: false,
			input_passthrough: false,
			..seed_setting
		};
		assert!(!setting.transparent);
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"

[window]
transparent = false
input_passthrough = false
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "window.transparent", serde_json::json!(true)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "window.input_passthrough", serde_json::json!(true)).unwrap();

		let window = manifest.get("window").and_then(toml::Value::as_table).unwrap();
		assert_eq!(window.get("transparent").and_then(toml::Value::as_bool), Some(true));
		assert_eq!(window.get("input_passthrough").and_then(toml::Value::as_bool), Some(true));
	}

	#[test]
	fn read_avatar_setting_ignores_legacy_spring_bones_for_unphysics_enabled() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unphysics-enabled-test-{}-{}.toml",
			std::process::id(),
			Instant::now().elapsed().as_nanos()
		));
		fs::write(
			&path,
			r#"title = "Test"
spring_bones = false

[profile]
id = "test"

[physics.dynamics]
enabled = true
"#,
		)
		.unwrap();
		let parsed = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let _ = fs::remove_file(path);
		assert!(parsed.dynamics_enabled);
	}

	#[test]
	fn read_avatar_setting_requires_v2_unphysics_enabled_to_disable_dynamics() {
		let path = std::env::temp_dir().join(format!(
			"un-avatar-unphysics-ignores-legacy-test-{}-{}.toml",
			std::process::id(),
			Instant::now().elapsed().as_nanos()
		));
		fs::write(
			&path,
			r#"title = "Test"
spring_bones = false

[profile]
id = "test"
"#,
		)
		.unwrap();
		let parsed = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let _ = fs::remove_file(path);
		assert!(parsed.dynamics_enabled);
	}

	#[test]
	fn contact_parameter_emission_setting_round_trips_manifest_value() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		assert!(!setting.contact_parameter_emission);
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.contacts.parameter_emission",
			serde_json::json!(true),
		)
		.unwrap();
		assert_eq!(
			manifest
				.get("physics")
				.and_then(toml::Value::as_table)
				.and_then(|physics| physics.get("contacts"))
				.and_then(toml::Value::as_table)
				.and_then(|contacts| contacts.get("parameter_emission"))
				.and_then(toml::Value::as_bool),
			Some(true)
		);

		let path = std::env::temp_dir().join(format!(
			"un-avatar-contact-emission-test-{}-{}.toml",
			std::process::id(),
			Instant::now().elapsed().as_nanos()
		));
		fs::write(&path, toml::to_string(&manifest).unwrap()).unwrap();
		let parsed = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let _ = fs::remove_file(path);
		assert!(parsed.contact_parameter_emission);
	}

	#[test]
	fn arm_pose_is_opt_in_and_validates_adjustments() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		assert_eq!(setting.arm_pose_mode, un_avatar_core::ArmPoseMode::Off);
		let mut manifest = parse_manifest_value("title='Test'", Path::new("test.toml")).unwrap();
		for (key, v) in [("mode", serde_json::json!("desk")), ("height", serde_json::json!(30))] {
			apply_avatar_setting_value(&mut manifest, &setting, &format!("arm_pose.{key}"), v).unwrap();
		}
		assert_eq!(manifest["arm_pose"]["height"].as_float(), Some(20.));
		assert!(apply_avatar_setting_value(&mut manifest, &setting, "arm_pose.mode", serde_json::json!("unknown")).is_err());
	}

	#[test]
	fn lip_sync_profile_is_opt_in_and_separate_from_audio_link() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		assert!(!setting.lip_sync_enabled);
		assert_eq!(setting.lip_sync_gain, 1.);
		let mut manifest = parse_manifest_value("title='Test'", Path::new("test.toml")).unwrap();
		for (key, value) in [
			("lip_sync.enabled", serde_json::json!(true)),
			("lip_sync.device", serde_json::json!("Test Mic")),
			("lip_sync.gain", serde_json::json!(1.5)),
		] {
			apply_avatar_setting_value(&mut manifest, &setting, key, value).unwrap();
		}
		assert_eq!(manifest["lip_sync"]["enabled"].as_bool(), Some(true));
		assert_eq!(manifest["lip_sync"]["device"].as_str(), Some("Test Mic"));
		assert_eq!(manifest["lip_sync"]["gain"].as_float(), Some(1.5));
		assert!(manifest.get("audio_link").is_none());
		apply_avatar_setting_value(&mut manifest, &setting, "lip_sync.device", serde_json::json!("")).unwrap();
		assert!(manifest["lip_sync"].get("device").is_none());
	}

	#[test]
	fn audio_link_setting_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "audio_link.source", serde_json::json!("input_device")).unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"audio_link.input_device_id",
			serde_json::json!("cpal:device-1"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"audio_link.input_device_name_hint",
			serde_json::json!("Main Mix"),
		)
		.unwrap();

		let audio_link = manifest
			.get("audio_link")
			.and_then(toml::Value::as_table)
			.expect("audio_link table");
		assert_eq!(audio_link.get("source").and_then(toml::Value::as_str), Some("input_device"));
		assert_eq!(
			audio_link.get("input_device_id").and_then(toml::Value::as_str),
			Some("cpal:device-1")
		);
		assert_eq!(
			audio_link.get("input_device_name_hint").and_then(toml::Value::as_str),
			Some("Main Mix")
		);

		let invalid =
			apply_avatar_setting_value(&mut manifest, &setting, "audio_link.source", serde_json::json!("system_mix")).unwrap_err();
		assert!(invalid.contains("expected none or input_device"));
	}

	#[test]
	fn read_unavatar_wardrobe_options_reads_sets_and_hides_base_duplicate() {
		let dir = std::env::temp_dir().join(format!("un-avatar-wardrobe-options-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		let avatar_path = dir.join("avatar.unavatar");
		fs::write(
			&avatar_path,
			r#"{
				"asset": {"version": "2.0"},
				"extensions": {
					"UN_avatar": {
						"wardrobe": {
							"baseSet": "base",
							"sets": [
								{"id": "base", "displayName": "Base"},
								{"id": "original", "displayName": "Original"},
								{"id": "noble13", "name": "Noble 13"}
							]
						}
					}
				}
			}"#,
		)
		.unwrap();

		let options = read_unavatar_wardrobe_options(avatar_path.display().to_string(), None).unwrap();

		assert!(options.available);
		assert_eq!(options.base_label, "Base");
		assert_eq!(options.error, None);
		assert_eq!(options.sets.len(), 2);
		assert_eq!(options.sets[0].id, "original");
		assert_eq!(options.sets[0].name, "Original");
		assert_eq!(options.sets[1].id, "noble13");
		assert_eq!(options.sets[1].name, "Noble 13");
		let _ = fs::remove_dir_all(&dir);
	}

	fn write_glb_with_json_and_bin_bytes(path: &Path, json: &str, bin_bytes: &[u8]) {
		let mut json_bytes = json.as_bytes().to_vec();
		while !json_bytes.len().is_multiple_of(4) {
			json_bytes.push(b' ');
		}
		let mut bin = bin_bytes.to_vec();
		while !bin.len().is_multiple_of(4) {
			bin.push(0);
		}
		let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
		let mut glb = Vec::with_capacity(total_len);
		glb.extend_from_slice(&0x46546C67u32.to_le_bytes());
		glb.extend_from_slice(&2u32.to_le_bytes());
		glb.extend_from_slice(&(total_len as u32).to_le_bytes());
		glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
		glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
		glb.extend_from_slice(&json_bytes);
		glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
		glb.extend_from_slice(&0x004E4942u32.to_le_bytes());
		glb.extend_from_slice(&bin);
		fs::write(path, glb).unwrap();
	}

	#[test]
	fn authored_dynamics_params_read_unavatar_profiles() {
		let dir = std::env::temp_dir().join(format!("un-avatar-authored-dynamics-unavatar-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		let avatar_path = dir.join("avatar.unavatar");
		let manifest_path = dir.join("profile.toml");
		write_glb_with_json_and_bin_bytes(
			&avatar_path,
			r#"{
				"asset": {"version": "2.0"},
				"scene": 0,
				"scenes": [{"nodes": [0]}],
				"nodes": [
					{"name": "Root", "children": [1]},
					{"name": "SquirrelEars_Root", "children": [2]},
					{"name": "SquirrelEars_Tip"}
				],
				"extensionsUsed": ["UN_avatar"],
				"extensions": {
					"UN_avatar": {
						"specVersion": "2.1",
						"dynamics": [{
							"id": "physbone:ears",
							"name": "SquirrelEars",
							"source": "vrc_physbone",
							"roots": [{"path": "Root/SquirrelEars_Root"}],
							"integrationType": "advanced",
							"pull": 0.36,
							"spring": 0.83,
							"stiffness": 0.2,
							"sourceParams": {
								"pull": 0.36,
								"spring": 0.83,
								"stiffness": 0.2
							}
						}]
					}
				}
			}"#,
			&[],
		);
		let authored = model_dynamics_category_authored_params(&avatar_path, &manifest_path).expect("authored params");
		let ears = authored.get("ears").expect("ears category");
		assert_eq!(ears.count, 1);
		assert!((ears.rest_response - 0.36).abs() < 1e-6);
		assert!((ears.shape_preservation - 0.2).abs() < 1e-6);
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn authored_dynamics_params_read_vrm_json_without_binary_payload() {
		let vrm0 = serde_json::json!({
			"nodes": [{"name": "HairRoot", "children": [1]}, {"name": "HairTip"}],
			"extensions": {"VRM": {"secondaryAnimation": {"boneGroups": [{
				"comment": "hair",
				"stiffiness": 0.42,
				"bones": [0]
			}]}}}
		});
		let authored = crate::vrm_dynamics_category_authored_params(&vrm0);
		let hair = authored.get("hair").expect("hair category");
		assert_eq!(hair.count, 1);
		assert!((hair.rest_response - 0.42).abs() < 1e-6);

		let vrm1 = serde_json::json!({
			"nodes": [{"name": "TailRoot"}, {"name": "TailTip"}],
			"extensions": {"VRMC_springBone": {"springs": [{
				"name": "tail",
				"joints": [{"node": 0, "stiffness": 0.25}, {"node": 1}]
			}]}}
		});
		let authored = crate::vrm_dynamics_category_authored_params(&vrm1);
		let tail = authored.get("tail").expect("tail category");
		assert_eq!(tail.count, 1);
		assert!((tail.rest_response - 0.25).abs() < 1e-6);
	}

	#[test]
	fn dynamics_authored_category_classification_matches_runtime_leaf_priority() {
		let dir = std::env::temp_dir().join(format!("un-avatar-authored-category-priority-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		let avatar_path = dir.join("avatar.unavatar");
		let manifest_path = dir.join("profile.toml");
		write_glb_with_json_and_bin_bytes(
			&avatar_path,
			r#"{
				"asset": {"version": "2.0"},
				"scene": 0,
				"scenes": [{"nodes": [0]}],
				"nodes": [
					{"name": "Root", "children": [1, 3, 5, 10, 12]},
					{"name": "CYCRPleated_skirtRoot", "children": [2]},
					{"name": "cycr_PocketWatch_Root", "children": [7]},
					{"name": "Upperarm_L", "children": [4]},
					{"name": "coat_hand_root_L", "children": [8]},
					{"name": "Chest", "children": [6]},
					{"name": "Breast_L", "children": [9]},
					{"name": "cycr_PocketWatch_Tip"},
					{"name": "coat_hand_tip_L"},
					{"name": "Breast_Tip_L"},
					{"name": "EarringsRoot_L", "children": [11]},
					{"name": "EarringsTip_L"},
					{"name": "Cycr_MaryJaneShoesL_Root", "children": [13]},
					{"name": "Cycr_MaryJaneShoesL_Tip"}
				],
				"extensionsUsed": ["UN_avatar"],
				"extensions": {
					"UN_avatar": {
						"specVersion": "2.1",
						"dynamics": [
							{
								"id": "physbone:B_White&Brown/Armature/Hips/CYCRPleated_skirtRoot/cycr_PocketWatch_Root",
								"name": "cycr_PocketWatch_Root",
								"source": "vrc_physbone",
								"roots": [{"path": "Root/CYCRPleated_skirtRoot/cycr_PocketWatch_Root"}],
								"pull": 0.20,
								"spring": 0.10,
								"stiffness": 0.05
							},
							{
								"id": "physbone:Armature/Hips/Spine/Chest/Shoulder_L/Upperarm_L/coat_hand_root_L",
								"name": "coat_hand_root_L",
								"source": "vrc_physbone",
								"roots": [{"path": "Root/Upperarm_L/coat_hand_root_L"}],
								"pull": 0.30,
								"spring": 0.10,
								"stiffness": 0.05
							},
							{
								"id": "physbone:Armature/Hips/Spine/Chest/Breast_L",
								"name": "Breast_L",
								"source": "vrc_physbone",
								"roots": [{"path": "Root/Chest/Breast_L"}],
								"pull": 0.40,
								"spring": 0.10,
								"stiffness": 0.05
							},
							{
								"id": "physbone:A_Brown&Gold/Armature/Hips/Spine/Chest/Neck/Head/EarringsRoot_L",
								"name": "EarringsRoot_L",
								"source": "vrc_physbone",
								"roots": [{"path": "Root/EarringsRoot_L"}],
								"pull": 0.50,
								"spring": 0.10,
								"stiffness": 0.05
							},
							{
								"id": "physbone:B_White&Brown/Armature/Hips/Upperleg_L/Lowerleg_L/Foot_L/Cycr_MaryJaneShoesL_Root",
								"name": "Cycr_MaryJaneShoesL_Root",
								"source": "vrc_physbone",
								"roots": [{"path": "Root/Cycr_MaryJaneShoesL_Root"}],
								"pull": 0.50,
								"spring": 0.10,
								"stiffness": 0.05
							}
						]
					}
				}
			}"#,
			&[],
		);
		let authored = model_dynamics_category_authored_params(&avatar_path, &manifest_path).expect("authored params");
		assert_eq!(authored.get("accessory").map(|item| item.count), Some(3));
		assert_eq!(authored.get("cloth").map(|item| item.count), Some(1));
		assert_eq!(authored.get("soft_body").map(|item| item.count), Some(1));
		assert_eq!(authored.get("other").map(|item| item.count), None);
		let _ = fs::remove_dir_all(&dir);
	}

	fn write_glb_with_declared_bin_len_and_prefix(path: &Path, json: &str, declared_bin_len: u64, bin_prefix: &[u8]) {
		let mut json_bytes = json.as_bytes().to_vec();
		while !json_bytes.len().is_multiple_of(4) {
			json_bytes.push(b' ');
		}
		let total_len = 12u64 + 8 + json_bytes.len() as u64 + 8 + declared_bin_len;
		let mut glb = Vec::with_capacity(12 + 8 + json_bytes.len() + 8 + bin_prefix.len());
		glb.extend_from_slice(&0x46546C67u32.to_le_bytes());
		glb.extend_from_slice(&2u32.to_le_bytes());
		glb.extend_from_slice(&(total_len as u32).to_le_bytes());
		glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
		glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
		glb.extend_from_slice(&json_bytes);
		glb.extend_from_slice(&(declared_bin_len as u32).to_le_bytes());
		glb.extend_from_slice(&0x004E4942u32.to_le_bytes());
		glb.extend_from_slice(bin_prefix);
		fs::write(path, glb).unwrap();
	}

	fn write_glb_with_declared_json_len(path: &Path, declared_json_len: u64) {
		let total_len = 12u64 + 8 + declared_json_len;
		let mut glb = Vec::with_capacity(20);
		glb.extend_from_slice(&0x46546C67u32.to_le_bytes());
		glb.extend_from_slice(&2u32.to_le_bytes());
		glb.extend_from_slice(&(total_len as u32).to_le_bytes());
		glb.extend_from_slice(&(declared_json_len as u32).to_le_bytes());
		glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
		fs::write(path, glb).unwrap();
	}

	#[test]
	fn read_unavatar_wardrobe_options_reads_glb_json_chunk_without_full_metadata_payload() {
		let dir = std::env::temp_dir().join(format!("un-avatar-wardrobe-options-glb-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		let avatar_path = dir.join("avatar.unavatar");
		write_glb_with_declared_bin_len_and_prefix(
			&avatar_path,
			r#"{
				"asset": {"version": "2.0"},
				"extensions": {
					"UN_avatar": {
						"wardrobe": {
							"baseSet": "",
							"sets": [
								{"id": "", "displayName": "Base"},
								{"id": "field_drape", "displayName": "Field Drape"}
							]
						}
					}
				}
			}"#,
			crate::MAX_UNAVATAR_PREVIEW_IMAGE_BYTES * 4,
			&[],
		);

		let options = read_unavatar_wardrobe_options(avatar_path.display().to_string(), None).unwrap();

		assert!(options.available);
		assert_eq!(options.base_label, "Base");
		assert_eq!(options.sets.len(), 1);
		assert_eq!(options.sets[0].id, "field_drape");
		assert_eq!(options.sets[0].name, "Field Drape");
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn read_unavatar_wardrobe_options_does_not_invent_base_set_fallback() {
		let dir = std::env::temp_dir().join(format!("un-avatar-wardrobe-options-no-base-fallback-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		let avatar_path = dir.join("avatar.unavatar");
		fs::write(
			&avatar_path,
			r#"{
				"asset": {"version": "2.0"},
				"extensions": {
					"UN_avatar": {
						"wardrobe": {
							"sets": [
								{"id": "base", "displayName": "Base Set"},
								{"id": "noble13", "displayName": "Noble 13"}
							]
						}
					}
				}
			}"#,
		)
		.unwrap();

		let options = read_unavatar_wardrobe_options(avatar_path.display().to_string(), None).unwrap();

		assert!(options.available);
		assert_eq!(options.sets.len(), 2);
		assert_eq!(options.sets[0].id, "base");
		assert_eq!(options.sets[0].name, "Base Set");
		assert_eq!(options.sets[1].id, "noble13");
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn read_avatar_setting_normalizes_legacy_texture_compression_modes() {
		for legacy_mode in ["auto", "advanced"] {
			let path = std::env::temp_dir().join(format!(
				"un-avatar-texture-compression-mode-test-{}-{}-{legacy_mode}.toml",
				std::process::id(),
				Instant::now().elapsed().as_nanos()
			));
			fs::write(
				&path,
				format!(
					r#"title = "Test"

[profile]
id = "test"

[render_quality]
texture_compression = "{legacy_mode}"
"#
				),
			)
			.unwrap();
			let parsed = read_avatar_setting(&path, ProfileStorage::User).unwrap();
			let _ = fs::remove_file(path);
			assert_eq!(parsed.texture_compression, "balanced");
		}
	}

	#[test]
	fn render_quality_texture_compression_alias_edits_save_v2_name() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"

[render_quality]
texture_compression = "source"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		for legacy_mode in ["auto", "advanced"] {
			apply_avatar_setting_value(
				&mut manifest,
				&setting,
				"render_quality.texture_compression",
				serde_json::json!(legacy_mode),
			)
			.unwrap();
			assert_eq!(
				manifest
					.get("render_quality")
					.and_then(toml::Value::as_table)
					.and_then(|quality| quality.get("texture_compression"))
					.and_then(toml::Value::as_str),
				Some("balanced")
			);
		}
	}

	#[test]
	fn render_quality_setting_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"
aa = "off"

[profile]
id = "test"

[render_quality]
aa = "off"
texture_resolution_limit = "off"
texture_compression = "source"
mipmap_filter = "mitchell"
processed_texture_cache = true
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		migrate_avatar_manifest_to_v2(&mut manifest).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "render_quality.aa", serde_json::json!("msaa")).unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.texture_resolution_limit",
			serde_json::json!("2k"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.texture_compression",
			serde_json::json!("balanced"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.mipmap_filter",
			serde_json::json!("lanczos3"),
		)
		.unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "render_quality.render_backend", serde_json::json!("dx12")).unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.block_compression_encoder",
			serde_json::json!("cpu"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.block_compression_cpu_threads",
			serde_json::json!(8),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.processed_texture_cache",
			serde_json::json!(false),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.skin_tone_matching",
			serde_json::json!(true),
		)
		.unwrap();

		let render_quality = manifest
			.get("render_quality")
			.and_then(toml::Value::as_table)
			.expect("render_quality table");
		assert!(manifest.get("aa").is_none());
		assert_eq!(render_quality.get("aa").and_then(toml::Value::as_str), Some("msaa"));
		assert_eq!(
			render_quality.get("texture_resolution_limit").and_then(toml::Value::as_str),
			Some("2k")
		);
		assert_eq!(
			render_quality.get("texture_compression").and_then(toml::Value::as_str),
			Some("balanced")
		);
		assert_eq!(render_quality.get("mipmap_filter").and_then(toml::Value::as_str), Some("lanczos3"));
		assert_eq!(render_quality.get("render_backend").and_then(toml::Value::as_str), Some("dx12"));
		assert_eq!(
			render_quality.get("block_compression_encoder").and_then(toml::Value::as_str),
			Some("cpu")
		);
		assert_eq!(
			render_quality
				.get("block_compression_cpu_threads")
				.and_then(toml::Value::as_integer),
			Some(8)
		);
		assert_eq!(
			render_quality.get("processed_texture_cache").and_then(toml::Value::as_bool),
			Some(false)
		);
		assert_eq!(render_quality.get("skin_tone_matching").and_then(toml::Value::as_bool), Some(true));
	}

	#[test]
	fn runtime_target_fps_setting_clamps_manifest_value() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "runtime.target_fps", serde_json::json!(500)).unwrap();
		assert_eq!(
			manifest
				.get("runtime")
				.and_then(toml::Value::as_table)
				.and_then(|runtime| runtime.get("target_fps"))
				.and_then(toml::Value::as_float),
			Some(300.0)
		);

		apply_avatar_setting_value(&mut manifest, &setting, "runtime.target_fps", serde_json::json!(12)).unwrap();
		assert_eq!(
			manifest
				.get("runtime")
				.and_then(toml::Value::as_table)
				.and_then(|runtime| runtime.get("target_fps"))
				.and_then(toml::Value::as_float),
			Some(30.0)
		);
	}

	#[test]
	fn render_quality_advanced_texture_preferences_save_normalized_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.texture_compression_advanced.emissive",
			serde_json::json!(" High-Quality "),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.texture_compression_advanced.normal",
			serde_json::json!("GPU-NATIVE"),
		)
		.unwrap();

		let advanced = manifest
			.get("render_quality")
			.and_then(toml::Value::as_table)
			.and_then(|quality| quality.get("texture_compression_advanced"))
			.and_then(toml::Value::as_table)
			.expect("advanced texture compression table");
		assert_eq!(advanced.get("emissive").and_then(toml::Value::as_str), Some("high_quality"));
		assert_eq!(advanced.get("normal").and_then(toml::Value::as_str), Some("gpu_native"));
	}

	#[test]
	fn render_quality_setting_rejects_invalid_policy_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		let invalid_limit = apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.texture_resolution_limit",
			serde_json::json!("16k"),
		)
		.unwrap_err();
		assert!(invalid_limit.contains("off, auto, 8k, 4k, 2k, 1k"));

		let invalid_compression = apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.texture_compression",
			serde_json::json!("lossless"),
		)
		.unwrap_err();
		assert!(invalid_compression.contains("source, balanced, memory, compat"));
		let invalid_mipmap = apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.mipmap_filter",
			serde_json::json!("nearest"),
		)
		.unwrap_err();
		assert!(invalid_mipmap.contains("box2x2, bilinear, bicubic, catmull_rom, lanczos3, mitchell"));
		let invalid_backend =
			apply_avatar_setting_value(&mut manifest, &setting, "render_quality.render_backend", serde_json::json!("metal")).unwrap_err();
		assert!(invalid_backend.contains("vulkan, dx12, auto"));

		let invalid_encoder = apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"render_quality.block_compression_encoder",
			serde_json::json!("magic"),
		)
		.unwrap_err();
		assert!(invalid_encoder.contains("gpu, cpu"));
	}

	#[test]
	fn prewarm_renderer_scene_cache_detail_reports_texture_and_pipeline_cache() {
		let stderr = r#"
un-avatar-renderer: gpu scene texture prepare summary: total=364.3ms images=231 resident=59 deferred=172 processed_cache=0/0/0 processed_cache_read_mb=0.0 compressed_cache=59/0/0
un-avatar-renderer: Vulkan pipeline cache store path=C:\Users\example\AppData\Local\UN Avatar\pipeline-cache\v1\cache.upc bytes=6025281
"#;

		assert_eq!(
			crate::prewarm_renderer_scene_cache_detail(stderr).as_deref(),
			Some("resident 59, processed 0/0/0, compressed 59/0/0, pipeline cache stored")
		);
	}

	#[test]
	fn prewarm_renderer_scene_cache_detail_reports_sequential_texture_cache() {
		let stderr = r#"
un-avatar-renderer: scene cache prewarm texture cache prewarm summary resident=72 ready=66
"#;

		assert_eq!(
			crate::prewarm_renderer_scene_cache_detail(stderr).as_deref(),
			Some("resident 72, ready 66")
		);
	}

	#[test]
	fn prewarm_renderer_scene_cache_error_detail_prefers_allocation_failure_over_backtrace_hint() {
		let stderr = r#"
un-avatar-renderer: scene cache prewarm progress phase=gpu-upload 115/515 Uploading cached source texture
memory allocation of 67108864 bytes failed
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
"#;

		assert_eq!(
			crate::prewarm_renderer_scene_cache_error_detail(stderr).as_deref(),
			Some("memory allocation of 67108864 bytes failed")
		);
	}

	#[test]
	fn scene_cache_prewarm_progress_parses_renderer_progress_line() {
		let progress = crate::scene_cache_prewarm_progress_from_line(
			"profile-1",
			"un-avatar-renderer: scene cache prewarm progress phase=gpu-upload 115/515 Uploading cached source texture",
			2.25,
		)
		.unwrap();
		assert_eq!(progress.setting_id, "profile-1");
		assert_eq!(progress.phase, "gpu-upload");
		assert_eq!((progress.current, progress.total), (115, 515));
		assert_eq!(progress.detail, "Uploading cached source texture");
		assert_eq!(progress.elapsed_secs, 2.25);

		let set_progress = crate::scene_cache_prewarm_progress_from_line(
			"profile-1",
			"un-avatar-renderer: scene cache prewarm progress set=wardrobe-1 phase=texture-cache 8/12 Preparing texture (12.0ms)",
			3.0,
		)
		.unwrap();
		assert_eq!(set_progress.phase, "texture-cache");
		assert_eq!((set_progress.current, set_progress.total), (8, 12));
	}

	#[test]
	fn clearing_cache_removes_prewarm_record_from_profile() {
		let manifest_toml = r#"
[profile.scene_cache]
fingerprint = "abc"
prewarmed_at = "20260711T120000Z"
"#;
		let mut manifest = toml::from_str::<toml::Value>(manifest_toml).unwrap();
		assert!(crate::clear_scene_cache_prewarm_record(&mut manifest));
		let scene_cache = manifest["profile"]["scene_cache"].as_table().unwrap();
		assert!(!scene_cache.contains_key("fingerprint"));
		assert!(!scene_cache.contains_key("prewarmed_at"));
		assert!(!crate::clear_scene_cache_prewarm_record(&mut manifest));
	}

	#[test]
	fn renderer_cache_directory_stats_count_nested_files() {
		let root = std::env::temp_dir().join(format!("un-avatar-cache-stats-{}", std::process::id()));
		let nested = root.join("nested");
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(&nested).unwrap();
		fs::write(root.join("a.utxc"), [1u8; 3]).unwrap();
		fs::write(nested.join("b.utbc"), [2u8; 5]).unwrap();

		let stats = crate::directory_file_count_and_bytes(&root).unwrap();
		let _ = fs::remove_dir_all(&root);

		assert_eq!(stats, (2, 8));
	}

	#[test]
	fn scene_cache_fingerprint_ignores_previous_prewarm_record() {
		let base: toml::Value = toml::from_str(
			r#"
title = "Main"
avatar_path = "main.unavatar"

[profile]
display_name = "Main"
"#,
		)
		.unwrap();
		let warmed: toml::Value = toml::from_str(
			r#"
title = "Main"
avatar_path = "main.unavatar"

[profile]
display_name = "Main"

[profile.scene_cache]
fingerprint = "old"
prewarmed_at = "20260614T000000Z"
"#,
		)
		.unwrap();
		assert_eq!(
			crate::scene_cache_manifest_fingerprint(&base),
			crate::scene_cache_manifest_fingerprint(&warmed)
		);
	}

	#[test]
	fn scene_cache_fingerprint_ignores_runtime_target_fps() {
		let base: toml::Value = toml::from_str(
			r#"
title = "Main"
avatar_path = "main.unavatar"
"#,
		)
		.unwrap();
		let with_target_fps: toml::Value = toml::from_str(
			r#"
title = "Main"
avatar_path = "main.unavatar"

[runtime]
target_fps = 300
"#,
		)
		.unwrap();
		assert_eq!(
			crate::scene_cache_manifest_fingerprint(&base),
			crate::scene_cache_manifest_fingerprint(&with_target_fps)
		);
	}

	#[test]
	fn scene_cache_fingerprint_ignores_initial_wardrobe_and_runtime_only_settings() {
		let window_preview: toml::Value = toml::from_str(
			r#"
title = "Main"
avatar_path = "main.unavatar"
wardrobe_set = "Base"

[output.spout2]
enabled = false

[window]
minimized = false
x = 100
y = 200

[wardrobe]
billboard_anchor = "head"
"#,
		)
		.unwrap();
		let spout_only: toml::Value = toml::from_str(
			r#"
title = "Main"
avatar_path = "main.unavatar"
wardrobe_set = "NoirLux"

[output.spout2]
enabled = true

[window]
minimized = true
x = 900
y = 700

[wardrobe]
billboard_anchor = "spine"
"#,
		)
		.unwrap();

		assert_eq!(
			crate::scene_cache_manifest_fingerprint(&window_preview),
			crate::scene_cache_manifest_fingerprint(&spout_only)
		);
	}

	#[test]
	fn scene_cache_fingerprint_changes_with_texture_processing_settings() {
		let source: toml::Value = toml::from_str(
			r#"
avatar_path = "main.unavatar"

[render_quality]
texture_resolution_limit = "off"
texture_compression = "source"
"#,
		)
		.unwrap();
		let compressed: toml::Value = toml::from_str(
			r#"
avatar_path = "main.unavatar"

[render_quality]
texture_resolution_limit = "4k"
texture_compression = "balanced"
"#,
		)
		.unwrap();

		assert_ne!(
			crate::scene_cache_manifest_fingerprint(&source),
			crate::scene_cache_manifest_fingerprint(&compressed)
		);
	}

	#[test]
	fn scene_cache_fingerprint_tracks_output_size_only_for_auto_texture_limit() {
		let window: toml::Value = toml::from_str(
			r#"
avatar_path = "main.unavatar"

[render_quality]
texture_resolution_limit = "auto"

[window]
width = 800
height = 600
"#,
		)
		.unwrap();
		let spout: toml::Value = toml::from_str(
			r#"
avatar_path = "main.unavatar"

[render_quality]
texture_resolution_limit = "auto"

[output.spout2]
enabled = true
width = 1920
height = 1080
"#,
		)
		.unwrap();

		assert_ne!(
			crate::scene_cache_manifest_fingerprint(&window),
			crate::scene_cache_manifest_fingerprint(&spout)
		);
	}

	#[test]
	fn scene_cache_fingerprint_changes_when_avatar_file_changes() {
		let root = std::env::temp_dir().join(format!("un-avatar-scene-cache-fingerprint-{}", std::process::id()));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(&root).unwrap();
		let manifest_path = root.join("profile.toml");
		let avatar_path = root.join("main.unavatar");
		fs::write(&avatar_path, b"first").unwrap();
		let manifest: toml::Value = toml::from_str(
			r#"
title = "Main"
avatar_path = "main.unavatar"
"#,
		)
		.unwrap();

		let first = crate::scene_cache_manifest_fingerprint_for_path(&manifest, &manifest_path);
		fs::write(&avatar_path, b"second export with more bytes").unwrap();
		let second = crate::scene_cache_manifest_fingerprint_for_path(&manifest, &manifest_path);
		let _ = fs::remove_dir_all(&root);

		assert_ne!(first, second);
	}

	#[test]
	fn dynamics_rule_transaction_preserves_order_and_rejects_partial_updates() {
		let root = tempfile::tempdir().unwrap();
		let path = root.path().join("edited.toml");
		let other = root.path().join("other.toml");
		let initial = "title = \"Physics rules\"\n[profile]\nid = \"physics-rules\"\n[custom]\nretained = true\n";
		fs::write(&path, initial).unwrap();
		fs::write(&other, initial).unwrap();
		let original = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let groups = serde_json::json!([
			{"source_id":"physbone:Hair", "solver":"xpbd", "constraint_iterations":7},
			{"source_id":"physbone:Tail", "solver":"verlet", "drag_scale":0.5}
		]);
		let rules = serde_json::json!([
			{"name":"broad", "source_id_contains":["Hair", "Tail"], "solver":"verlet", "drag_scale":0.75},
			{"name":"specific", "source_id_regex":["(?i)Hair/Tip$"], "solver":"xpbd", "constraint_iterations":9}
		]);
		let saved = super::update_avatar_setting_contents_locked(&path, &original, Some(&original.revision), |setting, manifest| {
			apply_avatar_setting_value(manifest, setting, "physics.dynamics.solver.group_overrides", groups.clone())?;
			apply_avatar_setting_value(manifest, setting, "physics.dynamics.solver.match_overrides", rules.clone())
		})
		.unwrap();
		let disk = crate::read_manifest_value(&path).unwrap();
		let solver = &disk["physics"]["dynamics"]["solver"];
		assert_eq!(serde_json::to_value(&solver["group_overrides"]).unwrap(), groups);
		assert_eq!(serde_json::to_value(&solver["match_overrides"]).unwrap(), rules);
		assert_eq!(saved.dynamics_group_overrides.len(), 2);
		assert_eq!(saved.dynamics_match_overrides.len(), 2);
		let before = fs::read(&path).unwrap();
		let stale = super::update_avatar_setting_contents_locked(&path, &original, Some(&original.revision), |_, _| {
			panic!("stale write must be rejected before applying changes")
		})
		.err()
		.expect("write must be rejected");
		assert!(stale.contains("profile_conflict"));
		assert_eq!(fs::read(&path).unwrap(), before);
		let invalid = super::update_avatar_setting_contents_locked(&path, &saved, Some(&saved.revision), |setting, manifest| {
			// A valid earlier batch change must not leak when a later rule fails validation.
			apply_avatar_setting_value(manifest, setting, "physics.dynamics.solver.group_overrides", serde_json::json!([]))?;
			apply_avatar_setting_value(
				manifest,
				setting,
				"physics.dynamics.solver.match_overrides",
				serde_json::json!([
					{"name":"invalid", "source_id_regex":["("]}
				]),
			)
		})
		.err()
		.expect("write must be rejected");
		assert!(invalid.contains("invalid regular expression"));
		assert_eq!(fs::read(&path).unwrap(), before);
		let incomplete = super::update_avatar_setting_contents_locked(&path, &saved, Some(&saved.revision), |setting, manifest| {
			apply_avatar_setting_value(
				manifest,
				setting,
				"physics.dynamics.solver.match_overrides",
				serde_json::json!([
					{"name":"first", "source_id_contains":["Hair"]},
					{"name":"editing", "source_id_contains":[], "source_id_regex":[], "solver":"xpbd", "constraint_iterations":9}
				]),
			)
		})
		.err()
		.expect("incomplete rule must not silently disappear");
		assert!(incomplete.contains("requires a source_id"));
		assert_eq!(fs::read(&path).unwrap(), before);
		let deleted = super::update_avatar_setting_contents_locked(&path, &saved, Some(&saved.revision), |setting, manifest| {
			apply_avatar_setting_value(manifest, setting, "physics.dynamics.solver.match_overrides", serde_json::json!([]))
		})
		.unwrap();
		assert!(deleted.dynamics_match_overrides.is_empty());
		assert_eq!(deleted.dynamics_group_overrides.len(), 2);
		let disk = crate::read_manifest_value(&path).unwrap();
		assert_eq!(
			serde_json::to_value(&disk["physics"]["dynamics"]["solver"]["group_overrides"]).unwrap(),
			groups
		);
		assert_eq!(disk["custom"]["retained"].as_bool(), Some(true));
		assert_eq!(fs::read_to_string(&other).unwrap(), initial);
	}

	#[test]
	fn dynamics_all_categories_disk_roundtrip_preserves_other_profile() {
		let nonce = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap()
			.as_nanos();
		let root = std::env::temp_dir().join(format!("una-physics-roundtrip-{}-{nonce}", std::process::id()));
		fs::create_dir(&root).unwrap();
		let path = root.join("edited.toml");
		let other = root.join("other.toml");
		let initial = "title = \"Physics audit\"\n[profile]\nid = \"physics-audit\"\n[custom]\nretained = \"unrelated value\"\n";
		fs::write(&path, initial).unwrap();
		fs::write(&other, initial).unwrap();
		let categories = ["hair", "ears", "tail", "cloth", "accessory", "soft_body", "other"];
		let values = [
			("damping_half_life_ms", serde_json::json!(123.0)),
			("bounce_scale", serde_json::json!(0.4)),
			("rest_response", serde_json::json!(0.2)),
			("shape_preservation", serde_json::json!(0.3)),
			("motion_coupling", serde_json::json!(0.6)),
			("stretch_range_scale", serde_json::json!(0.8)),
			("stretch_motion", serde_json::json!(0.7)),
			("xpbd_compliance", serde_json::json!(0.015)),
			("constraint_iterations", serde_json::json!(8)),
		];
		for category in categories {
			let setting = read_avatar_setting(&path, ProfileStorage::User).unwrap();
			let mut manifest = crate::read_manifest_value(&path).unwrap();
			let prefix = format!("physics.dynamics.solver.overrides.{category}");
			apply_avatar_setting_value(
				&mut manifest,
				&setting,
				&format!("{prefix}.mode"),
				serde_json::json!("override_xpbd"),
			)
			.unwrap();
			for (key, value) in &values {
				apply_avatar_setting_value(&mut manifest, &setting, &format!("{prefix}.{key}"), value.clone()).unwrap();
			}
			crate::write_manifest_value(&path, &manifest).unwrap();
			let reread = read_avatar_setting(&path, ProfileStorage::User).unwrap();
			let item = reread
				.dynamics_category_overrides
				.iter()
				.find(|item| item.category == category)
				.unwrap();
			assert_eq!(item.mode, "override_xpbd");
			assert_eq!(item.constraint_iterations, 8);
			assert!((item.damping_half_life_ms - 123.0).abs() < 1e-6);
			let disk = crate::read_manifest_value(&path).unwrap();
			let saved = disk["physics"]["dynamics"]["solver"]["overrides"]
				.as_array()
				.unwrap()
				.iter()
				.find(|item| item["category"].as_str() == Some(category))
				.unwrap();
			for (key, expected) in &values {
				let actual = serde_json::to_value(&saved[*key]).unwrap();
				assert!(
					(actual.as_f64().unwrap() - expected.as_f64().unwrap()).abs() < 1e-6,
					"{category}.{key}: {actual} != {expected}"
				);
			}
			assert_eq!(disk["custom"]["retained"].as_str(), Some("unrelated value"));
			assert_eq!(fs::read_to_string(&other).unwrap(), initial);
		}
		let before_invalid = fs::read(&path).unwrap();
		let setting = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		let mut manifest = crate::read_manifest_value(&path).unwrap();
		assert!(
			apply_avatar_setting_value(
				&mut manifest,
				&setting,
				"physics.dynamics.solver.overrides.ears.constraint_iterations",
				serde_json::json!(0)
			)
			.is_err()
		);
		assert_eq!(fs::read(&path).unwrap(), before_invalid);
		for category in categories {
			let setting = read_avatar_setting(&path, ProfileStorage::User).unwrap();
			let mut manifest = crate::read_manifest_value(&path).unwrap();
			apply_avatar_setting_value(
				&mut manifest,
				&setting,
				&format!("physics.dynamics.solver.overrides.{category}.mode"),
				serde_json::json!("authored"),
			)
			.unwrap();
			crate::write_manifest_value(&path, &manifest).unwrap();
		}
		let final_setting = read_avatar_setting(&path, ProfileStorage::User).unwrap();
		assert!(final_setting.dynamics_category_overrides.iter().all(|item| item.mode == "authored"));
		assert_eq!(fs::read_to_string(&other).unwrap(), initial);
		fs::remove_dir_all(&root).unwrap();
	}

	#[test]
	fn dynamics_category_override_setting_updates_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let ears_setting = setting
			.dynamics_category_overrides
			.iter()
			.find(|item| item.category == "ears")
			.expect("ears setting");
		let ears_json = serde_json::to_value(ears_setting).expect("ears setting json");
		assert!(ears_json.get("rest_response").is_some());
		assert!(ears_json.get("rest_response_configured").is_some());
		assert!(ears_json.get("authored_rest_response").is_some());
		assert!(ears_json.get("stiffness_hz").is_none());
		assert!(ears_json.get("stiffness_configured").is_none());
		assert!(ears_json.get("authored_stiffness_hz").is_none());
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.mode",
			serde_json::json!("override_xpbd"),
		)
		.unwrap();
		{
			let overrides = manifest
				.get("physics")
				.and_then(|v| v.get("dynamics"))
				.and_then(|v| v.get("solver"))
				.and_then(|v| v.get("overrides"))
				.and_then(toml::Value::as_array)
				.expect("overrides");
			let item = overrides[0].as_table().expect("override item");
			assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("xpbd"));
			assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.08).abs() < 1e-6);
			assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.06).abs() < 1e-6);
			assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.5).abs() < 1e-6);
			assert!((item.get("damping_half_life_ms").and_then(toml::Value::as_float).unwrap_or_default() - 95.0).abs() < 1e-6);
			assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.70).abs() < 1e-6);
			assert!((item.get("xpbd_compliance").and_then(toml::Value::as_float).unwrap_or_default() - 0.004).abs() < 1e-6);
			assert_eq!(item.get("constraint_iterations").and_then(toml::Value::as_integer), Some(6));
		}
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.xpbd_compliance",
			serde_json::json!(0.015),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.constraint_iterations",
			serde_json::json!(8),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.bounce_scale",
			serde_json::json!(0.35),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.rest_response",
			serde_json::json!(0.12),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.shape_preservation",
			serde_json::json!(0.09),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.motion_coupling",
			serde_json::json!(0.4),
		)
		.unwrap();

		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("overrides"))
			.and_then(toml::Value::as_array)
			.expect("overrides");
		assert!(manifest.get("physics").and_then(|v| v.get("spring_bone")).is_none());
		assert_eq!(overrides.len(), 1);
		let item = overrides[0].as_table().expect("override item");
		assert_eq!(item.get("category").and_then(toml::Value::as_str), Some("ears"));
		assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("xpbd"));
		assert!((item.get("xpbd_compliance").and_then(toml::Value::as_float).unwrap_or_default() - 0.015).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.35).abs() < 1e-6);
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.12).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.09).abs() < 1e-6);
		assert!(item.get("stiffness_hz").is_none());
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.4).abs() < 1e-6);
		assert_eq!(item.get("constraint_iterations").and_then(toml::Value::as_integer), Some(8));

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.preset",
			serde_json::json!("snappy"),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("overrides"))
			.and_then(toml::Value::as_array)
			.expect("overrides");
		let item = overrides[0].as_table().expect("override item");
		assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("xpbd"));
		assert_eq!(item.get("constraint_iterations").and_then(toml::Value::as_integer), Some(7));
		assert!((item.get("damping_half_life_ms").and_then(toml::Value::as_float).unwrap_or_default() - 55.0).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.50).abs() < 1e-6);
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.18).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.15).abs() < 1e-6);
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.75).abs() < 1e-6);
		assert!(item.get("stiffness_hz").is_none());

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.mode",
			serde_json::json!("override_verlet"),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("overrides"))
			.and_then(toml::Value::as_array)
			.expect("overrides");
		let item = overrides[0].as_table().expect("override item");
		assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("verlet"));
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.08).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.06).abs() < 1e-6);
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.5).abs() < 1e-6);
		assert!((item.get("damping_half_life_ms").and_then(toml::Value::as_float).unwrap_or_default() - 95.0).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.70).abs() < 1e-6);

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.preset",
			serde_json::json!("soft"),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("overrides"))
			.and_then(toml::Value::as_array)
			.expect("overrides");
		let item = overrides[0].as_table().expect("override item");
		assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("verlet"));
		assert!((item.get("damping_half_life_ms").and_then(toml::Value::as_float).unwrap_or_default() - 160.0).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.45).abs() < 1e-6);
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.02).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.015).abs() < 1e-6);
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.30).abs() < 1e-6);
		assert!(item.get("xpbd_compliance").is_none());
		assert!(item.get("constraint_iterations").is_none());

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.ears.mode",
			serde_json::json!("authored"),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("overrides"))
			.and_then(toml::Value::as_array)
			.expect("overrides");
		assert!(overrides.is_empty());
	}

	#[test]
	fn soft_body_recommended_preset_writes_unphysics_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		assert!(setting.dynamics_category_overrides.iter().any(|item| item.category == "soft_body"));
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.soft_body.mode",
			serde_json::json!("override_verlet"),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("overrides"))
			.and_then(toml::Value::as_array)
			.expect("overrides");
		let item = overrides[0].as_table().expect("override item");
		assert_eq!(item.get("category").and_then(toml::Value::as_str), Some("soft_body"));
		assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("verlet"));
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.035).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.018).abs() < 1e-6);
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.52).abs() < 1e-6);
		assert!((item.get("damping_half_life_ms").and_then(toml::Value::as_float).unwrap_or_default() - 140.0).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.55).abs() < 1e-6);

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.overrides.soft_body.preset",
			serde_json::json!("lively"),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("overrides"))
			.and_then(toml::Value::as_array)
			.expect("overrides");
		let item = overrides[0].as_table().expect("override item");
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.025).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.012).abs() < 1e-6);
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.42).abs() < 1e-6);
		assert!((item.get("damping_half_life_ms").and_then(toml::Value::as_float).unwrap_or_default() - 180.0).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.75).abs() < 1e-6);
	}

	#[test]
	fn dynamics_group_overrides_survive_runtime_setting_payload() {
		let path = std::env::temp_dir().join(format!("un-avatar-group-override-profile-{}.toml", std::process::id()));
		fs::write(
			&path,
			r#"title = "Group Override Test"
avatar_path = "target/tmp/usagi.unavatar"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120

[[physics.dynamics.solver.overrides]]
category = "ears"
solver = "xpbd"
rest_response = 0.03

[[physics.dynamics.solver.match_overrides]]
name = "soft cape"
source_id_contains = ["cape"]
source_id_regex = ["(?i)ribbon"]
solver = "verlet"
rest_response = 0.07
shape_preservation = 0.04
bounce_scale = 0.7
stretch_range_scale = 0.5
stretch_motion = 0.4
motion_coupling = 0.3
drag_scale = 0.6

[[physics.dynamics.solver.group_overrides]]
source_id = "physbone:Armature/Hips/Spine/Chest/Neck/Head/Bone"
solver = "verlet"
rest_response = 0.12
shape_preservation = 0.09
bounce_scale = 0.8
motion_coupling = 0.45
drag_scale = 1.4
"#,
		)
		.unwrap();
		let setting = read_avatar_setting(&path, ProfileStorage::User).expect("setting");
		assert_eq!(setting.dynamics_match_overrides.len(), 1);
		assert_eq!(setting.dynamics_group_overrides.len(), 1);
		let renderer_setting: RendererDynamicsSetting =
			serde_json::from_value(serde_json::to_value(&setting).expect("json")).expect("renderer setting");
		let physics = renderer_dynamics_physics_config(&renderer_setting).expect("physics config");
		assert_eq!(physics.match_overrides.len(), 1);
		assert_eq!(physics.match_overrides[0].name, "soft cape");
		assert_eq!(physics.match_overrides[0].source_id_contains, ["cape"]);
		assert_eq!(physics.match_overrides[0].source_id_regex, ["(?i)ribbon"]);
		assert_eq!(physics.match_overrides[0].params.solver.as_deref(), Some("verlet"));
		assert_eq!(physics.match_overrides[0].params.rest_response, Some(0.07));
		assert_eq!(physics.match_overrides[0].params.shape_preservation, Some(0.04));
		assert_eq!(physics.match_overrides[0].params.bounce_scale, Some(0.7));
		assert_eq!(physics.match_overrides[0].params.stretch_range_scale, Some(0.5));
		assert_eq!(physics.match_overrides[0].params.stretch_motion, Some(0.4));
		assert_eq!(physics.match_overrides[0].params.motion_coupling, Some(0.3));
		assert_eq!(physics.match_overrides[0].params.drag_scale, Some(0.6));
		assert_eq!(physics.group_overrides.len(), 1);
		assert_eq!(
			physics.group_overrides[0].source_id,
			"physbone:Armature/Hips/Spine/Chest/Neck/Head/Bone"
		);
		assert_eq!(physics.group_overrides[0].params.solver.as_deref(), Some("verlet"));
		assert_eq!(physics.group_overrides[0].params.rest_response, Some(0.12));
		assert_eq!(physics.group_overrides[0].params.shape_preservation, Some(0.09));
		assert_eq!(physics.group_overrides[0].params.bounce_scale, Some(0.8));
		assert_eq!(physics.group_overrides[0].params.motion_coupling, Some(0.45));
		assert_eq!(physics.group_overrides[0].params.drag_scale, Some(1.4));
		let _ = fs::remove_file(path);
	}

	#[test]
	fn dynamics_collider_augment_overrides_survive_runtime_setting_payload() {
		let path = std::env::temp_dir().join(format!("un-avatar-collider-augment-profile-{}.toml", std::process::id()));
		fs::write(
			&path,
			r#"title = "Collider Augment Test"
avatar_path = "target/tmp/usagi.unavatar"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120

[[physics.dynamics.solver.collider_augment_overrides]]
name = " cloth body "
source_id_contains = [" cloth source ", "", "cloth panel"]
collider_path_contains = [" torso collider ", "limb collider"]

[[physics.dynamics.solver.collider_augment_overrides]]
name = "incomplete"
source_id_contains = ["cloth source"]
"#,
		)
		.unwrap();
		let setting = read_avatar_setting(&path, ProfileStorage::User).expect("setting");
		assert_eq!(setting.dynamics_collider_augment_overrides.len(), 1);
		assert_eq!(setting.dynamics_collider_augment_overrides[0].name, "cloth body");
		assert_eq!(
			setting.dynamics_collider_augment_overrides[0].source_id_contains,
			["cloth source", "cloth panel"]
		);
		assert_eq!(
			setting.dynamics_collider_augment_overrides[0].collider_path_contains,
			["torso collider", "limb collider"]
		);
		let renderer_setting: RendererDynamicsSetting =
			serde_json::from_value(serde_json::to_value(&setting).expect("json")).expect("renderer setting");
		let physics = renderer_dynamics_physics_config(&renderer_setting).expect("physics config");
		assert_eq!(physics.collider_augment_overrides.len(), 1);
		assert_eq!(physics.collider_augment_overrides[0].name, "cloth body");
		assert_eq!(
			physics.collider_augment_overrides[0].source_id_contains,
			["cloth source", "cloth panel"]
		);
		assert_eq!(
			physics.collider_augment_overrides[0].collider_path_contains,
			["torso collider", "limb collider"]
		);
		let _ = fs::remove_file(path);
	}

	#[test]
	fn dynamics_surface_constraints_survive_runtime_setting_payload() {
		let path = std::env::temp_dir().join(format!("un-avatar-surface-constraints-profile-{}.toml", std::process::id()));
		fs::write(
			&path,
			r#"title = "Surface Constraint Test"
avatar_path = "target/tmp/usagi.unavatar"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120

[physics.dynamics.solver.surface_constraints]
enabled = false
topology_max_edge_distance_m = 0.04
topology_max_mean_edge_distance_m = 0.02
spatial_max_distance_m = 0.01
topology_stiffness = 0.25
spatial_stiffness = 0.8
min_edge_count = 4
"#,
		)
		.unwrap();
		let setting = read_avatar_setting(&path, ProfileStorage::User).expect("setting");
		assert!(!setting.dynamics_surface_constraints_enabled);
		assert!((setting.dynamics_surface_constraint_topology_max_edge_distance_m - 0.04).abs() < 1e-6);
		assert!((setting.dynamics_surface_constraint_topology_max_mean_edge_distance_m - 0.02).abs() < 1e-6);
		assert!((setting.dynamics_surface_constraint_spatial_max_distance_m - 0.01).abs() < 1e-6);
		assert!((setting.dynamics_surface_constraint_topology_stiffness - 0.25).abs() < 1e-6);
		assert!((setting.dynamics_surface_constraint_spatial_stiffness - 0.8).abs() < 1e-6);
		assert_eq!(setting.dynamics_surface_constraint_min_edge_count, 4);
		let renderer_setting: RendererDynamicsSetting =
			serde_json::from_value(serde_json::to_value(&setting).expect("json")).expect("renderer setting");
		let physics = renderer_dynamics_physics_config(&renderer_setting).expect("physics config");
		assert!(!physics.surface_constraints_enabled);
		assert!((physics.surface_constraint_topology_max_edge_distance_m - 0.04).abs() < 1e-6);
		assert!((physics.surface_constraint_topology_max_mean_edge_distance_m - 0.02).abs() < 1e-6);
		assert!((physics.surface_constraint_spatial_max_distance_m - 0.01).abs() < 1e-6);
		assert!((physics.surface_constraint_topology_stiffness - 0.25).abs() < 1e-6);
		assert!((physics.surface_constraint_spatial_stiffness - 0.8).abs() < 1e-6);
		assert_eq!(physics.surface_constraint_min_edge_count, 4);
		let _ = fs::remove_file(path);
	}

	#[test]
	fn dynamics_surface_constraints_setting_updates_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120
"#,
			Path::new("test.toml"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.surface_constraints",
			serde_json::json!({
				"enabled": false,
				"topology_max_edge_distance_m": 0.04,
				"topology_max_mean_edge_distance_m": 0.02,
				"spatial_max_distance_m": 0.01,
				"topology_stiffness": 0.25,
				"spatial_stiffness": 0.8,
				"min_edge_count": 4
			}),
		)
		.unwrap();
		let surface = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("surface_constraints"))
			.and_then(toml::Value::as_table)
			.expect("surface_constraints");
		assert_eq!(surface.get("enabled").and_then(toml::Value::as_bool), Some(false));
		assert!(
			(surface
				.get("topology_max_edge_distance_m")
				.and_then(toml::Value::as_float)
				.unwrap_or_default()
				- 0.04)
				.abs()
				< 1e-6
		);
		assert!(
			(surface
				.get("topology_max_mean_edge_distance_m")
				.and_then(toml::Value::as_float)
				.unwrap_or_default()
				- 0.02)
				.abs()
				< 1e-6
		);
		assert!(
			(surface
				.get("spatial_max_distance_m")
				.and_then(toml::Value::as_float)
				.unwrap_or_default()
				- 0.01)
				.abs()
				< 1e-6
		);
		assert!(
			(surface
				.get("topology_stiffness")
				.and_then(toml::Value::as_float)
				.unwrap_or_default()
				- 0.25)
				.abs()
				< 1e-6
		);
		assert!((surface.get("spatial_stiffness").and_then(toml::Value::as_float).unwrap_or_default() - 0.8).abs() < 1e-6);
		assert_eq!(surface.get("min_edge_count").and_then(toml::Value::as_integer), Some(4));
	}

	#[test]
	fn dynamics_mesh_cloth_assist_survives_runtime_setting_payload() {
		let path = std::env::temp_dir().join(format!("un-avatar-mesh-cloth-assist-profile-{}.toml", std::process::id()));
		fs::write(
			&path,
			r#"title = "Mesh Cloth Assist Test"
avatar_path = "target/tmp/usagi.unavatar"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120

[physics.dynamics.solver.mesh_cloth_assist]
enabled = true
body_dominance_threshold = 0.7
min_existing_dynamic_weight = 0.02
seed_missing_dynamic_influence = true
max_assist_weight = 0.45
mesh_path_contains = ["Cloth_Panel", " Cloth "]
"#,
		)
		.unwrap();
		let setting = read_avatar_setting(&path, ProfileStorage::User).expect("setting");
		let assist = setting.dynamics_mesh_cloth_assist.as_ref().expect("mesh cloth assist");
		assert!(assist.enabled);
		assert!((assist.body_dominance_threshold - 0.7).abs() < 1e-6);
		assert!((assist.min_existing_dynamic_weight - 0.02).abs() < 1e-6);
		assert!(assist.seed_missing_dynamic_influence);
		assert!((assist.max_assist_weight - 0.45).abs() < 1e-6);
		assert_eq!(assist.mesh_path_contains, ["Cloth_Panel", "Cloth"]);
		let renderer_setting: RendererDynamicsSetting =
			serde_json::from_value(serde_json::to_value(&setting).expect("json")).expect("renderer setting");
		let physics = renderer_dynamics_physics_config(&renderer_setting).expect("physics config");
		let assist = physics.mesh_cloth_assist.expect("runtime mesh cloth assist");
		assert!(assist.enabled);
		assert_eq!(assist.mesh_path_contains, ["Cloth_Panel", "Cloth"]);
		let _ = fs::remove_file(path);
	}

	#[test]
	fn dynamics_mesh_cloth_assist_setting_updates_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120
"#,
			Path::new("test.toml"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.mesh_cloth_assist",
			serde_json::json!({
				"enabled": true,
				"body_dominance_threshold": 0.72,
				"min_existing_dynamic_weight": 0.03,
				"seed_missing_dynamic_influence": false,
				"max_assist_weight": 0.5,
				"mesh_path_contains": [" Cloth_Panel ", "", "Cloth"]
			}),
		)
		.unwrap();
		let assist = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("mesh_cloth_assist"))
			.and_then(toml::Value::as_table)
			.expect("mesh_cloth_assist");
		assert_eq!(assist.get("enabled").and_then(toml::Value::as_bool), Some(true));
		assert!(
			(assist
				.get("body_dominance_threshold")
				.and_then(toml::Value::as_float)
				.unwrap_or_default()
				- 0.72)
				.abs()
				< 1e-6
		);
		assert!(
			(assist
				.get("min_existing_dynamic_weight")
				.and_then(toml::Value::as_float)
				.unwrap_or_default()
				- 0.03)
				.abs()
				< 1e-6
		);
		assert_eq!(
			assist.get("seed_missing_dynamic_influence").and_then(toml::Value::as_bool),
			Some(false)
		);
		assert!((assist.get("max_assist_weight").and_then(toml::Value::as_float).unwrap_or_default() - 0.5).abs() < 1e-6);
		let mesh_paths = assist
			.get("mesh_path_contains")
			.and_then(toml::Value::as_array)
			.expect("mesh_path_contains");
		assert_eq!(mesh_paths.len(), 2);
		assert_eq!(mesh_paths[0].as_str(), Some("Cloth_Panel"));
		assert_eq!(mesh_paths[1].as_str(), Some("Cloth"));

		let error = apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.mesh_cloth_assist.max_assist_weight",
			serde_json::json!(2.0),
		)
		.unwrap_err();
		assert!(error.contains("max_assist_weight must be in [0, 0.95]"));
	}

	#[test]
	fn dynamics_collider_augment_override_setting_updates_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120
"#,
			Path::new("test.toml"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.collider_augment_overrides",
			serde_json::json!([
				{
					"name": " body colliders ",
					"source_id_contains": [" cloth source ", "", "cloth panel"],
					"collider_path_contains": [" torso collider ", "limb collider"]
				}
			]),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("collider_augment_overrides"))
			.and_then(toml::Value::as_array)
			.expect("collider_augment_overrides");
		assert_eq!(overrides.len(), 1);
		let item = overrides[0].as_table().expect("collider augment override table");
		assert_eq!(item.get("name").and_then(toml::Value::as_str), Some("body colliders"));
		assert_eq!(
			item.get("source_id_contains")
				.and_then(toml::Value::as_array)
				.map(|items| items.iter().filter_map(toml::Value::as_str).collect::<Vec<_>>()),
			Some(vec!["cloth source", "cloth panel"])
		);
		assert_eq!(
			item.get("collider_path_contains")
				.and_then(toml::Value::as_array)
				.map(|items| items.iter().filter_map(toml::Value::as_str).collect::<Vec<_>>()),
			Some(vec!["torso collider", "limb collider"])
		);

		let before = manifest.clone();
		for incomplete in [
			serde_json::json!({"source_id_contains": ["cloth source"]}),
			serde_json::json!({"collider_path_contains": ["torso"]}),
			serde_json::json!({"source_id_contains": ["cloth source"], "collider_path_contains": [" "]}),
		] {
			let error = apply_avatar_setting_value(
				&mut manifest,
				&setting,
				"physics.dynamics.solver.collider_augment_overrides",
				serde_json::json!([{"source_id_contains": ["hair"], "collider_path_contains": ["head"]}, incomplete]),
			)
			.unwrap_err();
			assert!(error.contains("requires non-empty"));
			assert_eq!(manifest, before, "incomplete rule must not replace existing rules");
		}

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.collider_augment_overrides",
			serde_json::json!([]),
		)
		.unwrap();
		assert!(
			manifest
				.get("physics")
				.and_then(|v| v.get("dynamics"))
				.and_then(|v| v.get("solver"))
				.and_then(|v| v.get("collider_augment_overrides"))
				.is_none()
		);
	}

	#[test]
	fn dynamics_group_override_setting_updates_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120
"#,
			Path::new("test.toml"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.group_overrides",
			serde_json::json!([
				{
					"sourceId": " physbone:Armature/Hips/Spine/Chest/Neck/Head/Bone ",
					"solver": "xpbd",
					"rest_response": 0.07,
					"shape_preservation": 0.04,
					"bounce_scale": 0.65,
					"motion_coupling": 0.3,
					"drag_scale": 0.75,
					"xpbd_compliance": 0.12,
					"constraint_iterations": 6
				},
				{
					"source_id": "   ",
					"solver": "verlet"
				}
			]),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("group_overrides"))
			.and_then(toml::Value::as_array)
			.expect("group_overrides");
		assert_eq!(overrides.len(), 1);
		let item = overrides[0].as_table().expect("group override table");
		assert_eq!(
			item.get("source_id").and_then(toml::Value::as_str),
			Some("physbone:Armature/Hips/Spine/Chest/Neck/Head/Bone")
		);
		assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("xpbd"));
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.07).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.04).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.65).abs() < 1e-6);
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.3).abs() < 1e-6);
		assert!((item.get("drag_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.75).abs() < 1e-6);
		assert!((item.get("xpbd_compliance").and_then(toml::Value::as_float).unwrap_or_default() - 0.12).abs() < 1e-6);
		assert_eq!(item.get("constraint_iterations").and_then(toml::Value::as_integer), Some(6));

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.group_overrides",
			serde_json::json!([]),
		)
		.unwrap();
		assert!(
			manifest
				.get("physics")
				.and_then(|v| v.get("dynamics"))
				.and_then(|v| v.get("solver"))
				.and_then(|v| v.get("group_overrides"))
				.is_none()
		);
	}

	#[test]
	fn dynamics_match_override_setting_updates_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[physics.dynamics]
enabled = true

[physics.dynamics.solver]
simulation_hz = 120
"#,
			Path::new("test.toml"),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.match_overrides",
			serde_json::json!([
				{
					"name": " cape and ribbons ",
					"source_id_contains": [" cape ", "", "skirt"],
					"source_id_regex": [" (?i)ribbon "],
					"solver": "xpbd",
					"rest_response": 0.06,
					"shape_preservation": 0.025,
					"bounce_scale": 0.7,
					"stretch_range_scale": 0.55,
					"stretch_motion": 0.35,
					"motion_coupling": 0.28,
					"drag_scale": 0.6,
					"xpbd_compliance": 0.02,
					"constraint_iterations": 5
				}
			]),
		)
		.unwrap();
		let overrides = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(|v| v.get("match_overrides"))
			.and_then(toml::Value::as_array)
			.expect("match_overrides");
		assert_eq!(overrides.len(), 1);
		let item = overrides[0].as_table().expect("match override table");
		assert_eq!(item.get("name").and_then(toml::Value::as_str), Some("cape and ribbons"));
		assert_eq!(item.get("solver").and_then(toml::Value::as_str), Some("xpbd"));
		assert_eq!(
			item.get("source_id_contains")
				.and_then(toml::Value::as_array)
				.map(|items| items.iter().filter_map(toml::Value::as_str).collect::<Vec<_>>()),
			Some(vec!["cape", "skirt"])
		);
		assert_eq!(
			item.get("source_id_regex")
				.and_then(toml::Value::as_array)
				.map(|items| items.iter().filter_map(toml::Value::as_str).collect::<Vec<_>>()),
			Some(vec!["(?i)ribbon"])
		);
		assert!((item.get("rest_response").and_then(toml::Value::as_float).unwrap_or_default() - 0.06).abs() < 1e-6);
		assert!((item.get("shape_preservation").and_then(toml::Value::as_float).unwrap_or_default() - 0.025).abs() < 1e-6);
		assert!((item.get("bounce_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.7).abs() < 1e-6);
		assert!((item.get("stretch_range_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.55).abs() < 1e-6);
		assert!((item.get("stretch_motion").and_then(toml::Value::as_float).unwrap_or_default() - 0.35).abs() < 1e-6);
		assert!((item.get("motion_coupling").and_then(toml::Value::as_float).unwrap_or_default() - 0.28).abs() < 1e-6);
		assert!((item.get("drag_scale").and_then(toml::Value::as_float).unwrap_or_default() - 0.6).abs() < 1e-6);
		assert!((item.get("xpbd_compliance").and_then(toml::Value::as_float).unwrap_or_default() - 0.02).abs() < 1e-6);
		assert_eq!(item.get("constraint_iterations").and_then(toml::Value::as_integer), Some(5));

		let before = manifest.clone();
		for draft in [serde_json::json!({"name": "draft rule"}), serde_json::json!({})] {
			let error = apply_avatar_setting_value(
				&mut manifest,
				&setting,
				"physics.dynamics.solver.match_overrides",
				serde_json::json!([{"source_id_contains": ["new"]}, draft]),
			)
			.expect_err("a missing matcher must reject the whole change");
			assert!(error.contains("match_overrides[1] requires a source_id"));
			assert_eq!(manifest, before);
		}

		let error = apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.match_overrides",
			serde_json::json!([
				{
					"name": "broken",
					"source_id_regex": ["("]
				}
			]),
		)
		.expect_err("invalid regex should be rejected on Supervisor save");
		assert!(error.contains("invalid regular expression"));

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.match_overrides",
			serde_json::json!([]),
		)
		.unwrap();
		assert!(
			manifest
				.get("physics")
				.and_then(|v| v.get("dynamics"))
				.and_then(|v| v.get("solver"))
				.and_then(|v| v.get("match_overrides"))
				.is_none()
		);
	}

	#[test]
	fn spring_bone_solver_edits_migrate_legacy_table_to_v2_schema() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"

[physics.spring_bone]
simulation_hz = 120.0
substeps = 3

[[physics.spring_bone.overrides]]
category = "hair"
solver = "xpbd"
damping_half_life_ms = 90.0
xpbd_compliance = 0.02
constraint_iterations = 6
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"physics.dynamics.solver.simulation_hz",
			serde_json::json!(144.0),
		)
		.unwrap();

		assert!(manifest.get("physics").and_then(|v| v.get("spring_bone")).is_none());
		let solver = manifest
			.get("physics")
			.and_then(|v| v.get("dynamics"))
			.and_then(|v| v.get("solver"))
			.and_then(toml::Value::as_table)
			.expect("v2 dynamics solver");
		assert_eq!(solver.get("simulation_hz").and_then(toml::Value::as_float), Some(144.0));
		assert_eq!(solver.get("substeps").and_then(toml::Value::as_integer), Some(3));
		let overrides = solver
			.get("overrides")
			.and_then(toml::Value::as_array)
			.expect("legacy overrides migrated");
		assert_eq!(overrides.len(), 1);
		assert_eq!(overrides[0].get("category").and_then(toml::Value::as_str), Some("hair"));
		assert_eq!(overrides[0].get("solver").and_then(toml::Value::as_str), Some("xpbd"));
	}

	#[test]
	fn avatar_outline_setting_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.outline.policy",
			serde_json::json!("override"),
		)
		.unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.avatar.outline.type", serde_json::json!("double")).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.avatar.outline.width", serde_json::json!(0.004)).unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.outline.color",
			serde_json::json!([0.02, 0.01, 0.03]),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.outline.lighting_mix",
			serde_json::json!(0.25),
		)
		.unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.avatar.outline.roundness", serde_json::json!(0.75)).unwrap();

		let outline = manifest
			.get("effects")
			.and_then(toml::Value::as_table)
			.and_then(|effects| effects.get("avatar"))
			.and_then(toml::Value::as_table)
			.and_then(|avatar| avatar.get("outline"))
			.and_then(toml::Value::as_table)
			.expect("effects.avatar.outline table");
		assert_eq!(outline.get("policy").and_then(toml::Value::as_str), Some("override"));
		assert_eq!(outline.get("type").and_then(toml::Value::as_str), Some("double"));
		assert!((outline.get("width").and_then(toml::Value::as_float).unwrap_or_default() - 0.004).abs() < 1e-6);
		assert!((outline.get("lighting_mix").and_then(toml::Value::as_float).unwrap_or_default() - 0.25).abs() < 1e-6);
		assert!((outline.get("roundness").and_then(toml::Value::as_float).unwrap_or_default() - 0.75).abs() < 1e-6);
		let color = outline
			.get("color")
			.and_then(toml::Value::as_array)
			.map(|values| values.iter().filter_map(toml::Value::as_float).collect::<Vec<_>>())
			.expect("outline color");
		assert_eq!(color.len(), 3);
		assert!((color[0] - 0.02).abs() < 1e-6);
		assert!((color[1] - 0.01).abs() < 1e-6);
		assert!((color[2] - 0.03).abs() < 1e-6);
	}

	#[test]
	fn avatar_outline_authored_legacy_value_migrates_to_off() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.outline.policy",
			serde_json::json!("authored"),
		)
		.unwrap();

		let policy = manifest
			.get("effects")
			.and_then(toml::Value::as_table)
			.and_then(|effects| effects.get("avatar"))
			.and_then(toml::Value::as_table)
			.and_then(|avatar| avatar.get("outline"))
			.and_then(toml::Value::as_table)
			.and_then(|outline| outline.get("policy"))
			.and_then(toml::Value::as_str);
		assert_eq!(policy, Some("off"));
	}

	#[test]
	fn avatar_outline_legacy_mtoon_type_migrates_to_silhouette() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "effects.avatar.outline.type", serde_json::json!("mtoon")).unwrap();

		let outline_type = manifest
			.get("effects")
			.and_then(toml::Value::as_table)
			.and_then(|effects| effects.get("avatar"))
			.and_then(toml::Value::as_table)
			.and_then(|avatar| avatar.get("outline"))
			.and_then(toml::Value::as_table)
			.and_then(|outline| outline.get("type"))
			.and_then(toml::Value::as_str);
		assert_eq!(outline_type, Some("silhouette"));
	}

	#[test]
	fn environment_color_setting_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "environment.color.exposure", serde_json::json!(0.25)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "environment.color.contrast", serde_json::json!(1.2)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "environment.color.saturation", serde_json::json!(0.8)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "environment.color.look", serde_json::json!("film")).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "environment.color.intensity", serde_json::json!(0.45)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "environment.color.temperature", serde_json::json!(0.2)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "environment.color.tint", serde_json::json!(-0.15)).unwrap();

		let color = manifest
			.get("environment")
			.and_then(toml::Value::as_table)
			.and_then(|environment| environment.get("color"))
			.and_then(toml::Value::as_table)
			.expect("environment.color table");
		assert!((color.get("exposure").and_then(toml::Value::as_float).unwrap_or_default() - 0.25).abs() < 1e-6);
		assert!((color.get("contrast").and_then(toml::Value::as_float).unwrap_or_default() - 1.2).abs() < 1e-6);
		assert!((color.get("saturation").and_then(toml::Value::as_float).unwrap_or_default() - 0.8).abs() < 1e-6);
		assert_eq!(color.get("look").and_then(toml::Value::as_str), Some("film"));
		assert!((color.get("intensity").and_then(toml::Value::as_float).unwrap_or_default() - 0.45).abs() < 1e-6);
		assert!((color.get("temperature").and_then(toml::Value::as_float).unwrap_or_default() - 0.2).abs() < 1e-6);
		assert!((color.get("tint").and_then(toml::Value::as_float).unwrap_or_default() + 0.15).abs() < 1e-6);
	}

	#[test]
	fn bloom_setting_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.bloom.enabled", serde_json::json!(true)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.bloom.strength", serde_json::json!(0.4)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.bloom.threshold", serde_json::json!(0.9)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.bloom.radius", serde_json::json!(12.0)).unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.post.bloom.quality",
			serde_json::json!("high_quality"),
		)
		.unwrap();

		let bloom = manifest
			.get("effects")
			.and_then(toml::Value::as_table)
			.and_then(|effects| effects.get("post"))
			.and_then(toml::Value::as_table)
			.and_then(|post| post.get("bloom"))
			.and_then(toml::Value::as_table)
			.expect("effects.post.bloom table");
		assert_eq!(bloom.get("enabled").and_then(toml::Value::as_bool), Some(true));
		assert!((bloom.get("strength").and_then(toml::Value::as_float).unwrap_or_default() - 0.4).abs() < 1e-6);
		assert!((bloom.get("threshold").and_then(toml::Value::as_float).unwrap_or_default() - 0.9).abs() < 1e-6);
		assert!((bloom.get("radius").and_then(toml::Value::as_float).unwrap_or_default() - 12.0).abs() < 1e-6);
		assert_eq!(bloom.get("quality").and_then(toml::Value::as_str), Some("high_quality"));
	}

	#[test]
	fn ssao_setting_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.ssao.enabled", serde_json::json!(true)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.ssao.strength", serde_json::json!(0.25)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.ssao.radius", serde_json::json!(4.0)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.ssao.bias", serde_json::json!(0.001)).unwrap();
		apply_avatar_setting_value(&mut manifest, &setting, "effects.post.ssao.range", serde_json::json!(0.03)).unwrap();

		let ssao = manifest
			.get("effects")
			.and_then(toml::Value::as_table)
			.and_then(|effects| effects.get("post"))
			.and_then(toml::Value::as_table)
			.and_then(|post| post.get("ssao"))
			.and_then(toml::Value::as_table)
			.expect("effects.post.ssao table");
		assert_eq!(ssao.get("enabled").and_then(toml::Value::as_bool), Some(true));
		assert!((ssao.get("strength").and_then(toml::Value::as_float).unwrap_or_default() - 0.25).abs() < 1e-6);
		assert!((ssao.get("radius").and_then(toml::Value::as_float).unwrap_or_default() - 4.0).abs() < 1e-6);
		assert!((ssao.get("bias").and_then(toml::Value::as_float).unwrap_or_default() - 0.001).abs() < 1e-6);
		assert!((ssao.get("range").and_then(toml::Value::as_float).unwrap_or_default() - 0.03).abs() < 1e-6);
	}

	#[test]
	fn contact_shadow_setting_updates_write_expected_manifest_values() {
		let setting = read_avatar_setting(&repo_root().join("profiles").join("main.toml"), ProfileStorage::Seed).unwrap();
		let mut manifest = parse_manifest_value(
			r#"title = "Test"

[profile]
id = "test"
"#,
			Path::new("test.toml"),
		)
		.unwrap();

		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.contact_shadow.enabled",
			serde_json::json!(true),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.contact_shadow.strength",
			serde_json::json!(0.4),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.contact_shadow.radius",
			serde_json::json!(0.7),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.contact_shadow.softness",
			serde_json::json!(2.0),
		)
		.unwrap();
		apply_avatar_setting_value(
			&mut manifest,
			&setting,
			"effects.avatar.contact_shadow.height",
			serde_json::json!(0.02),
		)
		.unwrap();

		let shadow = manifest
			.get("effects")
			.and_then(toml::Value::as_table)
			.and_then(|effects| effects.get("avatar"))
			.and_then(toml::Value::as_table)
			.and_then(|avatar| avatar.get("contact_shadow"))
			.and_then(toml::Value::as_table)
			.expect("effects.avatar.contact_shadow table");
		assert_eq!(shadow.get("enabled").and_then(toml::Value::as_bool), Some(true));
		assert!((shadow.get("strength").and_then(toml::Value::as_float).unwrap_or_default() - 0.4).abs() < 1e-6);
		assert!((shadow.get("radius").and_then(toml::Value::as_float).unwrap_or_default() - 0.7).abs() < 1e-6);
		assert!((shadow.get("softness").and_then(toml::Value::as_float).unwrap_or_default() - 2.0).abs() < 1e-6);
		assert!((shadow.get("height").and_then(toml::Value::as_float).unwrap_or_default() - 0.02).abs() < 1e-6);
	}

	#[test]
	fn diagnostics_export_paths_parse_timestamp_and_archive_name() {
		let path = Path::new("target/tmp/diagnostics/un-avatar-supervisor-1715000000.json");
		assert_eq!(diagnostics_generated_at_secs(path), Some(1_715_000_000));
		assert_eq!(
			diagnostics_archive_path(path),
			Path::new("target/tmp/diagnostics/un-avatar-supervisor-1715000000.zip")
		);
	}

	#[test]
	fn spout_dimension_validation_bounds_runtime_presets() {
		assert_eq!(validate_spout_dimension(None, "width").unwrap(), None);
		assert_eq!(validate_spout_dimension(Some(1280), "width").unwrap(), Some(1280));
		assert!(validate_spout_dimension(Some(0), "width").is_err());
		assert!(validate_spout_dimension(Some(8193), "height").is_err());
	}

	#[test]
	fn spout_runtime_note_reports_sender_not_initialized() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.spout_sender_initialized = Some(false);

		assert_eq!(spout_runtime_note(&telemetry).as_deref(), Some("Spout2 sender is not initialized"));
	}

	#[test]
	fn spout_runtime_note_allows_delayed_sender_initialization() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.spout_frames_attempted = 0;
		telemetry.spout_sender_initialized = None;
		telemetry.spout_sender_width = None;
		telemetry.spout_sender_height = None;

		assert_eq!(
			spout_runtime_note(&telemetry),
			None,
			"Spout2 sender state may be unknown before the first runtime output frame because renderer-local startup presentation must not create or publish a sender"
		);
	}

	#[test]
	fn spout_runtime_note_reports_sender_size_mismatch() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.spout_sender_width = Some(640);
		telemetry.spout_sender_height = Some(360);

		assert_eq!(
			spout_runtime_note(&telemetry).as_deref(),
			Some("Spout2 sender size 640 x 360 differs from requested 1280 x 720")
		);
	}

	#[test]
	fn spout_runtime_note_prioritizes_send_failures() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.spout_consecutive_failures = 3;
		telemetry.spout_sender_initialized = Some(false);

		assert_eq!(
			spout_runtime_note(&telemetry).as_deref(),
			Some("Spout2 send failed for 3 consecutive frame(s)")
		);
	}

	#[test]
	fn texture_runtime_note_reports_bc_unavailable_fallback() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.texture_compression = Some("auto".to_string());
		telemetry.texture_summary = Some(TextureRuntimeSummary {
			image_count: 2,
			compression_bc_supported: false,
			compression_fallback_count: 2,
			..TextureRuntimeSummary::default()
		});

		assert_eq!(
			texture_runtime_note(&telemetry).as_deref(),
			Some("Texture compression fell back to RGBA for 2 image(s) because BC upload is unavailable")
		);
	}

	#[test]
	fn texture_runtime_note_reports_partial_fallback() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.texture_compression = Some("advanced".to_string());
		telemetry.texture_summary = Some(TextureRuntimeSummary {
			image_count: 3,
			compression_bc_supported: true,
			compressed_count: 2,
			compression_fallback_count: 1,
			..TextureRuntimeSummary::default()
		});

		assert_eq!(
			texture_runtime_note(&telemetry).as_deref(),
			Some("Texture compression used 2 image(s), kept 1 as RGBA")
		);
	}

	#[test]
	fn texture_runtime_note_reports_cubemap_fallback_first() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.texture_compression = Some("source".to_string());
		telemetry.texture_summary = Some(TextureRuntimeSummary {
			image_count: 3,
			cubemap_count: 2,
			cubemap_fallback_count: 1,
			compression_fallback_count: 1,
			..TextureRuntimeSummary::default()
		});

		assert_eq!(
			texture_runtime_note(&telemetry).as_deref(),
			Some("Cubemap upload used fallback for 1/2 cube texture(s); re-export or check sourceLayout metadata")
		);
	}

	#[test]
	fn texture_runtime_note_ignores_source_mode() {
		let mut telemetry = runtime_telemetry_fixture();
		telemetry.texture_compression = Some("source".to_string());
		telemetry.texture_summary = Some(TextureRuntimeSummary {
			image_count: 1,
			compression_fallback_count: 1,
			..TextureRuntimeSummary::default()
		});

		assert!(texture_runtime_note(&telemetry).is_none());
	}

	#[test]
	fn renderer_control_sends_shutdown_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(address, &RendererControlCommand::Shutdown).unwrap();
		assert_eq!(server.join().unwrap().trim(), r#"{"command":"shutdown"}"#);
	}

	#[test]
	fn renderer_control_sends_environment_color_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::SetEnvironmentColor {
				exposure: Some(0.25),
				contrast: Some(1.2),
				saturation: Some(0.8),
				look: Some("film".to_string()),
				intensity: Some(0.45),
				temperature: Some(0.2),
				tint: Some(-0.15),
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"set_environment_color","exposure":0.25,"contrast":1.2,"saturation":0.8,"look":"film","intensity":0.45,"temperature":0.2,"tint":-0.15}"#
		);
	}

	#[test]
	fn renderer_control_sends_activate_action_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::ActivateAction {
				action_id: None,
				menu_path: Some("Wardrobe".to_string()),
				wardrobe_set_id: Some("field_drape".to_string()),
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"activate_action","menu_path":"Wardrobe","wardrobe_set_id":"field_drape"}"#
		);
	}

	#[test]
	fn renderer_control_sends_activate_action_command_by_action_id() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::ActivateAction {
				action_id: Some("wardrobe:field_drape".to_string()),
				menu_path: None,
				wardrobe_set_id: None,
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"activate_action","action_id":"wardrobe:field_drape"}"#
		);
	}

	#[test]
	fn renderer_control_sends_set_parameter_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::SetParameter {
				name: "Hat".to_string(),
				value: 0.0,
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"set_parameter","name":"Hat","value":0.0}"#
		);
	}

	#[test]
	fn renderer_control_sends_dynamics_enabled_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::SetDynamicsEnabled {
				source_id: "physbone:hair".to_string(),
				enabled: true,
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"set_dynamics_enabled","source_id":"physbone:hair","enabled":true}"#
		);
	}

	#[test]
	fn renderer_control_sends_bloom_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::SetBloom {
				enabled: Some(true),
				strength: Some(0.4),
				threshold: Some(0.9),
				radius: Some(12.0),
				quality: Some("high_quality".to_string()),
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"set_bloom","enabled":true,"strength":0.4,"threshold":0.9,"radius":12.0,"quality":"high_quality"}"#
		);
	}

	#[test]
	fn renderer_control_sends_ssao_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::SetSsao {
				enabled: Some(true),
				strength: Some(0.25),
				radius: Some(4.0),
				bias: Some(0.001),
				range: Some(0.03),
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"set_ssao","enabled":true,"strength":0.25,"radius":4.0,"bias":0.001,"range":0.03}"#
		);
	}

	#[test]
	fn renderer_control_sends_contact_shadow_command() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut command = String::new();
			BufReader::new(stream.try_clone().unwrap()).read_line(&mut command).unwrap();
			writeln!(stream, "ok").unwrap();
			command
		});

		send_renderer_control(
			address,
			&RendererControlCommand::SetContactShadow {
				enabled: Some(true),
				strength: Some(0.4),
				radius: Some(0.7),
				softness: Some(2.0),
				height: Some(0.02),
			},
		)
		.unwrap();
		assert_eq!(
			server.join().unwrap().trim(),
			r#"{"command":"set_contact_shadow","enabled":true,"strength":0.4,"radius":0.7,"softness":2.0,"height":0.02}"#
		);
	}

	#[test]
	fn renderer_control_session_reuses_connection() {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		let address = listener.local_addr().unwrap();
		let server = thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut reader = BufReader::new(stream.try_clone().unwrap());
			let mut commands = Vec::new();
			for _ in 0..2 {
				let mut command = String::new();
				reader.read_line(&mut command).unwrap();
				commands.push(command.trim().to_string());
				writeln!(stream, "ok").unwrap();
			}
			commands
		});

		let session = Arc::new(Mutex::new(None));
		send_renderer_control_session(&session, address, &RendererControlCommand::Shutdown).unwrap();
		send_renderer_control_session(&session, address, &RendererControlCommand::ResetCamera).unwrap();
		drop(session.lock().unwrap().take());

		assert_eq!(
			server.join().unwrap(),
			vec![r#"{"command":"shutdown"}"#.to_string(), r#"{"command":"reset_camera"}"#.to_string()]
		);
	}
	#[test]
	fn renderer_profile_identity_survives_rename_and_rejects_reused_path() {
		let mut renderer = managed_renderer_with_telemetry(runtime_telemetry_fixture()).info;
		renderer.profile_id = Some("original".into());
		renderer.manifest_path = Some("C:/profiles/old.toml".into());
		assert!(crate::renderer_matches_profile(&renderer, "original", "C:/profiles/renamed.toml"));
		assert!(!crate::renderer_matches_profile(&renderer, "different", "C:/profiles/old.toml"));
		renderer.profile_id = None;
		assert!(crate::renderer_matches_profile(&renderer, "legacy", "c:/profiles/old.toml"));
		assert!(!crate::renderer_matches_profile(&renderer, "legacy", "c:/profiles/other.toml"));
	}
}

#[cfg(test)]
mod runtime_bus_probe;
