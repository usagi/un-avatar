//! winit + wgpu で独立アバター用ウィンドウを開く最小ブートストラップ（開発計画 Commit 1.1〜1.2）。

mod audio_link;
mod avatar_material;
mod camera;
mod debug_dump;
mod debug_log;
mod gpu;
mod wardrobe_audio;
mod wardrobe_fx;
pub use wardrobe_fx::Style as WardrobeEffect;
mod liltoon_features;
mod manifest;
mod mesh_pass;
mod microphone;
mod model_loader;
mod options;
mod pipeline_cache;
mod post_process;
mod preview;
mod received_shadow;
#[cfg(windows)]
mod renderer_tray;
mod scene_transform;
#[cfg(test)]
mod shader_validation;
mod skin_tone;
#[cfg(windows)]
mod spout;
mod stage;
mod texture_pipeline;
#[cfg(windows)]
mod windows_identity;

use clap::Parser;
use serde::{Deserialize, Serialize};
use std::{
	cell::Cell,
	collections::{BTreeMap, VecDeque},
	io::{BufRead, BufReader, Write},
	net::SocketAddr,
	path::{Path, PathBuf},
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	thread,
	time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub use debug_log::WindowDebugOptions;
pub use gpu::FrameTimings;
pub use gpu::clips::ClipFile;
use gpu::{DocumentAttachOptions, GpuState, PreparedDocumentScene, WardrobeAssetUploadPlan, wardrobe_asset_upload_plan_is_default};
pub use mesh_pass::{AvatarOutlineKind, AvatarOutlineOptions, AvatarOutlinePolicy, SceneMeshLoadOpts};
pub use options::{
	AaMode, AnimatorActionBindingOptions, AnimatorActionTransitionOptions, AvatarWindowOptions, BlockCompressionEncoder, BloomOptions,
	BloomQuality, ColorGradingLook, ContactShadowOptions, DirectionalLightOptions, EnvironmentColorOptions, EnvironmentLightOptions,
	LightingOptions, RenderBackend, SpoutWindowOptions, SsaoOptions, TextureCompressionAdvancedOptions, TextureCompressionMode,
	TextureCompressionPreference, TextureMipmapFilter, TextureResolutionLimit, WardrobeBindingKind, WardrobeBindingOptions,
};
use un_avatar_skeleton::{BoneColliderConfig, DynamicsPhysicsConfig};
use unuit::controls::{self, Button, Controls, Input, Look, View};
#[cfg(windows)]
use winit::platform::windows::{WindowAttributesExtWindows, WindowExtWindows};
use winit::{
	application::ApplicationHandler,
	dpi::{PhysicalPosition, PhysicalSize},
	event::{DeviceEvent, ElementState, MouseButton, MouseScrollDelta, WindowEvent},
	event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoop, EventLoopProxy},
	keyboard::{Key, ModifiersState, PhysicalKey},
	window::{CursorIcon, Icon, ResizeDirection, Window, WindowLevel},
};
/// イベントループまたは初期化エラー。
#[derive(Debug)]
pub enum RunError {
	/// イベントループ生成・実行の失敗。
	EventLoop(String),
}

impl std::fmt::Display for RunError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			RunError::EventLoop(s) => write!(f, "{s}"),
		}
	}
}

impl std::error::Error for RunError {}

/// `RendererControlEvent` の同期 command 結果をコントロールチャネルへ返すための共有スロット。
type CommandResultSlot = Arc<Mutex<Option<Result<(), String>>>>;
type SceneStateResultSlot = Arc<Mutex<Option<String>>>;

fn log_slow_renderer_step(label: impl std::fmt::Display, elapsed: Duration) {
	let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
	if elapsed_ms >= 50.0 {
		eprintln!("un-avatar-renderer: renderer {label}: {elapsed_ms:.1}ms");
	}
}

const SCENE_STATE_STARTUP_PROGRESS: &str = "startup_progress";
const SCENE_STATE_AVATAR_SCENE: &str = "avatar_scene";
const SCENE_STATE_FAILED: &str = "failed";
const WINDOW_TITLE_STATUS_MAX_CHARS: usize = 120;
const SURFACE_RESIZE_SETTLE_DELAY: Duration = Duration::from_millis(80);
#[cfg(windows)]
const RENDERER_TRAY_REFRESH_INTERVAL: Duration = Duration::from_millis(250);
const RUNTIME_STATUS_METADATA_REFRESH_FRAMES: u32 = 3600;
const RUNTIME_STATUS_MEMORY_REFRESH_FRAMES: u32 = 240;
const WINDOW_TITLE_REFRESH_FRAMES: u32 = 60;
const DEFAULT_TARGET_FPS: f32 = 60.0;
const MIN_TARGET_FPS: f32 = 30.0;
const MAX_TARGET_FPS: f32 = 300.0;
const TARGET_FPS_ENV: &str = "UN_AVATAR_TARGET_FPS";
const DEFAULT_FRAME_POLL_MARGIN: Duration = Duration::from_micros(500);
const FRAME_POLL_MARGIN_ENV: &str = "UN_AVATAR_FRAME_POLL_MARGIN_US";
const FRAME_PACING_RESYNC_AFTER_LATE: Duration = Duration::from_millis(1);
/// 拍手のように短い合図でも、表情が見えるだけの長さ。
const SIGN_FACE_LEAST: Duration = Duration::from_millis(1500);
const WARDROBE_TRANSITION_EXIT_MS: u32 = 700;
const WARDROBE_TRANSITION_MIN_BILLBOARD_VISIBLE_MS: u32 = 700;
const WARDROBE_TRANSITION_ENTER_MS: u32 = 700;
const STARTUP_PROGRESS_OVERLAY_RECT_CENTER: [f32; 2] = [0.0, 0.0];
const STARTUP_PROGRESS_OVERLAY_RECT_HALF_SIZE: [f32; 2] = [1.0, 1.0];
const RESOLVER_CACHE_KEY_STATUS_ENV: &str = "UN_AVATAR_RESOLVER_CACHE_KEY_STATUS";
const RENDERER_CONTROL_CAPABILITIES: &[&str] = &[
	"shutdown",
	"reset_camera",
	"set_camera_orbit",
	"set_clear_color",
	"set_spout_output",
	"set_window",
	"screenshot",
	"set_preview",
	"set_camera_shot",
	"set_wardrobe",
	"set_wardrobe_effect",
	"refresh_fit",
	"activate_action",
	"set_parameter",
	"set_dynamics_enabled",
	"set_animator_profile",
	"set_input_bindings",
	"set_expression_override",
	"clear_expression_overrides",
	"set_look_at",
	"activate",
	"set_show_axes",
	"set_show_bone_colliders",
	"set_camera_lock",
	"set_camera_fov",
	"set_camera_state",
	"camera_effect",
	"reload_arm_pose",
	"set_input_devices",
	"try_input_devices",
	"reload_lip_sync",
	"set_apply_vmc_root_translation",
	"set_hand_signs",
	"set_idle",
	"set_motion_clips",
	"play_motion",
	"set_primary_motion_source",
	"set_motion_receivers",
	"set_dynamics",
	"shake_dynamics",
	"reset_pose",
	"set_prop",
	"set_dial",
	"set_avatar_outline",
	"set_lighting",
	"set_environment_color",
	"set_bloom",
	"set_ssao",
	"set_contact_shadow",
	"set_target_fps",
	"scene_state",
	"dump_scene_nodes",
	"dump_runtime_state",
];

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CameraTransitionEasing {
	None,
	Linear,
	EaseInSine,
	EaseOutSine,
	EaseInOutSine,
	EaseInQuad,
	EaseOutQuad,
	EaseInOutQuad,
	EaseInCubic,
	EaseOutCubic,
	EaseInOutCubic,
	EaseInQuart,
	EaseOutQuart,
	EaseInOutQuart,
	EaseInQuint,
	EaseOutQuint,
	EaseInOutQuint,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CameraTransitionMode {
	Queue,
	Replace,
}

impl Default for CameraTransitionMode {
	fn default() -> Self {
		Self::Queue
	}
}

impl Default for CameraTransitionEasing {
	fn default() -> Self {
		Self::EaseOutCubic
	}
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct CameraTransitionOptions {
	#[serde(default = "default_camera_transition_duration_ms")]
	#[serde(alias = "durationMs")]
	duration_ms: u32,
	#[serde(default)]
	easing: CameraTransitionEasing,
	#[serde(default)]
	mode: CameraTransitionMode,
}

fn default_camera_transition_duration_ms() -> u32 {
	320
}

fn frame_poll_margin_from_env() -> Duration {
	let Some(raw) = std::env::var_os(FRAME_POLL_MARGIN_ENV) else {
		return DEFAULT_FRAME_POLL_MARGIN;
	};
	let raw = raw.to_string_lossy();
	let trimmed = raw.trim();
	if trimmed.is_empty() || trimmed == "0" || trimmed.eq_ignore_ascii_case("off") || trimmed.eq_ignore_ascii_case("false") {
		return Duration::ZERO;
	}
	let Ok(micros) = trimmed.parse::<u64>() else {
		return DEFAULT_FRAME_POLL_MARGIN;
	};
	Duration::from_micros(micros.min(5_000))
}

fn clamp_target_fps(value: f32) -> f32 {
	if value.is_finite() {
		value.clamp(MIN_TARGET_FPS, MAX_TARGET_FPS)
	} else {
		DEFAULT_TARGET_FPS
	}
}

fn target_fps_from_env() -> Option<f32> {
	let raw = std::env::var_os(TARGET_FPS_ENV)?;
	let raw = raw.to_string_lossy();
	raw.trim().parse::<f32>().ok().map(clamp_target_fps)
}

fn target_frame_interval(target_fps: f32) -> Duration {
	Duration::from_secs_f64(1.0 / f64::from(clamp_target_fps(target_fps)))
}

fn frame_interval_from_hz(hz: f32) -> Option<Duration> {
	if hz.is_finite() && hz > 0.0 {
		Some(Duration::from_secs_f64(1.0 / f64::from(hz)))
	} else {
		None
	}
}

#[derive(Clone, Copy, Debug)]
struct FrameRateLimit {
	target_fps: f32,
	frame_interval: Duration,
	poll_margin: Duration,
}

impl FrameRateLimit {
	fn new(target_fps: f32, poll_margin: Duration) -> Self {
		let target_fps = clamp_target_fps(target_fps);
		Self {
			target_fps,
			frame_interval: target_frame_interval(target_fps),
			poll_margin,
		}
	}
}

fn renderer_startup_frame_role(
	renderer_startup_overlay: Option<gpu::StartupProgressOverlayFrame>,
	startup_pending_document: bool,
	startup_failed: bool,
) -> Option<gpu::RenderedFrameRole> {
	if renderer_startup_overlay.is_some() || startup_pending_document || startup_failed {
		Some(gpu::RenderedFrameRole::RendererStartup(gpu::RendererStartupPresentation {
			progress_overlay: renderer_startup_overlay,
		}))
	} else {
		None
	}
}

fn wardrobe_transition_frame_role(wardrobe_billboard: Option<gpu::WardrobeChangingBillboardFrame>) -> Option<gpu::RenderedFrameRole> {
	wardrobe_billboard.map(|billboard| {
		gpu::RenderedFrameRole::WardrobeTransition(gpu::WardrobeTransitionPresentation {
			changing_billboard: billboard,
		})
	})
}

fn wardrobe_billboard_min_visible_elapsed(started_at: Option<Instant>, now: Instant) -> bool {
	started_at.is_none_or(|started_at| {
		now.saturating_duration_since(started_at) >= Duration::from_millis(u64::from(WARDROBE_TRANSITION_MIN_BILLBOARD_VISIBLE_MS))
	})
}

fn rendered_frame_role_label(frame_role: &gpu::RenderedFrameRole) -> &'static str {
	match frame_role {
		gpu::RenderedFrameRole::RuntimeAvatar => "runtime_avatar",
		gpu::RenderedFrameRole::WardrobeTransition(_) => "wardrobe_transition",
		gpu::RenderedFrameRole::RendererStartup(_) => "renderer_startup",
	}
}

fn should_evaluate_runtime_actions_for_frame(frame_role: &gpu::RenderedFrameRole) -> bool {
	!matches!(frame_role, gpu::RenderedFrameRole::WardrobeTransition(_))
}

#[derive(Clone, Copy, Debug)]
struct CameraStatePatch {
	target: Option<[f32; 3]>,
	longitude_deg: Option<f32>,
	latitude_deg: Option<f32>,
	radius: Option<f32>,
	diagonal_fov_deg: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
struct QueuedCameraTransition {
	patch: CameraStatePatch,
	options: CameraTransitionOptions,
}

#[derive(Clone, Copy, Debug)]
struct ActiveCameraTransition {
	start: gpu::CameraStateSnapshot,
	end: gpu::CameraStateSnapshot,
	started_at: Instant,
	duration: Duration,
	easing: CameraTransitionEasing,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum CameraEffectPose {
	Orbit {
		target_xyz: Option<[f32; 3]>,
		longitude_deg: Option<f32>,
		latitude_deg: Option<f32>,
		radius: Option<f32>,
	},
	Cartesian {
		position_xyz: Option<[f32; 3]>,
		rotation_euler_deg: Option<CameraEffectEulerRotation>,
		rotation_order: Option<CameraEffectRotationOrder>,
	},
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraEffectEulerRotation {
	yaw: Option<f32>,
	pitch: Option<f32>,
	roll: Option<f32>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CameraEffectRotationOrder {
	Yxz,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraEffectTransition {
	duration_ms: Option<u32>,
	easing: Option<CameraTransitionEasing>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CameraEffectConflictPolicy {
	Replace,
	Queue,
	IgnoreIfActive,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CameraEffectReturnTo {
	CapturedAtStart,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraEffectRequest {
	pose: Option<CameraEffectPose>,
	diagonal_fov_deg: Option<f32>,
	enter: Option<CameraEffectTransition>,
	hold_ms: Option<u32>,
	leave: Option<CameraEffectTransition>,
	conflict_policy: Option<CameraEffectConflictPolicy>,
	return_to: Option<CameraEffectReturnTo>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CameraEffectPhase {
	Enter,
	Hold,
	Leave,
}

#[derive(Clone, Copy, Debug)]
struct ActiveCameraEffect {
	captured: gpu::CameraStateSnapshot,
	target: gpu::CameraStateSnapshot,
	enter: ResolvedCameraEffectTransition,
	hold_ms: u32,
	leave: ResolvedCameraEffectTransition,
	phase: CameraEffectPhase,
	phase_started_at: Instant,
}

#[derive(Clone, Copy, Debug)]
struct ResolvedCameraEffectTransition {
	duration_ms: u32,
	easing: CameraTransitionEasing,
}

fn enqueue_camera_effect_request(
	active: &mut Option<ActiveCameraEffect>,
	queue: &mut std::collections::VecDeque<CameraEffectRequest>,
	request: CameraEffectRequest,
) -> bool {
	match request.conflict_policy.unwrap_or(CameraEffectConflictPolicy::Replace) {
		CameraEffectConflictPolicy::IgnoreIfActive if active.is_some() || !queue.is_empty() => return false,
		CameraEffectConflictPolicy::Replace => {
			*active = None;
			queue.clear();
		}
		_ => {}
	}
	queue.push_back(request);
	true
}

fn advance_active_camera_effect(mut active: ActiveCameraEffect, now: Instant) -> (gpu::CameraStateSnapshot, Option<ActiveCameraEffect>) {
	loop {
		let elapsed = now.saturating_duration_since(active.phase_started_at);
		match active.phase {
			CameraEffectPhase::Enter => {
				let duration = Duration::from_millis(u64::from(active.enter.duration_ms));
				let raw_t = if duration.is_zero() {
					1.0
				} else {
					(elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
				};
				let state = lerp_camera_state(active.captured, active.target, ease_camera_transition(raw_t, active.enter.easing));
				if raw_t < 1.0 {
					return (state, Some(active));
				}
				active.phase = CameraEffectPhase::Hold;
				active.phase_started_at = now;
			}
			CameraEffectPhase::Hold => {
				if elapsed < Duration::from_millis(u64::from(active.hold_ms)) {
					return (active.target, Some(active));
				}
				active.phase = CameraEffectPhase::Leave;
				active.phase_started_at = now;
			}
			CameraEffectPhase::Leave => {
				let duration = Duration::from_millis(u64::from(active.leave.duration_ms));
				let raw_t = if duration.is_zero() {
					1.0
				} else {
					(elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
				};
				let state = lerp_camera_state(active.target, active.captured, ease_camera_transition(raw_t, active.leave.easing));
				return if raw_t < 1.0 {
					(state, Some(active))
				} else {
					(active.captured, None)
				};
			}
		}
	}
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AnimatorTransitionCurve {
	Linear,
	EaseIn,
	EaseOut,
	EaseInOut,
}

#[derive(Clone, Debug)]
enum AnimatorTransitionTarget {
	Expression { name: String },
	Parameter { name: String },
}

#[derive(Clone, Debug)]
struct ActiveAnimatorTransition {
	target: AnimatorTransitionTarget,
	start: f32,
	end: f32,
	started_at: Instant,
	duration: Duration,
	curve: AnimatorTransitionCurve,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WardrobeTransitionPhase {
	Exit,
	BillboardPrimed,
	Preparing,
	Applying,
	BillboardHold,
	Enter,
}

/// ファイルごと着替える時の、最初に選んだモデルの衣装 ID。
pub(crate) const OUTFIT_BASE: &str = "base";

/// 両手の合図を続ける間だけの表情。
struct SignFace {
	sign: &'static str,
	face: Option<String>,
	/// 合図の前に選んでいた表情。
	before: Option<String>,
	since: Instant,
}

/// 裏で読み込んでいる、次に着る衣装。終わるまでは、いまの衣装で動き続ける。
struct OutfitLoad {
	turn: u64,
	set_id: String,
}

struct WardrobeTransitionState {
	build: Option<gpu::WardrobeBuild>,
	prepared_props: Option<(u64, un_avatar_io_gltf::UnavatarProps)>,
	// A live output cuts directly to the changing sign. Moving the camera
	// off stage would deliver fully transparent frames to the compositor.
	live_cut: bool,
	effect: Option<wardrobe_fx::Style>,
	sign: wardrobe_fx::Sign,
	audio: Option<wardrobe_audio::Voice>,
	set_id: String,
	/// ファイルごと着替える時の、読み込みの済んだ衣装。
	outfit: Option<Box<PreparedDocumentScene>>,
	result: CommandResultSlot,
	saved_camera: gpu::CameraStateSnapshot,
	billboard_center: [f32; 3],
	phase: WardrobeTransitionPhase,
	phase_started_at: Instant,
	billboard_started_at: Option<Instant>,
	started_at: Instant,
}

struct WardrobeApplyFrameResult {
	outcome: Result<(), String>,
	active_set_id: Option<String>,
	active_asset_groups: Vec<String>,
	asset_upload_plan: WardrobeAssetUploadPlan,
}

#[derive(Clone, Debug, Deserialize)]
struct AnimatorProfileActionControl {
	id: String,
	mode: String,
	#[serde(default)]
	value: Option<f32>,
	#[serde(default)]
	transition_curve: Option<String>,
	#[serde(default)]
	transition_ms: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
struct AnimatorProfileBindingControl {
	action_id: String,
	kind: String,
	#[serde(default)]
	binding: Option<String>,
	#[serde(default)]
	device: Option<String>,
	#[serde(default)]
	channel: Option<u8>,
	#[serde(default)]
	note: Option<u8>,
}

#[derive(Clone, Debug, Deserialize)]
struct WardrobeProfileBindingControl {
	set_id: String,
	kind: String,
	#[serde(default)]
	binding: Option<String>,
	#[serde(default)]
	device: Option<String>,
	#[serde(default)]
	channel: Option<u8>,
	#[serde(default)]
	note: Option<u8>,
}

#[allow(clippy::large_enum_variant)]
enum RendererControlEvent {
	Shutdown,
	ResetCamera,
	ShakeDynamics,
	ResetPose,
	SetCameraOrbit {
		longitude: Option<f32>,
		latitude: Option<f32>,
		radius: Option<f32>,
	},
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
	SetPreviewWindow {
		enabled: bool,
		activate: bool,
	},
	SetWindow {
		decorations: Option<bool>,
		transparent: Option<bool>,
		input_passthrough: Option<bool>,
		always_on_top: Option<bool>,
		minimized: Option<bool>,
		width: Option<u32>,
		height: Option<u32>,
	},
	SetPreview {
		request: preview::PreviewRequest,
	},
	SetCameraShot {
		shot: preview::CameraShot,
		result: CommandResultSlot,
	},
	Screenshot {
		path: std::path::PathBuf,
		result: CommandResultSlot,
	},
	RefreshFit {
		set_id: String,
		model: String,
		result: CommandResultSlot,
	},
	SetWardrobe {
		set_id: String,
		result: CommandResultSlot,
	},
	ActivateAction {
		action_id: Option<String>,
		supervisor_command: Option<String>,
		expression_menu_path: Option<String>,
		menu_path: Option<String>,
		wardrobe_set_id: Option<String>,
		parameter_name: Option<String>,
		parameter_value: Option<f32>,
		result: CommandResultSlot,
	},
	ActivateProfileAnimatorAction {
		action_id: String,
		result: CommandResultSlot,
	},
	SetParameter {
		name: String,
		value: f32,
		result: CommandResultSlot,
	},
	SetProp {
		id: String,
		on: bool,
		result: CommandResultSlot,
	},
	SetDial {
		id: String,
		value: f32,
		result: CommandResultSlot,
	},
	SetTargetFps {
		target_fps: f32,
		result: CommandResultSlot,
	},
	SetDynamicsEnabled {
		source_id: String,
		enabled: bool,
		result: CommandResultSlot,
	},
	SetCurrentWardrobeDynamicsEnabled {
		enabled: bool,
		result: CommandResultSlot,
	},
	SetAnimatorProfile {
		actions: Vec<AnimatorProfileActionControl>,
		bindings: Vec<AnimatorProfileBindingControl>,
		result: CommandResultSlot,
	},
	SetInputBindings {
		wardrobe_bindings: Vec<WardrobeProfileBindingControl>,
		animator_bindings: Vec<AnimatorProfileBindingControl>,
		result: CommandResultSlot,
	},
	SetWardrobeEffect {
		effect: WardrobeEffect,
		sign: wardrobe_fx::Sign,
		result: CommandResultSlot,
	},
	SetWardrobeTransition {
		billboard_anchor: String,
		billboard_y_offset_mm: f32,
		result: CommandResultSlot,
	},
	SceneState {
		result: SceneStateResultSlot,
	},
	DumpSceneNodes {
		path: std::path::PathBuf,
		filter: Option<String>,
		result: CommandResultSlot,
	},
	DumpRuntimeState {
		path: std::path::PathBuf,
		morphs_only: bool,
		result: CommandResultSlot,
	},
	SetExpressionOverride {
		name: String,
		weight: f32,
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
		target: Option<[f32; 3]>,
		longitude_deg: Option<f32>,
		latitude_deg: Option<f32>,
		radius: Option<f32>,
		diagonal_fov_deg: Option<f32>,
		transition: Option<CameraTransitionOptions>,
	},
	CameraEffect {
		request: CameraEffectRequest,
	},
	SetWindowPosition {
		x: Option<i32>,
		y: Option<i32>,
	},
	/// VMC `Root.translation` を scene root へ加算するかの切替。
	SetApplyVmcRootTranslation {
		enabled: bool,
	},
	ReloadArmPose {
		pose: Option<un_avatar_core::ArmPose>,
	},
	/// 本物の入力に合わせて、手元に出す仮の機器。
	SetInputDevices {
		devices: un_avatar_core::InputDevices,
	},
	/// 本物の入力には触らず、使っている様子をしばらく見せる。
	TryInputDevices,
	ReloadLipSync,
	/// 手の合図で、アバターの表情を変えるか。
	SetHandSigns {
		enabled: bool,
	},
	/// 動きが届かない間の待ち姿。
	SetIdle {
		enabled: bool,
	},
	/// ポーズやダンスのファイルの一覧。
	SetMotionClips {
		clips: Vec<ClipFile>,
	},
	/// ポーズや短い動きを始める。いまの物をもう一度か、`None` なら止める。
	PlayMotion {
		id: Option<String>,
		result: CommandResultSlot,
	},
	/// 旧 IPC 互換の primary motion source 更新。現在の姿勢適用は key 単位の後着優先。
	SetPrimaryMotionSource {
		source: crate::options::PrimaryMotionSource,
	},
	SetMotionReceivers {
		vmc_address: Option<SocketAddr>,
		unmotion_zenoh_enabled: bool,
		unmotion_zenoh_key: String,
		unmotion_zenoh_connect: Option<String>,
		unmotion_zenoh_subscriptions: Vec<crate::options::UnmotionZenohSubscriptionOptions>,
	},
	SetDynamics {
		enabled: bool,
		bone_colliders: BoneColliderConfig,
		/// None means no dynamics physics override; dynamics itself is controlled by `enabled`.
		physics_config: Option<DynamicsPhysicsConfig>,
	},
	SetAvatarOutline {
		policy: Option<String>,
		#[allow(dead_code)]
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
	#[cfg(windows)]
	TrayMenu {
		id: String,
	},
	#[cfg(windows)]
	TrayIconActivate,
	StartupProgress {
		phase: StartupPhase,
		current: u32,
		total: u32,
		message: String,
	},
	StartupReady {
		document: Arc<un_avatar_core::UnaDocument>,
		texture_summary: mesh_pass::TextureUploadSummary,
	},
	StartupSceneReady {
		prepared: PreparedDocumentScene,
		options: DocumentAttachOptions,
		fallback_texture_summary: mesh_pass::TextureUploadSummary,
	},
	StartupFailed {
		message: String,
	},
	OutfitLoaded {
		turn: u64,
		result: Result<Box<PreparedDocumentScene>, String>,
	},
}

#[derive(Debug, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
enum RendererControlCommand {
	Shutdown,
	ResetCamera,
	ShakeDynamics,
	ResetPose,
	SetCameraOrbit {
		longitude: Option<f32>,
		latitude: Option<f32>,
		radius: Option<f32>,
	},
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
		#[serde(default)]
		minimized: Option<bool>,
		width: Option<u32>,
		height: Option<u32>,
	},
	Screenshot {
		path: String,
	},
	/// いまの姿を `{bus_key}/preview` へ送る。数秒で切れるので、見ている間は頼み直す。
	SetPreview {
		max_width: u32,
		max_height: u32,
		interval_ms: u32,
	},
	/// 映す範囲を、顔・胸から上・全身に合わせる。
	SetCameraShot {
		shot: preview::CameraShot,
	},
	RefreshFit {
		set_id: String,
		model: String,
	},
	SetWardrobe {
		set_id: String,
	},
	ActivateAction {
		#[serde(default)]
		action_id: Option<String>,
		#[serde(default)]
		supervisor_command: Option<String>,
		#[serde(default, alias = "expressionMenuPath")]
		expression_menu_path: Option<String>,
		#[serde(default, alias = "menuPath")]
		menu_path: Option<String>,
		#[serde(default, alias = "wardrobeSetId")]
		wardrobe_set_id: Option<String>,
		#[serde(default, alias = "parameterName")]
		parameter_name: Option<String>,
		#[serde(default, alias = "parameterValue")]
		parameter_value: Option<f32>,
	},
	SetProp {
		id: String,
		on: bool,
	},
	SetDial {
		id: String,
		value: f32,
	},
	SetParameter {
		#[serde(alias = "parameterName")]
		name: String,
		#[serde(alias = "parameterValue")]
		value: f32,
	},
	SetTargetFps {
		#[serde(alias = "targetFps")]
		target_fps: f32,
	},
	SetDynamicsEnabled {
		#[serde(alias = "sourceId")]
		source_id: String,
		enabled: bool,
	},
	SetAnimatorProfile {
		#[serde(default)]
		actions: Vec<AnimatorProfileActionControl>,
		#[serde(default)]
		bindings: Vec<AnimatorProfileBindingControl>,
	},
	SetInputBindings {
		#[serde(default)]
		wardrobe_bindings: Vec<WardrobeProfileBindingControl>,
		#[serde(default)]
		animator_bindings: Vec<AnimatorProfileBindingControl>,
	},
	SetWardrobeEffect {
		effect: WardrobeEffect,
		#[serde(default)]
		sign_png: String,
		#[serde(default)]
		wait_for_sign: bool,
		#[serde(default)]
		sign_volume: Option<u8>,
	},
	SetWardrobeTransition {
		#[serde(default, alias = "billboardAnchor")]
		billboard_anchor: String,
		#[serde(default, alias = "billboardYOffsetMm")]
		billboard_y_offset_mm: f32,
	},
	SetExpressionOverride {
		name: String,
		weight: f32,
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
		#[serde(default)]
		target: Option<[f32; 3]>,
		#[serde(default)]
		longitude_deg: Option<f32>,
		#[serde(default)]
		latitude_deg: Option<f32>,
		#[serde(default)]
		radius: Option<f32>,
		#[serde(default)]
		diagonal_fov_deg: Option<f32>,
		#[serde(default)]
		transition: Option<CameraTransitionOptions>,
	},
	CameraEffect {
		#[serde(flatten)]
		request: CameraEffectRequest,
	},
	/// プロファイル `[window] x/y` を実行中レンダラーへ反映するときに送られる。
	/// `SetWindow` は inner サイズと装飾のみだったが、こちらは outer 位置を上書きする。
	SetWindowPosition {
		#[serde(default)]
		x: Option<i32>,
		#[serde(default)]
		y: Option<i32>,
	},
	/// VMC `Root.translation` を scene root へ加算するかの切替。
	SetApplyVmcRootTranslation {
		enabled: bool,
	},
	ReloadArmPose {
		pose: Option<un_avatar_core::ArmPose>,
	},
	/// 本物の入力に合わせて、手元に出す仮の機器。
	SetInputDevices {
		devices: un_avatar_core::InputDevices,
	},
	/// 本物の入力には触らず、使っている様子をしばらく見せる。
	TryInputDevices,
	ReloadLipSync,
	/// 手の合図で、アバターの表情を変えるか。
	SetHandSigns {
		enabled: bool,
	},
	/// 動きが届かない間の待ち姿。
	SetIdle {
		enabled: bool,
	},
	/// ポーズやダンスのファイルの一覧。
	SetMotionClips {
		clips: Vec<ClipFile>,
	},
	/// ポーズや短い動きを始める。いまの物をもう一度か、`None` なら止める。
	PlayMotion {
		#[serde(default)]
		id: Option<String>,
	},
	/// 旧 IPC 互換の primary motion source 更新。現在の姿勢適用は key 単位の後着優先。
	SetPrimaryMotionSource {
		source: crate::options::PrimaryMotionSource,
	},
	SetMotionReceivers {
		#[serde(default)]
		vmc_address: Option<SocketAddr>,
		#[serde(default)]
		unmotion_zenoh_enabled: bool,
		#[serde(default)]
		unmotion_zenoh_key: String,
		#[serde(default)]
		unmotion_zenoh_connect: Option<String>,
		#[serde(default)]
		unmotion_zenoh_subscriptions: Vec<crate::options::UnmotionZenohSubscriptionOptions>,
	},
	SetDynamics {
		enabled: bool,
		bone_colliders: BoneColliderConfig,
		/// None means no dynamics physics override; dynamics itself is controlled by `enabled`.
		#[serde(default)]
		#[serde(alias = "physics")]
		physics_config: Option<DynamicsPhysicsConfig>,
	},
	SetAvatarOutline {
		#[serde(default)]
		policy: Option<String>,
		#[serde(default, alias = "kind")]
		r#type: Option<String>,
		#[serde(default)]
		width: Option<f32>,
		#[serde(default)]
		color: Option<[f32; 3]>,
		#[serde(default)]
		lighting_mix: Option<f32>,
		#[serde(default)]
		roundness: Option<f32>,
	},
	SetLighting {
		#[serde(default)]
		environment_enabled: Option<bool>,
		#[serde(default)]
		environment_color: Option<[f32; 3]>,
		#[serde(default)]
		environment_intensity: Option<f32>,
		#[serde(default)]
		directional_enabled: Option<bool>,
		#[serde(default)]
		directional_color: Option<[f32; 3]>,
		#[serde(default)]
		directional_intensity: Option<f32>,
		#[serde(default)]
		#[serde(alias = "directional_longitude_deg")]
		directional_azimuth_deg: Option<f32>,
		#[serde(default)]
		#[serde(alias = "directional_latitude_deg")]
		directional_elevation_deg: Option<f32>,
		#[serde(default)]
		directional_follow_camera_yaw: Option<bool>,
		#[serde(default)]
		#[serde(rename = "directional_reference")]
		/// Deprecated control spelling. Kept only for existing local tools.
		legacy_directional_reference: Option<String>,
		#[serde(default)]
		directional_follow_camera_pitch: Option<bool>,
	},
	SetEnvironmentColor {
		#[serde(default)]
		exposure: Option<f32>,
		#[serde(default)]
		contrast: Option<f32>,
		#[serde(default)]
		saturation: Option<f32>,
		#[serde(default)]
		look: Option<String>,
		#[serde(default)]
		intensity: Option<f32>,
		#[serde(default)]
		temperature: Option<f32>,
		#[serde(default)]
		tint: Option<f32>,
	},
	SetBloom {
		#[serde(default)]
		enabled: Option<bool>,
		#[serde(default)]
		strength: Option<f32>,
		#[serde(default)]
		threshold: Option<f32>,
		#[serde(default)]
		radius: Option<f32>,
		#[serde(default)]
		quality: Option<String>,
	},
	SetSsao {
		#[serde(default)]
		enabled: Option<bool>,
		#[serde(default)]
		strength: Option<f32>,
		#[serde(default)]
		radius: Option<f32>,
		#[serde(default)]
		bias: Option<f32>,
		#[serde(default)]
		range: Option<f32>,
	},
	SetContactShadow {
		#[serde(default)]
		enabled: Option<bool>,
		#[serde(default)]
		strength: Option<f32>,
		#[serde(default)]
		radius: Option<f32>,
		#[serde(default)]
		softness: Option<f32>,
		#[serde(default)]
		height: Option<f32>,
	},
	DumpSceneNodes {
		path: String,
		#[serde(default)]
		filter: Option<String>,
	},
	DumpRuntimeState {
		path: String,
		#[serde(default)]
		morphs_only: bool,
	},
}

impl RendererControlCommand {
	fn into_event(self) -> RendererControlEvent {
		match self {
			Self::Shutdown => RendererControlEvent::Shutdown,
			Self::ResetCamera => RendererControlEvent::ResetCamera,
			Self::ShakeDynamics => RendererControlEvent::ShakeDynamics,
			Self::ResetPose => RendererControlEvent::ResetPose,
			Self::SetCameraOrbit {
				longitude,
				latitude,
				radius,
			} => RendererControlEvent::SetCameraOrbit {
				longitude,
				latitude,
				radius,
			},
			Self::SetClearColor { r, g, b, a } => RendererControlEvent::SetClearColor {
				r: color_component(r),
				g: color_component(g),
				b: color_component(b),
				a: color_component(a),
			},
			Self::SetSpoutOutput {
				enabled,
				name,
				width,
				height,
			} => RendererControlEvent::SetSpoutOutput {
				enabled,
				name,
				width,
				height,
			},
			Self::SetWindow {
				decorations,
				transparent,
				input_passthrough,
				always_on_top,
				minimized,
				width,
				height,
			} => RendererControlEvent::SetWindow {
				decorations,
				transparent,
				input_passthrough,
				always_on_top,
				minimized,
				width,
				height,
			},
			Self::SetPreview {
				max_width,
				max_height,
				interval_ms,
			} => RendererControlEvent::SetPreview {
				request: preview::PreviewRequest::new(max_width, max_height, interval_ms),
			},
			Self::SetCameraShot { .. } => unreachable!("SetCameraShot は runtime_control_response で個別に処理する"),
			Self::Screenshot { .. } => unreachable!("Screenshot は runtime_control_response で個別に処理する"),
			Self::RefreshFit { .. } | Self::SetWardrobe { .. } => unreachable!("SetWardrobe は runtime_control_response で個別に処理する"),
			Self::ActivateAction { .. } => unreachable!("ActivateAction は runtime_control_response で個別に処理する"),
			Self::SetProp { .. } => unreachable!("SetProp は runtime_control_response で個別に処理する"),
			Self::SetDial { .. } => unreachable!("SetDial は runtime_control_response で個別に処理する"),
			Self::SetParameter { .. } => unreachable!("SetParameter は runtime_control_response で個別に処理する"),
			Self::SetTargetFps { .. } => unreachable!("SetTargetFps は runtime_control_response で個別に処理する"),
			Self::SetDynamicsEnabled { .. } => unreachable!("SetDynamicsEnabled は runtime_control_response で個別に処理する"),
			Self::SetAnimatorProfile { .. } => unreachable!("SetAnimatorProfile は runtime_control_response で個別に処理する"),
			Self::SetInputBindings { .. } => unreachable!("SetInputBindings は runtime_control_response で個別に処理する"),
			Self::SetWardrobeEffect { .. } | Self::SetWardrobeTransition { .. } => {
				unreachable!("SetWardrobeTransition は runtime_control_response で個別に処理する")
			}
			Self::DumpSceneNodes { .. } => unreachable!("DumpSceneNodes は runtime_control_response で個別に処理する"),
			Self::DumpRuntimeState { .. } => unreachable!("DumpRuntimeState は runtime_control_response で個別に処理する"),
			Self::SetExpressionOverride { name, weight } => RendererControlEvent::SetExpressionOverride { name, weight },
			Self::ClearExpressionOverrides => RendererControlEvent::ClearExpressionOverrides,
			Self::SetLookAt { enabled, clamp_deg } => RendererControlEvent::SetLookAt { enabled, clamp_deg },
			Self::Activate => RendererControlEvent::Activate,
			Self::SetShowAxes { enabled } => RendererControlEvent::SetShowAxes { enabled },
			Self::SetShowBoneColliders { enabled } => RendererControlEvent::SetShowBoneColliders { enabled },
			Self::SetCameraLock { locked } => RendererControlEvent::SetCameraLock { locked },
			Self::SetCameraFov { diagonal_deg } => RendererControlEvent::SetCameraFov { diagonal_deg },
			Self::SetCameraState {
				target,
				longitude_deg,
				latitude_deg,
				radius,
				diagonal_fov_deg,
				transition,
			} => RendererControlEvent::SetCameraState {
				target,
				longitude_deg,
				latitude_deg,
				radius,
				diagonal_fov_deg,
				transition,
			},
			Self::CameraEffect { request } => RendererControlEvent::CameraEffect { request },
			Self::SetWindowPosition { x, y } => RendererControlEvent::SetWindowPosition { x, y },
			Self::ReloadArmPose { pose } => RendererControlEvent::ReloadArmPose { pose },
			Self::SetInputDevices { devices } => RendererControlEvent::SetInputDevices { devices },
			Self::TryInputDevices => RendererControlEvent::TryInputDevices,
			Self::ReloadLipSync => RendererControlEvent::ReloadLipSync,
			Self::SetHandSigns { enabled } => RendererControlEvent::SetHandSigns { enabled },
			Self::SetIdle { enabled } => RendererControlEvent::SetIdle { enabled },
			Self::SetMotionClips { clips } => RendererControlEvent::SetMotionClips { clips },
			Self::PlayMotion { .. } => unreachable!("PlayMotion は runtime_control_response で個別に処理する"),
			Self::SetApplyVmcRootTranslation { enabled } => RendererControlEvent::SetApplyVmcRootTranslation { enabled },
			Self::SetPrimaryMotionSource { source } => RendererControlEvent::SetPrimaryMotionSource { source },
			Self::SetMotionReceivers {
				vmc_address,
				unmotion_zenoh_enabled,
				unmotion_zenoh_key,
				unmotion_zenoh_connect,
				unmotion_zenoh_subscriptions,
			} => RendererControlEvent::SetMotionReceivers {
				vmc_address,
				unmotion_zenoh_enabled,
				unmotion_zenoh_key,
				unmotion_zenoh_connect,
				unmotion_zenoh_subscriptions,
			},
			Self::SetDynamics {
				enabled,
				bone_colliders,
				physics_config,
			} => RendererControlEvent::SetDynamics {
				enabled,
				bone_colliders,
				physics_config,
			},
			Self::SetAvatarOutline {
				policy,
				r#type,
				width,
				color,
				lighting_mix,
				roundness,
			} => RendererControlEvent::SetAvatarOutline {
				policy,
				r#type,
				width,
				color,
				lighting_mix,
				roundness,
			},
			Self::SetLighting {
				environment_enabled,
				environment_color,
				environment_intensity,
				directional_enabled,
				directional_color,
				directional_intensity,
				directional_azimuth_deg,
				directional_elevation_deg,
				directional_follow_camera_yaw,
				legacy_directional_reference,
				directional_follow_camera_pitch,
			} => RendererControlEvent::SetLighting {
				environment_enabled,
				environment_color,
				environment_intensity,
				directional_enabled,
				directional_color,
				directional_intensity,
				directional_azimuth_deg,
				directional_elevation_deg,
				directional_follow_camera_yaw: directional_follow_camera_yaw.or_else(|| {
					legacy_directional_reference
						.as_deref()
						.and_then(legacy_light_reference_to_follow_camera_yaw)
				}),
				directional_follow_camera_pitch,
			},
			Self::SetEnvironmentColor {
				exposure,
				contrast,
				saturation,
				look,
				intensity,
				temperature,
				tint,
			} => RendererControlEvent::SetEnvironmentColor {
				exposure,
				contrast,
				saturation,
				look,
				intensity,
				temperature,
				tint,
			},
			Self::SetBloom {
				enabled,
				strength,
				threshold,
				radius,
				quality,
			} => RendererControlEvent::SetBloom {
				enabled,
				strength,
				threshold,
				radius,
				quality,
			},
			Self::SetSsao {
				enabled,
				strength,
				radius,
				bias,
				range,
			} => RendererControlEvent::SetSsao {
				enabled,
				strength,
				radius,
				bias,
				range,
			},
			Self::SetContactShadow {
				enabled,
				strength,
				radius,
				softness,
				height,
			} => RendererControlEvent::SetContactShadow {
				enabled,
				strength,
				radius,
				softness,
				height,
			},
		}
	}
}

fn color_component(value: f64) -> f64 {
	if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }
}

fn apply_camera_state_patch(gpu: &mut GpuState, patch: CameraStatePatch) {
	gpu.set_camera_state(
		patch.target,
		patch.longitude_deg,
		patch.latitude_deg,
		patch.radius,
		patch.diagonal_fov_deg,
	);
}

fn patched_camera_state(mut state: gpu::CameraStateSnapshot, patch: CameraStatePatch) -> gpu::CameraStateSnapshot {
	if let Some(target) = patch.target {
		state.target = target;
	}
	if let Some(longitude_deg) = patch.longitude_deg {
		state.longitude_deg = longitude_deg;
	}
	if let Some(latitude_deg) = patch.latitude_deg {
		state.latitude_deg = latitude_deg;
	}
	if let Some(radius) = patch.radius {
		state.radius = radius;
	}
	if let Some(diagonal_fov_deg) = patch.diagonal_fov_deg {
		state.diagonal_fov_deg = diagonal_fov_deg;
	}
	state
}

fn camera_state_patch_from_snapshot(state: gpu::CameraStateSnapshot) -> CameraStatePatch {
	CameraStatePatch {
		target: Some(state.target),
		longitude_deg: Some(state.longitude_deg),
		latitude_deg: Some(state.latitude_deg),
		radius: Some(state.radius),
		diagonal_fov_deg: Some(state.diagonal_fov_deg),
	}
}

fn wardrobe_exit_camera_patch(state: gpu::CameraStateSnapshot) -> CameraStatePatch {
	let yaw = state.longitude_deg.to_radians();
	let right = [yaw.cos(), 0.0, -yaw.sin()];
	let shift = (state.radius * 1.15).clamp(0.55, 3.0);
	CameraStatePatch {
		target: Some([
			state.target[0] + right[0] * shift,
			state.target[1] + 0.12,
			state.target[2] + right[2] * shift,
		]),
		longitude_deg: Some(state.longitude_deg + 12.0),
		latitude_deg: Some((state.latitude_deg + 3.0).clamp(-89.0, 89.0)),
		radius: Some((state.radius * 0.86).max(0.05)),
		diagonal_fov_deg: Some((state.diagonal_fov_deg * 0.92).clamp(1.0, 160.0)),
	}
}

fn wardrobe_set_request_matches_active(active_set: Option<&str>, base_set: Option<&str>, requested_set: &str) -> bool {
	let base_set = model_loader::normalize_wardrobe_set_id(base_set);
	let requested_set = model_loader::normalize_wardrobe_set_id(Some(requested_set)).or(base_set);
	let active_set = model_loader::normalize_wardrobe_set_id(active_set).or(base_set);
	requested_set.is_some() && active_set == requested_set
}

fn ease_camera_transition(t: f32, easing: CameraTransitionEasing) -> f32 {
	let t = t.clamp(0.0, 1.0);
	match easing {
		CameraTransitionEasing::None => 1.0,
		CameraTransitionEasing::Linear => t,
		CameraTransitionEasing::EaseInSine => 1.0 - (t * std::f32::consts::FRAC_PI_2).cos(),
		CameraTransitionEasing::EaseOutSine => (t * std::f32::consts::FRAC_PI_2).sin(),
		CameraTransitionEasing::EaseInOutSine => (1.0 - (std::f32::consts::PI * t).cos()) * 0.5,
		CameraTransitionEasing::EaseInQuad => t * t,
		CameraTransitionEasing::EaseOutQuad => 1.0 - (1.0 - t).powi(2),
		CameraTransitionEasing::EaseInOutQuad => {
			if t < 0.5 {
				2.0 * t * t
			} else {
				1.0 - (-2.0 * t + 2.0).powi(2) * 0.5
			}
		}
		CameraTransitionEasing::EaseInCubic => t.powi(3),
		CameraTransitionEasing::EaseOutCubic => 1.0 - (1.0 - t).powi(3),
		CameraTransitionEasing::EaseInOutCubic => {
			if t < 0.5 {
				4.0 * t.powi(3)
			} else {
				1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
			}
		}
		CameraTransitionEasing::EaseInQuart => t.powi(4),
		CameraTransitionEasing::EaseOutQuart => 1.0 - (1.0 - t).powi(4),
		CameraTransitionEasing::EaseInOutQuart => {
			if t < 0.5 {
				8.0 * t.powi(4)
			} else {
				1.0 - (-2.0 * t + 2.0).powi(4) * 0.5
			}
		}
		CameraTransitionEasing::EaseInQuint => t.powi(5),
		CameraTransitionEasing::EaseOutQuint => 1.0 - (1.0 - t).powi(5),
		CameraTransitionEasing::EaseInOutQuint => {
			if t < 0.5 {
				16.0 * t.powi(5)
			} else {
				1.0 - (-2.0 * t + 2.0).powi(5) * 0.5
			}
		}
	}
}

fn validate_camera_effect(request: CameraEffectRequest) -> Result<CameraEffectRequest, String> {
	const MAX_TRANSITION_MS: u32 = 300_000;
	const MAX_HOLD_MS: u32 = 3_600_000;
	let _return_to = request.return_to.unwrap_or(CameraEffectReturnTo::CapturedAtStart);
	if let Some(diagonal_fov_deg) = request.diagonal_fov_deg {
		if !(1.0..=160.0).contains(&diagonal_fov_deg) || !diagonal_fov_deg.is_finite() {
			return Err("diagonal_fov_deg must be finite and within 1..=160".to_string());
		}
	}
	let enter = resolve_camera_effect_transition(request.enter, 450);
	let leave = resolve_camera_effect_transition(request.leave, 650);
	if enter.duration_ms > MAX_TRANSITION_MS || leave.duration_ms > MAX_TRANSITION_MS {
		return Err(format!("camera effect transition duration must be <= {MAX_TRANSITION_MS} ms"));
	}
	if request.hold_ms.unwrap_or(5_000) > MAX_HOLD_MS {
		return Err(format!("camera effect hold_ms must be <= {MAX_HOLD_MS}"));
	}
	for transition in [enter, leave] {
		if matches!(transition.easing, CameraTransitionEasing::None) && transition.duration_ms != 0 {
			return Err("camera effect easing=none requires duration_ms=0".to_string());
		}
	}
	let finite3 = |values: [f32; 3]| values.into_iter().all(f32::is_finite);
	match request.pose {
		Some(CameraEffectPose::Orbit {
			target_xyz,
			longitude_deg,
			latitude_deg,
			radius,
		}) => {
			if target_xyz.is_some_and(|value| !finite3(value))
				|| longitude_deg.is_some_and(|value| !value.is_finite())
				|| latitude_deg.is_some_and(|value| !value.is_finite())
				|| radius.is_some_and(|value| !value.is_finite())
			{
				return Err("orbit pose values must be finite".to_string());
			}
			if latitude_deg.is_some_and(|value| !(-89.9..=89.9).contains(&value))
				|| radius.is_some_and(|value| !(0.05..=100.0).contains(&value))
			{
				return Err("orbit latitude_deg must be within -89.9..=89.9 and radius within 0.05..=100".to_string());
			}
		}
		Some(CameraEffectPose::Cartesian {
			position_xyz,
			rotation_euler_deg,
			rotation_order,
		}) => {
			let rotation = rotation_euler_deg.unwrap_or(CameraEffectEulerRotation {
				yaw: None,
				pitch: None,
				roll: None,
			});
			if position_xyz.is_some_and(|value| !finite3(value))
				|| rotation.yaw.is_some_and(|value| !value.is_finite())
				|| rotation.pitch.is_some_and(|value| !value.is_finite())
				|| rotation.roll.is_some_and(|value| !value.is_finite())
			{
				return Err("cartesian pose values must be finite".to_string());
			}
			if rotation.pitch.is_some_and(|value| !(-89.9..=89.9).contains(&value)) {
				return Err("cartesian pitch must be within -89.9..=89.9".to_string());
			}
			if rotation.roll.is_some_and(|value| value.abs() > 0.001) {
				return Err("cartesian roll is unsupported by the orbit camera and must be zero".to_string());
			}
			let _ = rotation_order.unwrap_or(CameraEffectRotationOrder::Yxz);
		}
		None => {}
	}
	let changes_camera = request.diagonal_fov_deg.is_some()
		|| match request.pose {
			Some(CameraEffectPose::Orbit {
				target_xyz,
				longitude_deg,
				latitude_deg,
				radius,
			}) => target_xyz.is_some() || longitude_deg.is_some() || latitude_deg.is_some() || radius.is_some(),
			Some(CameraEffectPose::Cartesian {
				position_xyz,
				rotation_euler_deg,
				..
			}) => {
				position_xyz.is_some()
					|| rotation_euler_deg
						.is_some_and(|rotation| rotation.yaw.is_some() || rotation.pitch.is_some() || rotation.roll.is_some())
			}
			None => false,
		};
	if !changes_camera {
		return Err("camera effect must change at least one pose or FOV field".to_string());
	}
	Ok(request)
}

fn camera_effect_target(captured: gpu::CameraStateSnapshot, request: CameraEffectRequest) -> gpu::CameraStateSnapshot {
	let diagonal_fov_deg = request.diagonal_fov_deg.unwrap_or(captured.diagonal_fov_deg);
	let mut target = match request.pose {
		Some(CameraEffectPose::Orbit {
			target_xyz,
			longitude_deg,
			latitude_deg,
			radius,
		}) => gpu::CameraStateSnapshot {
			target: target_xyz.unwrap_or(captured.target),
			longitude_deg: longitude_deg.unwrap_or(captured.longitude_deg),
			latitude_deg: latitude_deg.unwrap_or(captured.latitude_deg),
			radius: radius.unwrap_or(captured.radius),
			diagonal_fov_deg,
		},
		Some(CameraEffectPose::Cartesian {
			position_xyz,
			rotation_euler_deg,
			rotation_order,
		}) => {
			let _ = rotation_order.unwrap_or(CameraEffectRotationOrder::Yxz);
			let captured_yaw = captured.longitude_deg - 180.0;
			let captured_pitch = -captured.latitude_deg;
			let rotation = rotation_euler_deg.unwrap_or(CameraEffectEulerRotation {
				yaw: None,
				pitch: None,
				roll: None,
			});
			let yaw_deg = rotation.yaw.unwrap_or(captured_yaw);
			let pitch_deg = rotation.pitch.unwrap_or(captured_pitch);
			let yaw = yaw_deg.to_radians();
			let pitch = pitch_deg.to_radians();
			let forward = [yaw.sin() * pitch.cos(), pitch.sin(), -yaw.cos() * pitch.cos()];
			let radius = captured.radius;
			let longitude = captured.longitude_deg.to_radians();
			let latitude = captured.latitude_deg.to_radians();
			let cos_latitude = latitude.cos();
			let captured_position = [
				captured.target[0] + radius * cos_latitude * longitude.sin(),
				captured.target[1] + radius * latitude.sin(),
				captured.target[2] - radius * cos_latitude * longitude.cos(),
			];
			let position_xyz = position_xyz.unwrap_or(captured_position);
			gpu::CameraStateSnapshot {
				target: [
					position_xyz[0] + forward[0] * radius,
					position_xyz[1] + forward[1] * radius,
					position_xyz[2] + forward[2] * radius,
				],
				longitude_deg: yaw_deg + 180.0,
				latitude_deg: -pitch_deg,
				radius,
				diagonal_fov_deg,
			}
		}
		None => gpu::CameraStateSnapshot {
			diagonal_fov_deg,
			..captured
		},
	};
	target.longitude_deg = target.longitude_deg.rem_euclid(360.0);
	target
}

fn resolve_camera_effect_transition(
	transition: Option<CameraEffectTransition>,
	default_duration_ms: u32,
) -> ResolvedCameraEffectTransition {
	let transition = transition.unwrap_or(CameraEffectTransition {
		duration_ms: None,
		easing: None,
	});
	let easing = transition.easing.unwrap_or(CameraTransitionEasing::EaseInOutCubic);
	let duration_ms = transition.duration_ms.unwrap_or_else(|| {
		if matches!(easing, CameraTransitionEasing::None) {
			0
		} else {
			default_duration_ms
		}
	});
	ResolvedCameraEffectTransition { duration_ms, easing }
}

fn parse_animator_transition_curve(value: &str) -> Option<AnimatorTransitionCurve> {
	match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"linear" => Some(AnimatorTransitionCurve::Linear),
		"ease_in" | "easein" => Some(AnimatorTransitionCurve::EaseIn),
		"ease_out" | "easeout" => Some(AnimatorTransitionCurve::EaseOut),
		"ease_in_out" | "easeinout" => Some(AnimatorTransitionCurve::EaseInOut),
		_ => None,
	}
}

fn normalize_animator_action_mode_runtime(value: &str) -> String {
	match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"one_shot" | "oneshot" | "momentary" | "button" => "one_shot".to_string(),
		"toggle" | "on_off" | "switch" => "toggle".to_string(),
		"off" | "none" | "disabled" => "off".to_string(),
		_ => "toggle".to_string(),
	}
}

fn normalize_animator_transition_curve_runtime(value: &str) -> Option<String> {
	let normalized = value.trim().to_ascii_lowercase().replace('-', "_");
	match normalized.as_str() {
		"linear" | "ease_in" | "ease_out" | "ease_in_out" => Some(normalized),
		_ => None,
	}
}

fn normalize_input_binding_kind_runtime(value: &str) -> WardrobeBindingKind {
	match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
		"midi_note" | "midi" | "note" => WardrobeBindingKind::MidiNote,
		"sign" => WardrobeBindingKind::Sign,
		_ => WardrobeBindingKind::Keyboard,
	}
}

fn wardrobe_bindings_from_runtime_controls(bindings: Vec<WardrobeProfileBindingControl>) -> Vec<WardrobeBindingOptions> {
	let mut out = Vec::new();
	for binding in bindings {
		let set_id = binding.set_id.trim().to_string();
		let kind = normalize_input_binding_kind_runtime(&binding.kind);
		match kind {
			WardrobeBindingKind::Keyboard | WardrobeBindingKind::Sign => {
				let binding_text = binding.binding.as_deref().map(str::trim).unwrap_or("");
				if binding_text.is_empty() {
					continue;
				}
				out.push(WardrobeBindingOptions {
					set_id,
					kind,
					binding: binding_text.to_string(),
					device: None,
					channel: None,
					note: None,
				});
			}
			WardrobeBindingKind::MidiNote => {
				let (Some(channel), Some(note)) = (binding.channel, binding.note) else {
					continue;
				};
				if !(1..=16).contains(&channel) || note > 127 {
					continue;
				}
				out.push(WardrobeBindingOptions {
					set_id,
					kind,
					binding: String::new(),
					device: binding.device.and_then(|device| {
						let device = device.trim().to_string();
						(!device.is_empty()).then_some(device)
					}),
					channel: Some(channel),
					note: Some(note),
				});
			}
		}
	}
	out
}

fn animator_bindings_from_runtime_controls(bindings: Vec<AnimatorProfileBindingControl>) -> Vec<AnimatorActionBindingOptions> {
	let mut out = Vec::new();
	for binding in bindings {
		let action_id = binding.action_id.trim();
		if action_id.is_empty() {
			continue;
		}
		let kind = normalize_input_binding_kind_runtime(&binding.kind);
		match kind {
			WardrobeBindingKind::Keyboard | WardrobeBindingKind::Sign => {
				let binding_text = binding.binding.as_deref().map(str::trim).unwrap_or("");
				if binding_text.is_empty() {
					continue;
				}
				out.push(AnimatorActionBindingOptions {
					action_id: action_id.to_string(),
					kind,
					binding: binding_text.to_string(),
					device: None,
					channel: None,
					note: None,
				});
			}
			WardrobeBindingKind::MidiNote => {
				let (Some(channel), Some(note)) = (binding.channel, binding.note) else {
					continue;
				};
				if !(1..=16).contains(&channel) || note > 127 {
					continue;
				}
				out.push(AnimatorActionBindingOptions {
					action_id: action_id.to_string(),
					kind,
					binding: String::new(),
					device: binding.device.and_then(|device| {
						let device = device.trim().to_string();
						(!device.is_empty()).then_some(device)
					}),
					channel: Some(channel),
					note: Some(note),
				});
			}
		}
	}
	out
}

fn ease_animator_transition(t: f32, curve: AnimatorTransitionCurve) -> f32 {
	let t = t.clamp(0.0, 1.0);
	match curve {
		AnimatorTransitionCurve::Linear => t,
		AnimatorTransitionCurve::EaseIn => t * t,
		AnimatorTransitionCurve::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
		AnimatorTransitionCurve::EaseInOut => {
			if t < 0.5 {
				2.0 * t * t
			} else {
				1.0 - (-2.0 * t + 2.0).powi(2) * 0.5
			}
		}
	}
}

fn lerp_camera_state(start: gpu::CameraStateSnapshot, end: gpu::CameraStateSnapshot, t: f32) -> gpu::CameraStateSnapshot {
	gpu::CameraStateSnapshot {
		target: [
			lerp(start.target[0], end.target[0], t),
			lerp(start.target[1], end.target[1], t),
			lerp(start.target[2], end.target[2], t),
		],
		longitude_deg: lerp_angle_deg(start.longitude_deg, end.longitude_deg, t),
		latitude_deg: lerp(start.latitude_deg, end.latitude_deg, t),
		radius: lerp(start.radius, end.radius, t),
		diagonal_fov_deg: lerp(start.diagonal_fov_deg, end.diagonal_fov_deg, t),
	}
}

fn lerp(start: f32, end: f32, t: f32) -> f32 {
	start + (end - start) * t
}

fn lerp_angle_deg(start: f32, end: f32, t: f32) -> f32 {
	start + shortest_angle_delta_deg(start, end) * t
}

fn shortest_angle_delta_deg(start: f32, end: f32) -> f32 {
	(end - start + 540.0).rem_euclid(360.0) - 180.0
}

fn parse_avatar_outline_policy(value: Option<&str>) -> Option<AvatarOutlinePolicy> {
	match value?.trim().to_ascii_lowercase().as_str() {
		"authored" => Some(AvatarOutlinePolicy::Authored),
		"off" | "none" | "disabled" => Some(AvatarOutlinePolicy::Off),
		"override" | "custom" => Some(AvatarOutlinePolicy::Override),
		_ => None,
	}
}

fn parse_avatar_outline_kind(value: Option<&str>) -> Option<AvatarOutlineKind> {
	match value?.trim().to_ascii_lowercase().as_str() {
		"silhouette" | "screen" | "mtoon" | "geometry" => Some(AvatarOutlineKind::Geometry),
		"ink" => Some(AvatarOutlineKind::Ink),
		"brush" | "hake" | "fude" => Some(AvatarOutlineKind::Brush),
		"double" | "double_outline" => Some(AvatarOutlineKind::Double),
		_ => None,
	}
}

fn avatar_outline_from_control(
	current: AvatarOutlineOptions,
	policy: Option<String>,
	kind: Option<String>,
	width: Option<f32>,
	color: Option<[f32; 3]>,
	lighting_mix: Option<f32>,
	roundness: Option<f32>,
) -> AvatarOutlineOptions {
	AvatarOutlineOptions {
		policy: parse_avatar_outline_policy(policy.as_deref()).unwrap_or(current.policy),
		kind: parse_avatar_outline_kind(kind.as_deref()).unwrap_or(current.kind),
		width: width.map(|v| v.clamp(0.0, 0.05)).or(current.width),
		color: color
			.map(|rgb| [rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)])
			.or(current.color),
		lighting_mix: lighting_mix.map(|v| v.clamp(0.0, 1.0)).or(current.lighting_mix),
		roundness: roundness.map(|v| v.clamp(0.0, 1.0)).or(current.roundness),
	}
}

fn clamp_rgb_control(rgb: [f32; 3]) -> [f32; 3] {
	[rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)]
}

fn legacy_light_reference_to_follow_camera_yaw(value: &str) -> Option<bool> {
	match value.trim().to_ascii_lowercase().as_str() {
		"camera" => Some(true),
		"world" | "model" => Some(false),
		_ => None,
	}
}

#[allow(clippy::too_many_arguments)]
fn lighting_from_control(
	current: LightingOptions,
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
) -> LightingOptions {
	LightingOptions {
		environment: EnvironmentLightOptions {
			enabled: environment_enabled.unwrap_or(current.environment.enabled),
			color: environment_color.map(clamp_rgb_control).unwrap_or(current.environment.color),
			intensity: environment_intensity.unwrap_or(current.environment.intensity).clamp(0.0, 2.0),
		},
		directional: DirectionalLightOptions {
			enabled: directional_enabled.unwrap_or(current.directional.enabled),
			color: directional_color.map(clamp_rgb_control).unwrap_or(current.directional.color),
			intensity: directional_intensity.unwrap_or(current.directional.intensity).clamp(0.0, 4.0),
			azimuth_deg: directional_azimuth_deg
				.unwrap_or(current.directional.azimuth_deg)
				.clamp(-360.0, 360.0),
			elevation_deg: directional_elevation_deg
				.unwrap_or(current.directional.elevation_deg)
				.clamp(-89.0, 89.0),
			follow_camera_yaw: directional_follow_camera_yaw.unwrap_or(current.directional.follow_camera_yaw),
			follow_camera_pitch: directional_follow_camera_pitch.unwrap_or(current.directional.follow_camera_pitch),
		},
	}
}

#[allow(clippy::too_many_arguments)]
fn environment_color_from_control(
	current: EnvironmentColorOptions,
	exposure: Option<f32>,
	contrast: Option<f32>,
	saturation: Option<f32>,
	look: Option<String>,
	intensity: Option<f32>,
	temperature: Option<f32>,
	tint: Option<f32>,
) -> EnvironmentColorOptions {
	let next_look = look
		.as_deref()
		.and_then(|value| value.parse::<ColorGradingLook>().ok())
		.unwrap_or(current.look);
	let mut next = EnvironmentColorOptions {
		exposure: exposure.unwrap_or(current.exposure).clamp(-4.0, 4.0),
		contrast: contrast.unwrap_or(current.contrast).clamp(0.0, 4.0),
		saturation: saturation.unwrap_or(current.saturation).clamp(0.0, 4.0),
		look: next_look,
		look_intensity: intensity.unwrap_or(current.look_intensity).clamp(0.0, 1.0),
		temperature: temperature.unwrap_or(current.temperature).clamp(-1.0, 1.0),
		tint: tint.unwrap_or(current.tint).clamp(-1.0, 1.0),
	};
	if matches!(next.look, ColorGradingLook::Neutral) {
		next.look_intensity = 0.0;
	}
	next
}

fn bloom_from_control(
	current: BloomOptions,
	enabled: Option<bool>,
	strength: Option<f32>,
	threshold: Option<f32>,
	radius: Option<f32>,
	quality: Option<String>,
) -> BloomOptions {
	BloomOptions {
		enabled: enabled.unwrap_or(current.enabled),
		strength: strength.unwrap_or(current.strength).clamp(0.0, 2.0),
		threshold: threshold.unwrap_or(current.threshold).clamp(0.0, 2.0),
		radius: radius.unwrap_or(current.radius).clamp(0.0, 32.0),
		quality: quality
			.as_deref()
			.and_then(|value| value.parse::<BloomQuality>().ok())
			.unwrap_or(current.quality),
	}
}

fn ssao_from_control(
	current: SsaoOptions,
	enabled: Option<bool>,
	strength: Option<f32>,
	radius: Option<f32>,
	bias: Option<f32>,
	range: Option<f32>,
) -> SsaoOptions {
	SsaoOptions {
		enabled: enabled.unwrap_or(current.enabled),
		strength: strength.unwrap_or(current.strength).clamp(0.0, 1.0),
		radius: radius.unwrap_or(current.radius).clamp(1.0, 24.0),
		bias: bias.unwrap_or(current.bias).clamp(0.0, 0.02),
		range: range.unwrap_or(current.range).clamp(0.001, 0.2),
	}
}

fn contact_shadow_from_control(
	current: ContactShadowOptions,
	enabled: Option<bool>,
	strength: Option<f32>,
	radius: Option<f32>,
	softness: Option<f32>,
	height: Option<f32>,
) -> ContactShadowOptions {
	ContactShadowOptions {
		enabled: enabled.unwrap_or(current.enabled),
		strength: strength.unwrap_or(current.strength).clamp(0.0, 1.0),
		radius: radius.unwrap_or(current.radius).clamp(0.05, 3.0),
		softness: softness.unwrap_or(current.softness).clamp(0.1, 8.0),
		height: height.unwrap_or(current.height).clamp(-1.0, 1.0),
	}
}

/// カメラの操作は、UN アプリの標準のまま。左ボタンは窓の移動に使うので、`VIEWER` ではない。
const CONTROLS: Controls = controls::STANDARD;

#[derive(Clone, Debug)]
enum StartupPhase {
	Model,
	TextureCache,
	TextureCompression,
	GpuUpload,
	Other(String),
}

impl StartupPhase {
	fn as_str(&self) -> &str {
		match self {
			Self::Model => "model",
			Self::TextureCache => "texture-cache",
			Self::TextureCompression => "texture-compression",
			Self::GpuUpload => "gpu-upload",
			Self::Other(phase) => phase.as_str(),
		}
	}

	fn overlay_phase_code(&self) -> f32 {
		match self {
			Self::Model => 1.0,
			Self::TextureCache => 2.0,
			Self::TextureCompression => 3.0,
			Self::GpuUpload => 4.0,
			Self::Other(_) => 0.0,
		}
	}
}

impl From<&str> for StartupPhase {
	fn from(value: &str) -> Self {
		match value {
			"model" => Self::Model,
			"texture-cache" => Self::TextureCache,
			"texture-compression" => Self::TextureCompression,
			"gpu-upload" => Self::GpuUpload,
			other => Self::Other(other.to_string()),
		}
	}
}

impl From<String> for StartupPhase {
	fn from(value: String) -> Self {
		match value.as_str() {
			"model" => Self::Model,
			"texture-cache" => Self::TextureCache,
			"texture-compression" => Self::TextureCompression,
			"gpu-upload" => Self::GpuUpload,
			_ => Self::Other(value),
		}
	}
}

fn startup_elapsed_suffix(started_at: Instant) -> String {
	let elapsed = started_at.elapsed();
	if elapsed.as_secs() >= 1 {
		format!(" ({:.1}s)", elapsed.as_secs_f32())
	} else {
		format!(" ({}ms)", elapsed.as_millis())
	}
}

fn startup_message(message: impl AsRef<str>, started_at: Instant) -> String {
	format!("{}{}", message.as_ref(), startup_elapsed_suffix(started_at))
}

fn compact_window_title_status(status: impl AsRef<str>) -> String {
	let status = status.as_ref();
	let mut compact = String::with_capacity(status.len().min(WINDOW_TITLE_STATUS_MAX_CHARS));
	for part in status.split_whitespace() {
		if !compact.is_empty() {
			compact.push(' ');
		}
		compact.push_str(part);
	}
	if compact.len() > WINDOW_TITLE_STATUS_MAX_CHARS {
		let mut char_indices = compact.char_indices();
		let truncate_at = char_indices
			.nth(WINDOW_TITLE_STATUS_MAX_CHARS.saturating_sub(1))
			.and_then(|(index, _)| char_indices.next().map(|_| index));
		if let Some(index) = truncate_at {
			compact.truncate(index);
			compact.push('…');
		}
	}
	compact
}

#[derive(Clone, Debug)]
struct StartupProgressState {
	phase: StartupPhase,
	current: u32,
	total: u32,
	message: String,
}

impl StartupProgressState {
	fn normalized_progress(&self) -> f32 {
		if self.total > 0 {
			(self.current as f32 / self.total as f32).clamp(0.0, 1.0)
		} else {
			-1.0
		}
	}
}

struct AvatarApp {
	opts: AvatarWindowOptions,
	title_base: String,
	event_proxy: EventLoopProxy<RendererControlEvent>,
	window: Option<Arc<Window>>,
	gpu: Option<GpuState>,
	stage: stage::Stage,
	preview_lease: Option<preview::PreviewLease>,
	preview_publisher: Option<preview::PreviewPublisher>,
	preview_window_enabled: bool,
	startup_progress: Option<StartupProgressState>,
	startup_pending_document: bool,
	startup_failed: Option<String>,
	runtime_status: Option<Arc<Mutex<RendererRuntimeSnapshot>>>,
	last_wall: Instant,
	next_frame_at: Instant,
	frame_rate_limit: FrameRateLimit,
	started_at: Instant,
	fps_smooth: f32,
	runtime_status_frame_seq: Cell<u32>,
	frame_pacing: FramePacingState,
	frame_trace: Option<FrameTraceState>,
	resolver_cache_key_generation: Arc<AtomicU64>,
	memory_stats_refresh_pending: Arc<AtomicBool>,
	/// 窓が後ろにある間も、キーボードとマウスを読んでいるか。
	listens_devices: bool,
	window_focused: bool,
	window_activation_seq: u64,
	title_refresh: u32,
	frame_bench: Option<FrameBenchState>,
	pending_surface_size: Option<(u32, u32)>,
	last_resize_at: Option<Instant>,
	/// カメラを動かすドラッグと、2度押し。
	look: controls::Pointer,
	look_clock: Instant,
	last_cursor_pos: Option<PhysicalPosition<f64>>,
	/// IPC からのカメラロック。true の間はマウスドラッグ / ホイールでカメラ操作不可。
	camera_locked: bool,
	current_modifiers: ModifiersState,
	close_hotkey: Option<CloseHotkey>,
	camera_transition_queue: VecDeque<QueuedCameraTransition>,
	active_camera_transition: Option<ActiveCameraTransition>,
	camera_effect_queue: VecDeque<CameraEffectRequest>,
	active_camera_effect: Option<ActiveCameraEffect>,
	wardrobe_transition: Option<WardrobeTransitionState>,
	outfit_load: Option<OutfitLoad>,
	/// 着替えの途中に頼まれた、次の衣装。最後の1つだけを覚える。
	next_outfit: Option<String>,
	outfit_turn: u64,
	portrait: Option<Icon>,
	portrait_attempts: u8,
	#[cfg(windows)]
	renderer_tray: Option<renderer_tray::RendererTray>,
	#[cfg(windows)]
	last_renderer_tray_refresh_at: Option<Instant>,
	#[cfg(windows)]
	wardrobe_hotkeys: Option<WardrobeHotkeyRuntime>,
	wardrobe_midi: Option<WardrobeMidiRuntime>,
	/// The expression worn over the tracked face, chosen by the window, a key or MIDI.
	chosen_face: Option<String>,
	/// 両手の合図で出している表情。
	sign_face: Option<SignFace>,
	active_profile_animator_actions: Vec<String>,
	active_animator_transitions: Vec<ActiveAnimatorTransition>,
}

#[derive(Clone, Debug)]
struct FrameBenchState {
	target_frames: u32,
	warmup_frames: u32,
	skipped_frames: u32,
	frames: u32,
	wall_ms: FrameBenchMetric,
	cpu_record_ms: FrameBenchMetric,
	cpu_record_no_surface_ms: FrameBenchMetric,
	cpu_total_ms: FrameBenchMetric,
	motion_apply_ms: FrameBenchMetric,
	dynamics_step_ms: FrameBenchMetric,
	dynamics_fixed_steps: FrameBenchMetric,
	dynamics_world_ms: FrameBenchMetric,
	dynamics_collider_ms: FrameBenchMetric,
	dynamics_solve_ms: FrameBenchMetric,
	dynamics_solve_collision_ms: FrameBenchMetric,
	dynamics_solve_propagate_ms: FrameBenchMetric,
	frame_globals_ms: FrameBenchMetric,
	surface_acquire_ms: FrameBenchMetric,
	target_prepare_ms: FrameBenchMetric,
	draw_state_refresh_ms: FrameBenchMetric,
	draw_doc_lock_ms: FrameBenchMetric,
	draw_expression_select_ms: FrameBenchMetric,
	draw_update_total_ms: FrameBenchMetric,
	scene_world_ms: FrameBenchMetric,
	draw_skin_palette_ms: FrameBenchMetric,
	draw_skin_palette_write_ms: FrameBenchMetric,
	draw_fur_source_vertices_ms: FrameBenchMetric,
	draw_expression_values_ms: FrameBenchMetric,
	draw_morph_weights_ms: FrameBenchMetric,
	draw_transform_loop_ms: FrameBenchMetric,
	bone_collider_debug_ms: FrameBenchMetric,
	command_encode_ms: FrameBenchMetric,
	submit_present_ms: FrameBenchMetric,
	spout_cpu_ms: FrameBenchMetric,
	contact_eval_ms: FrameBenchMetric,
	runtime_action_eval_ms: FrameBenchMetric,
	gpu_ms: FrameBenchMetric,
}

#[derive(Clone, Copy, Debug, Default)]
struct FrameBenchMetric {
	sum: f32,
	max: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct FramePacingSnapshot {
	wall_ms: f32,
	frame_target_late_ms: f32,
	wall_max_recent_ms: f32,
	wall_spike_count_recent: u32,
}

#[derive(Debug, Default)]
struct FramePacingState {
	wall_ms: VecDeque<f32>,
}

const FRAME_PACING_WINDOW_FRAMES: usize = 120;
const FRAME_PACING_SPIKE_TOLERANCE_MS: f32 = 1.0;
const FRAME_TRACE_ENV: &str = "UN_AVATAR_FRAME_TRACE_JSON";
const FRAME_TRACE_WINDOW_FRAMES: usize = 600;
const FRAME_TRACE_STARTUP_FRAMES: usize = 1200;

impl FramePacingState {
	fn push(&mut self, wall_ms: f32, frame_target_late_ms: f32, spike_threshold_ms: f32) -> FramePacingSnapshot {
		self.wall_ms.push_back(wall_ms);
		while self.wall_ms.len() > FRAME_PACING_WINDOW_FRAMES {
			self.wall_ms.pop_front();
		}
		let mut wall_max_recent_ms = 0.0f32;
		let mut wall_spike_count_recent = 0u32;
		for value in &self.wall_ms {
			wall_max_recent_ms = wall_max_recent_ms.max(*value);
			if *value > spike_threshold_ms + FRAME_PACING_SPIKE_TOLERANCE_MS {
				wall_spike_count_recent = wall_spike_count_recent.saturating_add(1);
			}
		}
		FramePacingSnapshot {
			wall_ms,
			frame_target_late_ms,
			wall_max_recent_ms,
			wall_spike_count_recent,
		}
	}
}

#[derive(Debug)]
struct FrameTraceState {
	path: PathBuf,
	started_at: Instant,
	next_seq: u64,
	last_unmotion_received_frames: u64,
	last_motion_applied_frames: u64,
	frames: VecDeque<FrameTraceEntry>,
	startup_frames: Vec<FrameTraceEntry>,
}

#[derive(Clone, Debug, Serialize)]
struct FrameTraceEntry {
	seq: u64,
	t_secs: f32,
	role: &'static str,
	wall_ms: f32,
	frame_target_late_ms: f32,
	wall_max_recent_ms: f32,
	wall_spike_count_recent: u32,
	cpu_busy_ms: f32,
	cpu_total_ms: f32,
	motion_apply_ms: f32,
	dynamics_step_ms: f32,
	dynamics_fixed_steps: u32,
	dynamics_world_ms: f32,
	dynamics_collider_ms: f32,
	dynamics_solve_ms: f32,
	dynamics_solve_collision_ms: f32,
	dynamics_solve_propagate_ms: f32,
	frame_globals_ms: f32,
	surface_acquire_ms: f32,
	target_prepare_ms: f32,
	draw_state_refresh_ms: f32,
	draw_doc_lock_ms: f32,
	draw_expression_select_ms: f32,
	draw_update_total_ms: f32,
	scene_world_ms: f32,
	draw_skin_palette_ms: f32,
	draw_skin_palette_write_ms: f32,
	draw_fur_source_vertices_ms: f32,
	draw_expression_values_ms: f32,
	draw_morph_weights_ms: f32,
	draw_transform_loop_ms: f32,
	bone_collider_debug_ms: f32,
	command_encode_ms: f32,
	submit_present_ms: f32,
	spout_cpu_ms: f32,
	contact_eval_ms: f32,
	runtime_action_eval_ms: f32,
	gpu_ms: f32,
	wardrobe_transition_active: bool,
	wardrobe_transition_remaining_work_bytes: u64,
	wardrobe_transition_total_work_bytes: u64,
	wardrobe_transition_image_budget_bytes: u64,
	wardrobe_transition_step_ms: u32,
	wardrobe_transition_ram_mb: Option<u64>,
	wardrobe_transition_memory_pressure: bool,
	unmotion_received_frames_total: u64,
	unmotion_received_frames_delta: u64,
	motion_applied_frames_total: u64,
	motion_applied_frames_delta: u64,
}

#[derive(Debug, Serialize)]
struct FrameTraceFile<'a> {
	version: u32,
	window_frames: usize,
	spike_threshold_ms: f32,
	frame_count: usize,
	frames: &'a VecDeque<FrameTraceEntry>,
	startup_frame_limit: usize,
	startup_frames: &'a [FrameTraceEntry],
}

impl FrameTraceState {
	fn from_env() -> Option<Self> {
		let raw = std::env::var_os(FRAME_TRACE_ENV)?;
		let raw = raw.to_string_lossy().trim().to_string();
		if raw.is_empty() || raw.eq_ignore_ascii_case("0") || raw.eq_ignore_ascii_case("false") || raw.eq_ignore_ascii_case("off") {
			return None;
		}
		let path = if raw.eq_ignore_ascii_case("1") || raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("on") {
			let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
			std::env::temp_dir().join(format!("un-avatar-frame-trace-{stamp}.json"))
		} else {
			PathBuf::from(raw)
		};
		eprintln!("un-avatar-renderer: frame trace enabled path={}", path.display());
		Some(Self {
			path,
			started_at: Instant::now(),
			next_seq: 0,
			last_unmotion_received_frames: 0,
			last_motion_applied_frames: 0,
			frames: VecDeque::with_capacity(FRAME_TRACE_WINDOW_FRAMES),
			startup_frames: Vec::with_capacity(FRAME_TRACE_STARTUP_FRAMES),
		})
	}

	fn push(
		&mut self,
		role: &'static str,
		timings: &FrameTimings,
		pacing: FramePacingSnapshot,
		unmotion_received_frames: u64,
		motion_applied_frames: u64,
		wardrobe_asset_upload: Option<&WardrobeAssetUploadPlan>,
	) {
		let unmotion_received_frames_delta = unmotion_received_frames.saturating_sub(self.last_unmotion_received_frames);
		let motion_applied_frames_delta = motion_applied_frames.saturating_sub(self.last_motion_applied_frames);
		let wardrobe_progress = wardrobe_asset_upload.map(|plan| &plan.transition_progress);
		self.last_unmotion_received_frames = unmotion_received_frames;
		self.last_motion_applied_frames = motion_applied_frames;
		self.frames.push_back(FrameTraceEntry {
			seq: self.next_seq,
			t_secs: self.started_at.elapsed().as_secs_f32(),
			role,
			wall_ms: pacing.wall_ms,
			frame_target_late_ms: pacing.frame_target_late_ms,
			wall_max_recent_ms: pacing.wall_max_recent_ms,
			wall_spike_count_recent: pacing.wall_spike_count_recent,
			cpu_busy_ms: frame_cpu_busy_ms(timings),
			cpu_total_ms: timings.cpu_total_ms,
			motion_apply_ms: timings.motion_apply_ms,
			dynamics_step_ms: timings.dynamics_step_ms,
			dynamics_fixed_steps: timings.dynamics_profile.fixed_steps,
			dynamics_world_ms: timings.dynamics_profile.world_ms,
			dynamics_collider_ms: timings.dynamics_profile.collider_ms,
			dynamics_solve_ms: timings.dynamics_profile.solve_ms,
			dynamics_solve_collision_ms: timings.dynamics_profile.solve_collision_ms,
			dynamics_solve_propagate_ms: timings.dynamics_profile.solve_propagate_ms,
			frame_globals_ms: timings.frame_globals_ms,
			surface_acquire_ms: timings.surface_acquire_ms,
			target_prepare_ms: timings.target_prepare_ms,
			draw_state_refresh_ms: timings.draw_state_refresh_ms,
			draw_doc_lock_ms: timings.draw_doc_lock_ms,
			draw_expression_select_ms: timings.draw_expression_select_ms,
			draw_update_total_ms: timings.draw_update_total_ms,
			scene_world_ms: timings.scene_world_ms,
			draw_skin_palette_ms: timings.draw_skin_palette_ms,
			draw_skin_palette_write_ms: timings.draw_skin_palette_write_ms,
			draw_fur_source_vertices_ms: timings.draw_fur_source_vertices_ms,
			draw_expression_values_ms: timings.draw_expression_values_ms,
			draw_morph_weights_ms: timings.draw_morph_weights_ms,
			draw_transform_loop_ms: timings.draw_transform_loop_ms,
			bone_collider_debug_ms: timings.bone_collider_debug_ms,
			command_encode_ms: timings.command_encode_ms,
			submit_present_ms: timings.submit_present_ms,
			spout_cpu_ms: timings.spout_cpu_ms,
			contact_eval_ms: timings.contact_eval_ms,
			runtime_action_eval_ms: timings.runtime_action_eval_ms,
			gpu_ms: timings.gpu_ms,
			wardrobe_transition_active: wardrobe_progress.is_some_and(|progress| progress.active),
			wardrobe_transition_remaining_work_bytes: wardrobe_progress.map_or(0, |progress| progress.remaining_work_bytes),
			wardrobe_transition_total_work_bytes: wardrobe_progress.map_or(0, |progress| progress.total_work_bytes),
			wardrobe_transition_image_budget_bytes: wardrobe_progress.map_or(0, |progress| progress.image_upload_budget_bytes),
			wardrobe_transition_step_ms: wardrobe_progress.map_or(0, |progress| progress.last_step_ms),
			wardrobe_transition_ram_mb: wardrobe_progress.and_then(|progress| progress.process_ram_mb),
			wardrobe_transition_memory_pressure: wardrobe_progress.is_some_and(|progress| progress.memory_pressure),
			unmotion_received_frames_total: unmotion_received_frames,
			unmotion_received_frames_delta,
			motion_applied_frames_total: motion_applied_frames,
			motion_applied_frames_delta,
		});
		if self.startup_frames.len() < FRAME_TRACE_STARTUP_FRAMES {
			self.startup_frames.push(self.frames.back().expect("frame just recorded").clone());
		}
		self.next_seq = self.next_seq.saturating_add(1);
		while self.frames.len() > FRAME_TRACE_WINDOW_FRAMES {
			self.frames.pop_front();
		}
	}

	fn write_json_with_threshold(&self, spike_threshold_ms: f32) -> Result<(), String> {
		if let Some(parent) = self.path.parent() {
			std::fs::create_dir_all(parent).map_err(|e| format!("create frame trace dir {}: {e}", parent.display()))?;
		}
		let file = FrameTraceFile {
			version: 1,
			window_frames: FRAME_TRACE_WINDOW_FRAMES,
			spike_threshold_ms,
			frame_count: self.frames.len(),
			frames: &self.frames,
			startup_frame_limit: FRAME_TRACE_STARTUP_FRAMES,
			startup_frames: &self.startup_frames,
		};
		let json = serde_json::to_string_pretty(&file).map_err(|e| format!("serialize frame trace: {e}"))?;
		std::fs::write(&self.path, json).map_err(|e| format!("write frame trace {}: {e}", self.path.display()))
	}
}

impl FrameBenchMetric {
	fn push(&mut self, value: f32) {
		self.sum += value;
		self.max = self.max.max(value);
	}

	fn avg(self, frames: u32) -> f32 {
		if frames == 0 { 0.0 } else { self.sum / frames as f32 }
	}
}

impl FrameBenchState {
	fn new(target_frames: u32) -> Self {
		Self {
			target_frames: target_frames.max(1),
			warmup_frames: 5,
			skipped_frames: 0,
			frames: 0,
			wall_ms: FrameBenchMetric::default(),
			cpu_record_ms: FrameBenchMetric::default(),
			cpu_record_no_surface_ms: FrameBenchMetric::default(),
			cpu_total_ms: FrameBenchMetric::default(),
			motion_apply_ms: FrameBenchMetric::default(),
			dynamics_step_ms: FrameBenchMetric::default(),
			dynamics_fixed_steps: FrameBenchMetric::default(),
			dynamics_world_ms: FrameBenchMetric::default(),
			dynamics_collider_ms: FrameBenchMetric::default(),
			dynamics_solve_ms: FrameBenchMetric::default(),
			dynamics_solve_collision_ms: FrameBenchMetric::default(),
			dynamics_solve_propagate_ms: FrameBenchMetric::default(),
			frame_globals_ms: FrameBenchMetric::default(),
			surface_acquire_ms: FrameBenchMetric::default(),
			target_prepare_ms: FrameBenchMetric::default(),
			draw_state_refresh_ms: FrameBenchMetric::default(),
			draw_doc_lock_ms: FrameBenchMetric::default(),
			draw_expression_select_ms: FrameBenchMetric::default(),
			draw_update_total_ms: FrameBenchMetric::default(),
			scene_world_ms: FrameBenchMetric::default(),
			draw_skin_palette_ms: FrameBenchMetric::default(),
			draw_skin_palette_write_ms: FrameBenchMetric::default(),
			draw_fur_source_vertices_ms: FrameBenchMetric::default(),
			draw_expression_values_ms: FrameBenchMetric::default(),
			draw_morph_weights_ms: FrameBenchMetric::default(),
			draw_transform_loop_ms: FrameBenchMetric::default(),
			bone_collider_debug_ms: FrameBenchMetric::default(),
			command_encode_ms: FrameBenchMetric::default(),
			submit_present_ms: FrameBenchMetric::default(),
			spout_cpu_ms: FrameBenchMetric::default(),
			contact_eval_ms: FrameBenchMetric::default(),
			runtime_action_eval_ms: FrameBenchMetric::default(),
			gpu_ms: FrameBenchMetric::default(),
		}
	}

	fn push(&mut self, timings: &FrameTimings) -> bool {
		if self.skipped_frames < self.warmup_frames {
			self.skipped_frames = self.skipped_frames.saturating_add(1);
			return false;
		}
		self.frames = self.frames.saturating_add(1);
		self.wall_ms.push(timings.wall_since_last_ms);
		self.cpu_record_ms.push(timings.cpu_record_ms);
		self.cpu_record_no_surface_ms.push(frame_cpu_busy_ms(timings));
		self.cpu_total_ms.push(timings.cpu_total_ms);
		self.motion_apply_ms.push(timings.motion_apply_ms);
		self.dynamics_step_ms.push(timings.dynamics_step_ms);
		self.dynamics_fixed_steps.push(timings.dynamics_profile.fixed_steps as f32);
		self.dynamics_world_ms.push(timings.dynamics_profile.world_ms);
		self.dynamics_collider_ms.push(timings.dynamics_profile.collider_ms);
		self.dynamics_solve_ms.push(timings.dynamics_profile.solve_ms);
		self.dynamics_solve_collision_ms.push(timings.dynamics_profile.solve_collision_ms);
		self.dynamics_solve_propagate_ms.push(timings.dynamics_profile.solve_propagate_ms);
		self.frame_globals_ms.push(timings.frame_globals_ms);
		self.surface_acquire_ms.push(timings.surface_acquire_ms);
		self.target_prepare_ms.push(timings.target_prepare_ms);
		self.draw_state_refresh_ms.push(timings.draw_state_refresh_ms);
		self.draw_doc_lock_ms.push(timings.draw_doc_lock_ms);
		self.draw_expression_select_ms.push(timings.draw_expression_select_ms);
		self.draw_update_total_ms.push(timings.draw_update_total_ms);
		self.scene_world_ms.push(timings.scene_world_ms);
		self.draw_skin_palette_ms.push(timings.draw_skin_palette_ms);
		self.draw_skin_palette_write_ms.push(timings.draw_skin_palette_write_ms);
		self.draw_fur_source_vertices_ms.push(timings.draw_fur_source_vertices_ms);
		self.draw_expression_values_ms.push(timings.draw_expression_values_ms);
		self.draw_morph_weights_ms.push(timings.draw_morph_weights_ms);
		self.draw_transform_loop_ms.push(timings.draw_transform_loop_ms);
		self.bone_collider_debug_ms.push(timings.bone_collider_debug_ms);
		self.command_encode_ms.push(timings.command_encode_ms);
		self.submit_present_ms.push(timings.submit_present_ms);
		self.spout_cpu_ms.push(timings.spout_cpu_ms);
		self.contact_eval_ms.push(timings.contact_eval_ms);
		self.runtime_action_eval_ms.push(timings.runtime_action_eval_ms);
		self.gpu_ms.push(timings.gpu_ms);
		self.frames >= self.target_frames
	}

	fn log_summary(&self) {
		let frames = self.frames.max(1);
		let fps = if self.wall_ms.avg(frames) > 0.01 {
			1000.0 / self.wall_ms.avg(frames)
		} else {
			0.0
		};
		let dynamics_profile_enabled = self.dynamics_fixed_steps.max > 0.0
			|| self.dynamics_world_ms.max > 0.0
			|| self.dynamics_collider_ms.max > 0.0
			|| self.dynamics_solve_ms.max > 0.0;
		eprintln!(
			"un-avatar-renderer: frame bench frames={} warmup={} fps_avg={:.1} wall_avg={:.2}ms wall_max={:.2}ms cpu_record_avg={:.2}ms cpu_record_max={:.2}ms cpu_no_surface_avg={:.2}ms cpu_no_surface_max={:.2}ms cpu_total_avg={:.2}ms cpu_total_max={:.2}ms gpu_avg={:.2}ms gpu_max={:.2}ms",
			self.frames,
			self.skipped_frames,
			fps,
			self.wall_ms.avg(frames),
			self.wall_ms.max,
			self.cpu_record_ms.avg(frames),
			self.cpu_record_ms.max,
			self.cpu_record_no_surface_ms.avg(frames),
			self.cpu_record_no_surface_ms.max,
			self.cpu_total_ms.avg(frames),
			self.cpu_total_ms.max,
			self.gpu_ms.avg(frames),
			self.gpu_ms.max,
		);
		let dynamics_profile_detail = if dynamics_profile_enabled {
			format!(
				" dyn_steps={:.2}/{:.2} dyn_world={:.2}/{:.2}ms dyn_colliders={:.2}/{:.2}ms dyn_solve={:.2}/{:.2}ms dyn_solve_collision={:.2}/{:.2}ms dyn_solve_propagate={:.2}/{:.2}ms",
				self.dynamics_fixed_steps.avg(frames),
				self.dynamics_fixed_steps.max,
				self.dynamics_world_ms.avg(frames),
				self.dynamics_world_ms.max,
				self.dynamics_collider_ms.avg(frames),
				self.dynamics_collider_ms.max,
				self.dynamics_solve_ms.avg(frames),
				self.dynamics_solve_ms.max,
				self.dynamics_solve_collision_ms.avg(frames),
				self.dynamics_solve_collision_ms.max,
				self.dynamics_solve_propagate_ms.avg(frames),
				self.dynamics_solve_propagate_ms.max,
			)
		} else {
			String::new()
		};
		eprintln!(
			"un-avatar-renderer: frame bench detail motion={:.2}/{:.2}ms dynamics={:.2}/{:.2}ms{} globals={:.2}/{:.2}ms surface={:.2}/{:.2}ms target={:.2}/{:.2}ms draw_state={:.2}/{:.2}ms doc_lock={:.2}/{:.2}ms expr_select={:.2}/{:.2}ms draw_update={:.2}/{:.2}ms scene_world={:.2}/{:.2}ms skin_palette={:.2}/{:.2}ms skin_write={:.2}/{:.2}ms fur_source={:.2}/{:.2}ms expr_values={:.2}/{:.2}ms morph_weights={:.2}/{:.2}ms draw_transform={:.2}/{:.2}ms collider_debug={:.2}/{:.2}ms command={:.2}/{:.2}ms submit={:.2}/{:.2}ms spout={:.2}/{:.2}ms contact={:.2}/{:.2}ms actions={:.2}/{:.2}ms",
			self.motion_apply_ms.avg(frames),
			self.motion_apply_ms.max,
			self.dynamics_step_ms.avg(frames),
			self.dynamics_step_ms.max,
			dynamics_profile_detail,
			self.frame_globals_ms.avg(frames),
			self.frame_globals_ms.max,
			self.surface_acquire_ms.avg(frames),
			self.surface_acquire_ms.max,
			self.target_prepare_ms.avg(frames),
			self.target_prepare_ms.max,
			self.draw_state_refresh_ms.avg(frames),
			self.draw_state_refresh_ms.max,
			self.draw_doc_lock_ms.avg(frames),
			self.draw_doc_lock_ms.max,
			self.draw_expression_select_ms.avg(frames),
			self.draw_expression_select_ms.max,
			self.draw_update_total_ms.avg(frames),
			self.draw_update_total_ms.max,
			self.scene_world_ms.avg(frames),
			self.scene_world_ms.max,
			self.draw_skin_palette_ms.avg(frames),
			self.draw_skin_palette_ms.max,
			self.draw_skin_palette_write_ms.avg(frames),
			self.draw_skin_palette_write_ms.max,
			self.draw_fur_source_vertices_ms.avg(frames),
			self.draw_fur_source_vertices_ms.max,
			self.draw_expression_values_ms.avg(frames),
			self.draw_expression_values_ms.max,
			self.draw_morph_weights_ms.avg(frames),
			self.draw_morph_weights_ms.max,
			self.draw_transform_loop_ms.avg(frames),
			self.draw_transform_loop_ms.max,
			self.bone_collider_debug_ms.avg(frames),
			self.bone_collider_debug_ms.max,
			self.command_encode_ms.avg(frames),
			self.command_encode_ms.max,
			self.submit_present_ms.avg(frames),
			self.submit_present_ms.max,
			self.spout_cpu_ms.avg(frames),
			self.spout_cpu_ms.max,
			self.contact_eval_ms.avg(frames),
			self.contact_eval_ms.max,
			self.runtime_action_eval_ms.avg(frames),
			self.runtime_action_eval_ms.max,
		);
	}
}

fn frame_cpu_busy_ms(timings: &FrameTimings) -> f32 {
	(timings.cpu_record_ms - timings.surface_acquire_ms).max(0.0)
}

impl AvatarApp {
	fn new(mut opts: AvatarWindowOptions, event_proxy: EventLoopProxy<RendererControlEvent>) -> Self {
		if opts.transparent {
			opts.clear_color.a = 0.0;
		} else {
			opts.clear_color.a = 1.0;
		}
		let title_base = opts.title.clone();
		opts.target_fps = clamp_target_fps(opts.target_fps);
		let runtime_status = if let Some(base_key) = opts.runtime_bus_key.clone() {
			Some(start_runtime_bus(base_key, &opts, event_proxy.clone()))
		} else {
			opts.runtime_status_address
				.map(|address| start_runtime_status_server(address, &opts))
		}
		.or_else(|| Some(Arc::new(Mutex::new(initial_runtime_snapshot(&opts)))));
		if let (Some(instance_id), Some(status)) = (opts.unaa_z_instance_id.clone(), runtime_status.as_ref()) {
			start_unaa_z_renderer(instance_id, opts.title.clone(), Arc::clone(status), event_proxy.clone());
		}
		let close_hotkey = match CloseHotkey::parse(&opts.close_hotkey) {
			Ok(close_hotkey) => close_hotkey,
			Err(error) => {
				eprintln!("un-avatar-renderer: invalid --close-hotkey '{}': {error}", opts.close_hotkey);
				CloseHotkey::parse("Escape").ok().flatten()
			}
		};
		let camera_locked = opts.camera_locked;
		let frame_bench = opts.bench_frames.map(FrameBenchState::new);
		let preview_window_enabled = !(opts.spout.enabled && opts.start_minimized);
		let frame_rate_limit = FrameRateLimit::new(opts.target_fps, frame_poll_margin_from_env());
		Self {
			stage: stage::Stage::new(opts.title.clone()),
			opts,
			title_base,
			event_proxy,
			window: None,
			gpu: None,
			preview_lease: None,
			preview_publisher: None,
			preview_window_enabled,
			startup_progress: None,
			startup_pending_document: false,
			startup_failed: None,
			runtime_status,
			last_wall: Instant::now(),
			next_frame_at: Instant::now(),
			frame_rate_limit,
			started_at: Instant::now(),
			fps_smooth: 60.0,
			runtime_status_frame_seq: Cell::new(0),
			frame_pacing: FramePacingState::default(),
			frame_trace: FrameTraceState::from_env(),
			resolver_cache_key_generation: Arc::new(AtomicU64::new(0)),
			memory_stats_refresh_pending: Arc::new(AtomicBool::new(false)),
			listens_devices: false,
			window_focused: false,
			window_activation_seq: 0,
			title_refresh: 0,
			frame_bench,
			pending_surface_size: None,
			last_resize_at: None,
			look: controls::Pointer::default(),
			look_clock: Instant::now(),
			last_cursor_pos: None,
			camera_locked,
			current_modifiers: ModifiersState::default(),
			close_hotkey,
			camera_transition_queue: VecDeque::new(),
			active_camera_transition: None,
			camera_effect_queue: VecDeque::new(),
			active_camera_effect: None,
			wardrobe_transition: None,
			outfit_load: None,
			next_outfit: None,
			outfit_turn: 0,
			portrait: None,
			portrait_attempts: 0,
			#[cfg(windows)]
			renderer_tray: None,
			#[cfg(windows)]
			last_renderer_tray_refresh_at: None,
			#[cfg(windows)]
			wardrobe_hotkeys: None,
			wardrobe_midi: None,
			chosen_face: None,
			sign_face: None,
			active_profile_animator_actions: Vec::new(),
			active_animator_transitions: Vec::new(),
		}
	}

	fn request_redraw(&self) {
		if let Some(w) = &self.window {
			w.request_redraw();
		}
	}

	fn schedule_next_window_frame_after_render(&mut self, now: Instant) {
		let frame_interval = self.effective_preview_frame_interval();
		let mut next = if now > self.next_frame_at + FRAME_PACING_RESYNC_AFTER_LATE {
			now + frame_interval
		} else {
			self.next_frame_at + frame_interval
		};
		if next <= now {
			next = now + frame_interval;
		}
		self.next_frame_at = next;
	}

	fn monitor_refresh_interval(&self) -> Option<Duration> {
		let Some(window) = self.window.as_ref() else {
			return None;
		};
		window
			.current_monitor()
			.and_then(|monitor| monitor.refresh_rate_millihertz())
			.map(|millihertz| millihertz as f32 / 1000.0)
			.and_then(frame_interval_from_hz)
	}

	fn effective_preview_frame_interval(&self) -> Duration {
		let Some(refresh_interval) = self.monitor_refresh_interval() else {
			return self.frame_rate_limit.frame_interval;
		};
		self.frame_rate_limit.frame_interval.max(refresh_interval)
	}

	fn should_defer_early_redraw(&self, now: Instant) -> bool {
		self.preview_window_enabled
			&& self.startup_progress.is_none()
			&& self.startup_failed.is_none()
			&& self
				.wardrobe_transition
				.as_ref()
				.is_none_or(|transition| !matches!(transition.phase, WardrobeTransitionPhase::Applying))
			&& now + Duration::from_micros(250) < self.next_frame_at
	}

	fn wait_until_next_frame(&self, event_loop: &ActiveEventLoop, now: Instant) {
		let poll_at = self
			.next_frame_at
			.checked_sub(self.frame_rate_limit.poll_margin)
			.unwrap_or(self.next_frame_at);
		if self.frame_rate_limit.poll_margin > Duration::ZERO && now >= poll_at {
			event_loop.set_control_flow(ControlFlow::Poll);
		} else {
			event_loop.set_control_flow(ControlFlow::WaitUntil(poll_at));
		}
	}

	fn effective_preview_frame_target_ms(&self) -> f32 {
		self.effective_preview_frame_interval().as_secs_f32() * 1000.0
	}

	/// 管理画面が見ている間だけ、いまの姿を送る。描いた1枚は、後のフレームで受け取る。
	fn step_preview(&mut self, shows_avatar: bool) {
		// 衣装替えの間は、カメラが舞台の袖へ動く。途中の姿は送らず、戻ってから送り直す。
		let dressing = self.wardrobe_transition.is_some();
		let now = Instant::now();
		let expired = self.preview_lease.is_some_and(|l| l.expired(now));
		if expired {
			self.preview_lease = None;
		}
		let request = self.stage.request(now);
		let Some(gpu) = self.gpu.as_mut() else { return };
		let need_portrait = self.portrait.is_none() && self.opts.icon_path.is_none() && self.portrait_attempts < 4;
		if !need_portrait && self.stage.pending.is_none() && self.preview_lease.is_none() && request.is_none() {
			if expired {
				gpu.drop_preview();
			}
			return;
		}
		let image = gpu.take_preview();
		let image_missing = image.is_none();
		if gpu.preview_pending() {
			return;
		}
		if need_portrait
			&& shows_avatar
			&& !dressing
			&& let Some(frame) = image.as_ref()
		{
			self.portrait_attempts += 1;
			if let Some(pixels) = portrait_pixels(frame)
				&& let Ok(icon) = Icon::from_rgba(pixels.clone(), 64, 64)
			{
				if let Some(window) = &self.window {
					#[cfg(windows)]
					window.set_taskbar_icon(Some(icon.clone()));
					window.set_window_icon(Some(icon.clone()));
				}
				self.portrait = Some(icon);
				#[cfg(windows)]
				if let Some(tray) = &self.renderer_tray {
					tray.portrait(pixels);
				}
			}
			if self.preview_lease.is_none() && self.stage.pending.is_none() {
				gpu.drop_preview();
			}
		}
		if let Some(rev) = self.stage.pending.take() {
			if let Some(image) = image
				&& !dressing
				&& shows_avatar
				&& request == Some(rev)
			{
				self.stage.finish(rev, image);
			}
			if self.preview_lease.is_none() {
				gpu.drop_preview();
			}
			return;
		}
		if let Some(image) = image
			&& self.preview_lease.is_some()
		{
			if self.preview_publisher.is_none()
				&& let Some(base) = &self.opts.runtime_bus_key
			{
				match preview::PreviewPublisher::start(format!("{base}/preview"), || renderer_runtime_session("preview")) {
					Ok(publisher) => self.preview_publisher = Some(publisher),
					Err(error) => eprintln!("un-avatar-renderer: start preview publisher: {error}"),
				}
			}
			if let Some(publisher) = &self.preview_publisher
				&& !dressing
			{
				publisher.send(image);
			}
		}
		if !shows_avatar || dressing {
			return;
		}
		if let Some(rev) = request {
			gpu.begin_preview((160, 160));
			if gpu.preview_pending() {
				self.stage.pending = Some(rev);
			}
		} else if let Some(lease) = &mut self.preview_lease
			&& lease.take_turn(now)
		{
			gpu.begin_preview((lease.request.max_width, lease.request.max_height));
		} else if self.preview_lease.is_none() && need_portrait && image_missing && shows_avatar {
			gpu.begin_preview((256, 256));
		}
	}

	fn set_target_fps(&mut self, target_fps: f32) {
		let next_limit = FrameRateLimit::new(target_fps, self.frame_rate_limit.poll_margin);
		if (next_limit.target_fps - self.frame_rate_limit.target_fps).abs() <= f32::EPSILON {
			return;
		}
		self.frame_rate_limit = next_limit;
		self.opts.target_fps = self.frame_rate_limit.target_fps;
		if let Some(gpu) = self.gpu.as_mut() {
			gpu.set_target_fps(self.frame_rate_limit.target_fps);
		}
		let now = Instant::now();
		if self.next_frame_at <= now {
			self.next_frame_at = now + self.effective_preview_frame_interval();
		}
		self.request_redraw();
	}

	fn reconfigure(&mut self, width: u32, height: u32) {
		self.pending_surface_size = Some((width, height));
		self.last_resize_at = Some(Instant::now());
		self.update_runtime_surface(width, height);
	}

	fn apply_pending_reconfigure(&mut self, now: Instant, window: &Window) -> bool {
		let Some((pending_width, pending_height)) = self.pending_surface_size else {
			return false;
		};
		if self
			.last_resize_at
			.is_some_and(|resized_at| now.saturating_duration_since(resized_at) < SURFACE_RESIZE_SETTLE_DELAY)
		{
			return true;
		}

		let size = window.inner_size();
		let width = if size.width == 0 { pending_width } else { size.width };
		let height = if size.height == 0 { pending_height } else { size.height };
		if width == 0 || height == 0 {
			return true;
		}
		if let Some(gpu) = self.gpu.as_mut() {
			gpu.resize(width, height);
		}
		self.pending_surface_size = None;
		self.last_resize_at = None;
		self.update_runtime_surface(width, height);
		false
	}

	fn update_runtime_surface(&self, width: u32, height: u32) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.surface_width = Some(width.max(1));
			status.surface_height = Some(height.max(1));
		}
	}

	/// 現在のウィンドウ outer 位置 / inner サイズを runtime telemetry に反映する。
	/// `WindowEvent::Moved` / `WindowEvent::Resized` から呼ばれる。
	fn update_runtime_window_geometry(&self) {
		let Some(window) = self.window.as_ref() else {
			return;
		};
		let Some(status) = &self.runtime_status else {
			return;
		};
		let Ok(mut status) = status.lock() else { return };
		if let Ok(pos) = window.outer_position() {
			status.window_position = Some([pos.x, pos.y]);
		}
		let size = window.inner_size();
		status.window_inner_size = Some([size.width, size.height]);
		status.minimized = !self.preview_window_enabled || window.is_minimized().unwrap_or(false);
	}

	fn preview_window_output_enabled(&self) -> bool {
		self.preview_window_enabled && self.window.as_ref().is_some_and(|window| !window.is_minimized().unwrap_or(false))
	}

	fn hide_minimized_spout_preview(&mut self) -> bool {
		if !self.opts.spout.enabled || !self.preview_window_enabled {
			return false;
		}
		let Some(window) = self.window.as_ref() else {
			return false;
		};
		if !window.is_minimized().unwrap_or(false) {
			return false;
		}
		self.set_preview_window_enabled(false, false);
		true
	}

	fn set_preview_window_enabled(&mut self, enabled: bool, activate: bool) {
		self.preview_window_enabled = enabled;
		if let Some(window) = &self.window {
			if enabled {
				window.set_visible(true);
				window.set_minimized(false);
				if activate {
					window.focus_window();
				}
			} else {
				window.set_visible(false);
			}
		}
		self.update_runtime_window_geometry();
	}

	fn toggle_preview_window_from_tray(&mut self) {
		let next_enabled = !self.preview_window_output_enabled();
		self.set_preview_window_enabled(next_enabled, next_enabled);
		self.request_redraw();
	}

	fn apply_configured_window_icon(&self) {
		let Some(window) = self.window.as_ref() else {
			return;
		};
		if let Some(icon) = self
			.opts
			.icon_path
			.as_deref()
			.and_then(load_window_icon)
			.or_else(|| self.portrait.clone())
			.or_else(load_default_window_icon)
		{
			#[cfg(windows)]
			window.set_taskbar_icon(Some(icon.clone()));
			window.set_window_icon(Some(icon));
		}
	}

	#[cfg(windows)]
	fn ensure_renderer_tray(&mut self) {
		if self.renderer_tray.is_some() {
			return;
		}
		let Some(status) = &self.runtime_status else {
			return;
		};
		let Ok(snapshot) = status.try_lock().map(|status| status.clone()) else {
			return;
		};
		match renderer_tray::RendererTray::new(&self.opts, &snapshot, self.event_proxy.clone()) {
			Ok(tray) => {
				self.renderer_tray = Some(tray);
			}
			Err(error) => eprintln!("un-avatar-renderer: renderer tray disabled: {error}"),
		}
	}

	#[cfg(windows)]
	fn refresh_renderer_tray(&mut self) {
		let now = Instant::now();
		if self
			.last_renderer_tray_refresh_at
			.is_some_and(|last| now.saturating_duration_since(last) < RENDERER_TRAY_REFRESH_INTERVAL)
		{
			return;
		}
		self.last_renderer_tray_refresh_at = Some(now);
		let Some(tray) = self.renderer_tray.as_mut() else {
			return;
		};
		let Some(status) = &self.runtime_status else {
			return;
		};
		let Ok(snapshot) = status.try_lock().map(|status| status.clone()) else {
			return;
		};
		tray.refresh(&self.opts, &snapshot);
	}

	#[cfg(windows)]
	fn handle_renderer_tray_menu(&mut self, event_loop: &ActiveEventLoop, id: String) {
		let Some(action) = self.renderer_tray.as_ref().and_then(|tray| tray.action(&id)) else {
			return;
		};
		self.handle_renderer_tray_action(event_loop, action);
	}

	#[cfg(windows)]
	fn report_tray_result(&self, result: Result<(), String>) {
		if let Err(error) = result {
			eprintln!("un-avatar-renderer: {error}");
			if let Some(status) = &self.runtime_status
				&& let Ok(mut st) = status.lock()
			{
				st.tray_failures = st.tray_failures.saturating_add(1);
			}
		}
	}
	#[cfg(windows)]
	fn handle_renderer_tray_action(&mut self, event_loop: &ActiveEventLoop, action: renderer_tray::RendererTrayAction) {
		use renderer_tray::RendererTrayAction;
		if let Some(events) = renderer_tray_output_events(&action) {
			for event in events {
				let _ = self.event_proxy.send_event(event);
			}
			return;
		}
		match action {
			RendererTrayAction::ActivatePreview => {
				let _ = self.event_proxy.send_event(RendererControlEvent::Activate);
			}
			RendererTrayAction::SetWindowPreview
			| RendererTrayAction::SetSpoutPreview
			| RendererTrayAction::SetSpoutOnly
			| RendererTrayAction::SetSpoutResolution { .. } => {}
			RendererTrayAction::SaveSpoutToProfile => self.report_tray_result(self.save_tray_spout_to_profile()),
			RendererTrayAction::SaveWindowToProfile => self.report_tray_result(self.save_tray_window_to_profile()),
			RendererTrayAction::RestoreWindowFromProfile => self.report_tray_result(self.restore_tray_window_from_profile()),
			RendererTrayAction::SaveCameraToProfile => self.report_tray_result(self.save_tray_camera_to_profile()),
			RendererTrayAction::RestoreCameraFromProfile => self.report_tray_result(self.restore_tray_camera_from_profile()),
			RendererTrayAction::SaveWardrobeToProfile => self.report_tray_result(self.save_tray_wardrobe_to_profile()),
			RendererTrayAction::SetAlwaysOnTop(always_on_top) => {
				let _ = self.event_proxy.send_event(RendererControlEvent::SetWindow {
					decorations: None,
					transparent: None,
					input_passthrough: None,
					always_on_top: Some(always_on_top),
					minimized: None,
					width: None,
					height: None,
				});
			}
			RendererTrayAction::SetInputPassthrough(input_passthrough) => {
				let _ = self.event_proxy.send_event(RendererControlEvent::SetWindow {
					decorations: None,
					transparent: None,
					input_passthrough: Some(input_passthrough),
					always_on_top: None,
					minimized: None,
					width: None,
					height: None,
				});
			}
			RendererTrayAction::SetCurrentWardrobeDynamics(enabled) => {
				let result = Arc::new(Mutex::new(None));
				let _ = self
					.event_proxy
					.send_event(RendererControlEvent::SetCurrentWardrobeDynamicsEnabled { enabled, result });
			}
			RendererTrayAction::SetWardrobe(set_id) => {
				let result = Arc::new(Mutex::new(None));
				let _ = self.event_proxy.send_event(RendererControlEvent::SetWardrobe { set_id, result });
			}
			RendererTrayAction::SetParameter { name, value } => {
				let result = Arc::new(Mutex::new(None));
				let _ = self
					.event_proxy
					.send_event(RendererControlEvent::SetParameter { name, value, result });
			}
			RendererTrayAction::ActivateAction(action_id) => {
				let result = Arc::new(Mutex::new(None));
				if self.opts.animator_action_modes.contains_key(&action_id) {
					let _ = self
						.event_proxy
						.send_event(RendererControlEvent::ActivateProfileAnimatorAction { action_id, result });
				} else {
					let _ = self.event_proxy.send_event(RendererControlEvent::ActivateAction {
						action_id: Some(action_id),
						supervisor_command: None,
						expression_menu_path: None,
						menu_path: None,
						wardrobe_set_id: None,
						parameter_name: None,
						parameter_value: None,
						result,
					});
				}
			}
			RendererTrayAction::OpenSupervisor => {
				if let Err(error) = renderer_tray::open_supervisor(self.opts.manifest_path.as_deref()) {
					eprintln!("un-avatar-renderer: {error}");
				}
			}
			RendererTrayAction::ResetCamera => {
				let _ = self.event_proxy.send_event(RendererControlEvent::ResetCamera);
			}
			RendererTrayAction::Quit => {
				self.hide_window_for_shutdown();
				event_loop.exit();
			}
		}
	}

	/// Wear one expression over the tracked face, or go back to following the motion.
	fn choose_face(&mut self, name: Option<String>) -> Result<(), String> {
		let gpu = self.gpu.as_mut().ok_or_else(|| "renderer is not initialized".to_string())?;
		gpu.clear_expression_overrides();
		let made = gpu.choose_made_face(name.as_deref());
		let name = name.map(|name| gpu.own_face_name(name));
		if let Some(name) = name.as_ref().filter(|_| !made) {
			gpu.set_expression_override(name, 1.0);
		}
		self.set_chosen_face(name);
		self.request_redraw();
		Ok(())
	}

	fn set_chosen_face(&mut self, name: Option<String>) {
		if let Some(status) = &self.runtime_status
			&& let Ok(mut status) = status.lock()
		{
			status.chosen_face.clone_from(&name);
		}
		self.chosen_face = name;
	}

	/// 届いた両手の合図に、割り当てた物を出す。
	fn follow_motion_signs(&mut self) {
		let Some(gpu) = self.gpu.as_ref() else { return };
		let (made, held) = (gpu.take_motion_signs(), gpu.held_motion_signs());
		let bound = |name: &str| {
			let by = |kind: &WardrobeBindingKind, binding: &str| *kind == WardrobeBindingKind::Sign && binding == name;
			self.opts.wardrobe_bindings.iter().any(|b| by(&b.kind, &b.binding))
				|| self.opts.animator_bindings.iter().any(|b| by(&b.kind, &b.binding))
		};
		let resting = held.iter().any(|name| bound(name));
		if let Some(gpu) = self.gpu.as_mut() {
			gpu.rest_hand_signs(resting);
		}
		for name in made {
			let outfits: Vec<_> = self
				.opts
				.wardrobe_bindings
				.iter()
				.filter(|b| b.kind == WardrobeBindingKind::Sign && b.binding == name)
				.map(|b| b.set_id.clone())
				.collect();
			let actions: Vec<_> = self
				.opts
				.animator_bindings
				.iter()
				.filter(|b| b.kind == WardrobeBindingKind::Sign && b.binding == name)
				.map(|b| b.action_id.clone())
				.collect();
			for set_id in outfits {
				self.start_wardrobe_transition(set_id, Arc::new(Mutex::new(None)));
			}
			for action in actions {
				let outcome = match action.strip_prefix("face:") {
					Some(face) => self.show_sign_face(name, face),
					None => self.activate_profile_animator_action(&action),
				};
				if let Err(error) = outcome {
					eprintln!("un-avatar-renderer: sign `{name}` failed: {error}");
				}
			}
		}
		let ended = self
			.sign_face
			.as_ref()
			.is_some_and(|s| !held.contains(&s.sign) && s.since.elapsed() >= SIGN_FACE_LEAST);
		if ended && let Some(shown) = self.sign_face.take() {
			// 途中で人が選び直した顔は、そのまま残す。
			if self.chosen_face == shown.face
				&& let Err(error) = self.choose_face(shown.before)
			{
				eprintln!("un-avatar-renderer: {error}");
			}
		}
	}

	/// 合図を続ける間だけ、表情を出す。
	fn show_sign_face(&mut self, sign: &'static str, face: &str) -> Result<(), String> {
		let before = match self.sign_face.take() {
			Some(shown) if shown.face == self.chosen_face => shown.before,
			_ => self.chosen_face.clone(),
		};
		self.choose_face(Some(face.to_string()))?;
		self.sign_face = Some(SignFace {
			sign,
			face: self.chosen_face.clone(),
			before,
			since: Instant::now(),
		});
		Ok(())
	}

	fn play_motion(&mut self, id: Option<&str>) -> Result<(), String> {
		self.gpu.as_mut().ok_or("renderer is not initialized")?.play_motion(id)?;
		self.request_redraw();
		Ok(())
	}

	fn activate_profile_animator_action(&mut self, action_id: &str) -> Result<(), String> {
		if let Some(id) = action_id.strip_prefix("motion:") {
			return self.play_motion(Some(id));
		}
		if action_id == "devices:pause" {
			let paused = self.gpu.as_mut().ok_or("renderer is not initialized")?.devices.pause();
			eprintln!("un-avatar-renderer: input devices {}", if paused { "paused" } else { "resumed" });
			return Ok(());
		}
		if let Some(name) = action_id.strip_prefix("burst:") {
			let (_, kind) = gpu::bursts::BURSTS
				.into_iter()
				.find(|(n, _)| *n == name)
				.ok_or_else(|| format!("unknown burst `{name}`"))?;
			self.gpu.as_mut().ok_or("renderer is not initialized")?.burst(kind);
			self.request_redraw();
			return Ok(());
		}
		// The same key again lets the face follow the motion.
		if let Some(name) = action_id.strip_prefix("face:") {
			let name = self
				.gpu
				.as_ref()
				.map_or(name.to_string(), |gpu| gpu.own_face_name(name.to_string()));
			let next = (!name.is_empty() && self.chosen_face.as_deref() != Some(name.as_str())).then_some(name);
			return self.choose_face(next);
		}
		let mode = self
			.opts
			.animator_action_modes
			.get(action_id)
			.cloned()
			.unwrap_or_else(|| "toggle".to_string());
		let active = self
			.active_profile_animator_actions
			.binary_search_by(|id| id.as_str().cmp(action_id))
			.is_ok()
			|| self
				.runtime_status
				.as_ref()
				.and_then(|status| status.lock().ok())
				.is_some_and(|status| {
					status
						.runtime_actions
						.iter()
						.any(|action| action.action_id == action_id && action.current_condition_state.as_deref() == Some("active"))
				});
		if mode == "toggle" && active {
			let parameter = self.runtime_status.as_ref().and_then(|status| {
				status.lock().ok().and_then(|status| {
					status
						.runtime_actions
						.iter()
						.find(|action| action.action_id == action_id)
						.and_then(|action| action.parameter_name.as_ref().zip(action.parameter_value))
						.map(|(name, value)| (name.clone(), value))
				})
			});
			let activation = if let Some((name, value)) = parameter {
				let inactive_value = if value.abs() <= un_avatar_core::UNA_RUNTIME_ACTION_PARAMETER_EPSILON {
					1.0
				} else {
					0.0
				};
				if self.schedule_animator_parameter_transition(action_id, &name, inactive_value) {
					None
				} else {
					let activation = match self.gpu.as_mut() {
						Some(gpu) => gpu.set_runtime_parameter(&name, inactive_value)?,
						None => return Err("renderer is not initialized".to_string()),
					};
					self.update_runtime_parameter(name, inactive_value);
					activation
				}
			} else {
				if self.schedule_animator_expression_transitions(action_id, false) {
					None
				} else {
					match self.gpu.as_mut() {
						Some(gpu) => Some(gpu.deactivate_runtime_action(action_id)?),
						None => return Err("renderer is not initialized".to_string()),
					}
				}
			};
			if let Ok(index) = self
				.active_profile_animator_actions
				.binary_search_by(|id| id.as_str().cmp(action_id))
			{
				self.active_profile_animator_actions.remove(index);
			}
			if let Some(activation) = activation.as_ref() {
				self.apply_runtime_activation_status(activation);
			}
			self.request_redraw();
			return Ok(());
		}
		let outcome = match self.gpu.as_mut() {
			Some(gpu) => gpu.activate_runtime_action(Some(action_id), None, None, None, None),
			None => Err("renderer is not initialized".to_string()),
		}?;
		self.schedule_animator_activation_transitions(action_id, &outcome);
		if mode == "toggle" {
			if let Err(index) = self
				.active_profile_animator_actions
				.binary_search_by(|id| id.as_str().cmp(action_id))
			{
				self.active_profile_animator_actions.insert(index, action_id.to_string());
			}
		}
		self.apply_runtime_activation_status(&outcome);
		self.request_redraw();
		Ok(())
	}

	/// 衣装のファイル。最初に選んだモデルも、衣装の1つとして数える。
	fn outfit_model_path(&self, set_id: &str) -> Option<PathBuf> {
		if set_id == OUTFIT_BASE {
			return self.opts.gltf_path.clone();
		}
		self.opts
			.outfit_models
			.iter()
			.find(|model| model.id == set_id)
			.map(|model| model.path.clone())
	}

	/// 起動時に着る衣装。覚えた衣装が一覧から消えていれば、最初のモデル。
	fn first_outfit_model(&self) -> String {
		let kept = model_loader::normalize_wardrobe_set_id(self.opts.wardrobe_set.as_deref());
		kept.filter(|id| self.outfit_model_path(id).is_some())
			.unwrap_or(OUTFIT_BASE)
			.to_string()
	}

	/// 次の衣装を裏で読み込む。頼みは受けた時点で返し、着替えは読み込みが済んでから始める。
	fn load_outfit_model(&mut self, set_id: &str) -> Result<(), String> {
		let set_id = model_loader::normalize_wardrobe_set_id(Some(set_id)).unwrap_or(OUTFIT_BASE);
		let path = self
			.outfit_model_path(set_id)
			.ok_or_else(|| format!("outfit `{set_id}` not found"))?;
		let gpu = self.gpu.as_ref().ok_or("renderer is not initialized")?;
		if self.startup_pending_document {
			return Err("the avatar is still loading".to_string());
		}
		// 読み込みの途中で別の衣装を選んだら、後の方を着る。いまの衣装なら、着替えをやめる。
		// 2着を同時に読むとメモリーが足りなくなりうるので、次は今の1着が済んでから読む。
		if let Some(load) = &self.outfit_load {
			self.next_outfit = (load.set_id != set_id).then(|| set_id.to_string());
			return Ok(());
		}
		self.outfit_turn += 1;
		if gpu.active_wardrobe_set().as_deref() == Some(set_id) {
			return Ok(());
		}
		let context = gpu.scene_build_context();
		let options = self.document_attach_options();
		let (turn, proxy) = (self.outfit_turn, self.event_proxy.clone());
		let action_ids = self.opts.animator_action_ids.clone();
		let action_values = self.opts.animator_action_values.clone();
		let (contacts, defer_images) = (self.opts.contact_parameter_emission, self.opts.processed_texture_cache);
		thread::Builder::new()
			.name("un-avatar-outfit-load".to_string())
			.spawn(move || {
				let started = Instant::now();
				let load = || {
					let document = model_loader::load_document(&path, None, &action_ids, &action_values, contacts, defer_images)?;
					context.prepare_document_scene(document, &options, false, |_| {}).map(Box::new)
				};
				let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load))
					.unwrap_or_else(|_| Err("outfit load panicked".to_string()))
					.map_err(|e| format!("{}: {e}", path.display()));
				eprintln!(
					"un-avatar-renderer: outfit loaded in {:.0} ms",
					started.elapsed().as_secs_f64() * 1000.0
				);
				let _ = proxy.send_event(RendererControlEvent::OutfitLoaded { turn, result });
			})
			.map_err(|e| format!("spawn outfit loader failed: {e}"))?;
		self.outfit_load = Some(OutfitLoad {
			turn,
			set_id: set_id.to_string(),
		});
		Ok(())
	}

	fn outfit_model_loaded(&mut self, turn: u64, result: Result<Box<PreparedDocumentScene>, String>) {
		if self.outfit_load.as_ref().is_none_or(|load| load.turn != turn) {
			return;
		}
		let Some(load) = self.outfit_load.take() else {
			return;
		};
		if let Some(next) = self.next_outfit.take() {
			// もう要らない1着。手放すのに時間がかかるので、裏で済ませる。
			let _ = thread::Builder::new()
				.name("un-avatar-outfit-drop".to_string())
				.spawn(move || drop(result));
			return self.start_wardrobe_transition(next, Arc::new(Mutex::new(None)));
		}
		match result {
			Ok(scene) => self.begin_wardrobe_transition(load.set_id, Some(scene), Arc::new(Mutex::new(None))),
			Err(error) => self.outfit_model_failed(&error),
		}
	}

	/// いまの衣装のまま続け、窓には着替えられなかったことを知らせる。
	fn outfit_model_failed(&self, error: &str) {
		eprintln!("un-avatar-renderer: outfit change failed: {error}");
		if let Some(mut status) = self.runtime_status.as_ref().and_then(|status| status.lock().ok()) {
			status.outfit_failures += 1;
		}
	}

	fn swap_outfit_model(&mut self, set_id: &str, scene: PreparedDocumentScene) -> Result<(), String> {
		let options = self.document_attach_options();
		let gpu = self.gpu.as_mut().ok_or("renderer is not initialized")?;
		gpu.swap_document(scene, options)?;
		gpu.wear_outfit_model(set_id, &self.opts.outfit_models);
		// 入れたままの操作は、前の体と一緒に消える。
		self.active_profile_animator_actions.clear();
		let activations = gpu.evaluate_runtime_parameter_actions()?;
		let (textures, parameters) = (gpu.texture_summary(), gpu.runtime_parameter_values());
		if let Some(face) = self.chosen_face.take() {
			self.choose_face(Some(face))?;
		}
		self.update_runtime_texture_summary(textures);
		self.update_runtime_parameters(parameters);
		// 表情や揺れる部位の一覧も、次のフレームで新しい体の物にする。
		self.runtime_status_frame_seq.set(0);
		for activation in &activations {
			self.apply_runtime_activation_status(activation);
		}
		self.update_runtime_action_metadata();
		#[cfg(windows)]
		{
			self.last_renderer_tray_refresh_at = None;
			self.refresh_renderer_tray();
		}
		Ok(())
	}

	fn start_wardrobe_transition(&mut self, set_id: String, result: CommandResultSlot) {
		if let Some(running) = &self.wardrobe_transition {
			self.next_outfit = (running.set_id != set_id).then_some(set_id);
			if let Ok(mut guard) = result.lock() {
				*guard = Some(Ok(()));
			}
			return;
		}
		if !self.opts.outfit_models.is_empty() {
			let outcome = self.load_outfit_model(&set_id);
			if let Ok(mut guard) = result.lock() {
				*guard = Some(outcome);
			}
			return;
		}
		self.begin_wardrobe_transition(set_id, None, result);
	}

	fn end_wardrobe_transition(&mut self) {
		self.stage.invalidate();
		self.wardrobe_transition = None;
		if let Some(set_id) = self.next_outfit.take() {
			self.start_wardrobe_transition(set_id, Arc::new(Mutex::new(None)));
		}
	}

	fn begin_wardrobe_transition(&mut self, set_id: String, outfit: Option<Box<PreparedDocumentScene>>, result: CommandResultSlot) {
		if self.wardrobe_transition.is_some() {
			if let Ok(mut guard) = result.lock() {
				*guard = Some(Err("wardrobe transition already running".to_string()));
			}
			return;
		}
		let Some(gpu) = self.gpu.as_ref() else {
			if let Ok(mut guard) = result.lock() {
				*guard = Some(Err("renderer is not initialized".to_string()));
			}
			return;
		};
		if wardrobe_set_request_matches_active(gpu.active_wardrobe_set().as_deref(), gpu.base_wardrobe_set().as_deref(), &set_id) {
			if let Ok(mut guard) = result.lock() {
				*guard = Some(Ok(()));
			}
			return;
		}
		let saved_camera = gpu.camera_state_snapshot();
		let billboard_center = gpu.wardrobe_billboard_anchor_world(
			saved_camera,
			&self.opts.wardrobe_billboard_anchor,
			self.opts.wardrobe_billboard_y_offset_m,
		);
		let now = Instant::now();
		let effect = (self.opts.wardrobe_effect != WardrobeEffect::Legacy).then_some(self.opts.wardrobe_effect);
		let live_cut = effect == Some(WardrobeEffect::None) || (effect.is_none() && self.opts.spout.enabled);
		self.wardrobe_transition = Some(WardrobeTransitionState {
			build: None,
			prepared_props: None,
			live_cut,
			effect,
			sign: self.opts.wardrobe_sign.clone(),
			audio: None,
			set_id,
			outfit,
			result,
			saved_camera,
			billboard_center,
			phase: if live_cut {
				WardrobeTransitionPhase::BillboardPrimed
			} else {
				WardrobeTransitionPhase::Exit
			},
			phase_started_at: now,
			billboard_started_at: live_cut.then_some(now),
			started_at: now,
		});
		if live_cut || effect.is_some() {
			self.request_redraw();
			return;
		}
		self.enqueue_camera_transition(
			wardrobe_exit_camera_patch(saved_camera),
			CameraTransitionOptions {
				duration_ms: WARDROBE_TRANSITION_EXIT_MS,
				easing: CameraTransitionEasing::EaseOutCubic,
				mode: CameraTransitionMode::Replace,
			},
		);
		self.request_redraw();
	}

	fn update_wardrobe_transition_before_frame(&mut self, now: Instant) {
		if let Some(t) = self.wardrobe_transition.as_mut()
			&& t.build.as_ref().is_some_and(gpu::WardrobeBuild::ready)
			&& let Some(build) = t.build.take()
		{
			t.phase = WardrobeTransitionPhase::Applying;
			t.phase_started_at = now;
			let outcome = self
				.gpu
				.as_mut()
				.ok_or_else(|| "renderer is not initialized".to_string())
				.and_then(|gpu| gpu.finish_wardrobe_build(build));
			match outcome {
				Ok(props) => t.prepared_props = props,
				Err(error) => {
					self.fail_wardrobe_build(error);
					return;
				}
			}
		}
		let Some(transition) = self.wardrobe_transition.as_mut() else {
			return;
		};
		match transition.phase {
			WardrobeTransitionPhase::Exit
				if now.saturating_duration_since(transition.phase_started_at)
					>= Duration::from_millis(
						transition
							.effect
							.map_or(u64::from(WARDROBE_TRANSITION_EXIT_MS), wardrobe_fx::Style::duration_ms),
					) =>
			{
				transition.phase = WardrobeTransitionPhase::BillboardPrimed;
				transition.phase_started_at = now;
				transition.billboard_started_at = Some(now);
				self.request_redraw();
			}
			WardrobeTransitionPhase::Enter
				if now.saturating_duration_since(transition.phase_started_at)
					>= Duration::from_millis(
						transition
							.effect
							.map_or(u64::from(WARDROBE_TRANSITION_ENTER_MS), wardrobe_fx::Style::duration_ms),
					) =>
			{
				self.end_wardrobe_transition();
				self.request_redraw();
			}
			WardrobeTransitionPhase::BillboardHold
				if transition.sign.as_ref().is_some_and(|clip| {
					clip.holding(now.saturating_duration_since(transition.billboard_started_at.unwrap_or(transition.started_at)))
				}) =>
			{
				self.request_redraw()
			}
			WardrobeTransitionPhase::BillboardHold
				if transition.effect == Some(WardrobeEffect::None)
					|| wardrobe_billboard_min_visible_elapsed(transition.billboard_started_at, now) =>
			{
				if transition.live_cut {
					self.end_wardrobe_transition();
					self.request_redraw();
					return;
				}
				transition.audio.take();
				transition.phase = WardrobeTransitionPhase::Enter;
				transition.phase_started_at = now;
				if transition.effect.is_some() {
					self.request_redraw();
					return;
				}
				let saved_camera = transition.saved_camera;
				self.enqueue_camera_transition(
					camera_state_patch_from_snapshot(saved_camera),
					CameraTransitionOptions {
						duration_ms: WARDROBE_TRANSITION_ENTER_MS,
						easing: CameraTransitionEasing::EaseOutCubic,
						mode: CameraTransitionMode::Replace,
					},
				);
			}
			WardrobeTransitionPhase::BillboardPrimed | WardrobeTransitionPhase::Preparing | WardrobeTransitionPhase::Applying => {
				self.request_redraw();
			}
			_ => {}
		}
	}

	fn wardrobe_changing_billboard_frame(&self, now: Instant) -> Option<gpu::WardrobeChangingBillboardFrame> {
		let transition = self.wardrobe_transition.as_ref()?;
		let billboard = transition
			.saved_camera
			.wardrobe_billboard_camera(self.wardrobe_transition_aspect_wh(), transition.billboard_center);
		let progress = self.wardrobe_transition_progress_fraction(transition.phase);
		matches!(
			transition.phase,
			WardrobeTransitionPhase::BillboardPrimed
				| WardrobeTransitionPhase::Preparing
				| WardrobeTransitionPhase::Applying
				| WardrobeTransitionPhase::BillboardHold
		)
		.then_some(gpu::WardrobeChangingBillboardFrame {
			time_secs: now.saturating_duration_since(transition.started_at).as_secs_f32(),
			progress,
			billboard_center: billboard.center,
			billboard_size: billboard.size,
			billboard_view_proj: billboard.view_proj,
			billboard_camera_pos: billboard.camera_pos,
		})
	}

	fn wardrobe_transition_progress_fraction(&self, phase: WardrobeTransitionPhase) -> f32 {
		match phase {
			WardrobeTransitionPhase::BillboardPrimed | WardrobeTransitionPhase::Preparing => 0.0,
			WardrobeTransitionPhase::BillboardHold | WardrobeTransitionPhase::Enter => 1.0,
			WardrobeTransitionPhase::Applying => {
				let Some(gpu) = self.gpu.as_ref() else {
					return 0.0;
				};
				let progress = gpu.wardrobe_asset_upload_plan().transition_progress;
				if progress.total_work_bytes > 0 {
					return (1.0 - progress.remaining_work_bytes as f32 / progress.total_work_bytes as f32).clamp(0.0, 1.0);
				}
				let total = progress
					.mesh_total
					.saturating_add(progress.image_total)
					.saturating_add(progress.cube_total)
					.saturating_add(progress.material_total)
					.saturating_add(progress.draw_resource_remaining);
				if total == 0 {
					return 0.5;
				}
				let remaining = progress
					.mesh_remaining
					.saturating_add(progress.image_remaining)
					.saturating_add(progress.cube_remaining)
					.saturating_add(progress.material_remaining)
					.saturating_add(progress.draw_resource_remaining);
				(1.0 - remaining as f32 / total as f32).clamp(0.0, 1.0)
			}
			WardrobeTransitionPhase::Exit => 0.0,
		}
	}

	fn wardrobe_apply_after_render_set_id(&self) -> Option<String> {
		let transition = self.wardrobe_transition.as_ref()?;
		matches!(transition.phase, WardrobeTransitionPhase::BillboardPrimed).then(|| transition.set_id.clone())
	}

	fn start_wardrobe_apply_after_render(&mut self, set_id: String) {
		if let Some(transition) = self.wardrobe_transition.as_mut() {
			transition.phase = WardrobeTransitionPhase::Applying;
			transition.phase_started_at = Instant::now();
		}
		let outfit = self.wardrobe_transition.as_mut().and_then(|transition| transition.outfit.take());
		let outcome = match (outfit, self.gpu.as_mut()) {
			(Some(scene), _) => {
				let outcome = self.swap_outfit_model(&set_id, *scene);
				if let Err(error) = &outcome {
					self.outfit_model_failed(error);
				}
				outcome
			}
			(None, Some(gpu)) => gpu.start_wardrobe_build(set_id, self.runtime_status.is_some()).map(|build| {
				let transition = self.wardrobe_transition.as_mut().expect("primed wardrobe");
				transition.build = Some(build);
				transition.phase = WardrobeTransitionPhase::Preparing;
			}),
			(None, None) => Err("renderer is not initialized".to_string()),
		};
		if let Err(error) = outcome {
			self.fail_wardrobe_build(error);
		}
		self.request_redraw();
	}

	fn fail_wardrobe_build(&mut self, error: String) {
		self.finish_wardrobe_apply_after_render(WardrobeApplyFrameResult {
			outcome: Err(error),
			active_set_id: None,
			active_asset_groups: Vec::new(),
			asset_upload_plan: WardrobeAssetUploadPlan::default(),
		});
	}

	fn finish_wardrobe_apply_after_gpu_ready(&mut self) {
		if !self
			.wardrobe_transition
			.as_ref()
			.is_some_and(|transition| matches!(transition.phase, WardrobeTransitionPhase::Applying))
		{
			return;
		}
		let Some(gpu) = self.gpu.as_ref() else {
			self.finish_wardrobe_apply_after_render(WardrobeApplyFrameResult {
				outcome: Err("renderer is not initialized".to_string()),
				active_set_id: None,
				active_asset_groups: Vec::new(),
				asset_upload_plan: WardrobeAssetUploadPlan::default(),
			});
			return;
		};
		if !gpu.document_state_applied() {
			return;
		}
		let active_set_id = gpu.active_wardrobe_set();
		let active_asset_groups = gpu.active_asset_groups();
		let asset_upload_plan = gpu.wardrobe_asset_upload_plan();
		self.finish_wardrobe_apply_after_render(WardrobeApplyFrameResult {
			outcome: Ok(()),
			active_set_id,
			active_asset_groups,
			asset_upload_plan,
		});
	}

	fn finish_wardrobe_apply_after_render(&mut self, result: WardrobeApplyFrameResult) {
		let saved_camera = self.wardrobe_transition.as_ref().map(|transition| transition.saved_camera);
		let success = result.outcome.is_ok();
		if let Some(transition) = self.wardrobe_transition.as_ref() {
			if let Ok(mut guard) = transition.result.lock() {
				*guard = Some(result.outcome.clone());
			}
		}
		if success {
			self.update_runtime_wardrobe_set(result.active_set_id);
			let prepared = self.wardrobe_transition.as_mut().and_then(|t| t.prepared_props.take());
			if let (Some((revision, props)), Some(gpu), Some(status)) = (prepared, &self.gpu, &self.runtime_status)
				&& gpu.matches_revision(revision)
			{
				let choices = gpu.prop_choices();
				if let Ok(mut status) = status.lock() {
					status.props = props;
					status.prop_choices = choices;
				}
			} else {
				self.update_runtime_props();
			}
			self.update_runtime_asset_groups(result.active_asset_groups);
			self.update_runtime_wardrobe_asset_upload(result.asset_upload_plan);
			self.update_runtime_resolver_cache_key_deferred();
		}
		if saved_camera.is_some() {
			if let Some(transition) = self.wardrobe_transition.as_mut() {
				if transition.effect.is_none() {
					transition.billboard_started_at = Some(Instant::now());
				}
				transition.phase = WardrobeTransitionPhase::BillboardHold;
				transition.phase_started_at = Instant::now();
			}
		} else {
			self.end_wardrobe_transition();
		}
		self.request_redraw();
	}

	fn apply_animator_profile_runtime(
		&mut self,
		actions: Vec<AnimatorProfileActionControl>,
		bindings: Vec<AnimatorProfileBindingControl>,
	) -> Result<(), String> {
		let mut action_ids = Vec::new();
		let mut action_modes = BTreeMap::new();
		let mut action_values = BTreeMap::new();
		let mut action_transitions = BTreeMap::new();
		for action in actions {
			let id = action.id.trim();
			if id.is_empty() {
				continue;
			}
			let mode = normalize_animator_action_mode_runtime(&action.mode);
			if mode == "off" {
				continue;
			}
			if action_modes.contains_key(id) {
				continue;
			}
			action_ids.push(id.to_string());
			action_modes.insert(id.to_string(), mode);
			if let Some(value) = action.value.filter(|value| value.is_finite()) {
				action_values.insert(id.to_string(), value.clamp(0.0, 1.0));
			}
			if let Some(curve) = action
				.transition_curve
				.as_deref()
				.and_then(normalize_animator_transition_curve_runtime)
			{
				let duration_ms = action.transition_ms.unwrap_or(0).min(3000);
				if duration_ms > 0 {
					action_transitions.insert(id.to_string(), AnimatorActionTransitionOptions { curve, duration_ms });
				}
			}
		}

		let next_bindings = animator_bindings_from_runtime_controls(bindings);

		let mut enabled = action_ids.clone();
		enabled.sort_unstable();
		enabled.dedup();
		self.active_profile_animator_actions.retain(|id| enabled.binary_search(id).is_ok());
		self.opts.animator_action_ids = action_ids;
		self.opts.animator_action_modes = action_modes;
		self.opts.animator_action_values = action_values;
		self.opts.animator_action_transitions = action_transitions;
		self.opts.animator_bindings = next_bindings;
		if let Some(gpu) = self.gpu.as_mut() {
			gpu.refresh_profile_expression_runtime_actions(&self.opts.animator_action_ids, &self.opts.animator_action_values)?;
		}
		self.restart_input_binding_runtimes();
		self.update_runtime_profile_animator_actions();
		#[cfg(windows)]
		{
			self.last_renderer_tray_refresh_at = None;
			self.refresh_renderer_tray();
		}
		Ok(())
	}

	fn apply_input_bindings_runtime(
		&mut self,
		wardrobe_bindings: Vec<WardrobeProfileBindingControl>,
		animator_bindings: Vec<AnimatorProfileBindingControl>,
	) -> Result<(), String> {
		self.opts.wardrobe_bindings = wardrobe_bindings_from_runtime_controls(wardrobe_bindings);
		self.opts.animator_bindings = animator_bindings_from_runtime_controls(animator_bindings);
		self.restart_input_binding_runtimes();
		#[cfg(windows)]
		{
			self.last_renderer_tray_refresh_at = None;
			self.refresh_renderer_tray();
		}
		Ok(())
	}

	fn apply_wardrobe_transition_runtime(&mut self, billboard_anchor: String, billboard_y_offset_mm: f32) -> Result<(), String> {
		let anchor = match billboard_anchor.trim().to_ascii_lowercase().as_str() {
			"head" => "head",
			"neck" => "neck",
			"spine" => "spine",
			_ => "neck",
		};
		self.opts.wardrobe_effect = WardrobeEffect::Legacy;
		self.opts.wardrobe_billboard_anchor = anchor.to_string();
		self.opts.wardrobe_billboard_y_offset_m = (billboard_y_offset_mm / 1000.0).clamp(-1.0, 1.0);
		Ok(())
	}

	fn restart_input_binding_runtimes(&mut self) {
		#[cfg(windows)]
		{
			self.wardrobe_hotkeys = None;
			self.wardrobe_hotkeys =
				WardrobeHotkeyRuntime::start(&self.opts.wardrobe_bindings, &self.opts.animator_bindings, self.event_proxy.clone());
		}
		self.wardrobe_midi = None;
		self.wardrobe_midi =
			WardrobeMidiRuntime::start(&self.opts.wardrobe_bindings, &self.opts.animator_bindings, self.event_proxy.clone());
	}

	fn animator_transition_options(&self, action_id: &str) -> Option<(AnimatorTransitionCurve, Duration)> {
		let AnimatorActionTransitionOptions { curve, duration_ms } = self.opts.animator_action_transitions.get(action_id)?;
		let curve = parse_animator_transition_curve(curve)?;
		if *duration_ms == 0 {
			return None;
		}
		Some((curve, Duration::from_millis(u64::from((*duration_ms).min(3000)))))
	}

	fn schedule_animator_activation_transitions(&mut self, action_id: &str, activation: &gpu::RuntimeActionActivation) {
		for (name, end) in &activation.parameter_values {
			let _ = self.schedule_animator_parameter_transition(action_id, name, *end);
		}
		let _ = self.schedule_animator_expression_transitions(action_id, true);
	}

	fn schedule_animator_parameter_transition(&mut self, action_id: &str, name: &str, end: f32) -> bool {
		let Some((curve, duration)) = self.animator_transition_options(action_id) else {
			return false;
		};
		let start = self
			.runtime_status
			.as_ref()
			.and_then(|status| status.lock().ok())
			.and_then(|status| status.runtime_parameter_values.get(name).copied())
			.unwrap_or_else(|| {
				if end.abs() <= un_avatar_core::UNA_RUNTIME_ACTION_PARAMETER_EPSILON {
					1.0
				} else {
					0.0
				}
			});
		if let Some(gpu) = self.gpu.as_mut() {
			let _ = gpu.set_runtime_parameter(name, start);
		}
		self.update_runtime_parameter(name, start);
		self.replace_animator_transition(ActiveAnimatorTransition {
			target: AnimatorTransitionTarget::Parameter { name: name.to_string() },
			start,
			end: end.clamp(0.0, 1.0),
			started_at: Instant::now(),
			duration,
			curve,
		});
		true
	}

	fn schedule_animator_expression_transitions(&mut self, action_id: &str, on: bool) -> bool {
		let Some((curve, duration)) = self.animator_transition_options(action_id) else {
			return false;
		};
		let targets = self
			.gpu
			.as_ref()
			.map(|gpu| gpu.runtime_action_expression_weights(action_id))
			.unwrap_or_default();
		if targets.is_empty() {
			return false;
		}
		let now = Instant::now();
		for (name, weight) in targets {
			let (start, end) = if on { (0.0, weight) } else { (weight, 0.0) };
			if let Some(gpu) = self.gpu.as_mut() {
				gpu.set_expression_override(&name, start);
			}
			self.replace_animator_transition(ActiveAnimatorTransition {
				target: AnimatorTransitionTarget::Expression { name },
				start: start.clamp(0.0, 1.0),
				end: end.clamp(0.0, 1.0),
				started_at: now,
				duration,
				curve,
			});
		}
		true
	}

	fn replace_animator_transition(&mut self, transition: ActiveAnimatorTransition) {
		self.active_animator_transitions
			.retain(|existing| match (&existing.target, &transition.target) {
				(AnimatorTransitionTarget::Expression { name: a }, AnimatorTransitionTarget::Expression { name: b }) => a != b,
				(AnimatorTransitionTarget::Parameter { name: a }, AnimatorTransitionTarget::Parameter { name: b }) => a != b,
				_ => true,
			});
		self.active_animator_transitions.push(transition);
	}

	fn advance_animator_transitions(&mut self, now: Instant) {
		if self.active_animator_transitions.is_empty() {
			return;
		}
		let mut next = Vec::new();
		let mut parameter_updates = BTreeMap::new();
		for transition in self.active_animator_transitions.drain(..) {
			let raw_t = if transition.duration.is_zero() {
				1.0
			} else {
				now.saturating_duration_since(transition.started_at).as_secs_f32() / transition.duration.as_secs_f32()
			};
			let done = raw_t >= 1.0;
			let value = lerp(transition.start, transition.end, ease_animator_transition(raw_t, transition.curve)).clamp(0.0, 1.0);
			match &transition.target {
				AnimatorTransitionTarget::Expression { name } => {
					if let Some(gpu) = self.gpu.as_mut() {
						gpu.set_expression_override(name, value);
					}
				}
				AnimatorTransitionTarget::Parameter { name } => {
					if let Some(gpu) = self.gpu.as_mut() {
						let _ = gpu.set_runtime_parameter(name, value);
					}
					parameter_updates.insert(name.clone(), value);
				}
			}
			if !done {
				next.push(transition);
			}
		}
		if !parameter_updates.is_empty() {
			self.update_runtime_parameters(parameter_updates);
		}
		self.active_animator_transitions = next;
		self.request_redraw();
	}

	#[cfg(windows)]
	fn tray_manifest_path(&self) -> Result<&std::path::Path, String> {
		self.opts
			.manifest_path
			.as_deref()
			.ok_or_else(|| "renderer has no profile manifest path".to_string())
	}

	#[cfg(windows)]
	fn tray_runtime_snapshot(&self) -> Result<RendererRuntimeSnapshot, String> {
		let status = self
			.runtime_status
			.as_ref()
			.ok_or_else(|| "renderer has no runtime status snapshot".to_string())?;
		status
			.lock()
			.map(|status| status.clone())
			.map_err(|_| "runtime status snapshot poisoned".to_string())
	}

	#[cfg(windows)]
	fn save_tray_spout_to_profile(&self) -> Result<(), String> {
		let manifest_path = self.tray_manifest_path()?;
		let snapshot = self.tray_runtime_snapshot()?;
		let state = renderer_tray::spout_profile_state_from_snapshot(&snapshot);
		renderer_tray::save_spout_state_to_profile(manifest_path, &state)
	}

	#[cfg(windows)]
	fn save_tray_window_to_profile(&self) -> Result<(), String> {
		let manifest_path = self.tray_manifest_path()?;
		let snapshot = self.tray_runtime_snapshot()?;
		let state = renderer_tray::window_profile_state_from_snapshot(&snapshot)?;
		renderer_tray::save_window_state_to_profile(manifest_path, &state)
	}

	#[cfg(windows)]
	fn restore_tray_window_from_profile(&self) -> Result<(), String> {
		let window = renderer_tray::read_window_state_from_profile(self.tray_manifest_path()?)?;
		if let Some([x, y]) = window.position {
			let _ = self
				.event_proxy
				.send_event(RendererControlEvent::SetWindowPosition { x: Some(x), y: Some(y) });
		}
		if let Some([width, height]) = window.inner_size {
			let _ = self.event_proxy.send_event(RendererControlEvent::SetWindow {
				decorations: None,
				transparent: None,
				input_passthrough: None,
				always_on_top: None,
				minimized: None,
				width: Some(width),
				height: Some(height),
			});
		}
		Ok(())
	}

	#[cfg(windows)]
	fn save_tray_camera_to_profile(&self) -> Result<(), String> {
		let manifest_path = self.tray_manifest_path()?;
		let snapshot = self.tray_runtime_snapshot()?;
		let camera = snapshot.camera.ok_or_else(|| "renderer has not reported camera yet".to_string())?;
		renderer_tray::save_camera_state_to_profile(manifest_path, &camera)
	}

	#[cfg(windows)]
	fn restore_tray_camera_from_profile(&self) -> Result<(), String> {
		let camera = renderer_tray::read_camera_state_from_profile(self.tray_manifest_path()?)?;
		let _ = self.event_proxy.send_event(RendererControlEvent::SetCameraState {
			target: camera.target,
			longitude_deg: camera.longitude_deg,
			latitude_deg: camera.latitude_deg,
			radius: camera.radius,
			diagonal_fov_deg: camera.diagonal_fov_deg,
			transition: None,
		});
		Ok(())
	}

	#[cfg(windows)]
	fn save_tray_wardrobe_to_profile(&self) -> Result<(), String> {
		let manifest_path = self.tray_manifest_path()?;
		let snapshot = self.tray_runtime_snapshot()?;
		renderer_tray::save_wardrobe_state_to_profile(
			manifest_path,
			snapshot.active_wardrobe_set.as_deref(),
			snapshot.base_wardrobe_set.as_deref(),
		)
	}

	fn update_runtime_focus_status(&self) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.window_focused = self.window_focused;
			status.window_activation_seq = self.window_activation_seq;
		}
	}

	fn update_runtime_profile_animator_actions(&self) {
		self.update_runtime_action_metadata();
	}

	fn update_runtime_action_metadata(&self) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status
				.active_profile_animator_actions
				.clone_from(&self.active_profile_animator_actions);
			if let Some(gpu) = self.gpu.as_ref() {
				status.wardrobe_actions = gpu.wardrobe_actions();
				status.runtime_actions = gpu.runtime_actions();
				status.menu_action_candidates = gpu.menu_action_candidates();
				status.menu_wardrobe_candidates = gpu.menu_wardrobe_candidates();
			}
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn apply_window_runtime(
		&mut self,
		decorations: Option<bool>,
		transparent: Option<bool>,
		input_passthrough: Option<bool>,
		always_on_top: Option<bool>,
		minimized: Option<bool>,
		width: Option<u32>,
		height: Option<u32>,
	) {
		if let Some(decorations) = decorations {
			self.opts.decorations = decorations;
			if let Some(window) = &self.window {
				window.set_decorations(decorations);
				if decorations {
					window.set_cursor(CursorIcon::Default);
				}
			}
		}
		if let Some(always_on_top) = always_on_top {
			self.opts.always_on_top = always_on_top;
			if let Some(window) = &self.window {
				window.set_window_level(if always_on_top {
					WindowLevel::AlwaysOnTop
				} else {
					WindowLevel::Normal
				});
			}
		}
		if let Some(transparent) = transparent {
			self.opts.transparent = transparent;
			if transparent {
				self.opts.clear_color.a = 0.0;
			} else {
				self.opts.clear_color.a = 1.0;
				self.opts.input_passthrough = false;
			}
			if let Some(window) = &self.window {
				window.set_transparent(transparent);
			}
			if let Some(gpu) = self.gpu.as_mut() {
				gpu.set_transparent(transparent);
			}
		}
		if let Some(input_passthrough) = input_passthrough {
			self.opts.input_passthrough = input_passthrough;
		}
		if !self.opts.transparent {
			self.opts.input_passthrough = false;
		}
		if let Some(window) = &self.window {
			apply_window_hittest(window, self.opts.transparent, self.opts.input_passthrough);
		}
		if width.is_some() || height.is_some() {
			let width = width.unwrap_or(self.opts.window_width).max(1);
			let height = height.unwrap_or(self.opts.window_height).max(1);
			self.opts.window_width = width;
			self.opts.window_height = height;
			if let Some(window) = &self.window {
				if let Some(size) = window.request_inner_size(PhysicalSize::new(width, height)) {
					self.reconfigure(size.width, size.height);
				}
			}
		}
		if let Some(minimized) = minimized {
			if self.opts.spout.enabled {
				self.set_preview_window_enabled(!minimized, !minimized);
			} else if let Some(window) = &self.window {
				self.preview_window_enabled = !minimized;
				window.set_minimized(minimized);
				if !minimized {
					window.set_visible(true);
				}
			}
		}
		self.update_runtime_window_geometry();
		self.request_redraw();
	}

	fn hide_window_for_shutdown(&self) {
		if let Some(window) = &self.window {
			window.set_visible(false);
		}
	}

	fn update_runtime_frame(&mut self, timings: &FrameTimings, pacing: FramePacingSnapshot) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		let status_arc = Arc::clone(status);
		if let Ok(mut status) = status.try_lock() {
			let runtime_status_frame_seq = self.runtime_status_frame_seq.get().wrapping_add(1);
			// Metadata reads the document. Keep publishing live frame data while
			// the wardrobe worker owns its write lock.
			let refresh_runtime_metadata = !self.wardrobe_transition.as_ref().is_some_and(|t| t.build.is_some())
				&& (runtime_status_frame_seq == 1 || runtime_status_frame_seq.is_multiple_of(RUNTIME_STATUS_METADATA_REFRESH_FRAMES));
			let refresh_dynamics = refresh_runtime_metadata
				&& self
					.gpu
					.as_mut()
					.is_none_or(|gpu| gpu.refresh_dynamics_status(runtime_status_frame_seq == 1));
			let gpu = self.gpu.as_ref();
			self.runtime_status_frame_seq.set(runtime_status_frame_seq);
			status.uptime_secs = self.started_at.elapsed().as_secs();
			status.fps = Some(self.fps_smooth);
			status.target_fps = self.frame_rate_limit.target_fps;
			status.frame_target_ms = self.effective_preview_frame_target_ms();
			status.cpu_ms = Some(frame_cpu_busy_ms(timings));
			status.frame_wall_ms = Some(pacing.wall_ms);
			status.frame_wall_max_recent_ms = Some(pacing.wall_max_recent_ms);
			status.frame_wall_spike_count_recent = Some(pacing.wall_spike_count_recent);
			status.frame_cpu_total_ms = Some(timings.cpu_total_ms);
			status.frame_motion_apply_ms = Some(timings.motion_apply_ms);
			status.frame_dynamics_step_ms = Some(timings.dynamics_step_ms);
			status.frame_globals_ms = Some(timings.frame_globals_ms);
			status.frame_surface_acquire_ms = Some(timings.surface_acquire_ms);
			status.frame_target_prepare_ms = Some(timings.target_prepare_ms);
			status.frame_draw_state_refresh_ms = Some(timings.draw_state_refresh_ms);
			status.frame_draw_doc_lock_ms = Some(timings.draw_doc_lock_ms);
			status.frame_draw_expression_select_ms = Some(timings.draw_expression_select_ms);
			status.frame_draw_update_total_ms = Some(timings.draw_update_total_ms);
			status.frame_scene_world_ms = Some(timings.scene_world_ms);
			status.frame_draw_skin_palette_ms = Some(timings.draw_skin_palette_ms);
			status.frame_draw_skin_palette_write_ms = Some(timings.draw_skin_palette_write_ms);
			status.frame_draw_fur_source_vertices_ms = Some(timings.draw_fur_source_vertices_ms);
			status.frame_draw_expression_values_ms = Some(timings.draw_expression_values_ms);
			status.frame_draw_morph_weights_ms = Some(timings.draw_morph_weights_ms);
			status.frame_draw_transform_loop_ms = Some(timings.draw_transform_loop_ms);
			status.frame_bone_collider_debug_ms = Some(timings.bone_collider_debug_ms);
			status.frame_command_encode_ms = Some(timings.command_encode_ms);
			status.frame_submit_present_ms = Some(timings.submit_present_ms);
			status.frame_spout_cpu_ms = Some(timings.spout_cpu_ms);
			status.frame_contact_eval_ms = Some(timings.contact_eval_ms);
			status.frame_runtime_action_eval_ms = Some(timings.runtime_action_eval_ms);
			status.gpu_ms = Some(timings.gpu_ms);
			status.dynamics_collision_projection_count = timings.dynamics_profile.collision_projection_count;
			if timings.dynamics_profile.collision_projection_count == 0 {
				status.dynamics_collision_projection_source_ids.clear();
				status.dynamics_collision_projection_collider_paths.clear();
				status.dynamics_collision_projection_collider_path_counts.clear();
				status.dynamics_collision_projection_top_collider_path = None;
				status.dynamics_collision_projection_top_collider_count = None;
			} else {
				status.dynamics_collision_projection_source_ids =
					runtime_sample_strings(&timings.dynamics_profile.collision_projection_source_ids, 16);
				status.dynamics_collision_projection_collider_paths =
					runtime_sample_strings(&timings.dynamics_profile.collision_projection_collider_paths, 16);
				status.dynamics_collision_projection_collider_path_counts =
					runtime_count_entries(&timings.dynamics_profile.collision_projection_collider_path_counts, 16);
				let top_collider_path = runtime_top_count_entry(&timings.dynamics_profile.collision_projection_collider_path_counts);
				status.dynamics_collision_projection_top_collider_path = top_collider_path.as_ref().map(|entry| entry.key.clone());
				status.dynamics_collision_projection_top_collider_count = top_collider_path.map(|entry| entry.count);
			}
			if status.ram_mb.is_none() || runtime_status_frame_seq.is_multiple_of(RUNTIME_STATUS_MEMORY_REFRESH_FRAMES) {
				spawn_runtime_memory_refresh(Arc::clone(&status_arc), Arc::clone(&self.memory_stats_refresh_pending));
			}
			status.unmotion_zenoh_enabled = gpu.is_some_and(|g| g.unmotion_zenoh_live());
			let unmotion_ids = self.opts.unmotion_zenoh.display_ids();
			if status.unmotion_zenoh_key != unmotion_ids {
				status.unmotion_zenoh_key = unmotion_ids;
			}
			status.unmotion_zenoh_received_frames = gpu.map_or(0, |g| g.unmotion_zenoh_received_frames());
			status.motion_arrived_frames = gpu.map_or(0, |g| g.motion_arrived_frames());
			status.motion_applied_frames = gpu.map_or(0, |g| g.motion_applied_frames());
			status.lip_sync_status = gpu.and_then(|g| g.lip_sync_status());
			status.hand_signs = gpu.map(|g| g.hand_signs()).unwrap_or_default();
			status.playing_motion = gpu.and_then(|g| g.playing_motion()).map(String::from);
			status.failed_motions = gpu.map(|g| g.failed_motions()).unwrap_or_default();
			status.devices_paused = gpu.and_then(|g| g.devices.paused_when_configured());
			status.motion_signs_arriving = gpu.is_some_and(|g| g.motion_signs_arriving());
			status.motion_sources = gpu.map(|g| g.motion_sources()).unwrap_or_default();
			#[cfg(windows)]
			{
				status.hotkeys_taken = self.wardrobe_hotkeys.as_ref().map(|keys| keys.taken.clone()).unwrap_or_default();
			}
			if refresh_runtime_metadata {
				let presets = gpu.map(|g| g.expression_presets()).unwrap_or(&[]);
				if status.expression_presets.as_slice() != presets {
					status.expression_presets = presets.to_vec();
				}
				status.made_faces = gpu.map(|g| g.made_faces().map(String::from).collect()).unwrap_or_default();
				let clamp = gpu.and_then(|g| g.eye_look_at_clamp_deg());
				status.look_at_enabled = clamp.is_some();
				status.look_at_clamp_deg = clamp;
				status.apply_vmc_root_translation = gpu.is_some_and(|g| g.apply_vmc_root_translation());
				status.audio_link_texture_needed = gpu.is_some_and(|g| g.audio_link_texture_needed());
				let runtime_requirements = gpu.map(|g| g.runtime_requirements()).unwrap_or_default();
				status.runtime_requires_audio_link_texture = runtime_requirements.audio_link_texture;
				status.runtime_requires_screen_refraction = runtime_requirements.screen_refraction;
				status.runtime_requires_fur = runtime_requirements.fur;
				status.base_wardrobe_set = gpu.and_then(|g| g.base_wardrobe_set());
				status.wardrobe_asset_upload = gpu.map(|g| g.wardrobe_asset_upload_plan()).unwrap_or_default();
				status.runtime_parameter_definitions = gpu.map(|g| g.runtime_parameter_definitions()).unwrap_or_default();
				status.runtime_parameter_conflicts = gpu.map(|g| g.runtime_parameter_conflicts()).unwrap_or_default();
				status.wardrobe_actions = gpu.map(|g| g.wardrobe_actions()).unwrap_or_default();
				status.runtime_actions = gpu.map(|g| g.runtime_actions()).unwrap_or_default();
				status
					.active_profile_animator_actions
					.clone_from(&self.active_profile_animator_actions);
				status.runtime_action_target_write_collisions = gpu.map(|g| g.runtime_action_target_write_collisions()).unwrap_or_default();
				status.runtime_action_restore_readiness = gpu.map(|g| g.runtime_action_restore_readiness()).unwrap_or_default();
				status.runtime_action_restore_baseline_candidates =
					gpu.map(|g| g.runtime_action_restore_baseline_candidates()).unwrap_or_default();
				status.runtime_action_restore_baseline_capture_plan =
					gpu.map(|g| g.runtime_action_restore_baseline_capture_plan()).unwrap_or_default();
				status.runtime_action_restore_apply_plan = gpu.map(|g| g.runtime_action_restore_apply_plan()).unwrap_or_default();
				status.menu_action_candidates = gpu.map(|g| g.menu_action_candidates()).unwrap_or_default();
				status.menu_wardrobe_candidates = gpu.map(|g| g.menu_wardrobe_candidates()).unwrap_or_default();
				status.contact_parameter_declarations = gpu.map(|g| g.contact_parameter_declarations()).unwrap_or_default();
				status.contact_parameter_emission_enabled = gpu.map(|g| g.contact_parameter_emission_enabled()).unwrap_or(false);
				status.primary_motion_source = gpu.map(|g| g.primary_motion_source()).unwrap_or(self.opts.primary_motion_source);
				status.show_axes = gpu.is_some_and(|g| g.show_axes());
				status.show_bone_colliders = gpu.is_some_and(|g| g.show_bone_colliders());
				status.bone_collider_count = gpu.map_or(0, |g| g.bone_collider_count());
				let bone_collider_source = gpu.map_or("off", |g| g.bone_collider_source());
				if status.bone_collider_source != bone_collider_source {
					status.bone_collider_source = bone_collider_source.to_string();
				}
				let dynamics = gpu.map_or(Default::default(), |g| g.dynamics_counts());
				status.dynamics_group_count = dynamics.groups;
				status.dynamics_enabled_group_count = dynamics.enabled_groups;
				status.dynamics_source_enabled_group_count = dynamics.source_enabled_groups;
				status.dynamics_enabled_override_count = dynamics.runtime_enabled_overrides;
				status.dynamics_vrm_spring_bone_group_count = dynamics.vrm_spring_bone_groups;
				status.dynamics_vrc_physbone_group_count = dynamics.vrc_physbone_groups;
				status.dynamics_unknown_group_count = dynamics.unknown_groups;
				status.dynamics_limit_group_count = dynamics.limit_groups;
				status.dynamics_angle_limit_group_count = dynamics.angle_limit_groups;
				status.dynamics_grabbing_enabled_group_count = dynamics.grabbing_enabled_groups;
				status.dynamics_posing_enabled_group_count = dynamics.posing_enabled_groups;
				status.dynamics_collider_count = dynamics.colliders;
				status.dynamics_vrm_spring_bone_collider_count = dynamics.vrm_spring_bone_colliders;
				status.dynamics_vrc_physbone_collider_count = dynamics.vrc_physbone_colliders;
				status.dynamics_unknown_collider_count = dynamics.unknown_colliders;
				status.dynamics_surface_constraint_count = dynamics.surface_constraints;
				status.dynamics_contact_count = dynamics.contacts;
				status.dynamics_vrc_contact_sender_count = dynamics.vrc_contact_senders;
				status.dynamics_vrc_contact_receiver_count = dynamics.vrc_contact_receivers;
				status.dynamics_contact_parameter_declaration_count = dynamics.contact_parameter_declarations;
				let contact_probe_status = gpu.map(|g| g.contact_probe_status()).unwrap_or_default();
				status.contact_probes = contact_probe_status.probes;
				status.dynamics_contact_probe_count = contact_probe_status.count;
				status.dynamics_contact_probe_would_emit_count = contact_probe_status.would_emit_count;
				let contact_emission_status = gpu.map(|g| g.contact_parameter_emission_status()).unwrap_or_default();
				status.contact_parameter_emissions = contact_emission_status.emissions;
				status.dynamics_contact_parameter_emission_count = contact_emission_status.count;
				status.dynamics_contact_parameter_emitted_count = contact_emission_status.emitted_count;
				status.dynamics_contact_parameter_reset_to_zero_count = contact_emission_status.reset_to_zero_count;
				status.dynamics_constraint_ref_count = dynamics.constraint_refs;
				status.dynamics_vrc_constraint_ref_count = dynamics.vrc_constraint_refs;
				let scene_constraints = gpu.map(|g| g.scene_node_constraint_counts()).unwrap_or_default();
				status.scene_node_constraint_count = scene_constraints.total;
				status.scene_parent_constraint_count = scene_constraints.parent;
				status.scene_parent_constraint_source_count = scene_constraints.parent_sources;
				status.scene_parent_constraint_multi_source_count = scene_constraints.parent_multi_source;
				if refresh_dynamics {
					status.dynamics_groups = gpu.map(|g| g.dynamics_groups()).unwrap_or_default();
					status.dynamics_stretch_limit_group_count = status
						.dynamics_groups
						.iter()
						.filter(|group| runtime_dynamics_group_has_length_limit(group))
						.count() as u32;
					status.dynamics_response_categories = gpu.map(|g| g.dynamics_response_categories()).unwrap_or_default();
					status.dynamics_response_groups = gpu.map(|g| g.dynamics_response_groups()).unwrap_or_default();
					status.dynamics_rotation_translation_writeback_group_count =
						runtime_dynamics_rotation_translation_writeback_group_count(&status) as u32;
					status.dynamics_translation_writeback_candidate_count =
						runtime_dynamics_rotation_translation_writeback_candidate_count(&status) as u32;
					status.dynamics_translation_writeback_target_count =
						runtime_dynamics_rotation_translation_writeback_target_count(&status) as u32;
					status.dynamics_stretch_translation_writeback_group_count =
						runtime_dynamics_stretch_translation_writeback_group_count(&status) as u32;
					status.dynamics_stretch_translation_writeback_target_group_count =
						runtime_dynamics_stretch_translation_writeback_target_group_count(&status) as u32;
				}
				status.dynamics_interaction_hooks = gpu.map(|g| g.dynamics_interaction_hooks()).unwrap_or_default();
				status.dynamics_colliders = gpu.map(|g| g.dynamics_colliders()).unwrap_or_default();
				status.dynamics_constraint_refs = gpu.map(|g| g.dynamics_constraint_refs()).unwrap_or_default();
				status.dynamics_warnings = runtime_dynamics_warnings(&status);
				if let Some(gpu) = gpu {
					status.dynamics_warnings.extend(gpu.dynamics_tuning_warnings());
				}
			}
			status.camera_locked = self.camera_locked;
			status.window_focused = self.window_focused;
			status.window_activation_seq = self.window_activation_seq;
			status.minimized = !self.preview_window_enabled || self.window.as_ref().is_some_and(|w| w.is_minimized().unwrap_or(false));
			status.camera = gpu.map(|g| g.camera_state_snapshot());
			let c = self.opts.clear_color;
			status.clear_color = [c.r, c.g, c.b, c.a];
			status.transparent_window = self.opts.transparent;
			status.input_passthrough = self.opts.input_passthrough;
			status.always_on_top = self.opts.always_on_top;
		}
	}

	fn update_runtime_spout(&self, active: bool) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.spout_enabled = active;
			status.spout_name = if active { Some(self.opts.spout.name.clone()) } else { None };
			status.spout_width = self.opts.spout.width;
			status.spout_height = self.opts.spout.height;
			if !active {
				status.spout_frames_attempted = 0;
				status.spout_frames_sent = 0;
				status.spout_frame_failures = 0;
				status.spout_consecutive_failures = 0;
				status.spout_last_send_ok = None;
				status.spout_last_readback_ms = None;
				status.spout_last_send_ms = None;
				status.spout_last_total_ms = None;
				status.spout_sender_initialized = None;
				status.spout_sender_width = None;
				status.spout_sender_height = None;
			}
		}
	}

	fn update_runtime_spout_stats(&self) {
		#[cfg(windows)]
		{
			let Some(stats) = self.gpu.as_ref().and_then(|gpu| gpu.spout_stats()) else {
				return;
			};
			let Some(status) = &self.runtime_status else {
				return;
			};
			if let Ok(mut status) = status.lock() {
				status.spout_frames_attempted = stats.frames_attempted;
				status.spout_frames_sent = stats.frames_sent;
				status.spout_frame_failures = stats.frame_failures;
				status.spout_consecutive_failures = stats.consecutive_failures;
				status.spout_last_send_ok = stats.last_send_ok;
				status.spout_last_readback_ms = stats.last_readback_ms;
				status.spout_last_send_ms = stats.last_send_ms;
				status.spout_last_total_ms = stats.last_total_ms;
				status.spout_sender_initialized = stats.sender_initialized;
				status.spout_sender_width = stats.sender_width;
				status.spout_sender_height = stats.sender_height;
				status.note = if status.spout_enabled && stats.consecutive_failures > 0 {
					Some(format!(
						"Spout2 send failed for {} consecutive frame(s)",
						stats.consecutive_failures
					))
				} else if status.note.as_deref().is_some_and(|note| note.starts_with("Spout2 send failed")) {
					None
				} else {
					status.note.take()
				};
			}
		}
	}

	fn resolve_action_id_by_menu_path(
		&self,
		action_id: Option<&str>,
		menu_path: Option<&str>,
		wardrobe_set_id: Option<&str>,
	) -> Result<Option<String>, String> {
		if let Some(action_id) = action_id {
			return Ok(Some(action_id.to_string()));
		}
		let Some(menu_path) = menu_path else {
			return Ok(None);
		};
		let candidates = self
			.gpu
			.as_ref()
			.ok_or_else(|| "renderer is not initialized".to_string())?
			.menu_wardrobe_candidates();
		let resolved_action_id = resolve_activate_action_from_menu_path(menu_path, wardrobe_set_id, &candidates).map_err(|error| {
			format!(
				"{error}{}",
				wardrobe_set_id.map_or(String::new(), |set_id| format!(" wardrobe_set_id={set_id}"))
			)
		})?;
		Ok(Some(resolved_action_id))
	}

	fn update_runtime_texture_summary(&self, texture_summary: Option<mesh_pass::TextureUploadSummary>) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.texture_summary = texture_summary;
		}
	}

	fn update_runtime_props(&self) {
		let (Some(status), Some(gpu)) = (&self.runtime_status, &self.gpu) else {
			return;
		};
		let (props, choices) = (gpu.props(), gpu.prop_choices());
		if let Ok(mut status) = status.lock() {
			status.props = props;
			status.prop_choices = choices;
		}
	}

	/// A dial moves many times a second, so only its own value is refreshed.
	fn update_runtime_dial(&self, id: &str, value: f32) {
		let (Some(status), Some(gpu)) = (&self.runtime_status, &self.gpu) else {
			return;
		};
		let choices = gpu.prop_choices();
		if let Ok(mut status) = status.lock() {
			status.prop_choices = choices;
			if let Some(dial) = status.props.dials.iter_mut().find(|d| d.id == id) {
				dial.value = value.clamp(0.0, 1.0);
			}
		}
	}

	fn update_runtime_wardrobe_set(&self, set_id: Option<String>) {
		self.stage.invalidate();
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.active_wardrobe_set = set_id;
		}
	}

	fn update_runtime_asset_groups(&self, asset_groups: Vec<String>) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.active_asset_groups = asset_groups;
		}
	}

	fn update_runtime_wardrobe_asset_upload(&self, plan: WardrobeAssetUploadPlan) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.wardrobe_asset_upload = plan;
		}
	}

	fn update_runtime_resolver_cache_key_deferred(&self) {
		let Some(status) = self.runtime_status.clone() else {
			return;
		};
		if std::env::var_os(RESOLVER_CACHE_KEY_STATUS_ENV).is_none() {
			if let Ok(mut status) = status.lock() {
				status.resolver_cache_key = None;
			}
			return;
		}
		let Some(document) = self.gpu.as_ref().and_then(GpuState::document_arc) else {
			return;
		};
		let generation = self.resolver_cache_key_generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
		let latest_generation = Arc::clone(&self.resolver_cache_key_generation);
		if let Ok(mut status) = status.lock() {
			status.resolver_cache_key = None;
		}
		let _ = thread::Builder::new()
			.name("un-avatar-resolver-cache-key".to_string())
			.spawn(move || {
				let start = Instant::now();
				let key = document.read().ok().map(|doc| doc.runtime_model().resolver_cache_key());
				if latest_generation.load(Ordering::Acquire) != generation {
					return;
				}
				if let Ok(mut status) = status.lock() {
					status.resolver_cache_key = key;
				}
				log_slow_renderer_step("deferred resolver cache key", start.elapsed());
			});
	}

	fn update_runtime_last_action(&self, action_id: Option<String>) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.last_action_id = action_id;
		}
	}

	fn update_runtime_parameters(&self, parameter_values: BTreeMap<String, f32>) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.runtime_parameter_values.extend(parameter_values);
		}
	}

	fn update_runtime_parameters_from_ref(&self, parameter_values: &BTreeMap<String, f32>) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status
				.runtime_parameter_values
				.extend(parameter_values.iter().map(|(name, value)| (name.clone(), *value)));
		}
	}

	fn update_runtime_parameter(&self, name: impl Into<String>, value: f32) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			status.runtime_parameter_values.insert(name.into(), value);
		}
	}

	fn apply_runtime_activation_status(&self, activation: &gpu::RuntimeActionActivation) {
		if let Some(active_set_id) = &activation.active_wardrobe_set {
			self.update_runtime_wardrobe_set(Some(active_set_id.clone()));
			self.update_runtime_asset_groups(self.gpu.as_ref().map(|gpu| gpu.active_asset_groups()).unwrap_or_default());
			self.update_runtime_wardrobe_asset_upload(self.gpu.as_ref().map(|gpu| gpu.wardrobe_asset_upload_plan()).unwrap_or_default());
			self.update_runtime_resolver_cache_key_deferred();
		}
		self.update_runtime_last_action(Some(activation.action_id.clone()));
		self.update_runtime_parameters_from_ref(&activation.parameter_values);
	}

	fn update_runtime_startup(&self) {
		let Some(status) = &self.runtime_status else {
			return;
		};
		if let Ok(mut status) = status.lock() {
			if let Some(progress) = &self.startup_progress {
				status.scene_state = SCENE_STATE_STARTUP_PROGRESS.to_string();
				status.startup_phase = Some(progress.phase.as_str().to_string());
				status.startup_progress = Some([progress.current, progress.total]);
				status.startup_message = Some(progress.message.clone());
			} else if let Some(error) = &self.startup_failed {
				status.scene_state = SCENE_STATE_FAILED.to_string();
				status.startup_phase = Some("failed".to_string());
				status.startup_progress = None;
				status.startup_message = Some(error.clone());
			} else {
				// Loading frames can publish empty metadata before the model exists.
				// Refresh on the first frame of the loaded scene rather than waiting
				// 3,600 frames (minutes when the preview is minimized).
				if status.scene_state != SCENE_STATE_AVATAR_SCENE {
					self.runtime_status_frame_seq.set(0);
				}
				status.scene_state = SCENE_STATE_AVATAR_SCENE.to_string();
				status.startup_phase = None;
				status.startup_progress = None;
				status.startup_message = None;
			}
		}
	}

	fn set_startup_progress(&mut self, phase: impl Into<StartupPhase>, current: u32, total: u32, message: impl Into<String>) {
		self.startup_progress = Some(StartupProgressState {
			phase: phase.into(),
			current,
			total,
			message: message.into(),
		});
		self.startup_failed = None;
		self.update_runtime_startup();
		self.update_loading_title();
		self.request_redraw();
	}

	fn clear_startup_progress(&mut self) {
		self.startup_progress = None;
		self.startup_failed = None;
		self.update_runtime_startup();
	}

	fn set_startup_failed(&mut self, message: impl Into<String>) {
		self.startup_pending_document = false;
		self.startup_progress = None;
		self.startup_failed = Some(message.into());
		self.update_runtime_startup();
		self.update_failed_title();
		self.request_redraw();
	}

	fn update_loading_title(&self) {
		let Some(window) = self.window.as_ref() else {
			return;
		};
		let Some(progress) = self.startup_progress.as_ref() else {
			return;
		};
		let diagnostic_suffix = self.title_diagnostic_suffix();
		if progress.total > 0 {
			window.set_title(&format!(
				"{}{} — {} {}/{}",
				self.title_base,
				diagnostic_suffix,
				compact_window_title_status(&progress.message),
				progress.current,
				progress.total
			));
		} else {
			window.set_title(&format!(
				"{}{} — {}",
				self.title_base,
				diagnostic_suffix,
				compact_window_title_status(&progress.message)
			));
		}
	}

	fn update_failed_title(&self) {
		let Some(window) = self.window.as_ref() else {
			return;
		};
		if let Some(error) = self.startup_failed.as_ref() {
			window.set_title(&format!(
				"{}{} — startup failed: {}",
				self.title_base,
				self.title_diagnostic_suffix(),
				compact_window_title_status(error)
			));
		}
	}

	fn title_diagnostic_suffix(&self) -> String {
		let opts = self.scene_mesh_load_opts();
		let mut suffix = String::new();
		let mut push_diagnostic = |label: &str| {
			if suffix.is_empty() {
				suffix.push_str(" [diagnostics: ");
			} else {
				suffix.push_str(", ");
			}
			suffix.push_str(label);
		};
		if opts.disable_fur {
			push_diagnostic("fur OFF");
		}
		if opts.debug_disable_reflection {
			push_diagnostic("reflection OFF");
		}
		if opts.debug_base_texture_only {
			push_diagnostic("base only");
		}
		if opts.debug_zero_morphs {
			push_diagnostic("zero morphs");
		}
		if self.opts.debug_vertex_pick_diagnostics {
			push_diagnostic("vertex pick");
		}
		if opts.debug_bind_pose {
			push_diagnostic("bind pose");
		}
		if opts.debug_skin_legacy_no_inv_mesh {
			push_diagnostic("legacy skin");
		}
		if !suffix.is_empty() {
			suffix.push(']');
		}
		suffix
	}

	fn start_async_model_load(&mut self, proxy: EventLoopProxy<RendererControlEvent>) {
		if self.startup_pending_document {
			return;
		}
		let Some(mut path) = self.opts.gltf_path.clone() else {
			return;
		};
		let mut wardrobe_set = self.opts.wardrobe_set.clone();
		if !self.opts.outfit_models.is_empty() {
			path = self.outfit_model_path(&self.first_outfit_model()).unwrap_or(path);
			wardrobe_set = None;
		}
		let wardrobe_props = self.opts.wardrobe_props.clone();
		let enabled_animator_action_ids = self.opts.animator_action_ids.clone();
		let animator_action_values = self.opts.animator_action_values.clone();
		let contact_parameter_emission = self.opts.contact_parameter_emission;
		let defer_initial_image_decode = self.opts.processed_texture_cache;
		let profile_import = self.opts.bench_frames.is_some() || std::env::var_os("UN_AVATAR_IMPORT_PROFILE").is_some();
		self.startup_pending_document = true;
		self.set_startup_progress("model", 0, 0, "Loading model");
		let spawn_result = thread::Builder::new().name("un-avatar-startup-load".to_string()).spawn(move || {
			let startup_started = Instant::now();
			let heartbeat_done = Arc::new(AtomicBool::new(false));
			let heartbeat_done_for_thread = Arc::clone(&heartbeat_done);
			let heartbeat_proxy = proxy.clone();
			let heartbeat_result = thread::Builder::new()
				.name("un-avatar-startup-load-heartbeat".to_string())
				.spawn(move || {
					while !heartbeat_done_for_thread.load(Ordering::Acquire) {
						thread::sleep(Duration::from_millis(250));
						if heartbeat_done_for_thread.load(Ordering::Acquire) {
							break;
						}
						let _ = heartbeat_proxy.send_event(RendererControlEvent::StartupProgress {
							phase: StartupPhase::Model,
							current: 0,
							total: 0,
							message: startup_message("Loading model", startup_started),
						});
					}
				});
			if let Err(e) = heartbeat_result {
				eprintln!("un-avatar-renderer: spawn startup loader heartbeat failed: {e}");
			}
			let _ = proxy.send_event(RendererControlEvent::StartupProgress {
				phase: StartupPhase::Model,
				current: 0,
				total: 0,
				message: startup_message("Loading model", startup_started),
			});
			let document = match if profile_import {
				model_loader::load_document_profiled(
					&path,
					wardrobe_set.as_deref(),
					&enabled_animator_action_ids,
					&animator_action_values,
					contact_parameter_emission,
					defer_initial_image_decode,
				)
			} else {
				model_loader::load_document(
					&path,
					wardrobe_set.as_deref(),
					&enabled_animator_action_ids,
					&animator_action_values,
					contact_parameter_emission,
					defer_initial_image_decode,
				)
			} {
				Ok(document) => model_loader::wear_props(document, &wardrobe_props),
				Err(e) => {
					heartbeat_done.store(true, Ordering::Release);
					let _ = proxy.send_event(RendererControlEvent::StartupFailed {
						message: format!("Failed to load model {}: {e}", path.display()),
					});
					return;
				}
			};
			heartbeat_done.store(true, Ordering::Release);
			let _ = proxy.send_event(RendererControlEvent::StartupProgress {
				phase: StartupPhase::Model,
				current: 1,
				total: 1,
				message: startup_message("Model imported", startup_started),
			});
			let _ = proxy.send_event(RendererControlEvent::StartupProgress {
				phase: StartupPhase::GpuUpload,
				current: 0,
				total: 0,
				message: startup_message("Waiting for GPU upload", startup_started),
			});
			let texture_summary = mesh_pass::TextureUploadSummary::default();
			let _ = proxy.send_event(RendererControlEvent::StartupReady { document, texture_summary });
		});
		if let Err(e) = spawn_result {
			self.set_startup_failed(format!("spawn startup loader failed: {e}"));
		}
	}

	fn scene_mesh_load_opts(&self) -> SceneMeshLoadOpts {
		gpu::scene_mesh_load_opts_for_window_options(&self.opts)
	}

	fn document_texture_target_size(&self) -> (u32, u32) {
		if self.opts.spout.enabled {
			(
				self.opts.spout.width.unwrap_or(self.opts.window_width).max(1),
				self.opts.spout.height.unwrap_or(self.opts.window_height).max(1),
			)
		} else if let Some(window) = self.window.as_ref() {
			let size = window.inner_size();
			(size.width.max(1), size.height.max(1))
		} else {
			(self.opts.window_width.max(1), self.opts.window_height.max(1))
		}
	}

	fn wardrobe_transition_aspect_wh(&self) -> f32 {
		let (width, height) = self.document_texture_target_size();
		width.max(1) as f32 / height.max(1) as f32
	}

	fn document_attach_options(&self) -> DocumentAttachOptions {
		Self::attach_options_for(&self.opts, self.document_texture_target_size())
	}

	fn attach_options_for(opts: &AvatarWindowOptions, (target_width, target_height): (u32, u32)) -> DocumentAttachOptions {
		let texture_max_dimension = opts.texture_resolution_limit.max_dimension(target_width, target_height);
		let bc_supported = cfg!(windows)
			&& !matches!(
				opts.texture_compression,
				TextureCompressionMode::Source | TextureCompressionMode::Compat
			);
		let mesh_diagnostics = gpu::scene_mesh_load_opts_for_window_options(opts);
		DocumentAttachOptions {
			mesh_diagnostics,
			texture_max_dimension,
			texture_compression: opts.texture_compression,
			block_compression_encoder: opts.block_compression_encoder,
			block_compression_cpu_threads: opts.block_compression_cpu_threads,
			mipmap_filter: opts.mipmap_filter,
			texture_compression_advanced: opts.texture_compression_advanced.clone(),
			texture_compression_bc_supported: bc_supported,
			texture_compression_astc_supported: false,
			texture_compression_etc2_supported: false,
			processed_texture_cache: opts.processed_texture_cache,
			dynamics_enabled: opts.dynamics_enabled,
			bone_colliders: opts.bone_colliders,
			dynamics_physics: opts.dynamics_physics.clone(),
			debug_material_dump: opts.debug_material_dump,
			vmc_address: opts.vmc_address,
			unmotion_zenoh: opts.unmotion_zenoh.clone(),
			audio_link: opts.audio_link.clone(),
			debug_vmc: opts.debug.vmc,
		}
	}

	fn start_async_scene_build(
		&mut self,
		document: Arc<un_avatar_core::UnaDocument>,
		fallback_texture_summary: mesh_pass::TextureUploadSummary,
	) -> Result<(), String> {
		let Some(gpu) = self.gpu.as_ref() else {
			return Err("GPU state is not initialized".to_string());
		};
		let context = gpu.scene_build_context();
		let options = self.document_attach_options();
		let proxy = self.event_proxy.clone();
		self.set_startup_progress(StartupPhase::GpuUpload, 0, 0, "Preparing GPU scene");
		thread::Builder::new()
			.name("un-avatar-gpu-scene-build".to_string())
			.spawn(move || {
				let gpu_started = Instant::now();
				let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
					context.prepare_document_scene(document, &options, true, |progress| {
						let _ = proxy.send_event(RendererControlEvent::StartupProgress {
							phase: StartupPhase::from(progress.phase),
							current: progress.current,
							total: progress.total,
							message: startup_message(progress.message, gpu_started),
						});
					})
				}));
				match result {
					Ok(Ok(prepared)) => {
						let _ = proxy.send_event(RendererControlEvent::StartupSceneReady {
							prepared,
							options,
							fallback_texture_summary,
						});
					}
					Ok(Err(error)) => {
						let _ = proxy.send_event(RendererControlEvent::StartupFailed { message: error });
					}
					Err(panic) => {
						let message = if let Some(message) = panic.downcast_ref::<&str>() {
							(*message).to_string()
						} else if let Some(message) = panic.downcast_ref::<String>() {
							message.clone()
						} else {
							"GPU scene build panicked".to_string()
						};
						let _ = proxy.send_event(RendererControlEvent::StartupFailed { message });
					}
				}
			})
			.map(|_| ())
			.map_err(|e| format!("spawn GPU scene builder failed: {e}"))
	}

	/// マウスの1手をカメラに伝える。
	fn look_around(&mut self, look: Look) {
		self.clear_camera_transitions();
		let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
		let Some(gpu) = self.gpu.as_mut() else { return };
		match look {
			Look::Orbit { dx, dy } => gpu.orbit_camera_pixels(dx.into(), dy.into()),
			Look::Pan { dx, dy } => gpu.pan_camera_pixels(f64::from(dx) * scale, f64::from(dy) * scale),
			Look::Reset(View::ResetOrbit) => gpu.reset_camera_rotation(),
			Look::Reset(View::ResetPan) => gpu.reset_camera_pan(),
			Look::Reset(_) => gpu.reset_camera(),
			_ => return,
		}
		self.request_redraw();
	}

	fn clear_camera_transitions(&mut self) {
		self.camera_transition_queue.clear();
		self.active_camera_transition = None;
		self.camera_effect_queue.clear();
		self.active_camera_effect = None;
	}

	fn enqueue_camera_effect(&mut self, request: CameraEffectRequest) {
		if !enqueue_camera_effect_request(&mut self.active_camera_effect, &mut self.camera_effect_queue, request) {
			return;
		}
		if matches!(
			request.conflict_policy.unwrap_or(CameraEffectConflictPolicy::Replace),
			CameraEffectConflictPolicy::Replace
		) {
			self.camera_transition_queue.clear();
			self.active_camera_transition = None;
		}
		self.request_redraw();
	}

	fn set_camera_state_snapshot(&mut self, state: gpu::CameraStateSnapshot) {
		if let Some(gpu) = self.gpu.as_mut() {
			gpu.set_camera_state(
				Some(state.target),
				Some(state.longitude_deg),
				Some(state.latitude_deg),
				Some(state.radius),
				Some(state.diagonal_fov_deg),
			);
		}
	}

	fn advance_camera_effect(&mut self, now: Instant) {
		for _ in 0..8 {
			if self.active_camera_effect.is_none() {
				let Some(request) = self.camera_effect_queue.pop_front() else {
					return;
				};
				let Some(gpu) = self.gpu.as_ref() else {
					self.camera_effect_queue.push_front(request);
					return;
				};
				let captured = gpu.camera_state_snapshot();
				let enter = resolve_camera_effect_transition(request.enter, 450);
				let leave = resolve_camera_effect_transition(request.leave, 650);
				self.active_camera_effect = Some(ActiveCameraEffect {
					captured,
					target: camera_effect_target(captured, request),
					enter,
					hold_ms: request.hold_ms.unwrap_or(5_000),
					leave,
					phase: CameraEffectPhase::Enter,
					phase_started_at: now,
				});
			}

			let Some(active) = self.active_camera_effect.take() else {
				return;
			};
			let (state, next) = advance_active_camera_effect(active, now);
			self.set_camera_state_snapshot(state);
			self.active_camera_effect = next;
			if self.active_camera_effect.is_some() {
				self.request_redraw();
				return;
			}
		}
		if self.active_camera_effect.is_some() || !self.camera_effect_queue.is_empty() {
			self.request_redraw();
		}
	}

	fn enqueue_camera_transition(&mut self, patch: CameraStatePatch, options: CameraTransitionOptions) {
		if matches!(options.mode, CameraTransitionMode::Replace) {
			self.clear_camera_transitions();
		}
		if options.duration_ms == 0 {
			if let Some(gpu) = self.gpu.as_mut() {
				apply_camera_state_patch(gpu, patch);
			} else {
				self.camera_transition_queue.push_back(QueuedCameraTransition {
					patch,
					options: CameraTransitionOptions {
						duration_ms: default_camera_transition_duration_ms(),
						easing: options.easing,
						mode: options.mode,
					},
				});
			}
			self.request_redraw();
			return;
		}
		self.camera_transition_queue.push_back(QueuedCameraTransition { patch, options });
		self.request_redraw();
	}

	fn advance_camera_transition(&mut self, now: Instant) {
		if self.active_camera_effect.is_some() || !self.camera_effect_queue.is_empty() {
			return;
		}
		if self.active_camera_transition.is_none() {
			let Some(next) = self.camera_transition_queue.pop_front() else {
				return;
			};
			let Some(gpu) = self.gpu.as_ref() else {
				self.camera_transition_queue.push_front(next);
				return;
			};
			let start = gpu.camera_state_snapshot();
			let end = patched_camera_state(start, next.patch);
			self.active_camera_transition = Some(ActiveCameraTransition {
				start,
				end,
				started_at: now,
				duration: Duration::from_millis(u64::from(next.options.duration_ms.max(1))),
				easing: next.options.easing,
			});
		}

		let Some(active) = self.active_camera_transition else {
			return;
		};
		let elapsed = now.saturating_duration_since(active.started_at);
		let raw_t = (elapsed.as_secs_f32() / active.duration.as_secs_f32()).clamp(0.0, 1.0);
		let eased_t = ease_camera_transition(raw_t, active.easing);
		let state = lerp_camera_state(active.start, active.end, eased_t);
		if let Some(gpu) = self.gpu.as_mut() {
			gpu.set_camera_state(
				Some(state.target),
				Some(state.longitude_deg),
				Some(state.latitude_deg),
				Some(state.radius),
				Some(state.diagonal_fov_deg),
			);
		}
		if raw_t >= 1.0 {
			self.active_camera_transition = None;
		}
		if self.active_camera_transition.is_some() || !self.camera_transition_queue.is_empty() {
			self.request_redraw();
		}
	}

	fn render_frame(&mut self) -> bool {
		let now = Instant::now();
		let wall = now.saturating_duration_since(self.last_wall);
		let effective_frame_target_ms = self.effective_preview_frame_target_ms();
		let frame_target_late_ms = if now > self.next_frame_at {
			now.saturating_duration_since(self.next_frame_at).as_secs_f32() * 1000.0
		} else {
			0.0
		};
		self.last_wall = now;

		let Some(win) = self.window.as_ref().cloned() else {
			return false;
		};
		if self.gpu.as_ref().is_some_and(gpu::GpuState::is_lost) {
			// この GPU の接続はもう戻らない。止まった絵を出し続けず、窓に呼び直してもらう。
			eprintln!("un-avatar-renderer: ERROR the graphics device was lost");
			return true;
		}
		if self.apply_pending_reconfigure(now, win.as_ref()) {
			// 最小化の間はずっとここへ来るので、休まずに回さない。
			let size = win.inner_size();
			self.next_frame_at = now + Duration::from_millis(if size.width == 0 || size.height == 0 { 100 } else { 16 });
			win.request_redraw();
			return false;
		}
		self.advance_camera_effect(now);
		self.advance_camera_transition(now);
		self.advance_animator_transitions(now);
		self.update_wardrobe_transition_before_frame(now);
		let preview_window_output_enabled = self.preview_window_output_enabled();

		let wall_clamped = wall.min(Duration::from_millis(500));
		let renderer_startup_overlay = if let Some(progress) = self.startup_progress.as_ref() {
			Some(gpu::StartupProgressOverlayFrame {
				time_secs: self.started_at.elapsed().as_secs_f32(),
				progress: progress.normalized_progress(),
				phase: progress.phase.overlay_phase_code(),
				rect_center: STARTUP_PROGRESS_OVERLAY_RECT_CENTER,
				rect_half_size: STARTUP_PROGRESS_OVERLAY_RECT_HALF_SIZE,
			})
		} else {
			self.startup_failed.as_ref().map(|_| gpu::StartupProgressOverlayFrame {
				time_secs: self.started_at.elapsed().as_secs_f32(),
				progress: -1.0,
				phase: 9.0,
				rect_center: STARTUP_PROGRESS_OVERLAY_RECT_CENTER,
				rect_half_size: STARTUP_PROGRESS_OVERLAY_RECT_HALF_SIZE,
			})
		};
		let frame_role = renderer_startup_frame_role(
			renderer_startup_overlay,
			self.startup_pending_document,
			self.startup_failed.is_some(),
		)
		.or_else(|| wardrobe_transition_frame_role(self.wardrobe_changing_billboard_frame(now)))
		.unwrap_or(gpu::RenderedFrameRole::RuntimeAvatar);
		let frame_role_label = rendered_frame_role_label(&frame_role);
		let evaluate_runtime_actions = should_evaluate_runtime_actions_for_frame(&frame_role);
		let shows_avatar = matches!(frame_role, gpu::RenderedFrameRole::RuntimeAvatar);
		let wardrobe_apply_after_render_set_id = self.wardrobe_apply_after_render_set_id();
		let wardrobe_transition_applying = self
			.wardrobe_transition
			.as_ref()
			.is_some_and(|transition| matches!(transition.phase, WardrobeTransitionPhase::Applying));
		let effect = self.wardrobe_transition.as_mut().and_then(|t| {
			let style = t.effect?;
			let phase = now.saturating_duration_since(t.phase_started_at).as_secs_f32();
			let elapsed = now.saturating_duration_since(t.started_at).as_secs_f32();
			let visibility = match t.phase {
				WardrobeTransitionPhase::Exit => style.visibility(phase, false),
				WardrobeTransitionPhase::Enter => style.visibility(phase, true),
				_ => 0.0,
			};
			let entering = matches!(t.phase, WardrobeTransitionPhase::Enter);
			let media_time = t
				.billboard_started_at
				.map_or(Duration::ZERO, |start| now.saturating_duration_since(start));
			if !entering && t.billboard_started_at.is_some() && t.audio.is_none() {
				if let Some(clip) = &t.sign
					&& !clip.audio.is_empty()
					&& clip.volume > 0
				{
					t.audio = Some(wardrobe_audio::Voice::start(clip, media_time));
				}
			}
			Some((
				[style as u32 as f32, visibility, elapsed, if entering { 1.0 } else { 0.0 }],
				&t.sign,
				media_time,
			))
		});
		let render_work = {
			let Some(gpu) = self.gpu.as_mut() else {
				return false;
			};
			let Some(mut timings) = gpu.render_frame(
				win.as_ref(),
				self.opts.clear_color,
				wall_clamped,
				frame_role,
				effect,
				preview_window_output_enabled,
			) else {
				win.request_redraw();
				return false;
			};
			let (parameter_updates, runtime_parameter_activations) = {
				if evaluate_runtime_actions {
					let t_contact0 = Instant::now();
					let parameter_updates = match gpu.apply_contact_parameter_emissions() {
						Ok(parameter_updates) => parameter_updates,
						Err(err) => {
							eprintln!("un-avatar-renderer: contact parameter emission failed: {err}");
							BTreeMap::new()
						}
					};
					let mut parameter_updates = parameter_updates;
					match gpu.apply_dynamics_interaction_parameter_emissions() {
						Ok(updates) => parameter_updates.extend(updates),
						Err(err) => {
							eprintln!("un-avatar-renderer: dynamics interaction parameter emission failed: {err}");
						}
					}
					timings.contact_eval_ms = t_contact0.elapsed().as_secs_f32() * 1000.0;
					let t_action0 = Instant::now();
					let activations = match gpu.evaluate_runtime_parameter_actions() {
						Ok(activations) => activations,
						Err(err) => {
							eprintln!("un-avatar-renderer: runtime parameter action evaluation failed: {err}");
							Vec::new()
						}
					};
					timings.runtime_action_eval_ms = t_action0.elapsed().as_secs_f32() * 1000.0;
					(parameter_updates, activations)
				} else {
					(BTreeMap::new(), Vec::new())
				}
			};
			let wardrobe_transition_progress_plan = if wardrobe_transition_applying {
				let t_draw_state0 = Instant::now();
				let _ = gpu.advance_wardrobe_transition_gpu_update();
				timings.draw_state_refresh_ms += t_draw_state0.elapsed().as_secs_f32() * 1000.0;
				Some(gpu.wardrobe_asset_upload_plan())
			} else {
				None
			};
			(
				timings,
				parameter_updates,
				runtime_parameter_activations,
				wardrobe_apply_after_render_set_id,
				wardrobe_transition_progress_plan,
			)
		};
		let (
			mut timings,
			parameter_updates,
			runtime_parameter_activations,
			wardrobe_apply_after_render_set_id,
			wardrobe_transition_progress_plan,
		) = render_work;
		self.step_preview(shows_avatar);
		timings.cpu_total_ms = now.elapsed().as_secs_f32() * 1000.0;
		if let Some(set_id) = wardrobe_apply_after_render_set_id {
			self.start_wardrobe_apply_after_render(set_id);
		}
		if let Some(plan) = wardrobe_transition_progress_plan.as_ref() {
			self.update_runtime_wardrobe_asset_upload(plan.clone());
		}
		self.finish_wardrobe_apply_after_gpu_ready();
		self.follow_motion_signs();
		if !parameter_updates.is_empty() {
			self.update_runtime_parameters(parameter_updates);
		}
		for activation in &runtime_parameter_activations {
			self.apply_runtime_activation_status(activation);
		}
		let inst_fps = if timings.wall_since_last_ms > 0.05 {
			1000.0 / timings.wall_since_last_ms
		} else {
			self.fps_smooth
		};
		self.fps_smooth = self.fps_smooth * 0.9 + inst_fps * 0.1;
		let pacing = self
			.frame_pacing
			.push(timings.wall_since_last_ms, frame_target_late_ms, effective_frame_target_ms);
		if let Some(trace) = self.frame_trace.as_mut() {
			let (unmotion_received_frames, motion_applied_frames) = self
				.gpu
				.as_ref()
				.map_or((0, 0), |gpu| (gpu.unmotion_zenoh_received_frames(), gpu.motion_applied_frames()));
			trace.push(
				frame_role_label,
				&timings,
				pacing,
				unmotion_received_frames,
				motion_applied_frames,
				wardrobe_transition_progress_plan.as_ref(),
			);
		}
		self.update_runtime_frame(&timings, pacing);
		self.update_runtime_spout_stats();
		#[cfg(windows)]
		self.refresh_renderer_tray();

		if self.startup_progress.is_some() {
			self.title_refresh = self.title_refresh.wrapping_add(1);
			if self.title_refresh.is_multiple_of(16) {
				self.update_loading_title();
			}
		} else if self.startup_failed.is_some() {
			self.title_refresh = self.title_refresh.wrapping_add(1);
			if self.title_refresh.is_multiple_of(16) {
				self.update_failed_title();
			}
		} else if self.opts.show_fps_in_title {
			self.title_refresh = self.title_refresh.wrapping_add(1);
			if self.title_refresh.is_multiple_of(WINDOW_TITLE_REFRESH_FRAMES) {
				win.set_title(&format!(
					"{}{} — {:.0}/{:.0} FPS  wall {:.1}/{:.1} ms s{}  cpu {:.2} ms  wait {:.2} ms  gpu~ {:.2} ms",
					self.title_base,
					self.title_diagnostic_suffix(),
					self.fps_smooth,
					self.frame_rate_limit.target_fps,
					pacing.wall_ms,
					pacing.wall_max_recent_ms,
					pacing.wall_spike_count_recent,
					frame_cpu_busy_ms(&timings),
					timings.surface_acquire_ms,
					timings.gpu_ms
				));
			}
		}

		if self.startup_progress.is_none() && self.startup_failed.is_none() {
			if let Some(bench) = self.frame_bench.as_mut() {
				if bench.push(&timings) {
					bench.log_summary();
					return true;
				}
			}
		}

		if self.preview_window_enabled {
			self.schedule_next_window_frame_after_render(now);
		}
		if self
			.wardrobe_transition
			.as_ref()
			.is_some_and(|transition| matches!(transition.phase, WardrobeTransitionPhase::Applying))
		{
			win.request_redraw();
		}
		false
	}

	fn close_hotkey_matches(&self, key: &Key) -> bool {
		self.close_hotkey
			.as_ref()
			.is_some_and(|hotkey| hotkey.matches(key, self.current_modifiers))
	}
}

impl Drop for AvatarApp {
	fn drop(&mut self) {
		if let Some(trace) = self.frame_trace.as_ref() {
			match trace.write_json_with_threshold(self.effective_preview_frame_target_ms()) {
				Ok(()) => eprintln!("un-avatar-renderer: frame trace written path={}", trace.path.display()),
				Err(error) => eprintln!("un-avatar-renderer: frame trace write failed: {error}"),
			}
		}
	}
}

#[cfg(windows)]
fn renderer_tray_output_events(action: &renderer_tray::RendererTrayAction) -> Option<Vec<RendererControlEvent>> {
	use renderer_tray::RendererTrayAction;
	match action {
		RendererTrayAction::SetWindowPreview => Some(vec![
			RendererControlEvent::SetPreviewWindow {
				enabled: true,
				activate: true,
			},
			RendererControlEvent::SetSpoutOutput {
				enabled: false,
				name: None,
				width: None,
				height: None,
			},
		]),
		RendererTrayAction::SetSpoutPreview => Some(vec![
			RendererControlEvent::SetSpoutOutput {
				enabled: true,
				name: None,
				width: None,
				height: None,
			},
			RendererControlEvent::SetPreviewWindow {
				enabled: true,
				activate: true,
			},
		]),
		RendererTrayAction::SetSpoutOnly => Some(vec![
			RendererControlEvent::SetSpoutOutput {
				enabled: true,
				name: None,
				width: None,
				height: None,
			},
			RendererControlEvent::SetPreviewWindow {
				enabled: false,
				activate: false,
			},
		]),
		RendererTrayAction::SetSpoutResolution { width, height } => Some(vec![RendererControlEvent::SetSpoutOutput {
			enabled: true,
			name: None,
			width: Some(*width),
			height: Some(*height),
		}]),
		_ => None,
	}
}

impl AvatarApp {
	fn write_vertex_pick_diagnostic(&mut self, position: PhysicalPosition<f64>) {
		let Some(window) = self.window.as_ref() else {
			return;
		};
		let Some(gpu) = self.gpu.as_mut() else {
			eprintln!("un-avatar-renderer: vertex pick diagnostics failed: renderer is not initialized");
			return;
		};
		let size = window.inner_size();
		let value = match gpu.pick_vertex_diagnostic(position.x as f32, position.y as f32, size.width, size.height) {
			Ok(value) => value,
			Err(error) => {
				eprintln!("un-avatar-renderer: vertex pick diagnostics failed: {error}");
				return;
			}
		};
		let millis = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map(|duration| duration.as_millis())
			.unwrap_or_default();
		let path = std::path::PathBuf::from("target")
			.join("tmp")
			.join(format!("renderer-picked-vertex-{millis}.json"));
		if let Some(parent) = path.parent() {
			if let Err(error) = std::fs::create_dir_all(parent) {
				eprintln!("un-avatar-renderer: vertex pick diagnostics create dir failed: {error}");
				return;
			}
		}
		match serde_json::to_vec_pretty(&value).and_then(|bytes| std::fs::write(&path, bytes).map_err(serde_json::Error::io)) {
			Ok(()) => eprintln!("un-avatar-renderer: vertex pick diagnostics wrote {}", path.display()),
			Err(error) => eprintln!("un-avatar-renderer: vertex pick diagnostics write failed: {error}"),
		}
	}
}

impl ApplicationHandler<RendererControlEvent> for AvatarApp {
	fn resumed(&mut self, event_loop: &ActiveEventLoop) {
		if self.window.is_some() {
			return;
		}

		let mut attrs = Window::default_attributes()
			.with_title(format!("{} — initializing", self.opts.title))
			.with_decorations(self.opts.decorations)
			.with_transparent(true)
			.with_visible(false)
			.with_window_level(if self.opts.always_on_top {
				WindowLevel::AlwaysOnTop
			} else {
				WindowLevel::Normal
			})
			.with_inner_size(PhysicalSize::new(self.opts.window_width.max(1), self.opts.window_height.max(1)));
		// manifest `[window] x = ... y = ...` または CLI `--position X,Y` で指定された場合、
		// プライマリモニタ既定位置ではなく明示位置で開く。OS 側で画面外座標になっても自動補正に任せる。
		if let Some([x, y]) = self.opts.window_position {
			attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(x, y));
		}
		attrs = attrs.with_active(!self.opts.start_minimized);
		#[cfg(windows)]
		{
			attrs = attrs.with_no_redirection_bitmap(true);
		}
		if let Some(icon) = self
			.opts
			.icon_path
			.as_deref()
			.and_then(load_window_icon)
			.or_else(|| self.portrait.clone())
			.or_else(load_default_window_icon)
		{
			#[cfg(windows)]
			{
				attrs = attrs.with_taskbar_icon(Some(icon.clone()));
			}
			attrs = attrs.with_window_icon(Some(icon));
		}

		let win = match event_loop.create_window(attrs) {
			Ok(w) => Arc::new(w),
			Err(e) => {
				eprintln!("un-avatar-renderer: create_window: {e}");
				event_loop.exit();
				return;
			}
		};
		self.window = Some(win.clone());
		self.apply_configured_window_icon();
		apply_window_hittest(&win, self.opts.transparent, self.opts.input_passthrough);
		if let Some([x, y]) = self.opts.window_position {
			win.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
		}
		if self.preview_window_enabled {
			if self.opts.start_minimized {
				win.set_minimized(true);
			}
			win.set_visible(true);
			self.apply_configured_window_icon();
		} else {
			win.set_visible(false);
		}

		let mesh_diagnostics = self.scene_mesh_load_opts();
		match GpuState::new_shell(
			win.clone(),
			self.opts.transparent,
			self.opts.primary_motion_source,
			self.opts.spout.clone(),
			self.opts.environment_color,
			self.opts.lighting,
			self.opts.bloom,
			self.opts.ssao,
			self.opts.contact_shadow,
			self.opts.aa,
			self.opts.render_backend,
			self.opts.gpu_adapter.as_deref(),
			self.opts.texture_compression,
			self.frame_rate_limit.target_fps,
			self.opts.debug.clone(),
			self.opts.disable_expression_morphs,
			self.opts.disable_vmc_eye_look,
			self.opts.eye_look_at_clamp_deg,
			self.opts.apply_vmc_root_translation,
			self.opts.synthetic_head_motion,
			mesh_diagnostics,
		) {
			Ok(mut gpu) => {
				gpu.set_show_axes(self.opts.show_axes);
				gpu.set_show_bone_colliders(self.opts.show_bone_colliders);
				if let Some(init) = self.opts.initial_camera_state {
					gpu.set_camera_state(
						init.target,
						init.longitude_deg,
						init.latitude_deg,
						init.radius,
						init.diagonal_fov_deg,
					);
				}
				gpu.reload_arm_pose(self.opts.manifest_path.as_deref());
				gpu.reload_lip_sync(self.opts.manifest_path.as_deref());
				gpu.set_input_devices(self.opts.input_devices);
				gpu.set_hand_signs(self.opts.hand_signs);
				gpu.set_idle(self.opts.idle);
				gpu.set_motion_clips(self.opts.motion_clips.clone());
				self.gpu = Some(gpu);
			}
			Err(e) => {
				eprintln!("un-avatar-renderer: {e}");
				event_loop.exit();
				return;
			}
		}

		if self.preview_window_enabled && !self.opts.start_minimized {
			win.focus_window();
		}
		self.last_wall = Instant::now();
		self.next_frame_at = self.last_wall;
		let size = win.inner_size();
		self.update_runtime_surface(size.width, size.height);
		self.update_runtime_window_geometry();
		#[cfg(windows)]
		self.ensure_renderer_tray();
		self.start_async_model_load(self.event_proxy.clone());
		win.request_redraw();
	}

	fn device_event(&mut self, _: &ActiveEventLoop, _: winit::event::DeviceId, event: DeviceEvent) {
		let Some(devices) = self.gpu.as_mut().map(|gpu| &mut gpu.devices).filter(|d| d.listens()) else {
			return;
		};
		match event {
			DeviceEvent::Key(key) => {
				if let PhysicalKey::Code(code) = key.physical_key {
					devices.key(code, key.state == ElementState::Pressed);
				}
			}
			DeviceEvent::MouseMotion { delta } => devices.mouse_moved(delta),
			DeviceEvent::Button { button, state } => devices.mouse_button(button, state == ElementState::Pressed),
			DeviceEvent::MouseWheel {
				delta: MouseScrollDelta::LineDelta(_, turns),
			} => devices.wheel(turns),
			_ => {}
		}
	}

	fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
		// 窓が後ろにある間も本物の入力を読むのは、手元の機器を出している時だけ。
		let listens = self.gpu.as_ref().is_some_and(|gpu| gpu.devices.listens());
		if listens != self.listens_devices {
			self.listens_devices = listens;
			event_loop.listen_device_events(if listens { DeviceEvents::Always } else { DeviceEvents::WhenFocused });
		}
		self.hide_minimized_spout_preview();
		if self.opts.spout.enabled && !self.preview_window_output_enabled() {
			let now = Instant::now();
			if now >= self.next_frame_at {
				if self.render_frame() {
					event_loop.exit();
				}
				// 窓が無い時の1コマは、窓のコマの予定を進めない。
				if self.next_frame_at <= now {
					self.next_frame_at = now.max(self.next_frame_at + self.frame_rate_limit.frame_interval);
				}
			}
			event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame_at));
		} else if let Some(window) = &self.window {
			let now = Instant::now();
			if now >= self.next_frame_at {
				window.request_redraw();
				event_loop.set_control_flow(ControlFlow::Wait);
			} else {
				self.wait_until_next_frame(event_loop, now);
			}
		}
	}

	fn window_event(&mut self, event_loop: &ActiveEventLoop, _: winit::window::WindowId, event: WindowEvent) {
		match event {
			WindowEvent::CloseRequested => {
				event_loop.exit();
			}
			WindowEvent::Resized(size) => {
				if self.hide_minimized_spout_preview() {
					return;
				}
				self.reconfigure(size.width, size.height);
				self.update_runtime_window_geometry();
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::Moved(_pos) => {
				// outer 位置の最新値を runtime telemetry に書き込み、Supervisor の Save Window State で
				// プロファイルへ保存できるようにする。
				self.update_runtime_window_geometry();
			}
			WindowEvent::Focused(focused) => {
				self.window_focused = focused;
				if focused {
					self.window_activation_seq = self.window_activation_seq.saturating_add(1);
				} else {
					self.look.cancel();
				}
				self.update_runtime_focus_status();
			}
			WindowEvent::RedrawRequested => {
				let now = Instant::now();
				if self.should_defer_early_redraw(now) {
					self.wait_until_next_frame(event_loop, now);
					return;
				}
				if self.render_frame() {
					event_loop.exit();
				}
			}
			WindowEvent::MouseInput { state, button, .. } => {
				if self.opts.debug_vertex_pick_diagnostics && button == MouseButton::Left && state == ElementState::Pressed {
					if let Some(position) = self.last_cursor_pos {
						self.write_vertex_pick_diagnostic(position);
					} else {
						eprintln!("un-avatar-renderer: vertex pick diagnostics failed: cursor position is unknown");
					}
					return;
				}
				if button == MouseButton::Left && state == ElementState::Pressed && !self.opts.decorations {
					if let (Some(window), Some(position)) = (&self.window, self.last_cursor_pos) {
						if let Some(direction) = borderless_resize_direction(position, window.inner_size()) {
							let _ = window.drag_resize_window(direction);
						} else {
							let _ = window.drag_window();
						}
					}
				}
				let side = match button {
					MouseButton::Left => Button::Left,
					MouseButton::Right => Button::Right,
					MouseButton::Middle => Button::Middle,
					_ => return,
				};
				if state == ElementState::Released {
					self.look.release(side);
				} else if !self.camera_locked {
					let mods = self.current_modifiers;
					let press = Input {
						main: mods.control_key(),
						shift: mods.shift_key(),
						alt: mods.alt_key(),
						..Input::drag(side)
					};
					if let Some(look) = self.look.press(&CONTROLS, press, self.look_clock.elapsed()) {
						self.look_around(look);
					}
				}
			}
			WindowEvent::CursorMoved { position, .. } => {
				if !self.opts.decorations {
					if let Some(window) = &self.window {
						let cursor = borderless_resize_direction(position, window.inner_size())
							.map(CursorIcon::from)
							.unwrap_or(CursorIcon::Default);
						window.set_cursor(cursor);
					}
				}
				let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
				let at = position.to_logical::<f32>(scale);
				if let Some(look) = self.look.move_to(at.x, at.y).filter(|_| !self.camera_locked) {
					self.look_around(look);
				}
				self.last_cursor_pos = Some(position);
			}
			WindowEvent::CursorLeft { .. } => {
				self.last_cursor_pos = None;
				self.look.leave();
				if let Some(window) = &self.window {
					window.set_cursor(CursorIcon::Default);
				}
			}
			WindowEvent::MouseWheel { delta, .. } => {
				if self.camera_locked {
					return;
				}
				let units = match delta {
					MouseScrollDelta::LineDelta(_, y) => y,
					MouseScrollDelta::PixelDelta(p) => p.y as f32 * 0.04,
				};
				if units != 0.0 {
					self.clear_camera_transitions();
					if let Some(gpu) = self.gpu.as_mut() {
						gpu.zoom_camera_wheel(units);
						self.request_redraw();
					}
				}
			}
			WindowEvent::ModifiersChanged(modifiers) => {
				self.current_modifiers = modifiers.state();
			}
			WindowEvent::KeyboardInput { event, .. } => {
				if !self.opts.decorations
					&& event.state == ElementState::Pressed
					&& !event.repeat
					&& self.close_hotkey_matches(&event.logical_key)
				{
					event_loop.exit();
				}
			}
			_ => {}
		}
	}

	fn user_event(&mut self, event_loop: &ActiveEventLoop, event: RendererControlEvent) {
		match event {
			RendererControlEvent::Shutdown => {
				self.hide_window_for_shutdown();
				event_loop.exit();
			}
			RendererControlEvent::ResetPose => {
				if let Some(Err(error)) = self.gpu.as_mut().map(gpu::GpuState::reset_pose) {
					eprintln!("un-avatar-renderer: reset pose failed: {error}");
				}
				self.request_redraw();
			}
			RendererControlEvent::ShakeDynamics => {
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.shake_dynamics();
				}
				self.request_redraw();
			}
			RendererControlEvent::ResetCamera => {
				self.clear_camera_transitions();
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.reset_camera();
					self.request_redraw();
				}
			}
			RendererControlEvent::SetCameraOrbit {
				longitude,
				latitude,
				radius,
			} => {
				self.clear_camera_transitions();
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_camera_orbit(longitude, latitude, radius);
					self.request_redraw();
				}
			}
			RendererControlEvent::SetClearColor { r, g, b, a } => {
				self.opts.clear_color = wgpu::Color {
					r,
					g,
					b,
					a: if self.opts.transparent { 0.0 } else { a },
				};
				self.request_redraw();
			}
			RendererControlEvent::SetSpoutOutput {
				enabled,
				name,
				width,
				height,
			} => {
				if let Some(name) = name.filter(|name| !name.is_empty()) {
					self.opts.spout.name = name;
				}
				if width.is_some() {
					self.opts.spout.width = width;
				}
				if height.is_some() {
					self.opts.spout.height = height;
				}
				self.opts.spout.enabled = enabled;
				let _active = if let Some(gpu) = self.gpu.as_mut() {
					let active = gpu.set_spout_output(enabled, self.opts.spout.clone());
					self.request_redraw();
					active
				} else {
					false
				};
				self.update_runtime_spout(self.opts.spout.enabled);
			}
			RendererControlEvent::SetPreviewWindow { enabled, activate } => {
				self.set_preview_window_enabled(enabled, activate);
				self.request_redraw();
			}
			RendererControlEvent::SetWindow {
				decorations,
				transparent,
				input_passthrough,
				always_on_top,
				minimized,
				width,
				height,
			} => self.apply_window_runtime(decorations, transparent, input_passthrough, always_on_top, minimized, width, height),
			RendererControlEvent::Screenshot { path, result } => {
				let outcome = match self.gpu.as_mut() {
					Some(gpu) => gpu.capture_screenshot(&path, self.opts.clear_color),
					None => Err("renderer is not initialized".to_string()),
				};
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::RefreshFit { set_id, model, result } => {
				let outcome = match self.gpu.as_mut() {
					Some(gpu)
						if self.wardrobe_transition.is_none()
							&& !set_id.trim().is_empty()
							&& wardrobe_set_request_matches_active(
								gpu.active_wardrobe_set().as_deref(),
								gpu.base_wardrobe_set().as_deref(),
								&set_id,
							) =>
					{
						gpu.refresh_fit(&set_id, &model)
					}
					_ => Err("fitting target no longer active".into()),
				};
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetWardrobe { set_id, result } => {
				self.start_wardrobe_transition(set_id, result);
			}
			RendererControlEvent::ActivateAction {
				action_id,
				supervisor_command,
				expression_menu_path,
				menu_path,
				wardrobe_set_id,
				parameter_name,
				parameter_value,
				result,
			} => {
				let resolved_action_id =
					match self.resolve_action_id_by_menu_path(action_id.as_deref(), menu_path.as_deref(), wardrobe_set_id.as_deref()) {
						Ok(action_id) => action_id,
						Err(e) => {
							if let Ok(mut guard) = result.lock() {
								*guard = Some(Err(e));
							}
							return;
						}
					};
				if let Some(set_id) = resolved_action_id
					.as_deref()
					.and_then(|action_id| self.gpu.as_ref().and_then(|gpu| gpu.runtime_action_wardrobe_set_id(action_id)))
				{
					self.start_wardrobe_transition(set_id, result);
					return;
				}
				let outcome = match self.gpu.as_mut() {
					Some(gpu) => gpu.activate_runtime_action(
						resolved_action_id.as_deref(),
						supervisor_command.as_deref(),
						menu_path.or(expression_menu_path).as_deref(),
						parameter_name.as_deref(),
						parameter_value,
					),
					None => Err("renderer is not initialized".to_string()),
				};
				if let Ok(activation) = &outcome {
					self.apply_runtime_activation_status(activation);
				}
				if outcome.is_ok() {
					self.request_redraw();
				}
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome.map(|_| ()));
				}
			}
			RendererControlEvent::ActivateProfileAnimatorAction { action_id, result } => {
				let outcome = self.activate_profile_animator_action(&action_id);
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetProp { id, on, result } => {
				// 着替えの途中は、どちらの衣装の小物か決まらない。
				let outcome = match self.gpu.as_mut() {
					_ if self.wardrobe_transition.is_some() => Err("wardrobe transition already running".to_string()),
					Some(gpu) => gpu.set_prop(&id, on),
					None => Err("renderer is not initialized".to_string()),
				};
				self.update_runtime_props();
				self.request_redraw();
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetDial { id, value, result } => {
				let outcome = match self.gpu.as_mut() {
					_ if self.wardrobe_transition.is_some() => Err("wardrobe transition already running".to_string()),
					Some(gpu) => gpu.set_dial(&id, value),
					None => Err("renderer is not initialized".to_string()),
				};
				if outcome.is_ok() {
					self.update_runtime_dial(&id, value);
				}
				self.request_redraw();
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetParameter { name, value, result } => {
				let outcome = match self.gpu.as_mut() {
					Some(gpu) => gpu.set_runtime_parameter(&name, value),
					None => Err("renderer is not initialized".to_string()),
				};
				if let Ok(activation) = &outcome {
					self.update_runtime_parameter(&name, value);
					if let Some(activation) = activation {
						self.apply_runtime_activation_status(activation);
					}
				}
				if outcome.is_ok() {
					self.request_redraw();
				}
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome.map(|_| ()));
				}
			}
			RendererControlEvent::SetPreview { request } => {
				self.preview_lease = Some(preview::PreviewLease::renew(self.preview_lease, request, Instant::now()));
			}
			RendererControlEvent::SetCameraShot { shot, result } => {
				self.clear_camera_transitions();
				let outcome = match self.gpu.as_mut() {
					Some(gpu) => gpu.frame_shot(shot),
					None => Err("renderer is not initialized".to_string()),
				};
				self.request_redraw();
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetTargetFps { target_fps, result } => {
				self.set_target_fps(target_fps);
				if let Ok(mut guard) = result.lock() {
					*guard = Some(Ok(()));
				}
			}
			RendererControlEvent::SetDynamicsEnabled {
				source_id,
				enabled,
				result,
			} => {
				let outcome = match self.gpu.as_mut() {
					Some(gpu) => gpu.set_runtime_dynamics_enabled(&source_id, enabled),
					None => Err("renderer is not initialized".to_string()),
				};
				if outcome.is_ok() {
					self.request_redraw();
				}
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetCurrentWardrobeDynamicsEnabled { enabled, result } => {
				let outcome = match self.gpu.as_mut() {
					Some(gpu) => gpu.set_current_wardrobe_runtime_dynamics_enabled(enabled),
					None => Err("renderer is not initialized".to_string()),
				};
				if outcome.is_ok() {
					self.request_redraw();
				}
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetAnimatorProfile { actions, bindings, result } => {
				let outcome = self.apply_animator_profile_runtime(actions, bindings);
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetInputBindings {
				wardrobe_bindings,
				animator_bindings,
				result,
			} => {
				let outcome = self.apply_input_bindings_runtime(wardrobe_bindings, animator_bindings);
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetWardrobeEffect { effect, sign, result } => {
				self.opts.wardrobe_effect = effect;
				self.opts.wardrobe_sign = sign;
				if let Ok(mut guard) = result.lock() {
					*guard = Some(Ok(()));
				}
			}
			RendererControlEvent::SetWardrobeTransition {
				billboard_anchor,
				billboard_y_offset_mm,
				result,
			} => {
				let outcome = self.apply_wardrobe_transition_runtime(billboard_anchor, billboard_y_offset_mm);
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SceneState { result } => {
				let state = if self.startup_failed.is_some() {
					SCENE_STATE_FAILED
				} else if self.startup_progress.is_some() || self.startup_pending_document {
					SCENE_STATE_STARTUP_PROGRESS
				} else {
					SCENE_STATE_AVATAR_SCENE
				};
				if let Ok(mut guard) = result.lock() {
					*guard = Some(state.to_string());
				}
			}
			RendererControlEvent::DumpSceneNodes { path, filter, result } => {
				let outcome = match self.gpu.as_ref() {
					Some(gpu) => gpu.dump_scene_nodes(&path, filter.as_deref()),
					None => Err("renderer is not initialized".to_string()),
				};
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::DumpRuntimeState { path, morphs_only, result } => {
				let outcome = match self.gpu.as_ref() {
					Some(gpu) => gpu.dump_runtime_state(&path, morphs_only),
					None => Err("renderer is not initialized".to_string()),
				};
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetExpressionOverride { name, weight } => {
				if let Some(gpu) = self.gpu.as_mut() {
					let name = gpu.own_face_name(name);
					let made = gpu.choose_made_face(Some(name.as_str()).filter(|_| weight > 0.5));
					if !made {
						gpu.set_expression_override(&name, weight);
					}
					self.set_chosen_face((weight > 0.5).then_some(name));
					self.request_redraw();
				}
			}
			RendererControlEvent::ClearExpressionOverrides => {
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.choose_made_face(None);
					gpu.clear_expression_overrides();
					self.set_chosen_face(None);
					self.request_redraw();
				}
			}
			RendererControlEvent::Activate => {
				if let Some(win) = self.window.as_ref() {
					win.set_minimized(false);
					win.set_visible(true);
					win.focus_window();
				}
			}
			RendererControlEvent::SetShowAxes { enabled } => {
				self.opts.show_axes = enabled;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_show_axes(enabled);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetShowBoneColliders { enabled } => {
				self.opts.show_bone_colliders = enabled;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_show_bone_colliders(enabled);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetCameraLock { locked } => {
				self.camera_locked = locked;
				self.opts.camera_locked = locked;
				if locked {
					self.look.cancel();
				}
			}
			RendererControlEvent::SetCameraFov { diagonal_deg } => {
				self.clear_camera_transitions();
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_camera_fov_diagonal_deg(diagonal_deg);
					self.request_redraw();
				}
			}
			RendererControlEvent::SetCameraState {
				target,
				longitude_deg,
				latitude_deg,
				radius,
				diagonal_fov_deg,
				transition,
			} => {
				let patch = CameraStatePatch {
					target,
					longitude_deg,
					latitude_deg,
					radius,
					diagonal_fov_deg,
				};
				if let Some(transition) = transition {
					self.enqueue_camera_transition(patch, transition);
				} else {
					self.clear_camera_transitions();
					if let Some(gpu) = self.gpu.as_mut() {
						apply_camera_state_patch(gpu, patch);
						self.request_redraw();
					}
				}
			}
			RendererControlEvent::CameraEffect { request } => {
				self.enqueue_camera_effect(request);
			}
			RendererControlEvent::SetLookAt { enabled, clamp_deg } => {
				let next = if enabled {
					Some(clamp_deg.unwrap_or(30.0).clamp(0.0, 90.0))
				} else {
					None
				};
				self.opts.eye_look_at_clamp_deg = next;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_eye_look_at_clamp_deg(next);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetWindowPosition { x, y } => {
				// 片方欠けても現在値を保ったまま反映できるよう、現在の outer 位置を読み出してから上書きする。
				if let Some(window) = self.window.as_ref() {
					let current = window.outer_position().ok();
					let new_x = x.or_else(|| current.map(|p| p.x));
					let new_y = y.or_else(|| current.map(|p| p.y));
					if let (Some(nx), Some(ny)) = (new_x, new_y) {
						window.set_outer_position(winit::dpi::PhysicalPosition::new(nx, ny));
						self.update_runtime_window_geometry();
					}
				}
			}
			RendererControlEvent::SetInputDevices { devices } => {
				self.opts.input_devices = devices;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_input_devices(devices);
				}
				self.request_redraw();
			}
			RendererControlEvent::TryInputDevices => {
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.devices.try_out();
				}
				self.request_redraw();
			}
			RendererControlEvent::ReloadArmPose { pose } => {
				if let Some(gpu) = self.gpu.as_mut() {
					if let Some(pose) = pose {
						gpu.set_arm_pose(pose);
					} else {
						gpu.reload_arm_pose(self.opts.manifest_path.as_deref());
					}
				}
				self.request_redraw();
			}
			RendererControlEvent::ReloadLipSync => {
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.reload_lip_sync(self.opts.manifest_path.as_deref());
				}
				self.request_redraw();
			}
			RendererControlEvent::SetHandSigns { enabled } => {
				self.opts.hand_signs = enabled;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_hand_signs(enabled);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetIdle { enabled } => {
				self.opts.idle = enabled;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_idle(enabled);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetMotionClips { clips } => {
				self.opts.motion_clips.clone_from(&clips);
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_motion_clips(clips);
				}
				self.request_redraw();
			}
			RendererControlEvent::PlayMotion { id, result } => {
				let outcome = self.play_motion(id.as_deref());
				if let Ok(mut guard) = result.lock() {
					*guard = Some(outcome);
				}
			}
			RendererControlEvent::SetApplyVmcRootTranslation { enabled } => {
				self.opts.apply_vmc_root_translation = enabled;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_apply_vmc_root_translation(enabled);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetPrimaryMotionSource { source } => {
				self.opts.primary_motion_source = source;
				if let Some(gpu) = self.gpu.as_ref() {
					gpu.set_primary_motion_source(source);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetMotionReceivers {
				vmc_address,
				unmotion_zenoh_enabled,
				unmotion_zenoh_key,
				unmotion_zenoh_connect,
				unmotion_zenoh_subscriptions,
			} => {
				self.opts.vmc_address = vmc_address;
				self.opts.unmotion_zenoh.enabled = unmotion_zenoh_enabled;
				self.opts.unmotion_zenoh.base_key_expr = if unmotion_zenoh_key.trim().is_empty() {
					"un-motion/frame".to_string()
				} else {
					unmotion_zenoh_key.trim().to_string()
				};
				self.opts.unmotion_zenoh.connect_address = unmotion_zenoh_connect
					.map(|address| address.trim().to_string())
					.filter(|address| !address.is_empty());
				self.opts.unmotion_zenoh.subscriptions = unmotion_zenoh_subscriptions;
				if let Some(gpu) = self.gpu.as_mut() {
					if let Err(e) =
						gpu.change_motion_receivers(self.opts.vmc_address, self.opts.unmotion_zenoh.clone(), self.opts.debug.vmc)
					{
						eprintln!("un-avatar-renderer: motion receiver reconfigure failed: {e}");
					}
				}
				self.request_redraw();
			}
			RendererControlEvent::SetDynamics {
				enabled,
				bone_colliders,
				physics_config,
			} => {
				self.opts.dynamics_enabled = enabled;
				self.opts.bone_colliders = bone_colliders;
				self.opts.dynamics_physics = physics_config.map(|physics| physics.normalized()).unwrap_or_default();
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.reconfigure_dynamics(enabled, bone_colliders, self.opts.dynamics_physics.clone());
				}
				// Simulator summaries must reflect the just-applied settings on
				// the next frame, including global disable and re-enable.
				self.runtime_status_frame_seq.set(0);
				self.request_redraw();
			}
			RendererControlEvent::SetAvatarOutline {
				policy,
				r#type,
				width,
				color,
				lighting_mix,
				roundness,
			} => {
				let next = avatar_outline_from_control(
					self.opts.mesh_diagnostics.avatar_outline,
					policy,
					r#type,
					width,
					color,
					lighting_mix,
					roundness,
				);
				self.opts.mesh_diagnostics.avatar_outline = next;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_avatar_outline(next);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetLighting {
				environment_enabled,
				environment_color,
				environment_intensity,
				directional_enabled,
				directional_color,
				directional_intensity,
				directional_azimuth_deg,
				directional_elevation_deg,
				directional_follow_camera_yaw,
				directional_follow_camera_pitch,
			} => {
				let next = lighting_from_control(
					self.opts.lighting,
					environment_enabled,
					environment_color,
					environment_intensity,
					directional_enabled,
					directional_color,
					directional_intensity,
					directional_azimuth_deg,
					directional_elevation_deg,
					directional_follow_camera_yaw,
					directional_follow_camera_pitch,
				);
				self.opts.lighting = next;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_lighting(next);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetEnvironmentColor {
				exposure,
				contrast,
				saturation,
				look,
				intensity,
				temperature,
				tint,
			} => {
				let next = environment_color_from_control(
					self.opts.environment_color,
					exposure,
					contrast,
					saturation,
					look,
					intensity,
					temperature,
					tint,
				);
				self.opts.environment_color = next;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_environment_color(next);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetBloom {
				enabled,
				strength,
				threshold,
				radius,
				quality,
			} => {
				let next = bloom_from_control(self.opts.bloom, enabled, strength, threshold, radius, quality);
				self.opts.bloom = next;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_bloom(next);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetSsao {
				enabled,
				strength,
				radius,
				bias,
				range,
			} => {
				let next = ssao_from_control(self.opts.ssao, enabled, strength, radius, bias, range);
				self.opts.ssao = next;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_ssao(next);
				}
				self.request_redraw();
			}
			RendererControlEvent::SetContactShadow {
				enabled,
				strength,
				radius,
				softness,
				height,
			} => {
				let next = contact_shadow_from_control(self.opts.contact_shadow, enabled, strength, radius, softness, height);
				self.opts.contact_shadow = next;
				if let Some(gpu) = self.gpu.as_mut() {
					gpu.set_contact_shadow(next);
				}
				self.request_redraw();
			}
			#[cfg(windows)]
			RendererControlEvent::TrayMenu { id } => {
				self.handle_renderer_tray_menu(event_loop, id);
			}
			#[cfg(windows)]
			RendererControlEvent::TrayIconActivate => {
				self.toggle_preview_window_from_tray();
			}
			RendererControlEvent::StartupProgress {
				phase,
				current,
				total,
				message,
			} => {
				if self.startup_pending_document {
					self.set_startup_progress(phase, current, total, message);
				}
			}
			RendererControlEvent::StartupReady { document, texture_summary } => {
				if let Err(e) = self.start_async_scene_build(document, texture_summary) {
					self.set_startup_failed(e.clone());
					eprintln!("un-avatar-renderer: {e}");
				}
			}
			RendererControlEvent::StartupSceneReady {
				prepared,
				options,
				fallback_texture_summary,
			} => {
				let startup_scene_ready_start = Instant::now();
				let Some(win) = self.window.as_ref().cloned() else {
					return;
				};
				let attach_start = Instant::now();
				let attach_result = self
					.gpu
					.as_mut()
					.ok_or_else(|| "GPU state is not initialized".to_string())
					.and_then(|gpu| gpu.attach_prepared_document(prepared, options));
				log_slow_renderer_step("startup scene attach", attach_start.elapsed());
				match attach_result {
					Ok(()) => {
						let outfit = self.first_outfit_model();
						if let Some(gpu) = self.gpu.as_mut() {
							gpu.wear_outfit_model(&outfit, &self.opts.outfit_models);
						}
						let runtime_actions_start = Instant::now();
						let startup_activations = match self.gpu.as_mut() {
							Some(gpu) => match gpu.evaluate_runtime_parameter_actions() {
								Ok(activations) => activations,
								Err(e) => {
									self.set_startup_failed(e.clone());
									eprintln!("un-avatar-renderer: runtime parameter action evaluation failed: {e}");
									return;
								}
							},
							None => Vec::new(),
						};
						log_slow_renderer_step("startup runtime action evaluation", runtime_actions_start.elapsed());
						let status_update_start = Instant::now();
						let actual_texture_summary = self
							.gpu
							.as_ref()
							.and_then(|gpu| gpu.texture_summary())
							.or(Some(fallback_texture_summary));
						self.startup_pending_document = false;
						self.clear_startup_progress();
						let step_start = Instant::now();
						self.update_runtime_texture_summary(actual_texture_summary);
						log_slow_renderer_step("startup status texture summary", step_start.elapsed());
						let step_start = Instant::now();
						let active_wardrobe_set = self.gpu.as_ref().and_then(|gpu| gpu.active_wardrobe_set());
						log_slow_renderer_step("startup collect active wardrobe set", step_start.elapsed());
						let step_start = Instant::now();
						self.update_runtime_wardrobe_set(active_wardrobe_set);
						self.update_runtime_props();
						log_slow_renderer_step("startup status wardrobe set", step_start.elapsed());
						let step_start = Instant::now();
						let active_asset_groups = self.gpu.as_ref().map(|gpu| gpu.active_asset_groups()).unwrap_or_default();
						log_slow_renderer_step("startup collect active asset groups", step_start.elapsed());
						let step_start = Instant::now();
						self.update_runtime_asset_groups(active_asset_groups);
						log_slow_renderer_step("startup status asset groups", step_start.elapsed());
						let step_start = Instant::now();
						let wardrobe_asset_upload = self.gpu.as_ref().map(|gpu| gpu.wardrobe_asset_upload_plan()).unwrap_or_default();
						log_slow_renderer_step("startup collect wardrobe asset upload", step_start.elapsed());
						let step_start = Instant::now();
						self.update_runtime_wardrobe_asset_upload(wardrobe_asset_upload);
						log_slow_renderer_step("startup status wardrobe asset upload", step_start.elapsed());
						let step_start = Instant::now();
						self.update_runtime_resolver_cache_key_deferred();
						log_slow_renderer_step("startup defer resolver cache key", step_start.elapsed());
						let step_start = Instant::now();
						let last_action_id = self.gpu.as_ref().and_then(|gpu| gpu.last_action_id());
						log_slow_renderer_step("startup collect last action", step_start.elapsed());
						let step_start = Instant::now();
						self.update_runtime_last_action(last_action_id);
						log_slow_renderer_step("startup status last action", step_start.elapsed());
						let step_start = Instant::now();
						let runtime_parameter_values = self.gpu.as_ref().map(|gpu| gpu.runtime_parameter_values()).unwrap_or_default();
						log_slow_renderer_step("startup collect runtime parameters", step_start.elapsed());
						let step_start = Instant::now();
						self.update_runtime_parameters(runtime_parameter_values);
						log_slow_renderer_step("startup status runtime parameters", step_start.elapsed());
						for activation in &startup_activations {
							let step_start = Instant::now();
							self.apply_runtime_activation_status(activation);
							log_slow_renderer_step("startup status runtime activation", step_start.elapsed());
						}
						let step_start = Instant::now();
						self.update_runtime_action_metadata();
						log_slow_renderer_step("startup status runtime action metadata", step_start.elapsed());
						#[cfg(windows)]
						{
							self.last_renderer_tray_refresh_at = None;
							self.refresh_renderer_tray();
						}
						let step_start = Instant::now();
						self.update_runtime_spout(self.opts.spout.enabled);
						log_slow_renderer_step("startup status spout", step_start.elapsed());
						log_slow_renderer_step("startup runtime status update", status_update_start.elapsed());
						let title_start = Instant::now();
						self.apply_configured_window_icon();
						win.set_title(&format!("{}{}", self.title_base, self.title_diagnostic_suffix()));
						self.request_redraw();
						log_slow_renderer_step("startup title/redraw request", title_start.elapsed());
						log_slow_renderer_step("startup scene ready handling total", startup_scene_ready_start.elapsed());
					}
					Err(e) => {
						self.set_startup_failed(e.clone());
						eprintln!("un-avatar-renderer: {e}");
					}
				}
			}
			RendererControlEvent::OutfitLoaded { turn, result } => self.outfit_model_loaded(turn, result),
			RendererControlEvent::StartupFailed { message } => {
				self.set_startup_failed(message.clone());
				eprintln!("un-avatar-renderer: {message}");
			}
		}
	}
}

fn borderless_resize_direction(position: PhysicalPosition<f64>, size: PhysicalSize<u32>) -> Option<ResizeDirection> {
	let edge = 12.0;
	let x = position.x;
	let y = position.y;
	let width = f64::from(size.width);
	let height = f64::from(size.height);
	let left = x <= edge;
	let right = x >= width - edge;
	let top = y <= edge;
	let bottom = y >= height - edge;
	match (left, right, top, bottom) {
		(true, _, true, _) => Some(ResizeDirection::NorthWest),
		(_, true, true, _) => Some(ResizeDirection::NorthEast),
		(true, _, _, true) => Some(ResizeDirection::SouthWest),
		(_, true, _, true) => Some(ResizeDirection::SouthEast),
		(true, _, _, _) => Some(ResizeDirection::West),
		(_, true, _, _) => Some(ResizeDirection::East),
		(_, _, true, _) => Some(ResizeDirection::North),
		(_, _, _, true) => Some(ResizeDirection::South),
		_ => None,
	}
}

fn apply_window_hittest(window: &Window, transparent: bool, input_passthrough: bool) {
	let _ = window.set_cursor_hittest(!(transparent && input_passthrough));
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CloseHotkey {
	key: String,
	control: bool,
	shift: bool,
	alt: bool,
	super_key: bool,
}

impl CloseHotkey {
	fn parse(text: &str) -> Result<Option<Self>, String> {
		let trimmed = text.trim();
		if trimmed.is_empty() || matches!(normalize_key_name(trimmed).as_str(), "none" | "disabled" | "off") {
			return Ok(None);
		}

		let mut key = None;
		let mut control = false;
		let mut shift = false;
		let mut alt = false;
		let mut super_key = false;
		for part in trimmed.split('+').map(str::trim).filter(|part| !part.is_empty()) {
			match normalize_key_name(part).as_str() {
				"ctrl" | "control" => control = true,
				"shift" => shift = true,
				"alt" | "option" => alt = true,
				"super" | "meta" | "cmd" | "command" | "win" | "windows" => super_key = true,
				candidate => {
					if key.replace(candidate.to_string()).is_some() {
						return Err("hotkey must contain a single non-modifier key".to_string());
					}
				}
			}
		}
		let key = key.ok_or_else(|| "hotkey must contain a non-modifier key".to_string())?;
		Ok(Some(Self {
			key,
			control,
			shift,
			alt,
			super_key,
		}))
	}

	fn matches(&self, key: &Key, modifiers: ModifiersState) -> bool {
		modifiers.control_key() == self.control
			&& modifiers.shift_key() == self.shift
			&& modifiers.alt_key() == self.alt
			&& modifiers.super_key() == self.super_key
			&& logical_key_name(key).as_deref() == Some(self.key.as_str())
	}
}

fn logical_key_name(key: &Key) -> Option<String> {
	match key {
		Key::Named(named) => Some(normalize_key_name(&format!("{named:?}"))),
		Key::Character(character) => Some(normalize_key_name(character.as_str())),
		Key::Dead(_) | Key::Unidentified(_) => None,
	}
}

fn normalize_key_name(name: &str) -> String {
	let normalized = name.trim().to_ascii_lowercase().replace(' ', "");
	match normalized.as_str() {
		"esc" => "escape".to_string(),
		"return" => "enter".to_string(),
		"spacebar" => "space".to_string(),
		"del" => "delete".to_string(),
		"left" => "arrowleft".to_string(),
		"right" => "arrowright".to_string(),
		"up" => "arrowup".to_string(),
		"down" => "arrowdown".to_string(),
		_ => normalized,
	}
}

struct WardrobeMidiRuntime {
	_connections: Vec<midir::MidiInputConnection<()>>,
}

impl WardrobeMidiRuntime {
	fn start(
		wardrobe_bindings: &[WardrobeBindingOptions],
		animator_bindings: &[AnimatorActionBindingOptions],
		proxy: EventLoopProxy<RendererControlEvent>,
	) -> Option<Self> {
		let bindings = midi_note_bindings(wardrobe_bindings, animator_bindings);
		if bindings.is_empty() {
			return None;
		}
		let discovery = match midir::MidiInput::new("un-avatar-renderer-midi-discovery") {
			Ok(input) => input,
			Err(error) => {
				eprintln!("un-avatar-renderer: MIDI input unavailable: {error}");
				return None;
			}
		};
		let ports = discovery.ports();
		if ports.is_empty() {
			eprintln!("un-avatar-renderer: no MIDI input ports available");
			return None;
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
		let mut connections = Vec::new();
		for (port_index, port_name) in port_names {
			let port_bindings = bindings
				.iter()
				.filter(|binding| midi_device_matches(binding.device.as_deref(), &port_name))
				.cloned()
				.collect::<Vec<_>>();
			if port_bindings.is_empty() {
				continue;
			}
			let proxy = proxy.clone();
			let port_name_for_callback = port_name.clone();
			let mut input = match midir::MidiInput::new(&format!("un-avatar-renderer-midi-{port_index}")) {
				Ok(input) => input,
				Err(error) => {
					eprintln!("un-avatar-renderer: create MIDI input for `{port_name}` failed: {error}");
					continue;
				}
			};
			input.ignore(midir::Ignore::None);
			let ports = input.ports();
			let Some(port) = ports.get(port_index).cloned() else {
				eprintln!("un-avatar-renderer: MIDI input `{port_name}` disappeared before connect");
				continue;
			};
			match input.connect(
				&port,
				&format!("un-avatar-renderer-{port_name}"),
				move |_timestamp, message, _| {
					if let Some(note_event) = parse_midi_note_event(message) {
						if !note_event.down {
							return;
						}
						for binding in &port_bindings {
							if binding.channel == note_event.channel && binding.note == note_event.note {
								let result = Arc::new(Mutex::new(None));
								match &binding.action {
									InputBindingAction::WardrobeSet(set_id) => {
										let _ = proxy.send_event(RendererControlEvent::SetWardrobe {
											set_id: set_id.clone(),
											result,
										});
									}
									InputBindingAction::AnimatorAction(action_id) => {
										let _ = proxy.send_event(RendererControlEvent::ActivateProfileAnimatorAction {
											action_id: action_id.clone(),
											result,
										});
									}
								}
							}
						}
					}
				},
				(),
			) {
				Ok(connection) => {
					eprintln!("un-avatar-renderer: listening for MIDI bindings on `{port_name_for_callback}`");
					connections.push(connection);
				}
				Err(error) => eprintln!("un-avatar-renderer: connect MIDI input `{port_name}` failed: {error}"),
			}
		}
		if connections.is_empty() {
			return None;
		}
		Some(Self { _connections: connections })
	}
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct WardrobeMidiNoteBinding {
	action: InputBindingAction,
	device: Option<String>,
	channel: u8,
	note: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum InputBindingAction {
	WardrobeSet(String),
	AnimatorAction(String),
}

fn midi_note_bindings(
	wardrobe_bindings: &[WardrobeBindingOptions],
	animator_bindings: &[AnimatorActionBindingOptions],
) -> Vec<WardrobeMidiNoteBinding> {
	let wardrobe = wardrobe_bindings
		.iter()
		.filter(|binding| binding.kind == WardrobeBindingKind::MidiNote)
		.filter_map(|binding| {
			let channel = binding.channel?;
			let note = binding.note?;
			if !(1..=16).contains(&channel) || note > 127 {
				return None;
			}
			Some(WardrobeMidiNoteBinding {
				action: InputBindingAction::WardrobeSet(binding.set_id.trim().to_string()),
				device: binding
					.device
					.as_ref()
					.map(|device| device.trim().to_string())
					.filter(|device| !device.is_empty()),
				channel,
				note,
			})
		});
	let animator = animator_bindings
		.iter()
		.filter(|binding| binding.kind == WardrobeBindingKind::MidiNote)
		.filter_map(|binding| {
			let action_id = binding.action_id.trim();
			let channel = binding.channel?;
			let note = binding.note?;
			if action_id.is_empty() || !(1..=16).contains(&channel) || note > 127 {
				return None;
			}
			Some(WardrobeMidiNoteBinding {
				action: InputBindingAction::AnimatorAction(action_id.to_string()),
				device: binding
					.device
					.as_ref()
					.map(|device| device.trim().to_string())
					.filter(|device| !device.is_empty()),
				channel,
				note,
			})
		});
	wardrobe.chain(animator).collect()
}

fn midi_device_matches(expected: Option<&str>, port_name: &str) -> bool {
	let Some(expected) = expected.map(str::trim).filter(|expected| !expected.is_empty()) else {
		return true;
	};
	port_name.to_ascii_lowercase().contains(&expected.to_ascii_lowercase())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct MidiNoteEvent {
	channel: u8,
	note: u8,
	down: bool,
}

fn parse_midi_note_event(message: &[u8]) -> Option<MidiNoteEvent> {
	if message.len() < 3 {
		return None;
	}
	let status = message[0];
	let command = status & 0xF0;
	let channel = (status & 0x0F) + 1;
	let note = message[1];
	if note > 127 {
		return None;
	}
	match command {
		0x90 => Some(MidiNoteEvent {
			channel,
			note,
			down: message[2] > 0,
		}),
		0x80 => Some(MidiNoteEvent {
			channel,
			note,
			down: false,
		}),
		_ => None,
	}
}

#[cfg(windows)]
struct WardrobeHotkeyRuntime {
	thread_id: u32,
	/// ほかのアバターやアプリが先に使っていて、登録できなかったキー。
	taken: Vec<String>,
	handle: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl WardrobeHotkeyRuntime {
	fn start(
		wardrobe_bindings: &[WardrobeBindingOptions],
		animator_bindings: &[AnimatorActionBindingOptions],
		proxy: EventLoopProxy<RendererControlEvent>,
	) -> Option<Self> {
		let registrations = global_hotkey_registrations(wardrobe_bindings, animator_bindings);
		if registrations.is_empty() {
			return None;
		}
		let (ready_tx, ready_rx) = std::sync::mpsc::channel();
		let handle = thread::spawn(move || wardrobe_hotkey_thread(registrations, proxy, ready_tx));
		match ready_rx.recv_timeout(Duration::from_secs(2)) {
			Ok((thread_id, taken)) if thread_id != 0 => Some(Self {
				thread_id,
				taken,
				handle: Some(handle),
			}),
			_ => {
				eprintln!("un-avatar-renderer: global hotkey thread did not start");
				None
			}
		}
	}
}

#[cfg(windows)]
impl Drop for WardrobeHotkeyRuntime {
	fn drop(&mut self) {
		if self.thread_id != 0 {
			unsafe {
				let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
					self.thread_id,
					windows::Win32::UI::WindowsAndMessaging::WM_QUIT,
					windows::Win32::Foundation::WPARAM(0),
					windows::Win32::Foundation::LPARAM(0),
				);
			}
		}
		if let Some(handle) = self.handle.take() {
			let _ = handle.join();
		}
	}
}

#[cfg(windows)]
#[derive(Clone, Debug, Eq, PartialEq)]
struct WardrobeHotkeyRegistration {
	id: i32,
	action: InputBindingAction,
	shortcut: String,
	modifiers: windows::Win32::UI::Input::KeyboardAndMouse::HOT_KEY_MODIFIERS,
	virtual_key: u32,
}

#[cfg(windows)]
fn global_hotkey_registrations(
	wardrobe_bindings: &[WardrobeBindingOptions],
	animator_bindings: &[AnimatorActionBindingOptions],
) -> Vec<WardrobeHotkeyRegistration> {
	let mut out = Vec::new();
	for binding in wardrobe_bindings {
		push_global_hotkey_registration(
			&mut out,
			InputBindingAction::WardrobeSet(binding.set_id.trim().to_string()),
			binding.kind.clone(),
			binding.binding.trim(),
		);
	}
	for binding in animator_bindings {
		push_global_hotkey_registration(
			&mut out,
			InputBindingAction::AnimatorAction(binding.action_id.trim().to_string()),
			binding.kind.clone(),
			binding.binding.trim(),
		);
	}
	out
}

#[cfg(windows)]
fn push_global_hotkey_registration(
	out: &mut Vec<WardrobeHotkeyRegistration>,
	action: InputBindingAction,
	kind: WardrobeBindingKind,
	binding_text: &str,
) {
	if kind != WardrobeBindingKind::Keyboard || binding_text.is_empty() {
		return;
	}
	if matches!(&action, InputBindingAction::AnimatorAction(id) if id.trim().is_empty()) {
		return;
	}
	match parse_windows_hotkey(binding_text) {
		Ok((modifiers, virtual_key)) => {
			if out
				.iter()
				.any(|existing: &WardrobeHotkeyRegistration| existing.modifiers.0 == modifiers.0 && existing.virtual_key == virtual_key)
			{
				eprintln!("un-avatar-renderer: duplicate global hotkey ignored: {binding_text}");
				return;
			}
			out.push(WardrobeHotkeyRegistration {
				id: 0x554E_5700_i32.saturating_add(out.len() as i32),
				action,
				shortcut: binding_text.to_string(),
				modifiers,
				virtual_key,
			});
		}
		Err(error) => eprintln!("un-avatar-renderer: invalid global hotkey `{binding_text}`: {error}"),
	}
}

#[cfg(windows)]
fn parse_windows_hotkey(text: &str) -> Result<(windows::Win32::UI::Input::KeyboardAndMouse::HOT_KEY_MODIFIERS, u32), String> {
	use windows::Win32::UI::Input::KeyboardAndMouse::*;
	let mut modifiers = MOD_NOREPEAT.0;
	let mut key = None;
	for part in text.split('+').map(str::trim).filter(|part| !part.is_empty()) {
		match normalize_key_name(part).as_str() {
			"ctrl" | "control" => modifiers |= MOD_CONTROL.0,
			"shift" => modifiers |= MOD_SHIFT.0,
			"alt" | "option" => modifiers |= MOD_ALT.0,
			"super" | "meta" | "cmd" | "command" | "win" | "windows" => modifiers |= MOD_WIN.0,
			candidate => {
				let vk = match candidate {
					"a" => VK_A.0,
					"b" => VK_B.0,
					"c" => VK_C.0,
					"d" => VK_D.0,
					"e" => VK_E.0,
					"f" => VK_F.0,
					"g" => VK_G.0,
					"h" => VK_H.0,
					"i" => VK_I.0,
					"j" => VK_J.0,
					"k" => VK_K.0,
					"l" => VK_L.0,
					"m" => VK_M.0,
					"n" => VK_N.0,
					"o" => VK_O.0,
					"p" => VK_P.0,
					"q" => VK_Q.0,
					"r" => VK_R.0,
					"s" => VK_S.0,
					"t" => VK_T.0,
					"u" => VK_U.0,
					"v" => VK_V.0,
					"w" => VK_W.0,
					"x" => VK_X.0,
					"y" => VK_Y.0,
					"z" => VK_Z.0,
					"0" => VK_0.0,
					"1" => VK_1.0,
					"2" => VK_2.0,
					"3" => VK_3.0,
					"4" => VK_4.0,
					"5" => VK_5.0,
					"6" => VK_6.0,
					"7" => VK_7.0,
					"8" => VK_8.0,
					"9" => VK_9.0,
					"f1" => VK_F1.0,
					"f2" => VK_F2.0,
					"f3" => VK_F3.0,
					"f4" => VK_F4.0,
					"f5" => VK_F5.0,
					"f6" => VK_F6.0,
					"f7" => VK_F7.0,
					"f8" => VK_F8.0,
					"f9" => VK_F9.0,
					"f10" => VK_F10.0,
					"f11" => VK_F11.0,
					"f12" => VK_F12.0,
					"f13" => VK_F13.0,
					"f14" => VK_F14.0,
					"f15" => VK_F15.0,
					"f16" => VK_F16.0,
					"f17" => VK_F17.0,
					"f18" => VK_F18.0,
					"f19" => VK_F19.0,
					"f20" => VK_F20.0,
					"f21" => VK_F21.0,
					"f22" => VK_F22.0,
					"f23" => VK_F23.0,
					"f24" => VK_F24.0,
					"escape" => VK_ESCAPE.0,
					"enter" => VK_RETURN.0,
					"space" => VK_SPACE.0,
					"tab" => VK_TAB.0,
					"delete" => VK_DELETE.0,
					"insert" => VK_INSERT.0,
					"home" => VK_HOME.0,
					"end" => VK_END.0,
					"pageup" => VK_PRIOR.0,
					"pagedown" => VK_NEXT.0,
					"arrowleft" => VK_LEFT.0,
					"arrowright" => VK_RIGHT.0,
					"arrowup" => VK_UP.0,
					"arrowdown" => VK_DOWN.0,
					_ => return Err("unsupported key".to_string()),
				};
				if key.replace(vk).is_some() {
					return Err("hotkey must contain a single non-modifier key".to_string());
				}
			}
		}
	}
	let key = key.ok_or_else(|| "hotkey must contain a non-modifier key".to_string())?;
	Ok((HOT_KEY_MODIFIERS(modifiers), u32::from(key)))
}

#[cfg(windows)]
fn wardrobe_hotkey_thread(
	registrations: Vec<WardrobeHotkeyRegistration>,
	proxy: EventLoopProxy<RendererControlEvent>,
	ready_tx: std::sync::mpsc::Sender<(u32, Vec<String>)>,
) {
	use windows::Win32::{
		System::Threading::GetCurrentThreadId,
		UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey},
		UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, TranslateMessage, WM_HOTKEY},
	};
	unsafe {
		let thread_id = GetCurrentThreadId();
		let mut message = MSG::default();
		let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
		let mut active = Vec::new();
		let mut taken = Vec::new();
		for registration in registrations {
			match RegisterHotKey(None, registration.id, registration.modifiers, registration.virtual_key) {
				Ok(()) => {
					eprintln!("un-avatar-renderer: registered global hotkey `{}`", registration.shortcut);
					active.push(registration);
				}
				Err(error) => {
					eprintln!(
						"un-avatar-renderer: register global hotkey `{}` failed: {error}",
						registration.shortcut
					);
					taken.push(registration.shortcut);
				}
			}
		}
		let _ = ready_tx.send((thread_id, taken));
		if active.is_empty() {
			return;
		}
		while GetMessageW(&mut message, None, 0, 0).into() {
			if message.message == WM_HOTKEY {
				let id = message.wParam.0 as i32;
				if let Some(registration) = active.iter().find(|registration| registration.id == id) {
					let result = Arc::new(Mutex::new(None));
					match &registration.action {
						InputBindingAction::WardrobeSet(set_id) => {
							let _ = proxy.send_event(RendererControlEvent::SetWardrobe {
								set_id: set_id.clone(),
								result,
							});
						}
						InputBindingAction::AnimatorAction(action_id) => {
							let _ = proxy.send_event(RendererControlEvent::ActivateProfileAnimatorAction {
								action_id: action_id.clone(),
								result,
							});
						}
					}
				}
			} else {
				let _ = TranslateMessage(&message);
				DispatchMessageW(&message);
			}
		}
		for registration in active {
			let _ = UnregisterHotKey(None, registration.id);
		}
	}
}

fn is_false(value: &bool) -> bool {
	!*value
}

fn runtime_dynamics_warnings(status: &RendererRuntimeSnapshot) -> Vec<String> {
	let mut warnings = Vec::new();
	if status.dynamics_group_count > 0 && status.dynamics_enabled_group_count == 0 {
		let samples = runtime_dynamics_group_samples(status);
		warnings.push(format!(
			"dynamics groups are present but none are currently enabled; groups={} source_enabled_groups={} runtime_enabled_overrides={}{}",
			status.dynamics_group_count,
			status.dynamics_source_enabled_group_count,
			status.dynamics_enabled_override_count,
			format_runtime_warning_samples(&samples)
		));
	}
	if status.dynamics_stretch_limit_group_count > 0 {
		let samples = runtime_dynamics_stretch_limit_samples(status);
		warnings.push(format!(
			"dynamics stretch limits are supported as simulation stretch; safe targets also use translation writeback while targetless groups keep node translations unchanged; runtime_stretch_limit_groups={} writeback_target_groups={}{}",
			status.dynamics_stretch_limit_group_count,
			status.dynamics_stretch_translation_writeback_target_group_count,
			format_runtime_warning_samples(&samples)
		));
	}
	let unsupported_writeback_groups = runtime_dynamics_unsupported_writeback_group_count(status);
	if unsupported_writeback_groups > 0 {
		let samples = runtime_dynamics_unsupported_writeback_samples(status);
		let unsupported_candidate_count = runtime_dynamics_unsupported_writeback_candidate_count(status);
		let unsupported_target_count = runtime_dynamics_unsupported_writeback_target_count(status);
		warnings.push(format!(
			"dynamics rotation_translation writeback has no safe translation target in the current solver; groups={} candidate_joints={} target_joints={}{}",
			unsupported_writeback_groups,
			unsupported_candidate_count,
			unsupported_target_count,
			format_runtime_warning_samples(&samples)
		));
	}
	let metadata_only_interaction_hook_count = status.dynamics_interaction_hooks.iter().filter(|hook| hook.metadata_only).count();
	if metadata_only_interaction_hook_count > 0 {
		let samples = runtime_dynamics_interaction_hook_samples(status);
		warnings.push(format!(
			"dynamics grabbing/posing interaction hooks without parameters are metadata-only in the current solver; hooks={}{}",
			metadata_only_interaction_hook_count,
			format_runtime_warning_samples(&samples)
		));
	}
	if status.dynamics_vrc_constraint_ref_count > 0 {
		let samples = runtime_dynamics_constraint_ref_samples(status);
		warnings.push(format!(
			"dynamics VRC constraint refs are metadata/reset refs only in the current solver; vrc_constraint_refs={}{}",
			status.dynamics_vrc_constraint_ref_count,
			format_runtime_warning_samples(&samples)
		));
	}
	if status.dynamics_contact_probe_would_emit_count > 0 && !status.contact_parameter_emission_enabled {
		let samples = runtime_dynamics_contact_probe_samples(status);
		warnings.push(format!(
			"dynamics contact probes would emit {} parameter value(s), but contact parameter emission is disabled{}",
			status.dynamics_contact_probe_would_emit_count,
			format_runtime_warning_samples(&samples)
		));
	}
	let invalid_match_regexes = runtime_dynamics_invalid_match_regex_samples(status);
	if !invalid_match_regexes.is_empty() {
		warnings.push(format!(
			"dynamics match override contains invalid regular expression(s){}",
			format_runtime_warning_samples(&invalid_match_regexes)
		));
	}
	warnings
}

fn runtime_dynamics_group_samples(status: &RendererRuntimeSnapshot) -> Vec<String> {
	status
		.dynamics_groups
		.iter()
		.take(4)
		.map(runtime_dynamics_group_sample_label)
		.collect()
}

fn runtime_dynamics_invalid_match_regex_samples(status: &RendererRuntimeSnapshot) -> Vec<String> {
	let mut samples = Vec::new();
	for group in &status.dynamics_response_groups {
		for message in &group.invalid_match_regexes {
			if !message.is_empty() && !samples.contains(message) {
				samples.push(message.clone());
				if samples.len() >= 4 {
					return samples;
				}
			}
		}
	}
	samples
}

fn runtime_dynamics_stretch_limit_samples(status: &RendererRuntimeSnapshot) -> Vec<String> {
	status
		.dynamics_groups
		.iter()
		.filter(|group| runtime_dynamics_group_has_length_limit(group))
		.take(4)
		.map(runtime_dynamics_group_sample_label)
		.collect()
}

fn runtime_dynamics_group_has_length_limit(group: &crate::gpu::RuntimeDynamicsGroupStatus) -> bool {
	let stretch_motion = group
		.stretch_motion
		.filter(|value| value.is_finite())
		.unwrap_or(1.0)
		.clamp(0.0, 1.0);
	let has_length_range = group
		.max_stretch
		.is_some_and(|max_stretch| max_stretch.is_finite() && max_stretch > 0.0)
		|| group
			.max_squish
			.is_some_and(|max_squish| max_squish.is_finite() && max_squish > 0.0)
		|| group.max_stretch_sample_has_positive
		|| group.max_squish_sample_has_positive;
	let has_motion = stretch_motion > 0.0 || group.stretch_motion_sample_has_positive;
	has_motion && has_length_range
}

fn runtime_dynamics_rotation_translation_writeback_group_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation)
		.count()
}

fn runtime_dynamics_unsupported_writeback_group_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| {
			group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation
				&& group.translation_writeback_target_count == 0
		})
		.count()
}

fn runtime_dynamics_unsupported_writeback_samples(status: &RendererRuntimeSnapshot) -> Vec<String> {
	status
		.dynamics_groups
		.iter()
		.filter(|group| {
			group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation
				&& group.translation_writeback_target_count == 0
		})
		.take(4)
		.map(runtime_dynamics_group_sample_label)
		.collect()
}

fn runtime_dynamics_rotation_translation_writeback_candidate_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation)
		.map(|group| group.translation_writeback_candidate_count)
		.sum()
}

fn runtime_dynamics_rotation_translation_writeback_target_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation)
		.map(|group| group.translation_writeback_target_count)
		.sum()
}

fn runtime_dynamics_unsupported_writeback_candidate_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| {
			group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation
				&& group.translation_writeback_target_count == 0
		})
		.map(|group| group.translation_writeback_candidate_count)
		.sum()
}

fn runtime_dynamics_unsupported_writeback_target_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| {
			group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation
				&& group.translation_writeback_target_count == 0
		})
		.map(|group| group.translation_writeback_target_count)
		.sum()
}

fn runtime_dynamics_stretch_translation_writeback_group_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| {
			runtime_dynamics_group_has_length_limit(group)
				&& group.writeback_mode == un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation
				&& group.translation_writeback_candidate_count > 0
		})
		.count()
}

fn runtime_dynamics_stretch_translation_writeback_target_group_count(status: &RendererRuntimeSnapshot) -> usize {
	status
		.dynamics_groups
		.iter()
		.filter(|group| runtime_dynamics_group_has_length_limit(group) && group.translation_writeback_target_count > 0)
		.count()
}

fn runtime_dynamics_group_sample_label(group: &crate::gpu::RuntimeDynamicsGroupStatus) -> String {
	let id = if group.source_id.is_empty() {
		format!("group[{}]", group.index)
	} else {
		group.source_id.clone()
	};
	match &group.root_path {
		Some(root_path) => format!("{id}@{root_path}"),
		None => id,
	}
}

fn runtime_dynamics_interaction_hook_samples(status: &RendererRuntimeSnapshot) -> Vec<String> {
	status
		.dynamics_interaction_hooks
		.iter()
		.filter(|hook| hook.metadata_only)
		.take(4)
		.map(|hook| {
			let id = if hook.source_id.is_empty() {
				format!("group[{}]", hook.group_index)
			} else {
				hook.source_id.clone()
			};
			match &hook.root_path {
				Some(root_path) => format!("{id}@{root_path}"),
				None => id,
			}
		})
		.collect()
}

fn runtime_dynamics_constraint_ref_samples(status: &RendererRuntimeSnapshot) -> Vec<String> {
	status
		.dynamics_constraint_refs
		.iter()
		.take(4)
		.map(|constraint_ref| {
			let id = if constraint_ref.source_id.is_empty() {
				format!("constraint_ref[{}]", constraint_ref.index)
			} else {
				constraint_ref.source_id.clone()
			};
			match &constraint_ref.target_path {
				Some(target_path) => format!("{id}@{target_path}"),
				None => id,
			}
		})
		.collect()
}

fn runtime_dynamics_contact_probe_samples(status: &RendererRuntimeSnapshot) -> Vec<String> {
	status
		.contact_probes
		.iter()
		.filter(|probe| probe.would_emit)
		.take(4)
		.map(|probe| {
			let receiver = if probe.receiver_source_id.is_empty() {
				format!("receiver[{}]", probe.receiver_index)
			} else {
				probe.receiver_source_id.clone()
			};
			let sender = if probe.sender_source_id.is_empty() {
				format!("sender[{}]", probe.sender_index)
			} else {
				probe.sender_source_id.clone()
			};
			let target = match &probe.receiver_node_path {
				Some(receiver_path) => format!("{receiver}@{receiver_path}"),
				None => receiver,
			};
			format!("{target}<={sender}:{}", probe.parameter)
		})
		.collect()
}

fn format_runtime_warning_samples(samples: &[String]) -> String {
	if samples.is_empty() {
		String::new()
	} else {
		format!(" samples=[{}]", samples.join(", "))
	}
}

#[derive(Clone, Serialize)]
struct RuntimeCountEntry {
	key: String,
	count: u32,
}

fn runtime_count_entries(counts: &BTreeMap<String, u32>, limit: usize) -> Vec<RuntimeCountEntry> {
	let mut entries = counts
		.iter()
		.map(|(key, count)| RuntimeCountEntry {
			key: key.clone(),
			count: *count,
		})
		.collect::<Vec<_>>();
	entries.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.key.cmp(&b.key)));
	entries.truncate(limit);
	entries
}

fn runtime_sample_strings(samples: &[String], limit: usize) -> Vec<String> {
	let mut out = Vec::new();
	for sample in samples {
		if out.len() >= limit {
			break;
		}
		if !out.iter().any(|item| item == sample) {
			out.push(sample.clone());
		}
	}
	out
}

fn runtime_top_count_entry(counts: &BTreeMap<String, u32>) -> Option<RuntimeCountEntry> {
	counts
		.iter()
		.max_by(|(left_key, left_count), (right_key, right_count)| left_count.cmp(right_count).then_with(|| right_key.cmp(left_key)))
		.map(|(key, count)| RuntimeCountEntry {
			key: key.clone(),
			count: *count,
		})
}

fn spawn_runtime_memory_refresh(status: Arc<Mutex<RendererRuntimeSnapshot>>, pending: Arc<AtomicBool>) {
	if pending.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
		return;
	}
	let pending_for_worker = Arc::clone(&pending);
	let spawn_result = thread::Builder::new().name("un-avatar-memory-stats".to_string()).spawn(move || {
		let ram_mb = memory_stats::memory_stats().map(|snapshot| snapshot.physical_mem as u64 / 1_048_576);
		if let Ok(mut status) = status.try_lock() {
			status.ram_mb = ram_mb;
		}
		pending_for_worker.store(false, Ordering::Release);
	});
	if spawn_result.is_err() {
		pending.store(false, Ordering::Release);
	}
}

#[derive(Clone, Serialize)]
struct RendererRuntimeSnapshot {
	connected: bool,
	#[serde(default)]
	pid: u32,
	protocol: String,
	control_capabilities: Vec<String>,
	#[serde(default)]
	scene_state: String,
	uptime_secs: u64,
	fps: Option<f32>,
	target_fps: f32,
	frame_target_ms: f32,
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
	frame_draw_doc_lock_ms: Option<f32>,
	frame_draw_expression_select_ms: Option<f32>,
	frame_draw_update_total_ms: Option<f32>,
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
	/// 現在のウィンドウ outer 位置（px）。プロファイルへの保存・復元用。
	#[serde(default)]
	window_position: Option<[i32; 2]>,
	/// 現在のウィンドウ inner サイズ（px）。プロファイルへの保存・復元用。
	#[serde(default)]
	window_inner_size: Option<[u32; 2]>,
	aa: AaMode,
	texture_resolution_limit: TextureResolutionLimit,
	texture_compression: TextureCompressionMode,
	mipmap_filter: TextureMipmapFilter,
	texture_compression_advanced: TextureCompressionAdvancedOptions,
	processed_texture_cache: bool,
	texture_summary: Option<mesh_pass::TextureUploadSummary>,
	#[serde(default)]
	active_wardrobe_set: Option<String>,
	#[serde(skip_deserializing)]
	props: un_avatar_io_gltf::UnavatarProps,
	#[serde(default)]
	prop_choices: BTreeMap<String, BTreeMap<String, f32>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	chosen_face: Option<String>,
	#[serde(default)]
	base_wardrobe_set: Option<String>,
	/// 衣装のファイルを読めずに、着替えをやめた回数。
	#[serde(default)]
	outfit_failures: u32,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	active_asset_groups: Vec<String>,
	#[serde(default, skip_serializing_if = "wardrobe_asset_upload_plan_is_default")]
	wardrobe_asset_upload: WardrobeAssetUploadPlan,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	resolver_cache_key: Option<un_avatar_core::UnaRuntimeResolverCacheKey>,
	#[serde(default)]
	last_action_id: Option<String>,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	runtime_parameter_values: BTreeMap<String, f32>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_parameter_definitions: Vec<un_avatar_core::UnaRuntimeParameterDefinition>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_parameter_conflicts: Vec<un_avatar_core::UnaRuntimeParameterConflict>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	wardrobe_actions: Vec<gpu::RuntimeWardrobeActionStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_actions: Vec<gpu::RuntimeActionStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	active_profile_animator_actions: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_target_write_collisions: Vec<un_avatar_core::UnaEvaluationTargetWriteCollision>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_readiness: Vec<un_avatar_core::UnaEvaluationRestoreReadiness>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_baseline_candidates: Vec<un_avatar_core::UnaEvaluationRestoreBaselineCandidate>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_baseline_capture_plan: Vec<un_avatar_core::UnaEvaluationRestoreBaselineEntry>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	runtime_action_restore_apply_plan: Vec<un_avatar_core::UnaEvaluationRestoreApplyEntry>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	menu_action_candidates: Vec<gpu::RuntimeMenuActionCandidateStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	menu_wardrobe_candidates: Vec<gpu::RuntimeMenuWardrobeCandidateStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	contact_parameter_declarations: Vec<gpu::RuntimeContactParameterDeclarationStatus>,
	#[serde(default, skip_serializing_if = "is_false")]
	contact_parameter_emission_enabled: bool,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	contact_parameter_emissions: Vec<gpu::RuntimeContactParameterEmissionStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	contact_probes: Vec<gpu::RuntimeContactProbeStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_groups: Vec<gpu::RuntimeDynamicsGroupStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_response_categories: Vec<un_avatar_skeleton::DynamicsResponseCategorySummary>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_response_groups: Vec<un_avatar_skeleton::DynamicsResponseGroupSummary>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_interaction_hooks: Vec<gpu::RuntimeDynamicsInteractionHookStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_colliders: Vec<gpu::RuntimeDynamicsColliderStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_constraint_refs: Vec<gpu::RuntimeDynamicsConstraintRefStatus>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_warnings: Vec<String>,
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
	/// 作者が手の合図のために仕上げた顔。
	#[serde(default)]
	made_faces: Vec<String>,
	/// 再生しているポーズや動き。
	playing_motion: Option<String>,
	/// 読めなかった動きのファイル。
	failed_motions: Vec<String>,
	#[serde(default)]
	look_at_enabled: bool,
	#[serde(default)]
	look_at_clamp_deg: Option<f32>,
	/// VMC `Root.translation` を scene root へ加算しているか（既定 false）。
	/// Waidayo 系のキャリブレーション都合で意図せず非ゼロな translation を送られる場合に、
	/// アバターが前後にズレないよう default OFF。フルボディトラッカー利用時は ON に切替。
	#[serde(default)]
	apply_vmc_root_translation: bool,
	/// UNMotion/Zenoh の receiver が動いているか。OFF (manifest `[motion.unmotion_zenoh] enabled = false`) なら false。
	#[serde(default)]
	unmotion_zenoh_enabled: bool,
	/// `ZenohTopicStrategy::base_key_expr` 現在値。Supervisor が UI に表示するため。
	#[serde(default)]
	unmotion_zenoh_key: String,
	#[serde(default)]
	unmotion_zenoh_received_frames: u64,
	/// 実際に届いた動きの数。
	#[serde(default)]
	motion_arrived_frames: u64,
	#[serde(default)]
	motion_applied_frames: u64,
	/// 現在の profile と可視 material set が external AudioLink texture を必要としているか。
	#[serde(default)]
	audio_link_texture_needed: bool,
	lip_sync_status: Option<String>,
	hand_signs: gpu::hand_signs::Status,
	/// 両手の合図を見分ける U.N. Motion から届いているか。
	motion_signs_arriving: bool,
	#[serde(default)]
	devices_paused: Option<bool>,
	#[serde(default)]
	tray_failures: u64,
	/// 部位ごとの、動きの届き先。
	motion_sources: Vec<gpu::motion_sources::Source>,
	/// ほかに取られていて、効いていないキー。
	hotkeys_taken: Vec<String>,
	#[serde(default)]
	runtime_requires_audio_link_texture: bool,
	#[serde(default)]
	runtime_requires_screen_refraction: bool,
	#[serde(default)]
	runtime_requires_fur: bool,
	/// 旧 status 互換の primary motion source。
	#[serde(default)]
	primary_motion_source: crate::options::PrimaryMotionSource,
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
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_collision_projection_source_ids: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_collision_projection_collider_paths: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	dynamics_collision_projection_collider_path_counts: Vec<RuntimeCountEntry>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	dynamics_collision_projection_top_collider_path: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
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
	scene_node_constraint_count: u32,
	#[serde(default)]
	scene_parent_constraint_count: u32,
	#[serde(default)]
	scene_parent_constraint_source_count: u32,
	#[serde(default)]
	scene_parent_constraint_multi_source_count: u32,
	#[serde(default)]
	camera_locked: bool,
	#[serde(default)]
	window_focused: bool,
	#[serde(default)]
	window_activation_seq: u64,
	#[serde(default)]
	minimized: bool,
	#[serde(default)]
	camera: Option<crate::gpu::CameraStateSnapshot>,
	/// 現在の背景クリアカラー（`opts.clear_color`）。Supervisor で `Alpha 0` / `Dark` ボタンの active 表示と
	/// Transparent ショートカットの状態判定に使う。
	#[serde(default)]
	clear_color: [f64; 4],
	/// renderer 起動時に `--transparent` で立ち上がった（≒ winit が透明ウィンドウ属性を持っている）か。
	/// Windows + winit ではランタイム切替が効かないため、ボタンの active 表示と「透けない原因」の説明に使う。
	#[serde(default)]
	transparent_window: bool,
	/// 現在 click-through (input passthrough) が有効か。
	#[serde(default)]
	input_passthrough: bool,
	/// 現在 always-on-top が有効か。
	#[serde(default)]
	always_on_top: bool,
	#[serde(default)]
	startup_phase: Option<String>,
	#[serde(default)]
	startup_progress: Option<[u32; 2]>,
	#[serde(default)]
	startup_message: Option<String>,
	note: Option<String>,
}

fn initial_runtime_snapshot(opts: &AvatarWindowOptions) -> RendererRuntimeSnapshot {
	RendererRuntimeSnapshot {
		connected: true,
		pid: std::process::id(),
		protocol: "local-tcp-json-v2".to_string(),
		control_capabilities: RENDERER_CONTROL_CAPABILITIES
			.iter()
			.map(|capability| (*capability).to_string())
			.collect(),
		scene_state: SCENE_STATE_STARTUP_PROGRESS.to_string(),
		uptime_secs: 0,
		fps: None,
		target_fps: clamp_target_fps(opts.target_fps),
		frame_target_ms: 1000.0 / clamp_target_fps(opts.target_fps),
		cpu_ms: None,
		frame_wall_ms: None,
		frame_wall_max_recent_ms: None,
		frame_wall_spike_count_recent: None,
		frame_cpu_total_ms: None,
		frame_motion_apply_ms: None,
		frame_dynamics_step_ms: None,
		frame_globals_ms: None,
		frame_surface_acquire_ms: None,
		frame_target_prepare_ms: None,
		frame_draw_state_refresh_ms: None,
		frame_draw_doc_lock_ms: None,
		frame_draw_expression_select_ms: None,
		frame_draw_update_total_ms: None,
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
		frame_contact_eval_ms: None,
		frame_runtime_action_eval_ms: None,
		gpu_ms: None,
		ram_mb: None,
		surface_width: opts.spout.width,
		surface_height: opts.spout.height,
		// 起動直後は未確定。ウィンドウ生成後に逐次更新される（about_to_wait などのフレームループで）。
		window_position: opts.window_position,
		window_inner_size: Some([opts.window_width, opts.window_height]),
		aa: opts.aa,
		texture_resolution_limit: opts.texture_resolution_limit,
		texture_compression: opts.texture_compression,
		mipmap_filter: opts.mipmap_filter,
		texture_compression_advanced: opts.texture_compression_advanced.clone(),
		processed_texture_cache: opts.processed_texture_cache,
		texture_summary: None,
		active_wardrobe_set: model_loader::normalize_wardrobe_set_id(opts.wardrobe_set.as_deref()).map(str::to_owned),
		props: Default::default(),
		prop_choices: BTreeMap::new(),
		chosen_face: None,
		base_wardrobe_set: None,
		outfit_failures: 0,
		active_asset_groups: Vec::new(),
		wardrobe_asset_upload: WardrobeAssetUploadPlan::default(),
		resolver_cache_key: None,
		last_action_id: None,
		runtime_parameter_values: BTreeMap::new(),
		runtime_parameter_definitions: Vec::new(),
		runtime_parameter_conflicts: Vec::new(),
		wardrobe_actions: Vec::new(),
		runtime_actions: Vec::new(),
		active_profile_animator_actions: Vec::new(),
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
		dynamics_groups: Vec::new(),
		dynamics_response_categories: Vec::new(),
		dynamics_response_groups: Vec::new(),
		dynamics_interaction_hooks: Vec::new(),
		dynamics_colliders: Vec::new(),
		dynamics_constraint_refs: Vec::new(),
		dynamics_warnings: Vec::new(),
		#[cfg(windows)]
		spout_available: crate::spout::backend_available(),
		#[cfg(not(windows))]
		spout_available: false,
		spout_enabled: opts.spout.enabled,
		spout_name: if opts.spout.enabled { Some(opts.spout.name.clone()) } else { None },
		spout_width: opts.spout.width,
		spout_height: opts.spout.height,
		spout_frames_attempted: 0,
		spout_frames_sent: 0,
		spout_frame_failures: 0,
		spout_consecutive_failures: 0,
		spout_last_send_ok: None,
		spout_last_readback_ms: None,
		spout_last_send_ms: None,
		spout_last_total_ms: None,
		spout_sender_initialized: None,
		spout_sender_width: None,
		spout_sender_height: None,
		expression_presets: Vec::new(),
		made_faces: Vec::new(),
		playing_motion: None,
		failed_motions: Vec::new(),
		look_at_enabled: opts.eye_look_at_clamp_deg.is_some(),
		look_at_clamp_deg: opts.eye_look_at_clamp_deg,
		apply_vmc_root_translation: opts.apply_vmc_root_translation,
		unmotion_zenoh_enabled: opts.unmotion_zenoh.enabled,
		unmotion_zenoh_key: opts.unmotion_zenoh.base_key_expr.clone(),
		unmotion_zenoh_received_frames: 0,
		motion_arrived_frames: 0,
		motion_applied_frames: 0,
		audio_link_texture_needed: false,
		lip_sync_status: None,
		hand_signs: Default::default(),
		motion_signs_arriving: false,
		devices_paused: None,
		tray_failures: 0,
		motion_sources: Vec::new(),
		hotkeys_taken: Vec::new(),
		runtime_requires_audio_link_texture: false,
		runtime_requires_screen_refraction: false,
		runtime_requires_fur: false,
		primary_motion_source: opts.primary_motion_source,
		show_axes: opts.show_axes,
		show_bone_colliders: opts.show_bone_colliders,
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
		scene_node_constraint_count: 0,
		scene_parent_constraint_count: 0,
		scene_parent_constraint_source_count: 0,
		scene_parent_constraint_multi_source_count: 0,
		camera_locked: opts.camera_locked,
		window_focused: false,
		window_activation_seq: 0,
		minimized: false,
		camera: None,
		clear_color: [opts.clear_color.r, opts.clear_color.g, opts.clear_color.b, opts.clear_color.a],
		transparent_window: opts.transparent,
		input_passthrough: opts.input_passthrough,
		always_on_top: opts.always_on_top,
		startup_phase: None,
		startup_progress: None,
		startup_message: None,
		note: None,
	}
}

fn start_runtime_status_server(address: SocketAddr, opts: &AvatarWindowOptions) -> Arc<Mutex<RendererRuntimeSnapshot>> {
	let status = Arc::new(Mutex::new(initial_runtime_snapshot(opts)));
	let thread_status = Arc::clone(&status);
	thread::spawn(move || {
		let listener = match std::net::TcpListener::bind(address) {
			Ok(listener) => listener,
			Err(e) => {
				eprintln!("un-avatar-renderer: runtime status bind {address}: {e}");
				return;
			}
		};
		for stream in listener.incoming() {
			let Ok(stream) = stream else {
				continue;
			};
			let client_status = Arc::clone(&thread_status);
			thread::spawn(move || handle_runtime_status_client(stream, client_status));
		}
	});
	status
}

fn handle_runtime_status_client(mut stream: std::net::TcpStream, status: Arc<Mutex<RendererRuntimeSnapshot>>) {
	let stream_mode = runtime_status_stream_requested(&stream);
	if stream_mode {
		while write_runtime_status_snapshot(&mut stream, &status).is_ok() {
			thread::sleep(Duration::from_millis(250));
		}
	} else {
		let _ = write_runtime_status_snapshot(&mut stream, &status);
	}
}

fn runtime_status_stream_requested(stream: &std::net::TcpStream) -> bool {
	let Ok(reader_stream) = stream.try_clone() else {
		return false;
	};
	let _ = reader_stream.set_read_timeout(Some(Duration::from_millis(20)));
	let mut request = String::new();
	let Ok(bytes_read) = BufReader::new(reader_stream).read_line(&mut request) else {
		return false;
	};
	if bytes_read == 0 {
		return false;
	}
	let request = request.trim();
	request.eq_ignore_ascii_case("stream")
		|| serde_json::from_str::<serde_json::Value>(request)
			.ok()
			.and_then(|value| {
				value
					.get("request")
					.and_then(|request| request.as_str())
					.map(|request| request.eq_ignore_ascii_case("stream"))
			})
			.unwrap_or(false)
}

fn write_runtime_status_snapshot(stream: &mut std::net::TcpStream, status: &Arc<Mutex<RendererRuntimeSnapshot>>) -> std::io::Result<()> {
	// This TCP worker can wait for an update. Release the lock before encoding or writing.
	let snapshot = status
		.lock()
		.map_err(|_| std::io::Error::other("runtime status lock poisoned"))?
		.clone();
	let json = serde_json::to_string(&snapshot).map_err(std::io::Error::other)?;
	writeln!(stream, "{json}")
}

#[derive(Deserialize)]
struct RuntimeBusControlRequest {
	request_id: String,
	command: serde_json::Value,
}

#[derive(Serialize)]
struct RuntimeBusControlResponse {
	request_id: String,
	ok: bool,
	error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UnaaZCommandEnvelope {
	schema_version: u32,
	kind: String,
	app_id: String,
	instance_id: String,
	command: String,
	args: serde_json::Value,
	request_id: String,
}

fn new_renderer_session_id() -> String {
	let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
	format!("renderer-{}-{nanos}", std::process::id())
}

fn unaa_z_snapshot_json(instance_id: &str, session_id: &str, display_name: &str, status: &Arc<Mutex<RendererRuntimeSnapshot>>) -> String {
	let ready = status
		.try_lock()
		.map(|status| status.connected && status.scene_state == SCENE_STATE_AVATAR_SCENE)
		.unwrap_or(false);
	serde_json::json!({
		"schema_version": 1,
		"kind": "app.snapshot",
		"app_id": "un-avatar",
		"instance_id": instance_id,
		"session_id": session_id,
		"display_name": display_name,
		"version": env!("CARGO_PKG_VERSION"),
		"running": true,
		"ready": ready,
		"capabilities": ["renderer", "camera_control"],
		"commands": ["camera.effect"],
		"reported_at": jiff::Timestamp::now().to_string(),
	})
	.to_string()
}

fn parse_unaa_z_camera_effect(
	payload: &[u8],
	instance_id: &str,
	session_id: &str,
) -> Result<(String, CameraEffectRequest), (Option<String>, String)> {
	let envelope =
		serde_json::from_slice::<UnaaZCommandEnvelope>(payload).map_err(|error| (None, format!("invalid_command_envelope: {error}")))?;
	let request_id = Some(envelope.request_id.clone());
	if envelope.schema_version != 1 || envelope.kind != "app.command" {
		return Err((request_id, "unsupported_command_envelope".to_string()));
	}
	if envelope.app_id != "un-avatar" || envelope.instance_id != instance_id {
		return Err((request_id, "target_identity_mismatch".to_string()));
	}
	if envelope.command != "camera.effect" {
		return Err((request_id, "unsupported_command".to_string()));
	}
	let mut args = envelope
		.args
		.as_object()
		.cloned()
		.ok_or_else(|| (request_id.clone(), "camera.effect args must be an object".to_string()))?;
	let target_session_id = args
		.remove("target_session_id")
		.and_then(|value| value.as_str().map(str::to_string))
		.ok_or_else(|| (request_id.clone(), "target_session_id_required".to_string()))?;
	if target_session_id != session_id {
		return Err((request_id, "target_session_mismatch".to_string()));
	}
	let request = serde_json::from_value::<CameraEffectRequest>(serde_json::Value::Object(args))
		.map_err(|error| (request_id.clone(), format!("invalid_camera_effect: {error}")))?;
	let request = validate_camera_effect(request).map_err(|error| (request_id.clone(), format!("invalid_camera_effect: {error}")))?;
	Ok((envelope.request_id, request))
}

fn unaa_z_command_response_json(request_id: &str, ok: bool, message: &str, error: Option<&str>) -> String {
	serde_json::json!({
		"schema_version": 1,
		"kind": "app.command.response",
		"request_id": request_id,
		"ok": ok,
		"command": "camera.effect",
		"message": message,
		"error": error,
	})
	.to_string()
}

fn start_unaa_z_renderer(
	instance_id: String,
	display_name: String,
	status: Arc<Mutex<RendererRuntimeSnapshot>>,
	proxy: EventLoopProxy<RendererControlEvent>,
) {
	if let Err(error) = thread::Builder::new()
		.name("un-avatar-unaa-z".to_string())
		.spawn(move || unaa_z_renderer_loop(instance_id, display_name, status, proxy))
	{
		eprintln!("un-avatar-renderer: spawn UNAA/Z service failed: {error}");
	}
}

// These services all use the same default network configuration. Independent
// sessions turn one Renderer into three separately discovered peers and allow
// its status to be reachable while its camera-command peer is still absent.
// Keep the data/control services on a single transport identity. Motion input
// with its explicitly configured endpoints remains a separate transport.
fn renderer_runtime_session(role: &str) -> Result<un_link_session::Session, String> {
	static SESSION: std::sync::OnceLock<Result<un_link_session::Session, String>> = std::sync::OnceLock::new();
	let session = SESSION
		.get_or_init(|| {
			let window = std::env::var(un_avatar_zenoh::WINDOW_BUS_ENV).ok();
			un_avatar_zenoh::open_renderer(window.as_deref()).map_err(|error| error.to_string())
		})
		.as_ref()
		.map_err(Clone::clone)?
		.clone();
	if std::env::var_os("UN_AVATAR_RUNTIME_BUS_DIAGNOSTICS").is_some() {
		eprintln!("runtime-bus shared session: {role}: {}", session.id());
	}
	Ok(session)
}

fn unaa_z_renderer_loop(
	instance_id: String,
	display_name: String,
	status: Arc<Mutex<RendererRuntimeSnapshot>>,
	proxy: EventLoopProxy<RendererControlEvent>,
) {
	use un_link_session::Wait as _;
	let session_id = new_renderer_session_id();
	let base_key = format!("un/app/un-avatar/{instance_id}");
	let snapshot_key = format!("{base_key}/snapshot");
	let announce_key = format!("{base_key}/announce");
	let command_key = format!("{base_key}/command");
	let response_key = format!("{base_key}/response");
	let session = match renderer_runtime_session("camera") {
		Ok(session) => session,
		Err(error) => {
			eprintln!("un-avatar-renderer: UNAA/Z open failed: {error}");
			return;
		}
	};
	let subscriber = match session.declare_subscriber(&command_key).wait() {
		Ok(subscriber) => subscriber,
		Err(error) => {
			eprintln!("un-avatar-renderer: UNAA/Z subscribe {command_key}: {error}");
			return;
		}
	};
	let queryable = match session.declare_queryable(&snapshot_key).wait() {
		Ok(queryable) => queryable,
		Err(error) => {
			eprintln!("un-avatar-renderer: UNAA/Z queryable {snapshot_key}: {error}");
			return;
		}
	};
	let mut last_announce = Instant::now() - Duration::from_secs(1);
	loop {
		while let Ok(Some(query)) = queryable.try_recv() {
			let payload = unaa_z_snapshot_json(&instance_id, &session_id, &display_name, &status);
			let _ = query.reply(&snapshot_key, payload).wait();
		}
		while let Ok(Some(sample)) = subscriber.try_recv() {
			let payload = sample.payload().to_bytes();
			let outcome = parse_unaa_z_camera_effect(&payload, &instance_id, &session_id);
			let (request_id, response) = match outcome {
				Ok((request_id, request)) => {
					let response = if proxy.send_event(RendererControlEvent::CameraEffect { request }).is_ok() {
						unaa_z_command_response_json(&request_id, true, "accepted", None)
					} else {
						unaa_z_command_response_json(&request_id, false, "rejected", Some("event_loop_closed"))
					};
					(request_id, response)
				}
				Err((Some(request_id), error)) => {
					let response = unaa_z_command_response_json(&request_id, false, "rejected", Some(&error));
					(request_id, response)
				}
				Err((None, error)) => {
					eprintln!("un-avatar-renderer: UNAA/Z command parse failed: {error}");
					continue;
				}
			};
			let _ = session.put(format!("{response_key}/{request_id}"), response).wait();
		}
		if last_announce.elapsed() >= Duration::from_secs(1) {
			let payload = unaa_z_snapshot_json(&instance_id, &session_id, &display_name, &status);
			let _ = session.put(&announce_key, payload).wait();
			last_announce = Instant::now();
		}
		thread::sleep(Duration::from_millis(20));
	}
}

fn start_runtime_bus(
	base_key: String,
	opts: &AvatarWindowOptions,
	proxy: EventLoopProxy<RendererControlEvent>,
) -> Arc<Mutex<RendererRuntimeSnapshot>> {
	let status = Arc::new(Mutex::new(initial_runtime_snapshot(opts)));
	if let Ok(mut status) = status.lock() {
		status.protocol = "zenoh-json-v1".to_string();
	}
	let publish_status = Arc::clone(&status);
	let publish_key = format!("{base_key}/status");
	if let Err(e) = thread::Builder::new()
		.name("un-avatar-runtime-status-zenoh".into())
		.spawn(move || publish_runtime_status_loop(publish_key, publish_status))
	{
		eprintln!("un-avatar-renderer: spawn runtime status bus failed: {e}");
	}

	let control_key = format!("{base_key}/control");
	let response_base_key = format!("{base_key}/control/response");
	if let Err(e) = thread::Builder::new()
		.name("un-avatar-runtime-control-zenoh".into())
		.spawn(move || runtime_control_bus_loop(control_key, response_base_key, proxy))
	{
		eprintln!("un-avatar-renderer: spawn runtime control bus failed: {e}");
	}
	status
}

fn publish_runtime_status_loop(status_key: String, status: Arc<Mutex<RendererRuntimeSnapshot>>) {
	use un_link_session::Wait as _;
	let diagnose = std::env::var_os("UN_AVATAR_RUNTIME_BUS_DIAGNOSTICS").is_some();
	if diagnose {
		eprintln!("runtime-bus status open begin: {status_key}");
	}
	const STATUS_PUBLISH_INTERVAL: Duration = Duration::from_millis(250);
	const STATUS_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
	let session = match renderer_runtime_session("status") {
		Ok(session) => session,
		Err(e) => {
			eprintln!("un-avatar-renderer: runtime status bus open failed: {e}");
			return;
		}
	};
	let mut last_json = String::new();
	let mut reported_publish = false;
	if diagnose {
		eprintln!("runtime-bus status open ready: {status_key}");
	}
	let mut last_publish = Instant::now() - STATUS_KEEPALIVE_INTERVAL;
	loop {
		let snapshot = match status.try_lock() {
			Ok(status) => status.clone(),
			Err(_) => {
				thread::sleep(STATUS_PUBLISH_INTERVAL);
				continue;
			}
		};
		if let Ok(json) = serde_json::to_string(&snapshot) {
			let should_publish = json != last_json || last_publish.elapsed() >= STATUS_KEEPALIVE_INTERVAL;
			if should_publish {
				let result = session.put(&status_key, json.as_str()).wait();
				if diagnose && !reported_publish {
					eprintln!("runtime-bus status first publish: {status_key}: {result:?}");
					reported_publish = true;
				}
				last_json = json;
				last_publish = Instant::now();
			}
		}
		thread::sleep(STATUS_PUBLISH_INTERVAL);
	}
}

fn runtime_control_bus_loop(control_key: String, response_base_key: String, proxy: EventLoopProxy<RendererControlEvent>) {
	use un_link_session::Wait as _;
	let diagnose = std::env::var_os("UN_AVATAR_RUNTIME_BUS_DIAGNOSTICS").is_some();
	if diagnose {
		eprintln!("runtime-bus control open begin: {control_key}");
	}
	let session = match renderer_runtime_session("control") {
		Ok(session) => session,
		Err(e) => {
			eprintln!("un-avatar-renderer: runtime control bus open failed: {e}");
			return;
		}
	};
	let subscriber = match session.declare_subscriber(&control_key).wait() {
		Ok(subscriber) => subscriber,
		Err(e) => {
			eprintln!("un-avatar-renderer: runtime control bus subscribe {control_key}: {e}");
			return;
		}
	};
	if diagnose {
		eprintln!("runtime-bus control subscribed: {control_key}");
	}
	while let Ok(sample) = subscriber.recv() {
		let request = match serde_json::from_slice::<RuntimeBusControlRequest>(&sample.payload().to_bytes()) {
			Ok(request) => request,
			Err(e) => {
				eprintln!("un-avatar-renderer: runtime control bus parse failed: {e}");
				continue;
			}
		};
		let command_text = if let Some(command) = request.command.as_str() {
			command.to_string()
		} else {
			request.command.to_string()
		};
		if diagnose {
			eprintln!("runtime-bus control received: {control_key}: {}", request.request_id);
		}
		let response_text = runtime_control_response(&command_text, &proxy);
		let response = RuntimeBusControlResponse {
			request_id: request.request_id.clone(),
			ok: response_text == "ok",
			error: (response_text != "ok").then(|| response_text.trim_prefix("err ").to_string()),
		};
		if let Ok(json) = serde_json::to_string(&response) {
			let _ = session.put(format!("{response_base_key}/{}", request.request_id), json).wait();
		}
	}
}

fn start_runtime_control_server(address: SocketAddr, proxy: EventLoopProxy<RendererControlEvent>) {
	thread::spawn(move || {
		let listener = match std::net::TcpListener::bind(address) {
			Ok(listener) => listener,
			Err(e) => {
				eprintln!("un-avatar-renderer: runtime control bind {address}: {e}");
				return;
			}
		};
		for stream in listener.incoming() {
			let Ok(stream) = stream else {
				continue;
			};
			let client_proxy = proxy.clone();
			thread::spawn(move || handle_runtime_control_client(stream, client_proxy));
		}
	});
}

fn handle_runtime_control_client(mut stream: std::net::TcpStream, proxy: EventLoopProxy<RendererControlEvent>) {
	let Ok(reader_stream) = stream.try_clone() else {
		let _ = writeln!(stream, "err read");
		return;
	};
	let mut reader = BufReader::new(reader_stream);
	loop {
		let mut command = String::new();
		match reader.read_line(&mut command) {
			Ok(0) => return,
			Ok(_) => {}
			Err(_) => {
				let _ = writeln!(stream, "err read");
				return;
			}
		}
		let command = command.trim();
		if command.is_empty() {
			continue;
		}
		let response = runtime_control_response(command, &proxy);
		if writeln!(stream, "{response}").is_err() {
			return;
		}
		let _ = stream.flush();
		if response == "err event-loop-closed" {
			return;
		}
	}
}

fn runtime_control_response(command: &str, proxy: &EventLoopProxy<RendererControlEvent>) -> String {
	if command == "scene_state" {
		return dispatch_scene_state_command(proxy);
	}
	match parse_renderer_control_command(command) {
		Ok(RendererControlCommand::Screenshot { path }) => dispatch_screenshot_command(proxy, path),
		Ok(RendererControlCommand::PlayMotion { id }) => dispatch_play_motion_command(proxy, id),
		Ok(RendererControlCommand::SetCameraShot { shot }) => dispatch_set_camera_shot_command(proxy, shot),
		Ok(RendererControlCommand::DumpSceneNodes { path, filter }) => dispatch_dump_scene_nodes_command(proxy, path, filter),
		Ok(RendererControlCommand::DumpRuntimeState { path, morphs_only }) => dispatch_dump_runtime_state_command(proxy, path, morphs_only),
		Ok(RendererControlCommand::RefreshFit { set_id, model }) => {
			let result: CommandResultSlot = Arc::new(Mutex::new(None));
			let event = RendererControlEvent::RefreshFit {
				set_id,
				model,
				result: Arc::clone(&result),
			};
			if proxy.send_event(event).is_err() {
				return "err event-loop-closed".into();
			}
			wait_command_result(result, Duration::from_secs(2), "refresh_fit")
		}
		Ok(RendererControlCommand::SetWardrobe { set_id }) => dispatch_set_wardrobe_command(proxy, set_id),
		Ok(RendererControlCommand::ActivateAction {
			action_id,
			supervisor_command,
			expression_menu_path,
			menu_path,
			wardrobe_set_id,
			parameter_name,
			parameter_value,
		}) => dispatch_activate_action_command(
			proxy,
			action_id,
			supervisor_command,
			expression_menu_path,
			menu_path,
			wardrobe_set_id,
			parameter_name,
			parameter_value,
		),
		Ok(RendererControlCommand::SetProp { id, on }) => {
			let result: CommandResultSlot = Arc::new(Mutex::new(None));
			let event = RendererControlEvent::SetProp {
				id,
				on,
				result: Arc::clone(&result),
			};
			if proxy.send_event(event).is_err() {
				return "err event-loop-closed".to_string();
			}
			wait_command_result(result, Duration::from_secs(3), "set_prop")
		}
		Ok(RendererControlCommand::SetDial { id, value }) => {
			let result: CommandResultSlot = Arc::new(Mutex::new(None));
			let event = RendererControlEvent::SetDial {
				id,
				value,
				result: Arc::clone(&result),
			};
			if proxy.send_event(event).is_err() {
				return "err event-loop-closed".to_string();
			}
			wait_command_result(result, Duration::from_secs(3), "set_dial")
		}
		Ok(RendererControlCommand::SetParameter { name, value }) => dispatch_set_parameter_command(proxy, name, value),
		Ok(RendererControlCommand::SetTargetFps { target_fps }) => dispatch_set_target_fps_command(proxy, target_fps),
		Ok(RendererControlCommand::SetDynamicsEnabled { source_id, enabled }) => {
			dispatch_set_dynamics_enabled_command(proxy, source_id, enabled)
		}
		Ok(RendererControlCommand::SetAnimatorProfile { actions, bindings }) => {
			dispatch_set_animator_profile_command(proxy, actions, bindings)
		}
		Ok(RendererControlCommand::SetInputBindings {
			wardrobe_bindings,
			animator_bindings,
		}) => dispatch_set_input_bindings_command(proxy, wardrobe_bindings, animator_bindings),
		Ok(RendererControlCommand::SetWardrobeEffect {
			effect,
			sign_png,
			wait_for_sign,
			sign_volume,
		}) => {
			// Decode on the command listener, never in the render loop.
			let decoded = wardrobe_fx::load_sign(&sign_png, wait_for_sign, sign_volume);
			let result: CommandResultSlot = Arc::new(Mutex::new(None));
			let event = RendererControlEvent::SetWardrobeEffect {
				effect,
				sign: decoded.as_ref().ok().cloned().flatten(),
				result: Arc::clone(&result),
			};
			if proxy.send_event(event).is_err() {
				return "err event-loop-closed".to_string();
			}
			let response = wait_command_result(result, Duration::from_secs(2), "set_wardrobe_effect");
			if let Err(err) = decoded {
				return format!("err wardrobe media unavailable, using animated sign: {err}");
			}
			response
		}
		Ok(RendererControlCommand::SetWardrobeTransition {
			billboard_anchor,
			billboard_y_offset_mm,
		}) => dispatch_set_wardrobe_transition_command(proxy, billboard_anchor, billboard_y_offset_mm),
		Ok(RendererControlCommand::CameraEffect { request }) => match validate_camera_effect(request) {
			Ok(request) => match proxy.send_event(RendererControlEvent::CameraEffect { request }) {
				Ok(()) => "ok".to_string(),
				Err(_) => "err event-loop-closed".to_string(),
			},
			Err(error) => format!("err {error}"),
		},
		Ok(command) => match proxy.send_event(command.into_event()) {
			Ok(()) => "ok".to_string(),
			Err(_) => "err event-loop-closed".to_string(),
		},
		Err(e) => format!("err {e}"),
	}
}

fn dispatch_set_parameter_command(proxy: &EventLoopProxy<RendererControlEvent>, name: String, value: f32) -> String {
	let name = name.trim().to_string();
	if name.is_empty() {
		return "err parameter name required".to_string();
	}
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetParameter {
		name,
		value,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "set_parameter")
}

fn dispatch_play_motion_command(proxy: &EventLoopProxy<RendererControlEvent>, id: Option<String>) -> String {
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	if proxy
		.send_event(RendererControlEvent::PlayMotion {
			id,
			result: Arc::clone(&result),
		})
		.is_err()
	{
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "play_motion")
}

fn dispatch_set_camera_shot_command(proxy: &EventLoopProxy<RendererControlEvent>, shot: preview::CameraShot) -> String {
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetCameraShot {
		shot,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "set_camera_shot")
}

fn dispatch_set_target_fps_command(proxy: &EventLoopProxy<RendererControlEvent>, target_fps: f32) -> String {
	if !target_fps.is_finite() {
		return "err target_fps must be finite".to_string();
	}
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetTargetFps {
		target_fps,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "set_target_fps")
}

fn dispatch_set_dynamics_enabled_command(proxy: &EventLoopProxy<RendererControlEvent>, source_id: String, enabled: bool) -> String {
	let source_id = source_id.trim().to_string();
	if source_id.is_empty() {
		return "err dynamics source_id required".to_string();
	}
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetDynamicsEnabled {
		source_id,
		enabled,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "set_dynamics_enabled")
}

fn dispatch_set_animator_profile_command(
	proxy: &EventLoopProxy<RendererControlEvent>,
	actions: Vec<AnimatorProfileActionControl>,
	bindings: Vec<AnimatorProfileBindingControl>,
) -> String {
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetAnimatorProfile {
		actions,
		bindings,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "set_animator_profile")
}

fn dispatch_set_input_bindings_command(
	proxy: &EventLoopProxy<RendererControlEvent>,
	wardrobe_bindings: Vec<WardrobeProfileBindingControl>,
	animator_bindings: Vec<AnimatorProfileBindingControl>,
) -> String {
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetInputBindings {
		wardrobe_bindings,
		animator_bindings,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "set_input_bindings")
}

fn dispatch_set_wardrobe_transition_command(
	proxy: &EventLoopProxy<RendererControlEvent>,
	billboard_anchor: String,
	billboard_y_offset_mm: f32,
) -> String {
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetWardrobeTransition {
		billboard_anchor,
		billboard_y_offset_mm,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "set_wardrobe_transition")
}

fn dispatch_set_wardrobe_command(proxy: &EventLoopProxy<RendererControlEvent>, set_id: String) -> String {
	let set_id = set_id.trim().to_string();
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SetWardrobe {
		set_id,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(10), "set_wardrobe")
}

fn dispatch_activate_action_command(
	proxy: &EventLoopProxy<RendererControlEvent>,
	action_id: Option<String>,
	supervisor_command: Option<String>,
	expression_menu_path: Option<String>,
	menu_path: Option<String>,
	wardrobe_set_id: Option<String>,
	parameter_name: Option<String>,
	parameter_value: Option<f32>,
) -> String {
	let action_id = action_id.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
	let supervisor_command = supervisor_command
		.map(|value| value.trim().to_string())
		.filter(|value| !value.is_empty());
	let expression_menu_path = expression_menu_path
		.map(|value| value.trim().to_string())
		.filter(|value| !value.is_empty());
	let menu_path = menu_path.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
	let wardrobe_set_id = wardrobe_set_id
		.map(|value| value.trim().to_string())
		.filter(|value| !value.is_empty());
	let parameter_name = parameter_name
		.map(|value| value.trim().to_string())
		.filter(|value| !value.is_empty());
	if parameter_value.is_some() && parameter_name.is_none() {
		return "err parameter_name required when parameter_value is provided".to_string();
	}
	if parameter_name.is_some() && parameter_value.is_none() {
		return "err parameter_value required when parameter_name is provided".to_string();
	}
	if action_id.is_none()
		&& supervisor_command.is_none()
		&& expression_menu_path.is_none()
		&& menu_path.is_none()
		&& parameter_name.is_none()
	{
		return "err action_id, menu_path, supervisor_command, expression_menu_path, wardrobe_set_id, or parameter_name required"
			.to_string();
	}
	if menu_path.is_none() && wardrobe_set_id.is_some() {
		return "err menu_path is required when wardrobe_set_id is provided".to_string();
	}
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::ActivateAction {
		action_id,
		supervisor_command,
		expression_menu_path,
		menu_path,
		wardrobe_set_id,
		parameter_name,
		parameter_value,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(2), "activate_action")
}

fn dispatch_scene_state_command(proxy: &EventLoopProxy<RendererControlEvent>) -> String {
	let result: SceneStateResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::SceneState {
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	let deadline = Instant::now() + Duration::from_secs(2);
	loop {
		if let Ok(guard) = result.lock() {
			if let Some(state) = guard.as_ref() {
				return state.clone();
			}
		}
		if Instant::now() >= deadline {
			return "err scene_state timeout".to_string();
		}
		thread::sleep(Duration::from_millis(20));
	}
}

fn dispatch_screenshot_command(proxy: &EventLoopProxy<RendererControlEvent>, path: String) -> String {
	if path.trim().is_empty() {
		return "err screenshot path required".to_string();
	}
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::Screenshot {
		path: std::path::PathBuf::from(path),
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(10), "screenshot")
}

fn dispatch_dump_scene_nodes_command(proxy: &EventLoopProxy<RendererControlEvent>, path: String, filter: Option<String>) -> String {
	if path.trim().is_empty() {
		return "err dump_scene_nodes path required".to_string();
	}
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::DumpSceneNodes {
		path: std::path::PathBuf::from(path),
		filter,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(5), "dump_scene_nodes")
}

fn dispatch_dump_runtime_state_command(proxy: &EventLoopProxy<RendererControlEvent>, path: String, morphs_only: bool) -> String {
	if path.trim().is_empty() {
		return "err dump_runtime_state path required".to_string();
	}
	let result: CommandResultSlot = Arc::new(Mutex::new(None));
	let event = RendererControlEvent::DumpRuntimeState {
		path: std::path::PathBuf::from(path),
		morphs_only,
		result: Arc::clone(&result),
	};
	if proxy.send_event(event).is_err() {
		return "err event-loop-closed".to_string();
	}
	wait_command_result(result, Duration::from_secs(5), "dump_runtime_state")
}

fn wait_command_result(result: CommandResultSlot, timeout: Duration, command_name: &str) -> String {
	let deadline = Instant::now() + timeout;
	loop {
		if let Ok(guard) = result.lock() {
			if let Some(outcome) = guard.as_ref() {
				return match outcome {
					Ok(()) => "ok".to_string(),
					Err(e) => format!("err {e}"),
				};
			}
		}
		if Instant::now() >= deadline {
			return format!("err {command_name} timeout");
		}
		thread::sleep(Duration::from_millis(20));
	}
}

fn parse_renderer_control_command(command: &str) -> Result<RendererControlCommand, String> {
	match command {
		"shutdown" => Ok(RendererControlCommand::Shutdown),
		"reset_camera" => Ok(RendererControlCommand::ResetCamera),
		command if command.starts_with('{') => serde_json::from_str(command).map_err(|e| format!("invalid-json-command: {e}")),
		_ => Err("unsupported-command".to_string()),
	}
}

fn normalize_menu_path(path: &str) -> Vec<String> {
	path.trim()
		.trim_matches('/')
		.split('/')
		.map(str::trim)
		.filter(|part| !part.is_empty())
		.map(str::to_string)
		.collect::<Vec<_>>()
}

fn resolve_activate_action_from_menu_path(
	menu_path: &str,
	wardrobe_set_id: Option<&str>,
	candidates: &[gpu::RuntimeMenuWardrobeCandidateStatus],
) -> Result<String, String> {
	let normalized_menu_path = normalize_menu_path(menu_path);
	if normalized_menu_path.is_empty() {
		return Err("menu_path is required".to_string());
	}
	let mut matching_action_ids = Vec::<String>::new();
	for candidate in candidates {
		let candidate_menu_path = candidate
			.menu_path
			.iter()
			.map(|part| part.trim())
			.filter(|part| !part.is_empty())
			.map(str::to_string)
			.collect::<Vec<_>>();
		let menu_path_matches = if normalized_menu_path.len() == candidate_menu_path.len() {
			normalized_menu_path == candidate_menu_path
		} else if normalized_menu_path.len() == candidate_menu_path.len() + 1 {
			normalized_menu_path.starts_with(&candidate_menu_path)
		} else {
			false
		};
		if menu_path_matches && wardrobe_set_id.is_none_or(|set_id| set_id == candidate.wardrobe_set_id.as_str()) {
			if !matching_action_ids.iter().any(|action_id| action_id == &candidate.action_id) {
				matching_action_ids.push(candidate.action_id.clone());
			}
		}
	}
	let resolved_action_id = matching_action_ids
		.first()
		.cloned()
		.ok_or_else(|| format!("no menu wardrobe candidate found for menu_path={menu_path}"))?;
	if matching_action_ids.len() > 1 {
		return Err(format!(
			"menu path {} is ambiguous across {} action(s): {}",
			menu_path,
			matching_action_ids.len(),
			matching_action_ids.join(", ")
		));
	}
	Ok(resolved_action_id)
}

/// イベントループをブロックしてウィンドウを表示する。
pub fn run(mut opts: AvatarWindowOptions) -> Result<(), RunError> {
	// Offline/loopback diagnostics must opt out before any control service is
	// started. Motion receiver settings remain explicit and independent.
	if std::env::var("UN_AVATAR_DIAGNOSTIC_NO_CONTROL_SERVICES").as_deref() == Ok("1") {
		opts.runtime_bus_key = None;
		opts.runtime_status_address = None;
		opts.runtime_control_address = None;
		opts.unaa_z_instance_id = None;
		eprintln!("un-avatar-renderer: diagnostic control services disabled");
	}
	#[cfg(windows)]
	if let Err(error) =
		windows_identity::set_renderer_app_user_model_id(opts.app_user_model_id.as_deref().unwrap_or("UsagiNetwork.UNAvatar.Renderer"))
	{
		eprintln!("un-avatar-renderer: set AppUserModelID failed: {error}");
	}
	let event_loop = EventLoop::<RendererControlEvent>::with_user_event()
		.build()
		.map_err(|e| RunError::EventLoop(e.to_string()))?;
	let event_proxy = event_loop.create_proxy();
	#[cfg(windows)]
	renderer_tray::install_event_handlers(event_proxy.clone());
	#[cfg(windows)]
	let wardrobe_hotkeys = WardrobeHotkeyRuntime::start(&opts.wardrobe_bindings, &opts.animator_bindings, event_proxy.clone());
	let wardrobe_midi = WardrobeMidiRuntime::start(&opts.wardrobe_bindings, &opts.animator_bindings, event_proxy.clone());
	if let Some(address) = opts.runtime_control_address {
		start_runtime_control_server(address, event_proxy.clone());
	}

	let mut app = AvatarApp::new(opts, event_proxy);
	#[cfg(windows)]
	{
		app.wardrobe_hotkeys = wardrobe_hotkeys;
	}
	app.wardrobe_midi = wardrobe_midi;
	event_loop.run_app(&mut app).map_err(|e| RunError::EventLoop(e.to_string()))?;
	if app.gpu.as_ref().is_some_and(gpu::GpuState::is_lost) {
		return Err(RunError::EventLoop("the graphics device was lost".to_string()));
	}
	Ok(())
}

// Dedicated one-shot process. No presentation, control bus, live inputs or streaming.
#[allow(deprecated)]
fn fitting_proof(path: PathBuf, outfit: String, model: String) -> Result<(), String> {
	use std::io::{Read, Write};
	let start = std::time::Instant::now();
	let opts = AvatarWindowOptions {
		mipmap_filter: options::TextureMipmapFilter::Box2x2,
		window_width: 800,
		window_height: 1000,
		texture_compression: options::TextureCompressionMode::Source,
		texture_resolution_limit: options::TextureResolutionLimit::K2,
		processed_texture_cache: false,
		dynamics_enabled: false,
		..Default::default()
	};
	let mut doc = model_loader::load_document(&path, None, &[], &Default::default(), false, true)?;
	let document = Arc::get_mut(&mut doc).ok_or("shared proof document")?;
	model_loader::apply_required_wardrobe_set(document, &outfit)?;
	un_avatar_core::fitting::apply(document, &outfit).map_err(|e| e.to_string())?;
	if doc
		.runtime_state
		.fitting
		.directory
		.as_deref()
		.and_then(|p| p.file_name())
		.and_then(|s| s.to_str())
		!= Some(&model)
	{
		return Err("model changed".into());
	}
	let events = EventLoop::<RendererControlEvent>::with_user_event()
		.build()
		.map_err(|e| e.to_string())?;
	let win = Arc::new(
		events
			.create_window(
				Window::default_attributes()
					.with_visible(false)
					.with_active(false)
					.with_inner_size(winit::dpi::PhysicalSize::new(800, 1000)),
			)
			.map_err(|e| e.to_string())?,
	);
	let mesh_diagnostics = gpu::scene_mesh_load_opts_for_window_options(&opts);
	let mut gpu = GpuState::new_shell(
		win.clone(),
		opts.transparent,
		opts.primary_motion_source,
		opts.spout.clone(),
		opts.environment_color,
		opts.lighting,
		opts.bloom,
		opts.ssao,
		opts.contact_shadow,
		opts.aa,
		opts.render_backend,
		opts.gpu_adapter.as_deref(),
		opts.texture_compression,
		opts.target_fps,
		opts.debug.clone(),
		opts.disable_expression_morphs,
		opts.disable_vmc_eye_look,
		opts.eye_look_at_clamp_deg,
		opts.apply_vmc_root_translation,
		opts.synthetic_head_motion,
		mesh_diagnostics,
	)
	.map_err(|e| e.to_string())?;
	eprintln!("FIT shell+document {:?}", start.elapsed());
	let options = AvatarApp::attach_options_for(&opts, (800, 1000));
	let prepared = gpu.scene_build_context().prepare_document_scene(doc, &options, false, |_| {})?;
	gpu.attach_prepared_document(prepared, options)?;
	eprintln!("FIT ready {:?}", start.elapsed());
	// Private anonymous pipes. No stage receiver, output publisher or shared camera.
	let mut input = std::io::stdin().lock();
	let mut output = std::io::stdout().lock();
	let mut overview = None;
	let mut angle = 0.;
	let io = |e: std::io::Error| e.to_string();
	loop {
		let mut request = [0u8; 36];
		if input.read(&mut request[..1]).map_err(io)? == 0 {
			return Ok(());
		}
		input.read_exact(&mut request[1..]).map_err(io)?;
		let [yaw, x, y, level, reload, track, px, py, pz] =
			std::array::from_fn(|i| f32::from_le_bytes(request[i * 4..i * 4 + 4].try_into().unwrap()));
		if !matches!(level, 1. | 2. | 4. | 6.) || !(-360. ..=360.).contains(&yaw) || !(-4. ..=4.).contains(&x) || !(0. ..=1.).contains(&y) {
			return Err("invalid lens".into());
		}
		let t = std::time::Instant::now();
		if reload != 0. {
			gpu.refresh_fit(&outfit, &model)?;
			overview = None;
		}
		if overview.is_none() || angle != yaw {
			overview = Some(gpu.proof(yaw, None)?);
			angle = yaw;
		}
		let map = overview.as_ref().unwrap();
		if map.size.0 == 0 || map.size.1 == 0 {
			return Err("empty overview".into());
		}
		let (w, h) = (map.size.0 as f32, map.size.1 as f32);
		let [x, y] = if track == 1. {
			let [u, v] = gpu.proof_focus([px, py, pz], map);
			if u.is_finite() && v.is_finite() {
				[u.clamp(-4., 4.), v.clamp(0., 1.)]
			} else {
				[x, y]
			}
		} else {
			[x, y]
		};
		let aspect = 760. / 660.;
		let height = (w / aspect).max(h) / level;
		let width = height * aspect;
		let left = (w * 0.5 + x * h - width * 0.5).clamp(0., (w - width).max(0.));
		let top = (y * h - height * 0.5).clamp(0., (h - height).max(0.));
		let rect = [
			(map.origin.0 as f32 + left + (w - width).min(0.) * 0.5) / 768.,
			(map.origin.1 as f32 + top + (h - height).min(0.) * 0.5) / 960.,
			width / 768.,
			height / 960.,
		];
		let tile = gpu.proof(yaw, Some(rect))?;
		output.write_all(&x.to_le_bytes()).map_err(io)?;
		output.write_all(&y.to_le_bytes()).map_err(io)?;
		for img in [map, &tile] {
			let bytes = img.encode();
			output.write_all(&(bytes.len() as u32).to_le_bytes()).map_err(io)?;
			output.write_all(&bytes).map_err(io)?;
		}
		output.flush().map_err(io)?;
		eprintln!("FIT view {yaw} {level} {:?}", t.elapsed());
	}
}

/// `un-avatar-renderer` バイナリと同一の clap CLI で起動する。
pub fn run_cli() -> Result<(), RunError> {
	let mut args = std::env::args_os().skip(1);
	if args.next().as_deref() == Some(std::ffi::OsStr::new("--fitting-proof")) {
		let path = args.next().ok_or_else(|| RunError::EventLoop("missing model".into()))?;
		let id = args
			.next()
			.and_then(|s| s.into_string().ok())
			.ok_or_else(|| RunError::EventLoop("missing outfit".into()))?;
		let model = args
			.next()
			.and_then(|s| s.into_string().ok())
			.ok_or_else(|| RunError::EventLoop("missing model key".into()))?;
		return fitting_proof(path.into(), id, model).map_err(RunError::EventLoop);
	}
	#[derive(Parser, Debug)]
	#[command(name = "un-avatar-renderer", version)]
	struct Cli {
		#[arg(
			long,
			value_name = "PATH",
			help = "renderer起動manifest（TOML）。CLIで明示した値はmanifestを上書き"
		)]
		manifest: Option<PathBuf>,
		#[arg(long, hide = true)]
		validate_startup: bool,
		#[arg(long, hide = true)]
		bench_gpu_scene: bool,
		#[arg(
			long,
			help = "モデルのGPU sceneをウィンドウなしで構築し、texture / compressed texture / pipeline cacheを生成して終了する"
		)]
		prewarm_scene_cache: bool,
		#[arg(long, hide = true)]
		prewarm_shaders: bool,
		#[arg(long, hide = true)]
		dump_skin_tone_matching: bool,
		#[arg(long, default_value = "UN Avatar")]
		title: String,
		#[arg(long, help = "透過ウィンドウ（環境により未対応の場合あり）")]
		transparent: bool,
		#[arg(long, help = "Transparent時にrenderer windowのmouse hit-testを背面へ通す")]
		input_passthrough: bool,
		#[arg(long, help = "タイトルバーと枠を非表示にする")]
		undecorated: bool,
		#[arg(long, help = "ウィンドウを常に最前面にする")]
		always_on_top: bool,
		#[arg(
			long,
			default_value = "Escape",
			value_name = "HOTKEY",
			help = "ボーダーレス時にrenderer process内で閉じるhotkey（例: Escape, Ctrl+Q, None）"
		)]
		close_hotkey: String,
		#[arg(long, default_value_t = 800, value_name = "PX", help = "ウィンドウ初期幅")]
		window_width: u32,
		#[arg(long, default_value_t = 600, value_name = "PX", help = "ウィンドウ初期高さ")]
		window_height: u32,
		#[arg(long, default_value_t = 0.12)]
		cr: f64,
		#[arg(long, default_value_t = 0.14)]
		cg: f64,
		#[arg(long, default_value_t = 0.18)]
		cb: f64,
		#[arg(long, default_value_t = 1.0)]
		ca: f64,
		#[arg(long, help = "タイトルバーへの FPS・計測表示を出さない（ウィンドウタイトルは --title 固定）")]
		no_fps_title: bool,
		#[arg(long, value_name = "N", help = "ロード完了後 N フレームの timing を stderr へ出力して終了する")]
		bench_frames: Option<u32>,
		#[arg(
			long,
			value_name = "PATH",
			help = "表示するモデル: glTF（.gltf / .glb）または VRM（.vrm / VRM 拡張付き .glb）または .unavatar。メッシュ表示モード（空シーンのスカイに代わる）"
		)]
		gltf: Option<PathBuf>,
		#[arg(
			long,
			value_name = "ID",
			help = ".unavatar wardrobe set id。Base 適用後に指定セットを重ねてからロード"
		)]
		wardrobe_set: Option<String>,
		#[arg(long, value_name = "PATH", help = "ウィンドウ・タスクバー用アイコン画像（PNG/JPEG等）")]
		icon: Option<PathBuf>,
		#[arg(long, hide = true)]
		app_user_model_id: Option<String>,
		#[arg(
			long,
			value_name = "ID",
			help = "UNAA/Z Renderer instance ID（通常はprofile.id。Supervisorが明示）"
		)]
		unaa_z_instance_id: Option<String>,
		#[arg(long, value_name = "IP:PORT", help = "VMC Marionette: UDP 待受アドレス（例: 0.0.0.0:39539）")]
		vmc_address: Option<SocketAddr>,
		#[arg(long, value_name = "PORT", hide = true)]
		vmc_port: Option<u16>,
		#[arg(
			long,
			help = "Spout2 送出（Windows）。標準配布は cargo xtask package でSpout2込みビルドを作成。開発手動ビルドは --features spout-sdk と SPOUT2_* / PATH が必要"
		)]
		spout: bool,
		#[arg(long, help = "Spout 送信者名（省略時はプロファイル設定）")]
		spout_name: Option<String>,
		#[arg(long, value_name = "PX", help = "Spout 解像度幅（省略時はウィンドウ幅）")]
		spout_width: Option<u32>,
		#[arg(long, value_name = "PX", help = "Spout 解像度高さ（省略時はウィンドウ高さ）")]
		spout_height: Option<u32>,
		#[arg(long, value_enum, default_value_t = AaMode::Off, help = "Anti-aliasing mode: off / fxaa / smaa / msaa")]
		aa: AaMode,
		#[arg(
			long,
			value_enum,
			default_value_t = TextureResolutionLimit::Off,
			help = "ロード時のテクスチャ長辺上限: off / auto / 8k / 4k / 2k / 1k。offが既定"
		)]
		texture_resolution_limit: TextureResolutionLimit,
		#[arg(
			long,
			value_enum,
			default_value_t = TextureCompressionMode::Balanced,
			help = "テクスチャ圧縮方針: source / balanced / memory / compat。既定はbalanced。旧auto/advancedはbalancedとして読む"
		)]
		texture_compression: TextureCompressionMode,
		#[arg(
			long,
			value_enum,
			default_value_t = TextureMipmapFilter::Mitchell,
			help = "mipmap生成フィルタ: box2x2 / bilinear / bicubic / catmull_rom / lanczos3 / mitchell。既定はmitchell"
		)]
		mipmap_filter: TextureMipmapFilter,
		#[arg(long, value_enum, default_value_t = RenderBackend::Vulkan, help = "wgpu backend: vulkan / dx12 / auto。既定はvulkan")]
		render_backend: RenderBackend,
		#[arg(
			long,
			value_name = "SELECTOR",
			help = "wgpu adapter selector。auto なら従来通りHighPerformance adapterを自動選択"
		)]
		gpu_adapter: Option<String>,
		#[arg(long, value_enum, default_value_t = BlockCompressionEncoder::Gpu, help = "BCn encoder: gpu / cpu。既定はgpu")]
		block_compression_encoder: BlockCompressionEncoder,
		#[arg(
			long,
			default_value_t = 4,
			value_name = "N",
			help = "CPU BCn worker threads。実行時に論理CPU数でclamp"
		)]
		block_compression_cpu_threads: usize,
		#[arg(long, help = "processed texture cacheを無効化（resize/mipmap済みRGBAのディスクキャッシュ）")]
		no_processed_texture_cache: bool,
		#[arg(long, help = "実験的な顔/体テクスチャの肌色合わせを有効化（ロード時処理）")]
		skin_tone_matching: bool,
		#[arg(
			long,
			value_name = "IP:PORT",
			help = "Supervisor runtime status endpoint（通常はSupervisorが指定）"
		)]
		runtime_status_address: Option<SocketAddr>,
		#[arg(
			long,
			value_name = "IP:PORT",
			help = "Supervisor runtime control endpoint（通常はSupervisorが指定）"
		)]
		runtime_control_address: Option<SocketAddr>,
		#[arg(
			long = "runtime-bus-key",
			value_name = "KEY",
			help = "Supervisor runtime IPC Zenoh base key（通常はSupervisorが指定）"
		)]
		runtime_bus_key: Option<String>,
		#[arg(
			long = "no-dynamics",
			alias = "no-spring-bones",
			help = "UNPhysics / UNDynamics シミュレーションを無効化（既定 ON。静止画用途で揺れを完全に止めたいときに指定）"
		)]
		no_dynamics: bool,
		#[arg(
			long,
			value_name = "PATH",
			help = "調査用ログの追記先。--debug-vmc 等と併用。省略時はカテゴリ有効なら stderr のみ"
		)]
		debug_log: Option<PathBuf>,
		#[arg(long, help = "--debug-log 指定時にファイルに加えて標準エラーにも同じ行を出す")]
		debug_stderr: bool,
		#[arg(long, help = "VMC: 受信元・バイト数・OSC デコード失敗時の hex・Humanoid に落ちないボーン名など")]
		debug_vmc: bool,
		#[arg(long, help = "シーン: Humanoid プロファイルのキー・ルートなどを低頻度で記録")]
		debug_scene: bool,
		#[arg(long, help = "モーフ: 式プリセットウェイト要約を低頻度で記録")]
		debug_morph: bool,
		#[arg(long, help = "上記 debug_vmc / debug_scene / debug_morph をまとめて有効化")]
		debug_all: bool,
		#[arg(long, help = "式プリセット・VMC Blend をモーフに適用しない（既定は適用する）")]
		no_expression_morphs: bool,
		#[arg(long, help = "VMC の LeftEye/RightEye 骨変形を適用しない（視線の切り分け用）")]
		no_eye_look: bool,
		#[arg(long, help = "VRM 1.0 LookAt 簡易クランプを無効化（VMC eye 回転をそのまま使う）")]
		no_look_at: bool,
		#[arg(long, help = "LookAt 簡易クランプの yaw/pitch 上限角度（度、既定 30°）", value_name = "DEG")]
		look_at_clamp_deg: Option<f32>,
		#[arg(
			long,
			help = "VMC `/VMC/Ext/Root/Pos` の translation を scene root に加算する（既定 OFF）。フルボディトラッカーで位置移動も載せたい時に ON。"
		)]
		apply_vmc_root_translation: bool,
		#[arg(
			long = "unmotion-zenoh",
			help = "UNMotion/Zenoh で UNMotionFrame を受信する（既定 OFF）。--gltf 必須。"
		)]
		unmotion_zenoh_enabled: bool,
		#[arg(
			long = "unmotion-zenoh-key",
			value_name = "KEY",
			help = "UNMotion/Zenoh の base key (既定 \"un-motion/frame\")。subscribe key は実際には \"<key>/v1\" に展開される。"
		)]
		unmotion_zenoh_key: Option<String>,
		#[arg(
			long = "unmotion-zenoh-connect",
			value_name = "HOST:PORT",
			help = "UNMF/Z PublisherへTCPで直接接続する。省略時は従来どおり自動探索する。"
		)]
		unmotion_zenoh_connect: Option<String>,
		#[arg(
			long = "primary-motion-source",
			value_enum,
			help = "VMC と UNMotion 同時受信時の primary 選択 (既定 vmc)。"
		)]
		primary_motion_source: Option<crate::options::PrimaryMotionSource>,
		#[arg(long, help = "診断用: renderer 内で Head を sin 波 yaw 駆動する。UNMF/Z を経由しない")]
		debug_synthetic_head_motion: bool,
		#[arg(long, default_value_t = 45.0, value_name = "DEG", help = "診断用 Head sin yaw 振幅")]
		debug_synthetic_head_amplitude_deg: f32,
		#[arg(long, default_value_t = 0.5, value_name = "HZ", help = "診断用 Head sin yaw 周波数")]
		debug_synthetic_head_frequency_hz: f32,
		#[arg(long, help = "XYZ デバッグ軸を表示（既定は非表示）")]
		show_axes: bool,
		#[arg(long, help = "起動直後にウィンドウを最小化する（既定は非最小化）")]
		start_minimized: bool,
		#[arg(
			long,
			help = "診断用: UNToon geometry outline 描画を全 skip（一部 VRM で目周辺に肌色寄りの太い outline が出る現象の切り分け用）"
		)]
		disable_geometry_outlines: bool,
		#[arg(long, help = "互換 alias: --disable-geometry-outlines と同じ")]
		disable_mtoon_outlines: bool,
		#[arg(
			long,
			help = "診断用: 全メッシュを不透明 LitLambert + baseColorTexture のみで描画（UNToon/アルファ表現をシェーダ側で無視）"
		)]
		simple_basecolor_only: bool,
		#[arg(long, help = "ロード時にマテリアル名・alphaMode・スキン joint 本数などを stderr に出す")]
		debug_material_dump: bool,
		#[arg(long, help = "スキニングを無効化しメッシュ三角形をバインド姿勢の剛体変形のみで描画")]
		debug_bind_pose: bool,
		#[arg(long, help = "テクスチャを無視してプリミティブごとに異なる単色で描画")]
		debug_primitive_colors: bool,
		#[arg(long, help = "式に加え default モーフウェイトも含めモーフをすべて 0（目の閉じの切り分け）")]
		debug_zero_morphs: bool,
		#[arg(
			long,
			help = "名前が iris/pupil 等に一致するマテリアルをシェーダ上 Opaque 扱いにして MASK discard を避ける"
		)]
		relax_iris_alpha: bool,
		#[arg(
			long,
			help = "ジョイント行列を inv(meshWorld)*joint*IBM ではなく joint*IBM のみに（旧実装・エクスポータ差の確認）"
		)]
		debug_skin_legacy_no_inv_mesh: bool,
		#[arg(long, help = "診断用: UNToon rim lighting 寄与を 0 に固定")]
		debug_disable_rim_lighting: bool,
		#[arg(long, help = "互換 no-op: v1 MToon shading shift 診断キー。v2-UNToon shader では未使用")]
		debug_force_shading_shift_zero: bool,
		#[arg(long, help = "診断用: UNToon matcap / sphere add 寄与を 0 に固定")]
		debug_disable_matcap: bool,
		#[arg(long, help = "診断用: emissive (emissive_factor × emissive_tex) 寄与を 0 に固定")]
		debug_disable_emissive: bool,
		#[arg(
			long,
			help = "診断用: UNToon shade term を base 色で置換（shade_color × shade_tex を base に差し替え）"
		)]
		debug_disable_shade_color: bool,
		#[arg(long, help = "診断用: normalTexture を使わず頂点法線のみで shading / rim を計算")]
		debug_disable_normal_map: bool,
		#[arg(long, help = "診断用: lilToon reflection / specular / gem reflection 寄与を 0 に固定")]
		debug_disable_reflection: bool,
		#[arg(
			long,
			help = "診断用: toon path を base (alb × base_color) のみで早期 return（shading/GI/rim/matcap/emissive 全 skip）"
		)]
		debug_base_texture_only: bool,
		#[arg(long, help = "診断用: lilToon Fur shell pass を完全に無効化")]
		debug_disable_fur: bool,
	}

	let cli = Cli::parse();
	let debug_all = cli.debug_all;
	let mut opts = if let Some(path) = cli.manifest.as_deref() {
		let mut opts = AvatarWindowOptions::default();
		match manifest::RendererManifest::load(path) {
			Ok(manifest) => manifest.apply_to(&mut opts),
			Err(e) => {
				eprintln!("un-avatar-renderer: {e}");
				return Err(RunError::EventLoop(e));
			}
		}
		opts.manifest_path = Some(path.to_path_buf());
		opts
	} else {
		AvatarWindowOptions::default()
	};
	let cli_opts = AvatarWindowOptions {
		title: cli.title,
		decorations: !cli.undecorated,
		transparent: cli.transparent,
		input_passthrough: cli.input_passthrough,
		always_on_top: cli.always_on_top,
		close_hotkey: cli.close_hotkey,
		window_width: cli.window_width,
		window_height: cli.window_height,
		// CLI からは位置指定なし。manifest 経由で指定された場合のみ apply される。
		window_position: None,
		show_fps_in_title: !cli.no_fps_title,
		target_fps: AvatarWindowOptions::default().target_fps,
		bench_frames: cli.bench_frames,
		gltf_path: cli.gltf,
		manifest_path: None,
		wardrobe_set: cli.wardrobe_set,
		wardrobe_props: Default::default(),
		outfit_models: Vec::new(),
		wardrobe_billboard_anchor: AvatarWindowOptions::default().wardrobe_billboard_anchor,
		wardrobe_effect: Default::default(),
		wardrobe_sign: None,
		wardrobe_billboard_y_offset_m: AvatarWindowOptions::default().wardrobe_billboard_y_offset_m,
		wardrobe_bindings: Vec::new(),
		animator_action_ids: Vec::new(),
		animator_action_modes: Default::default(),
		animator_action_values: Default::default(),
		animator_action_transitions: Default::default(),
		animator_bindings: Vec::new(),
		icon_path: cli.icon,
		app_user_model_id: None,
		unaa_z_instance_id: cli.unaa_z_instance_id.clone(),
		vmc_address: cli.vmc_address.or_else(|| cli.vmc_port.map(vmc_addr_from_port)),
		unmotion_zenoh: crate::options::UnmotionZenohOptions {
			enabled: cli.unmotion_zenoh_enabled,
			base_key_expr: cli.unmotion_zenoh_key.clone().unwrap_or_else(|| "un-motion/frame".to_string()),
			connect_address: cli.unmotion_zenoh_connect.clone(),
			subscriptions: Vec::new(),
		},
		synthetic_head_motion: crate::options::SyntheticHeadMotionOptions {
			enabled: cli.debug_synthetic_head_motion,
			amplitude_deg: cli.debug_synthetic_head_amplitude_deg,
			frequency_hz: cli.debug_synthetic_head_frequency_hz,
		},
		audio_link: Default::default(),
		primary_motion_source: cli.primary_motion_source.unwrap_or_default(),
		spout: SpoutWindowOptions {
			enabled: cli.spout,
			name: SpoutWindowOptions::default().name,
			width: cli.spout_width,
			height: cli.spout_height,
		},
		environment_color: EnvironmentColorOptions::default(),
		lighting: LightingOptions::default(),
		bloom: BloomOptions::default(),
		aa: cli.aa,
		contact_parameter_emission: false,
		texture_resolution_limit: cli.texture_resolution_limit,
		texture_compression: cli.texture_compression,
		mipmap_filter: cli.mipmap_filter,
		render_backend: cli.render_backend,
		gpu_adapter: cli.gpu_adapter.clone().and_then(normalize_gpu_adapter_cli_value),
		block_compression_encoder: cli.block_compression_encoder,
		block_compression_cpu_threads: cli.block_compression_cpu_threads.max(1),
		texture_compression_advanced: TextureCompressionAdvancedOptions::default(),
		processed_texture_cache: true,
		skin_tone_matching: cli.skin_tone_matching,
		runtime_status_address: cli.runtime_status_address,
		runtime_control_address: cli.runtime_control_address,
		runtime_bus_key: cli.runtime_bus_key.clone(),
		clear_color: wgpu::Color {
			r: cli.cr,
			g: cli.cg,
			b: cli.cb,
			a: cli.ca,
		},
		dynamics_enabled: !cli.no_dynamics,
		bone_colliders: Default::default(),
		dynamics_physics: DynamicsPhysicsConfig::default(),
		debug: WindowDebugOptions {
			log_path: cli.debug_log.clone(),
			mirror_stderr: cli.debug_stderr,
			vmc: cli.debug_vmc || debug_all,
			scene: cli.debug_scene || debug_all,
			morph: cli.debug_morph || debug_all,
		},
		disable_expression_morphs: cli.no_expression_morphs,
		disable_vmc_eye_look: cli.no_eye_look,
		eye_look_at_clamp_deg: AvatarWindowOptions::default().eye_look_at_clamp_deg,
		apply_vmc_root_translation: cli.apply_vmc_root_translation,
		idle: AvatarWindowOptions::default().idle,
		motion_clips: Vec::new(),
		hand_signs: false,
		input_devices: Default::default(),
		simple_basecolor_only: cli.simple_basecolor_only,
		debug_material_dump: cli.debug_material_dump,
		show_axes: false,
		show_bone_colliders: false,
		camera_locked: false,
		start_minimized: cli.start_minimized,
		disable_geometry_outlines: cli.disable_geometry_outlines || cli.disable_mtoon_outlines,
		debug_disable_rim_lighting: cli.debug_disable_rim_lighting,
		debug_force_shading_shift_zero: cli.debug_force_shading_shift_zero,
		debug_disable_matcap: cli.debug_disable_matcap,
		debug_disable_emissive: cli.debug_disable_emissive,
		debug_disable_shade_color: cli.debug_disable_shade_color,
		debug_disable_normal_map: cli.debug_disable_normal_map,
		debug_base_texture_only: cli.debug_base_texture_only,
		debug_vertex_pick_diagnostics: false,
		initial_camera_state: None,
		mesh_diagnostics: SceneMeshLoadOpts {
			force_simple_basecolor: false,
			debug_bind_pose: cli.debug_bind_pose,
			debug_primitive_colors: cli.debug_primitive_colors,
			debug_zero_morphs: cli.debug_zero_morphs,
			relax_iris_alpha: cli.relax_iris_alpha,
			debug_skin_legacy_no_inv_mesh: cli.debug_skin_legacy_no_inv_mesh,
			disable_geometry_outlines: cli.disable_geometry_outlines || cli.disable_mtoon_outlines,
			debug_disable_rim_lighting: cli.debug_disable_rim_lighting,
			debug_force_shading_shift_zero: cli.debug_force_shading_shift_zero,
			debug_disable_matcap: cli.debug_disable_matcap,
			debug_disable_emissive: cli.debug_disable_emissive,
			debug_disable_shade_color: cli.debug_disable_shade_color,
			debug_disable_normal_map: cli.debug_disable_normal_map,
			debug_disable_reflection: cli.debug_disable_reflection,
			debug_base_texture_only: cli.debug_base_texture_only,
			disable_fur: cli.debug_disable_fur,
			avatar_outline: Default::default(),
			skin_tone_matching: cli.skin_tone_matching,
			mesh_cloth_assist: Default::default(),
			mesh_cloth_assist_categories: un_avatar_skeleton::DynamicsPhysicsConfig::default().normalized().categories,
			dynamic_deforming_node_indices: Default::default(),
		},
		contact_shadow: Default::default(),
		ssao: Default::default(),
	};
	merge_cli_options(&mut opts, cli_opts, cli.spout_name);
	if opts.mesh_diagnostics.disable_fur {
		eprintln!("un-avatar-renderer: diagnostics active: lilToon Fur shell pass disabled");
	}
	if opts.mesh_diagnostics.debug_disable_reflection {
		eprintln!("un-avatar-renderer: diagnostics active: lilToon reflection disabled");
	}
	if cli.no_processed_texture_cache {
		opts.processed_texture_cache = false;
	}
	if cli.no_look_at {
		opts.eye_look_at_clamp_deg = None;
	} else if let Some(deg) = cli.look_at_clamp_deg {
		opts.eye_look_at_clamp_deg = Some(deg);
	}
	if cli.apply_vmc_root_translation {
		opts.apply_vmc_root_translation = true;
	}
	if cli.show_axes {
		opts.show_axes = true;
	}
	if cli.start_minimized {
		opts.start_minimized = true;
	}
	if cli.disable_geometry_outlines || cli.disable_mtoon_outlines {
		opts.disable_geometry_outlines = true;
	}
	if cli.debug_disable_rim_lighting {
		opts.debug_disable_rim_lighting = true;
	}
	if cli.debug_force_shading_shift_zero {
		opts.debug_force_shading_shift_zero = true;
	}
	if cli.debug_disable_matcap {
		opts.debug_disable_matcap = true;
	}
	if cli.debug_disable_emissive {
		opts.debug_disable_emissive = true;
	}
	if cli.debug_disable_shade_color {
		opts.debug_disable_shade_color = true;
	}
	if cli.debug_disable_normal_map {
		opts.debug_disable_normal_map = true;
	}
	if cli.debug_base_texture_only {
		opts.debug_base_texture_only = true;
	}
	if let Some(target_fps) = target_fps_from_env() {
		opts.target_fps = target_fps;
	}
	if cli.validate_startup {
		validate_startup_options(&opts).map_err(RunError::EventLoop)?;
		return Ok(());
	}
	if cli.bench_gpu_scene {
		gpu::warmup_gpu_scene_startup(&opts, gpu::GpuSceneWarmupPurpose::Benchmark).map_err(RunError::EventLoop)?;
		return Ok(());
	}
	if cli.prewarm_scene_cache {
		gpu::warmup_gpu_scene_startup(&opts, gpu::GpuSceneWarmupPurpose::PrewarmSceneCache).map_err(RunError::EventLoop)?;
		return Ok(());
	}
	if cli.prewarm_shaders {
		gpu::prewarm_shader_pipelines(&opts).map_err(RunError::EventLoop)?;
		return Ok(());
	}
	if cli.dump_skin_tone_matching {
		dump_skin_tone_matching(&opts).map_err(RunError::EventLoop)?;
		return Ok(());
	}
	run(opts)
}

fn validate_startup_options(opts: &AvatarWindowOptions) -> Result<(), String> {
	if let Some(path) = opts.gltf_path.as_deref() {
		if !path.is_file() {
			return Err(format!("startup validation: model not found: {}", path.display()));
		}
		model_loader::load_document(
			path,
			opts.wardrobe_set.as_deref(),
			&opts.animator_action_ids,
			&opts.animator_action_values,
			opts.contact_parameter_emission,
			opts.processed_texture_cache,
		)
		.map(|_| ())
		.map_err(|e| format!("startup validation: model import failed: {}: {e}", path.display()))
	} else {
		Ok(())
	}
}

fn normalize_gpu_adapter_cli_value(value: String) -> Option<String> {
	let value = value.trim().to_string();
	if value.is_empty() || value.eq_ignore_ascii_case("auto") {
		None
	} else {
		Some(value)
	}
}

fn standalone_runtime_bus_key_for_manifest(path: &Path) -> String {
	format!("un-avatar/runtime/standalone/{:016x}", stable_manifest_path_hash(path))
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

fn dump_skin_tone_matching(opts: &AvatarWindowOptions) -> Result<(), String> {
	let Some(path) = opts.gltf_path.as_deref() else {
		return Err("skin tone matching dump: --gltf or manifest avatar_path is required".to_string());
	};
	let document = model_loader::load_document(
		path,
		opts.wardrobe_set.as_deref(),
		&opts.animator_action_ids,
		&opts.animator_action_values,
		opts.contact_parameter_emission,
		opts.processed_texture_cache,
	)
	.map_err(|e| format!("skin tone matching dump: model import failed: {}: {e}", path.display()))?;
	let runtime_model = document.runtime_model();
	let Some(scene) = runtime_model.scene() else {
		return Err(format!("skin tone matching dump: model has no scene: {}", path.display()));
	};
	let debug = mesh_pass::skin_tone_matching_debug_for_scene(scene);
	let text = serde_json::to_string_pretty(&debug).map_err(|e| format!("skin tone matching dump: serialize debug: {e}"))?;
	println!("{text}");
	Ok(())
}

fn merge_cli_options(opts: &mut AvatarWindowOptions, cli: AvatarWindowOptions, spout_name: Option<String>) {
	let default = AvatarWindowOptions::default();
	if cli.title != default.title {
		opts.title = cli.title;
	}
	if !cli.decorations {
		opts.decorations = false;
	}
	if cli.transparent {
		opts.transparent = true;
	}
	if cli.input_passthrough {
		opts.input_passthrough = true;
	}
	if cli.always_on_top {
		opts.always_on_top = true;
	}
	if cli.close_hotkey != default.close_hotkey {
		opts.close_hotkey = cli.close_hotkey;
	}
	if cli.window_width != default.window_width {
		opts.window_width = cli.window_width;
	}
	if cli.window_height != default.window_height {
		opts.window_height = cli.window_height;
	}
	if cli.gltf_path.is_some() {
		opts.gltf_path = cli.gltf_path;
	}
	if cli.manifest_path.is_some() {
		opts.manifest_path = cli.manifest_path;
	}
	if cli.wardrobe_set.is_some() {
		opts.wardrobe_set = cli.wardrobe_set;
	}
	if cli.icon_path.is_some() {
		opts.icon_path = cli.icon_path;
	}
	if cli.app_user_model_id.is_some() {
		opts.app_user_model_id = cli.app_user_model_id;
	}
	if cli.unaa_z_instance_id.is_some() {
		opts.unaa_z_instance_id = cli.unaa_z_instance_id;
	}
	if cli.clear_color != default.clear_color {
		opts.clear_color = cli.clear_color;
	}
	if !cli.show_fps_in_title {
		opts.show_fps_in_title = false;
	}
	if cli.bench_frames.is_some() {
		opts.bench_frames = cli.bench_frames;
	}
	if cli.vmc_address.is_some() {
		opts.vmc_address = cli.vmc_address;
	}
	if cli.spout.enabled {
		opts.spout.enabled = true;
	}
	if let Some(name) = spout_name {
		opts.spout.name = name;
	}
	if cli.spout.width.is_some() {
		opts.spout.width = cli.spout.width;
	}
	if cli.spout.height.is_some() {
		opts.spout.height = cli.spout.height;
	}
	if cli.aa != default.aa {
		opts.aa = cli.aa;
	}
	if cli.texture_resolution_limit != default.texture_resolution_limit {
		opts.texture_resolution_limit = cli.texture_resolution_limit;
	}
	if cli.texture_compression != default.texture_compression {
		opts.texture_compression = cli.texture_compression;
	}
	if cli.mipmap_filter != default.mipmap_filter {
		opts.mipmap_filter = cli.mipmap_filter;
	}
	if cli.render_backend != default.render_backend {
		opts.render_backend = cli.render_backend;
	}
	if let Some(gpu_adapter) = cli.gpu_adapter {
		opts.gpu_adapter = Some(gpu_adapter);
	}
	if cli.block_compression_encoder != default.block_compression_encoder {
		opts.block_compression_encoder = cli.block_compression_encoder;
	}
	if cli.block_compression_cpu_threads != default.block_compression_cpu_threads {
		opts.block_compression_cpu_threads = cli.block_compression_cpu_threads.max(1);
	}
	if cli.skin_tone_matching {
		opts.skin_tone_matching = true;
	}
	if cli.runtime_status_address.is_some() {
		opts.runtime_status_address = cli.runtime_status_address;
	}
	if cli.runtime_control_address.is_some() {
		opts.runtime_control_address = cli.runtime_control_address;
	}
	if cli.runtime_bus_key.is_some() {
		opts.runtime_bus_key = cli.runtime_bus_key;
	}
	if opts.runtime_bus_key.is_none() {
		if let Some(manifest_path) = opts.manifest_path.as_deref() {
			opts.runtime_bus_key = Some(standalone_runtime_bus_key_for_manifest(manifest_path));
		}
	}
	if cli.audio_link != default.audio_link {
		opts.audio_link = cli.audio_link;
	}
	// CLI で `--no-dynamics` が指定されたときだけ強制 OFF。指定なしは
	// manifest 値（または既定値 true）をそのまま使う。
	if !cli.dynamics_enabled {
		opts.dynamics_enabled = false;
	}
	if cli.debug.log_path.is_some() {
		opts.debug.log_path = cli.debug.log_path;
	}
	if cli.debug.mirror_stderr {
		opts.debug.mirror_stderr = true;
	}
	if cli.debug.vmc {
		opts.debug.vmc = true;
	}
	if cli.debug.scene {
		opts.debug.scene = true;
	}
	if cli.debug.morph {
		opts.debug.morph = true;
	}
	if cli.disable_expression_morphs {
		opts.disable_expression_morphs = true;
	}
	if cli.disable_vmc_eye_look {
		opts.disable_vmc_eye_look = true;
	}
	// CLI で `--apply-vmc-root-translation` が指定されたら強制 ON。指定なしは
	// manifest 値（または既定値 false）をそのまま使う。OFF への切替は IPC 経由で行う。
	if cli.apply_vmc_root_translation {
		opts.apply_vmc_root_translation = true;
	}
	// `--unmotion-zenoh` 系: CLI が ON にしていれば強制 ON、key が default と異なれば差し替え。
	if cli.unmotion_zenoh.enabled {
		opts.unmotion_zenoh.enabled = true;
	}
	if cli.unmotion_zenoh.base_key_expr != default.unmotion_zenoh.base_key_expr {
		opts.unmotion_zenoh.base_key_expr = cli.unmotion_zenoh.base_key_expr;
	}
	if cli.unmotion_zenoh.connect_address.is_some() {
		opts.unmotion_zenoh.connect_address = cli.unmotion_zenoh.connect_address;
	}
	if cli.synthetic_head_motion.enabled {
		opts.synthetic_head_motion = cli.synthetic_head_motion;
		opts.vmc_address = None;
		opts.unmotion_zenoh.enabled = false;
	}
	if cli.primary_motion_source != default.primary_motion_source {
		opts.primary_motion_source = cli.primary_motion_source;
	}
	if cli.simple_basecolor_only {
		opts.simple_basecolor_only = true;
	}
	if cli.debug_material_dump {
		opts.debug_material_dump = true;
	}
	if cli.mesh_diagnostics.debug_bind_pose {
		opts.mesh_diagnostics.debug_bind_pose = true;
	}
	if cli.mesh_diagnostics.debug_primitive_colors {
		opts.mesh_diagnostics.debug_primitive_colors = true;
	}
	if cli.mesh_diagnostics.debug_zero_morphs {
		opts.mesh_diagnostics.debug_zero_morphs = true;
	}
	if cli.mesh_diagnostics.relax_iris_alpha {
		opts.mesh_diagnostics.relax_iris_alpha = true;
	}
	if cli.mesh_diagnostics.debug_skin_legacy_no_inv_mesh {
		opts.mesh_diagnostics.debug_skin_legacy_no_inv_mesh = true;
	}
	if cli.mesh_diagnostics.debug_disable_reflection {
		opts.mesh_diagnostics.debug_disable_reflection = true;
	}
	if cli.mesh_diagnostics.disable_fur {
		opts.mesh_diagnostics.disable_fur = true;
	}
	if cli.debug_disable_rim_lighting {
		opts.debug_disable_rim_lighting = true;
	}
	if cli.debug_force_shading_shift_zero {
		opts.debug_force_shading_shift_zero = true;
	}
	if cli.debug_disable_matcap {
		opts.debug_disable_matcap = true;
	}
	if cli.debug_disable_emissive {
		opts.debug_disable_emissive = true;
	}
	if cli.debug_disable_shade_color {
		opts.debug_disable_shade_color = true;
	}
	if cli.debug_disable_normal_map {
		opts.debug_disable_normal_map = true;
	}
	if cli.debug_base_texture_only {
		opts.debug_base_texture_only = true;
	}
}

fn vmc_addr_from_port(port: u16) -> SocketAddr {
	SocketAddr::from(([0, 0, 0, 0], port))
}

// Reuse the alpha-cropped preview once. Never sample the desktop or write a portrait to disk.
fn portrait_pixels(frame: &preview::PreviewImage) -> Option<Vec<u8>> {
	let (w, h) = frame.size;
	if w == 0 || h == 0 {
		return None;
	}
	let src = image::RgbaImage::from_raw(w, h, frame.rgba.clone())?;
	let side = w.min(h).min((h / 2).max(1));
	let head = image::imageops::crop_imm(&src, (w - side) / 2, 0, side, side);
	Some(image::imageops::resize(&*head, 64, 64, image::imageops::FilterType::Triangle).into_raw())
}

fn load_window_icon(path: &Path) -> Option<Icon> {
	let image = match image::open(path) {
		Ok(image) => image.into_rgba8(),
		Err(e) => {
			eprintln!("un-avatar-renderer: icon {}: {e}", path.display());
			return None;
		}
	};
	let (width, height) = image.dimensions();
	Icon::from_rgba(image.into_raw(), width, height)
		.map_err(|e| eprintln!("un-avatar-renderer: icon {}: {e}", path.display()))
		.ok()
}

fn load_default_window_icon() -> Option<Icon> {
	let bytes = include_bytes!("../../../assets/brand/un-avatar-artwork-renderer.png");
	let image = match image::load_from_memory(bytes) {
		Ok(image) => image.into_rgba8(),
		Err(e) => {
			eprintln!("un-avatar-renderer: bundled icon: {e}");
			return None;
		}
	};
	let (width, height) = image.dimensions();
	Icon::from_rgba(image.into_raw(), width, height)
		.map_err(|e| eprintln!("un-avatar-renderer: bundled icon: {e}"))
		.ok()
}

#[cfg(test)]
mod tests {
	use std::{
		collections::BTreeMap,
		io::{BufRead, BufReader, Read, Write},
		net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
		path::Path,
		sync::{Arc, Mutex},
		thread,
		time::{Duration, Instant},
	};

	#[cfg(windows)]
	use super::global_hotkey_registrations;
	#[cfg(windows)]
	use super::parse_windows_hotkey;
	use super::{
		ActiveCameraEffect, AvatarOutlineKind, AvatarOutlinePolicy, AvatarWindowOptions, CameraEffectConflictPolicy, CameraEffectPhase,
		CameraEffectRequest, CameraTransitionEasing, CameraTransitionMode, CloseHotkey, RendererControlCommand, RendererControlEvent,
		SCENE_STATE_AVATAR_SCENE, SCENE_STATE_STARTUP_PROGRESS, WINDOW_TITLE_STATUS_MAX_CHARS, WardrobeAssetUploadPlan,
		WardrobeBindingKind, WardrobeBindingOptions, advance_active_camera_effect, avatar_outline_from_control, camera_effect_target,
		camera_state_patch_from_snapshot, compact_window_title_status, gpu, initial_runtime_snapshot, parse_midi_note_event,
		parse_renderer_control_command, parse_unaa_z_camera_effect, patched_camera_state, renderer_startup_frame_role,
		resolve_activate_action_from_menu_path, resolve_camera_effect_transition, runtime_dynamics_warnings,
		standalone_runtime_bus_key_for_manifest, start_runtime_status_server, unaa_z_snapshot_json, validate_camera_effect,
		wardrobe_exit_camera_patch, wardrobe_set_request_matches_active, wardrobe_transition_frame_role,
	};
	use winit::keyboard::{Key, ModifiersState};

	fn reserve_runtime_status_address() -> SocketAddr {
		let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
		listener.local_addr().unwrap()
	}

	#[test]
	fn runtime_dump_morphs_only_is_explicit_and_backward_compatible() {
		for (input, expected) in [
			(r#"{"command":"dump_runtime_state","path":"snapshot.json"}"#, false),
			(
				r#"{"command":"dump_runtime_state","path":"snapshot.json","morphs_only":true}"#,
				true,
			),
		] {
			let RendererControlCommand::DumpRuntimeState { path, morphs_only } = parse_renderer_control_command(input).unwrap() else {
				panic!("wrong command");
			};
			assert_eq!(path, "snapshot.json");
			assert_eq!(morphs_only, expected);
		}
		assert!(parse_renderer_control_command(r#"{"command":"dump_runtime_state","path":"snapshot.json","morphs_only":"true"}"#).is_err());
	}

	#[test]
	fn cli_spout_name_preserves_manifest_unless_explicitly_supplied() {
		let mut opts = AvatarWindowOptions::default();
		opts.spout.name = "usagi diagnostic".into();
		super::merge_cli_options(&mut opts, AvatarWindowOptions::default(), None);
		assert_eq!(opts.spout.name, "usagi diagnostic");
		// Even an explicit name equal to the internal default is an override.
		super::merge_cli_options(&mut opts, AvatarWindowOptions::default(), Some("UN Avatar".into()));
		assert_eq!(opts.spout.name, "UN Avatar");
		super::merge_cli_options(&mut opts, AvatarWindowOptions::default(), Some("UN Avatar Spout".into()));
		assert_eq!(opts.spout.name, "UN Avatar Spout");
	}

	fn connect_runtime_status(address: SocketAddr) -> TcpStream {
		let started = Instant::now();
		loop {
			match TcpStream::connect(address) {
				Ok(stream) => return stream,
				Err(_error) if started.elapsed() < Duration::from_secs(1) => {
					thread::sleep(Duration::from_millis(10));
				}
				Err(error) => panic!("connect runtime status {address}: {error}"),
			}
		}
	}

	fn test_startup_overlay() -> gpu::StartupProgressOverlayFrame {
		gpu::StartupProgressOverlayFrame {
			time_secs: 0.0,
			progress: 0.25,
			phase: 1.0,
			rect_center: [0.0, 0.0],
			rect_half_size: [1.0, 1.0],
		}
	}

	fn test_wardrobe_billboard() -> gpu::WardrobeChangingBillboardFrame {
		gpu::WardrobeChangingBillboardFrame {
			time_secs: 0.0,
			progress: 0.0,
			billboard_center: [0.0, 1.0, 0.0],
			billboard_size: 0.5,
			billboard_view_proj: [[0.0; 4]; 4],
			billboard_camera_pos: [0.0, 0.0, 2.0],
		}
	}

	#[test]
	fn runtime_count_entries_are_bounded_and_sorted() {
		let counts = BTreeMap::from([
			("Body/Back".to_string(), 2),
			("Body/Chest".to_string(), 5),
			("Body/Arm".to_string(), 5),
		]);
		let entries = super::runtime_count_entries(&counts, 2);
		assert_eq!(entries.len(), 2);
		assert_eq!(entries[0].key, "Body/Arm");
		assert_eq!(entries[0].count, 5);
		assert_eq!(entries[1].key, "Body/Chest");
		assert_eq!(entries[1].count, 5);
		let top = super::runtime_top_count_entry(&counts).unwrap();
		assert_eq!(top.key, "Body/Arm");
		assert_eq!(top.count, 5);
	}

	#[test]
	fn runtime_sample_strings_are_bounded_and_unique() {
		let samples = vec![
			"physbone:a".to_string(),
			"physbone:a".to_string(),
			"physbone:b".to_string(),
			"physbone:c".to_string(),
		];

		let out = super::runtime_sample_strings(&samples, 2);

		assert_eq!(out, vec!["physbone:a".to_string(), "physbone:b".to_string()]);
	}

	#[test]
	fn rendered_frame_role_keeps_startup_and_wardrobe_mutually_exclusive() {
		let pending = renderer_startup_frame_role(None, true, false)
			.or_else(|| wardrobe_transition_frame_role(Some(test_wardrobe_billboard())))
			.unwrap_or(gpu::RenderedFrameRole::RuntimeAvatar);
		assert!(
			matches!(
				pending,
				gpu::RenderedFrameRole::RendererStartup(gpu::RendererStartupPresentation { progress_overlay: None })
			),
			"startup-pending frames must remain renderer-local even if a wardrobe billboard is queued"
		);

		let loading = renderer_startup_frame_role(Some(test_startup_overlay()), false, false)
			.or_else(|| wardrobe_transition_frame_role(Some(test_wardrobe_billboard())))
			.unwrap_or(gpu::RenderedFrameRole::RuntimeAvatar);
		assert!(
			matches!(
				loading,
				gpu::RenderedFrameRole::RendererStartup(gpu::RendererStartupPresentation { progress_overlay: Some(_) })
			),
			"startup overlay must not be co-rendered with wardrobe billboard output"
		);

		let failed = renderer_startup_frame_role(None, false, true)
			.or_else(|| wardrobe_transition_frame_role(Some(test_wardrobe_billboard())))
			.unwrap_or(gpu::RenderedFrameRole::RuntimeAvatar);
		assert!(
			matches!(
				failed,
				gpu::RenderedFrameRole::RendererStartup(gpu::RendererStartupPresentation { progress_overlay: None })
			),
			"startup failure presentation is renderer-local and must not fall through to wardrobe output"
		);

		let wardrobe = renderer_startup_frame_role(None, false, false)
			.or_else(|| wardrobe_transition_frame_role(Some(test_wardrobe_billboard())))
			.unwrap_or(gpu::RenderedFrameRole::RuntimeAvatar);
		assert!(matches!(wardrobe, gpu::RenderedFrameRole::WardrobeTransition(_)));

		let runtime = renderer_startup_frame_role(None, false, false)
			.or_else(|| wardrobe_transition_frame_role(None))
			.unwrap_or(gpu::RenderedFrameRole::RuntimeAvatar);
		assert!(matches!(runtime, gpu::RenderedFrameRole::RuntimeAvatar));
	}

	#[test]
	fn wardrobe_transition_frame_skips_runtime_action_evaluation() {
		let startup = gpu::RenderedFrameRole::RendererStartup(gpu::RendererStartupPresentation {
			progress_overlay: Some(test_startup_overlay()),
		});
		let wardrobe = gpu::RenderedFrameRole::WardrobeTransition(gpu::WardrobeTransitionPresentation {
			changing_billboard: test_wardrobe_billboard(),
		});
		assert!(super::should_evaluate_runtime_actions_for_frame(
			&gpu::RenderedFrameRole::RuntimeAvatar
		));
		assert!(super::should_evaluate_runtime_actions_for_frame(&startup));
		assert!(
			!super::should_evaluate_runtime_actions_for_frame(&wardrobe),
			"wardrobe transition billboard frames should not contend with document/action evaluation while the apply worker is active"
		);
	}

	#[test]
	fn wardrobe_billboard_min_visibility_adds_no_wait_after_long_apply() {
		let started_at = Instant::now();
		let before_minimum = started_at + Duration::from_millis(u64::from(super::WARDROBE_TRANSITION_MIN_BILLBOARD_VISIBLE_MS - 1));
		let after_minimum = started_at + Duration::from_millis(u64::from(super::WARDROBE_TRANSITION_MIN_BILLBOARD_VISIBLE_MS));

		assert!(!super::wardrobe_billboard_min_visible_elapsed(Some(started_at), before_minimum));
		assert!(super::wardrobe_billboard_min_visible_elapsed(Some(started_at), after_minimum));
		assert!(super::wardrobe_billboard_min_visible_elapsed(None, started_at));
	}

	#[test]
	fn frame_trace_retains_startup_after_recent_window_rolls_over() {
		let mut trace = super::FrameTraceState {
			path: std::path::PathBuf::new(),
			started_at: std::time::Instant::now(),
			next_seq: 0,
			last_unmotion_received_frames: 0,
			last_motion_applied_frames: 0,
			frames: std::collections::VecDeque::new(),
			startup_frames: Vec::new(),
		};
		let mut pacing = super::FramePacingState::default();
		let timings = super::FrameTimings::default();
		let count = super::FRAME_TRACE_STARTUP_FRAMES + super::FRAME_TRACE_WINDOW_FRAMES + 7;
		for i in 0..count {
			let wall_ms = if i == 0 { 125.0 } else { 16.6667 };
			trace.push(
				"runtime_avatar",
				&timings,
				pacing.push(wall_ms, 0.0, 16.6667),
				i as u64,
				i as u64,
				None,
			);
		}
		assert_eq!(trace.startup_frames.len(), super::FRAME_TRACE_STARTUP_FRAMES);
		assert_eq!(trace.startup_frames[0].seq, 0);
		assert_eq!(trace.startup_frames[0].wall_ms, 125.0);
		assert_eq!(
			trace.startup_frames.last().unwrap().seq,
			(super::FRAME_TRACE_STARTUP_FRAMES - 1) as u64
		);
		assert_eq!(trace.frames.len(), super::FRAME_TRACE_WINDOW_FRAMES);
		assert_eq!(trace.frames.front().unwrap().seq, (count - super::FRAME_TRACE_WINDOW_FRAMES) as u64);
		assert_eq!(trace.frames.back().unwrap().seq, (count - 1) as u64);
	}

	#[test]
	fn frame_pacing_tracks_recent_wall_spikes() {
		let mut pacing = super::FramePacingState::default();
		let spike_threshold_ms = 16.7;
		for _ in 0..super::FRAME_PACING_WINDOW_FRAMES {
			let snapshot = pacing.push(16.6, 0.0, spike_threshold_ms);
			assert_eq!(snapshot.wall_spike_count_recent, 0);
		}
		let snapshot = pacing.push(
			spike_threshold_ms + super::FRAME_PACING_SPIKE_TOLERANCE_MS + 0.1,
			0.0,
			spike_threshold_ms,
		);
		assert_eq!(snapshot.wall_spike_count_recent, 1);
		assert!(snapshot.wall_max_recent_ms > spike_threshold_ms);
		for _ in 0..super::FRAME_PACING_WINDOW_FRAMES {
			let snapshot = pacing.push(16.6, 0.0, spike_threshold_ms);
			if snapshot.wall_spike_count_recent == 0 {
				assert_eq!(snapshot.wall_max_recent_ms, 16.6);
				return;
			}
		}
		panic!("old pacing spike should age out of the recent window");
	}

	#[test]
	fn resumed_marks_startup_before_first_redraw() {
		let source = include_str!("lib.rs");
		let anchor = "fn resumed(&mut self, event_loop: &ActiveEventLoop)";
		let resumed = source.split(anchor).nth(1).expect("resumed method exists");
		let startup = resumed
			.find("self.start_async_model_load(self.event_proxy.clone());")
			.expect("resumed starts async model load");
		let redraw = resumed.find("win.request_redraw();").expect("resumed requests first redraw");
		assert!(
			startup < redraw,
			"startup state must be established before the first redraw so Spout2 never receives a pre-startup runtime frame"
		);
	}

	#[test]
	fn startup_ready_publishes_runtime_action_metadata_before_redraw() {
		let source = include_str!("lib.rs");
		let anchor = "RendererControlEvent::StartupSceneReady { result } =>";
		let startup_ready = source.split(anchor).nth(1).expect("startup ready handler exists");
		let metadata = startup_ready
			.find("self.update_runtime_action_metadata();")
			.expect("startup ready publishes runtime action metadata");
		let tray_refresh = startup_ready
			.find("self.refresh_renderer_tray();")
			.expect("startup ready refreshes renderer tray");
		let spout = startup_ready
			.find("self.update_runtime_spout(self.opts.spout.enabled);")
			.expect("startup ready updates spout status");
		let redraw = startup_ready.find("self.request_redraw();").expect("startup ready requests redraw");
		assert!(
			metadata < tray_refresh && tray_refresh < spout && metadata < redraw,
			"tray-visible wardrobe/runtime actions must be in the runtime snapshot before startup redraw and tray refresh"
		);
	}

	#[test]
	fn runtime_dynamics_warnings_explain_metadata_only_and_disabled_emission() {
		let mut status = initial_runtime_snapshot(&AvatarWindowOptions::default());
		status.dynamics_group_count = 3;
		status.dynamics_enabled_group_count = 0;
		status.dynamics_source_enabled_group_count = 0;
		status.dynamics_enabled_override_count = 0;
		status.dynamics_stretch_limit_group_count = 2;
		status.dynamics_rotation_translation_writeback_group_count = 1;
		status.dynamics_translation_writeback_candidate_count = 1;
		status.dynamics_translation_writeback_target_count = 1;
		status.dynamics_stretch_translation_writeback_group_count = 1;
		status.dynamics_stretch_translation_writeback_target_group_count = 1;
		status.dynamics_groups = vec![crate::gpu::RuntimeDynamicsGroupStatus {
			index: 0,
			source_kind: un_avatar_core::UnaDynamicsSourceKind::VrcPhysBone,
			authored_enabled: true,
			effective_enabled: true,
			resident_in_active_assets: true,
			solver_enabled: true,
			runtime_enabled_override: None,
			source_id: "physbone:hair".to_string(),
			comment: String::new(),
			category: String::new(),
			bone_count: 2,
			visual_target: true,
			skinned_joint_count: 2,
			mesh_subtree_node_count: 0,
			root_node: Some(1),
			root_path: Some("root/hair".to_string()),
			tip_node: Some(2),
			tip_path: Some("root/hair/tip".to_string()),
			stiffness: 0.0,
			pull: 0.0,
			spring: 0.0,
			integration_type: Default::default(),
			drag_force: 0.0,
			gravity_power: 0.0,
			gravity_falloff: 0.0,
			immobile: 0.0,
			immobile_type: Default::default(),
			gravity_dir: [0.0, -1.0, 0.0],
			hit_radius: 0.0,
			hit_radius_sample_count: 0,
			hit_radius_sample_min: None,
			hit_radius_sample_max: None,
			center_node: None,
			center_path: None,
			limit_type: Some("Angle".to_string()),
			limit_rotation: Some([0.0, 0.0, 0.0]),
			max_angle_x: Some(45.0),
			max_angle_z: Some(45.0),
			max_stretch: Some(0.25),
			max_squish: Some(0.0),
			stretch_motion: None,
			max_stretch_sample_has_positive: false,
			max_squish_sample_has_positive: false,
			stretch_motion_sample_has_positive: false,
			writeback_mode: un_avatar_core::UnaDynamicsWritebackMode::RotationTranslation,
			translation_writeback_candidate_count: 1,
			translation_writeback_target_count: 1,
			allow_grabbing: None,
			allow_posing: None,
			interaction_parameter: String::new(),
		}];
		status.dynamics_grabbing_enabled_group_count = 1;
		status.dynamics_posing_enabled_group_count = 2;
		status.dynamics_interaction_hooks = vec![crate::gpu::RuntimeDynamicsInteractionHookStatus {
			group_index: 0,
			source_kind: un_avatar_core::UnaDynamicsSourceKind::VrcPhysBone,
			authored_enabled: true,
			effective_enabled: true,
			source_id: "physbone:hair".to_string(),
			root_path: Some("root/hair".to_string()),
			allow_grabbing: true,
			allow_posing: true,
			parameter: String::new(),
			suffix_parameters: Vec::new(),
			metadata_only: true,
		}];
		status.dynamics_vrc_constraint_ref_count = 4;
		status.dynamics_constraint_refs = vec![crate::gpu::RuntimeDynamicsConstraintRefStatus {
			index: 0,
			source_kind: un_avatar_core::UnaDynamicsSourceKind::VrcPhysBone,
			source_id: "constraint:parent".to_string(),
			target_node: 1,
			target_path: Some("root/target".to_string()),
			source_nodes: vec![0],
			source_paths: vec!["root/source".to_string()],
			constraint_type: "parent".to_string(),
			weight: 1.0,
		}];
		status.dynamics_contact_probe_would_emit_count = 3;
		status.contact_probes = vec![crate::gpu::RuntimeContactProbeStatus {
			index: 0,
			receiver_index: 0,
			sender_index: 1,
			receiver_source_id: "contact:hand".to_string(),
			sender_source_id: "contact:sender".to_string(),
			receiver_node: 1,
			receiver_node_path: Some("root/hand".to_string()),
			sender_node: 2,
			sender_node_path: Some("root/sender".to_string()),
			parameter: "ContactHand".to_string(),
			matched_tags: vec!["Hand".to_string()],
			tag_match: true,
			overlap: true,
			would_emit: true,
			distance: 0.0,
			threshold: 0.1,
			receiver_radius: 0.05,
			sender_radius: 0.05,
			receiver_shape: un_avatar_core::UnaDynamicsColliderShape::Sphere,
			sender_shape: un_avatar_core::UnaDynamicsColliderShape::Sphere,
			approximation: "sphere".to_string(),
		}];
		status.contact_parameter_emission_enabled = false;
		status.dynamics_response_groups = vec![un_avatar_skeleton::DynamicsResponseGroupSummary {
			source_id: "physbone:hair".to_string(),
			category: "hair".to_string(),
			matched_overrides: Vec::new(),
			group_override_applied: false,
			invalid_match_regexes: vec!["broken regex: regex parse error".to_string()],
			joint_count: 1,
			average_rest_response: 0.0,
			min_rest_response: 0.0,
			max_rest_response: 0.0,
			average_pull: 0.0,
			average_stiffness: 0.0,
			average_shape_preservation: 0.0,
			min_shape_preservation: 0.0,
			max_shape_preservation: 0.0,
			average_bounce_response: 0.0,
			min_bounce_response: 0.0,
			max_bounce_response: 0.0,
			average_max_stretch_response: 0.0,
			min_max_stretch_response: 0.0,
			max_max_stretch_response: 0.0,
			average_max_squish_response: 0.0,
			min_max_squish_response: 0.0,
			max_max_squish_response: 0.0,
			average_stretch_motion_response: 0.0,
			min_stretch_motion_response: 0.0,
			max_stretch_motion_response: 0.0,
			average_spring: 0.0,
			average_drag_force: 0.0,
			average_parent_motion_follow: 0.0,
			min_parent_motion_follow: 0.0,
			max_parent_motion_follow: 0.0,
			average_orientation_follow: 0.0,
			..Default::default()
		}];

		let warnings = runtime_dynamics_warnings(&status);
		assert_eq!(warnings.len(), 6);
		assert!(warnings.iter().any(
			|warning| warning.contains("dynamics groups are present but none are currently enabled")
				&& warning.contains("samples=[physbone:hair@root/hair]")
		));
		assert!(warnings.iter().any(
			|warning| warning.contains("dynamics stretch limits are supported as simulation stretch")
				&& warning.contains("writeback_target_groups=1")
				&& warning.contains("physbone:hair@root/hair")
		));
		assert!(
			!warnings
				.iter()
				.any(|warning| warning.contains("dynamics rotation_translation writeback has no safe translation target"))
		);
		assert!(warnings.iter().any(|warning| {
			warning.contains("dynamics grabbing/posing interaction hooks without parameters are metadata-only in the current solver")
				&& warning.contains("samples=[physbone:hair@root/hair]")
		}));
		assert!(warnings.iter().any(|warning| {
			warning.contains("dynamics VRC constraint refs are metadata/reset refs only in the current solver")
				&& warning.contains("samples=[constraint:parent@root/target]")
		}));
		assert!(
			warnings
				.iter()
				.any(|warning| warning.contains("dynamics VRC constraint refs are metadata/reset refs only in the current solver"))
		);
		assert!(warnings.iter().any(
			|warning| warning.contains("dynamics contact probes would emit 3 parameter value(s)")
				&& warning.contains("samples=[contact:hand@root/hand<=contact:sender:ContactHand]")
		));
		assert!(warnings.iter().any(
			|warning| warning.contains("dynamics match override contains invalid regular expression")
				&& warning.contains("broken regex: regex parse error")
		));
	}

	#[test]
	fn compact_window_title_status_collapses_whitespace_and_truncates() {
		assert_eq!(
			compact_window_title_status("  Loading\tmodel\n textures  "),
			"Loading model textures"
		);

		let long = "x".repeat(WINDOW_TITLE_STATUS_MAX_CHARS + 8);
		let compact = compact_window_title_status(long);
		assert_eq!(compact.chars().count(), WINDOW_TITLE_STATUS_MAX_CHARS);
		assert!(compact.ends_with('…'));
	}

	#[test]
	fn runtime_status_server_keeps_one_shot_compatibility() {
		let address = reserve_runtime_status_address();
		let opts = AvatarWindowOptions {
			wardrobe_set: Some(" field_drape ".to_string()),
			..Default::default()
		};
		let status = start_runtime_status_server(address, &opts);
		{
			let mut status = status.lock().unwrap();
			status.wardrobe_asset_upload = WardrobeAssetUploadPlan {
				mode: "draw-scoped-resource-scoped".to_string(),
				total_draw_mesh_primitive_count: 3,
				resident_draw_mesh_primitive_count: 2,
				inactive_draw_mesh_primitive_count: 1,
				total_draw_mesh_buffer_bytes: 3000,
				resident_draw_mesh_buffer_bytes: 2000,
				inactive_draw_mesh_buffer_bytes: 1000,
				total_image_texture_count: 4,
				resident_image_texture_count: 3,
				inactive_image_texture_count: 1,
				draws_using_inactive_image_texture_count: 2,
				active_draws_using_inactive_image_texture_count: 1,
				inactive_image_textures_used_by_active_draw_count: 1,
				inactive_image_textures_used_by_active_draw: vec![3],
				active_draws_using_inactive_cube_texture_count: 1,
				inactive_cube_textures_used_by_active_draw_count: 1,
				inactive_cube_textures_used_by_active_draw: vec![6],
				total_material_slot_count: 5,
				resident_material_slot_count: 4,
				inactive_material_slot_count: 1,
				active_draws_using_inactive_material_slot_count: 1,
				inactive_material_slots_used_by_active_draw_count: 1,
				inactive_material_slots_used_by_active_draw: vec![4],
				pending_image_texture_upload_count: 1,
				pending_cube_texture_upload_count: 1,
				pending_material_slot_upload_count: 1,
				last_mesh_buffer_scoped_load_count: 1,
				last_mesh_buffer_scoped_unload_count: 2,
				scoped_draw_supported: true,
				scoped_upload_supported: true,
				all_resident: false,
				active_residency_gaps_detected: true,
				residency_gap_index_status_limit: 64,
				..Default::default()
			};
			status.runtime_parameter_definitions = vec![un_avatar_core::UnaRuntimeParameterDefinition {
				name: "Outfit".to_string(),
				owner_keys: vec!["action:wardrobe:field_drape".to_string()],
				source_kinds: vec!["action_condition".to_string(), "action_trigger".to_string()],
				value_samples: vec![1.0],
				current_value: Some(1.0),
				transient: false,
				..Default::default()
			}];
			status.runtime_parameter_conflicts = vec![un_avatar_core::UnaRuntimeParameterConflict {
				name: "ContactHand".to_string(),
				reason: "contact_transient_overlaps_action_parameter".to_string(),
				owner_keys: vec!["action:contact-react".to_string(), "contact:hand".to_string()],
				source_kinds: vec!["action_condition".to_string(), "contact_receiver".to_string()],
				value_samples: vec![0.0, 1.0],
			}];
			status.wardrobe_actions = vec![crate::gpu::RuntimeWardrobeActionStatus {
				action_id: "wardrobe:field_drape".to_string(),
				label: "Field Drape".to_string(),
				set_id: "field_drape".to_string(),
				expression_menu_path: Some("Wardrobe/Field Drape".to_string()),
				supervisor_command: Some("field_drape".to_string()),
				parameter_name: Some("Outfit".to_string()),
				parameter_value: Some(1.0),
			}];
			status.runtime_actions = vec![crate::gpu::RuntimeActionStatus {
				action_id: "wardrobe:field_drape".to_string(),
				label: "Field Drape".to_string(),
				effect_count: 5,
				expression_menu_path: Some("Wardrobe/Field Drape".to_string()),
				supervisor_command: Some("field_drape".to_string()),
				parameter_name: Some("Outfit".to_string()),
				parameter_value: Some(1.0),
				condition_parameter_names: vec!["Outfit".to_string()],
				current_condition_state: Some("active".to_string()),
				available: true,
				wardrobe_set_id: Some("field_drape".to_string()),
				target_writes: vec![un_avatar_core::UnaEvaluationRuntimeActionTargetWrite {
					owner_key: "action:wardrobe:field_drape".to_string(),
					action_id: "wardrobe:field_drape".to_string(),
					effect_kind: "node_visibility".to_string(),
					target_kind: un_avatar_core::UnaEvaluationTargetKind::NodeVisibility,
					target_key: "Avatar/Coat".to_string(),
				}],
				node_visibility_effects: vec![crate::gpu::RuntimeActionNodeVisibilityEffectStatus {
					node_index: Some(3),
					path: Some("Avatar/Coat".to_string()),
					visible: true,
					..Default::default()
				}],
				material_property_effects: vec![crate::gpu::RuntimeActionMaterialPropertyEffectStatus {
					property_kind: "color".to_string(),
					material_index: Some(2),
					material_name: Some("Coat".to_string()),
					parameter: "_Color".to_string(),
					color_value: Some([1.0, 0.5, 0.25, 1.0]),
					..Default::default()
				}],
				material_slot_effects: vec![crate::gpu::RuntimeActionMaterialSlotEffectStatus {
					node_index: Some(3),
					path: Some("Avatar/Coat".to_string()),
					primitive_index: Some(0),
					material_index: Some(2),
					material_name: Some("Coat".to_string()),
					..Default::default()
				}],
				expression_weight_effects: vec![crate::gpu::RuntimeActionExpressionWeightEffectStatus {
					name: "Smile".to_string(),
					weight: 0.75,
				}],
				dynamics_enabled_effects: vec![crate::gpu::RuntimeActionDynamicsEnabledEffectStatus {
					source_id: "physbone:hair".to_string(),
					enabled: true,
				}],
				effect_kinds: [
					("node_visibility".to_string(), 1),
					("expression_weight".to_string(), 1),
					("material_color".to_string(), 1),
					("material_slot".to_string(), 1),
					("dynamics_enabled".to_string(), 1),
				]
				.into_iter()
				.collect(),
			}];
			status.runtime_action_target_write_collisions = vec![un_avatar_core::UnaEvaluationTargetWriteCollision {
				target_kind: un_avatar_core::UnaEvaluationTargetKind::NodeVisibility,
				target_key: "Avatar/Coat".to_string(),
				owner_keys: vec!["action:wardrobe:field_drape".to_string(), "action:wardrobe:coat_off".to_string()],
				action_ids: vec!["wardrobe:field_drape".to_string(), "wardrobe:coat_off".to_string()],
				writes: Vec::new(),
			}];
			status.runtime_action_restore_readiness = vec![un_avatar_core::UnaEvaluationRestoreReadiness {
				owner_key: "action:wardrobe:field_drape".to_string(),
				action_id: "wardrobe:field_drape".to_string(),
				effect_kind: "node_visibility".to_string(),
				target_kind: un_avatar_core::UnaEvaluationTargetKind::NodeVisibility,
				target_key: "Avatar/Coat".to_string(),
				restore_target: true,
				current_value_available: true,
				current_value: Some(serde_json::Value::from(true)),
				baseline_required: true,
				ready: false,
				reason: "baseline_not_captured".to_string(),
			}];
			status.runtime_action_restore_baseline_candidates = vec![un_avatar_core::UnaEvaluationRestoreBaselineCandidate {
				owner_key: "action:wardrobe:field_drape".to_string(),
				action_id: "wardrobe:field_drape".to_string(),
				effect_kind: "node_visibility".to_string(),
				target_kind: un_avatar_core::UnaEvaluationTargetKind::NodeVisibility,
				target_key: "Avatar/Coat".to_string(),
				baseline_value: serde_json::Value::from(true),
			}];
			status.runtime_action_restore_baseline_capture_plan = vec![un_avatar_core::UnaEvaluationRestoreBaselineEntry {
				owner_key: "action:wardrobe:field_drape".to_string(),
				target_kind: un_avatar_core::UnaEvaluationTargetKind::NodeVisibility,
				target_key: "Avatar/Coat".to_string(),
				baseline_value: serde_json::Value::from(true),
				source_action_ids: vec!["wardrobe:field_drape".to_string()],
				source_effect_kinds: vec!["node_visibility".to_string()],
			}];
			status.runtime_action_restore_apply_plan = vec![un_avatar_core::UnaEvaluationRestoreApplyEntry {
				owner_key: "action:wardrobe:field_drape".to_string(),
				action_id: "wardrobe:field_drape".to_string(),
				condition_state: Some("inactive".to_string()),
				target_kind: un_avatar_core::UnaEvaluationTargetKind::NodeVisibility,
				target_key: "Avatar/Coat".to_string(),
				baseline_value: Some(serde_json::Value::from(true)),
				current_value_available: true,
				current_value: Some(serde_json::Value::from(false)),
				ready: true,
				reason: "ready".to_string(),
			}];
			status.menu_action_candidates = vec![crate::gpu::RuntimeMenuActionCandidateStatus {
				menu_component_index: 2,
				menu_key: "component:2".to_string(),
				menu_path: vec!["Wardrobe".to_string()],
				menu_path_truncated: false,
				menu_label: Some("Wardrobe".to_string()),
				control_type: None,
				parameter_name: "Outfit".to_string(),
				parameter_value: 1.0,
				action_id: "wardrobe:field_drape".to_string(),
				action_label: "Field Drape".to_string(),
				match_kind: "trigger".to_string(),
				inverted: false,
				available: true,
				effect_count: 4,
				effect_kinds: [
					("node_visibility".to_string(), 1),
					("expression_weight".to_string(), 2),
					("material_color".to_string(), 1),
					("material_scalar".to_string(), 1),
				]
				.into_iter()
				.collect(),
				wardrobe_set_ids: vec!["field_drape".to_string()],
			}];
			status.menu_wardrobe_candidates = vec![crate::gpu::RuntimeMenuWardrobeCandidateStatus {
				menu_component_index: 2,
				menu_key: "component:2".to_string(),
				menu_path: vec!["Wardrobe".to_string()],
				menu_path_truncated: false,
				menu_label: Some("Wardrobe".to_string()),
				action_id: "wardrobe:field_drape".to_string(),
				wardrobe_set_id: "field_drape".to_string(),
				match_kind: "trigger".to_string(),
				inverted: false,
			}];
			status.contact_parameter_declarations = vec![crate::gpu::RuntimeContactParameterDeclarationStatus {
				owner_key: "contact:hand".to_string(),
				source_id: "contact:hand".to_string(),
				node: 1,
				node_path: Some("root/receiver".to_string()),
				parameter: "ContactHand".to_string(),
				collision_tags: vec!["Hand".to_string(), "Interact".to_string()],
			}];
			status.contact_parameter_emission_enabled = true;
			status.contact_parameter_emissions = vec![crate::gpu::RuntimeContactParameterEmissionStatus {
				owner_key: "contact:hand".to_string(),
				source_id: "contact:hand".to_string(),
				receiver_index: 0,
				receiver_node: 1,
				receiver_node_path: Some("root/receiver".to_string()),
				parameter: "ContactHand".to_string(),
				value: 1.0,
				emitted: true,
				sender_source_ids: vec!["contact:sender".to_string()],
			}];
			status.contact_probes = vec![crate::gpu::RuntimeContactProbeStatus {
				index: 0,
				receiver_index: 0,
				sender_index: 1,
				receiver_source_id: "contact:hand".to_string(),
				sender_source_id: "contact:sender".to_string(),
				receiver_node: 1,
				receiver_node_path: Some("root/receiver".to_string()),
				sender_node: 2,
				sender_node_path: Some("root/sender".to_string()),
				parameter: "ContactHand".to_string(),
				matched_tags: vec!["Hand".to_string()],
				tag_match: true,
				overlap: true,
				would_emit: true,
				distance: 0.07,
				threshold: 0.09,
				receiver_radius: 0.05,
				sender_radius: 0.04,
				receiver_shape: un_avatar_core::UnaDynamicsColliderShape::Sphere,
				sender_shape: un_avatar_core::UnaDynamicsColliderShape::Sphere,
				approximation: "sphere".to_string(),
			}];
			status.dynamics_contact_count = 2;
			status.dynamics_vrc_contact_sender_count = 1;
			status.dynamics_vrc_contact_receiver_count = 1;
			status.dynamics_collider_count = 1;
			status.dynamics_vrc_physbone_collider_count = 1;
			status.dynamics_contact_parameter_declaration_count = 1;
			status.dynamics_contact_probe_count = 1;
			status.dynamics_contact_probe_would_emit_count = 1;
			status.dynamics_contact_parameter_emission_count = 1;
			status.dynamics_contact_parameter_emitted_count = 1;
			status.dynamics_contact_parameter_reset_to_zero_count = 0;
			status.dynamics_groups = vec![crate::gpu::RuntimeDynamicsGroupStatus {
				index: 0,
				source_kind: un_avatar_core::UnaDynamicsSourceKind::VrcPhysBone,
				authored_enabled: false,
				effective_enabled: true,
				resident_in_active_assets: true,
				solver_enabled: true,
				runtime_enabled_override: Some(true),
				source_id: "physbone:hair".to_string(),
				comment: "Hair".to_string(),
				category: "secondary".to_string(),
				bone_count: 3,
				visual_target: true,
				skinned_joint_count: 3,
				mesh_subtree_node_count: 1,
				root_node: Some(1),
				root_path: Some("root/hair".to_string()),
				tip_node: Some(3),
				tip_path: Some("root/hair/tip".to_string()),
				stiffness: 0.35,
				pull: 0.35,
				spring: 0.0,
				integration_type: Default::default(),
				drag_force: 0.2,
				gravity_power: 0.1,
				gravity_falloff: 0.0,
				immobile: 0.0,
				immobile_type: Default::default(),
				gravity_dir: [0.0, -1.0, 0.0],
				hit_radius: 0.04,
				hit_radius_sample_count: 2,
				hit_radius_sample_min: Some(0.02),
				hit_radius_sample_max: Some(0.04),
				center_node: Some(0),
				center_path: Some("root".to_string()),
				limit_type: Some("Angle".to_string()),
				limit_rotation: Some([0.0, 0.0, 0.0]),
				max_angle_x: Some(45.0),
				max_angle_z: Some(30.0),
				max_stretch: Some(0.0),
				max_squish: Some(0.0),
				stretch_motion: None,
				max_stretch_sample_has_positive: false,
				max_squish_sample_has_positive: false,
				stretch_motion_sample_has_positive: false,
				writeback_mode: Default::default(),
				translation_writeback_candidate_count: 0,
				translation_writeback_target_count: 0,
				allow_grabbing: Some(true),
				allow_posing: Some(false),
				interaction_parameter: "HairPB".to_string(),
			}];
			status.dynamics_response_categories = vec![un_avatar_skeleton::DynamicsResponseCategorySummary {
				category: "hair".to_string(),
				group_count: 1,
				joint_count: 3,
				visual_target_group_count: 1,
				nonvisual_group_count: 0,
				visible_skinned_joint_count: 3,
				visible_mesh_subtree_node_count: 1,
				matched_override_group_count: 1,
				group_override_group_count: 1,
				average_rest_response: 0.35,
				min_rest_response: 0.20,
				max_rest_response: 0.45,
				average_pull: 0.35,
				average_stiffness: 0.35,
				average_shape_preservation: 0.34,
				min_shape_preservation: 0.18,
				max_shape_preservation: 0.42,
				average_bounce_response: 0.2,
				min_bounce_response: 0.1,
				max_bounce_response: 0.3,
				average_max_stretch_response: 0.25,
				min_max_stretch_response: 0.1,
				max_max_stretch_response: 0.4,
				average_max_squish_response: 0.05,
				min_max_squish_response: 0.0,
				max_max_squish_response: 0.1,
				average_stretch_motion_response: 0.6,
				min_stretch_motion_response: 0.4,
				max_stretch_motion_response: 0.8,
				average_spring: 0.2,
				average_drag_force: 0.2,
				average_parent_motion_follow: 0.5,
				min_parent_motion_follow: 0.3,
				max_parent_motion_follow: 0.7,
				average_orientation_follow: 0.17,
				..Default::default()
			}];
			status.dynamics_response_groups = vec![un_avatar_skeleton::DynamicsResponseGroupSummary {
				source_id: "physbone:hair".to_string(),
				category: "hair".to_string(),
				matched_overrides: vec!["soft hair".to_string()],
				group_override_applied: true,
				invalid_match_regexes: vec!["broken regex: regex parse error".to_string()],
				joint_count: 3,
				average_rest_response: 0.35,
				min_rest_response: 0.20,
				max_rest_response: 0.45,
				average_pull: 0.35,
				average_stiffness: 0.35,
				average_shape_preservation: 0.34,
				min_shape_preservation: 0.18,
				max_shape_preservation: 0.42,
				average_bounce_response: 0.2,
				min_bounce_response: 0.1,
				max_bounce_response: 0.3,
				average_max_stretch_response: 0.25,
				min_max_stretch_response: 0.1,
				max_max_stretch_response: 0.4,
				average_max_squish_response: 0.05,
				min_max_squish_response: 0.0,
				max_max_squish_response: 0.1,
				average_stretch_motion_response: 0.6,
				min_stretch_motion_response: 0.4,
				max_stretch_motion_response: 0.8,
				average_spring: 0.2,
				average_drag_force: 0.2,
				average_parent_motion_follow: 0.5,
				min_parent_motion_follow: 0.3,
				max_parent_motion_follow: 0.7,
				average_orientation_follow: 0.17,
				..Default::default()
			}];
			status.dynamics_interaction_hooks = vec![crate::gpu::RuntimeDynamicsInteractionHookStatus {
				group_index: 0,
				source_kind: un_avatar_core::UnaDynamicsSourceKind::VrcPhysBone,
				authored_enabled: false,
				effective_enabled: true,
				source_id: "physbone:hair".to_string(),
				root_path: Some("root/hair".to_string()),
				allow_grabbing: true,
				allow_posing: false,
				parameter: "HairPB".to_string(),
				suffix_parameters: un_avatar_core::UNA_PHYSBONE_PARAMETER_SUFFIXES
					.iter()
					.map(|suffix| format!("HairPB{suffix}"))
					.collect(),
				metadata_only: true,
			}];
			status.dynamics_colliders = vec![crate::gpu::RuntimeDynamicsColliderStatus {
				index: 0,
				source_kind: un_avatar_core::UnaDynamicsSourceKind::VrcPhysBone,
				source_id: "physbone:hair".to_string(),
				collider_path: "root/collider".to_string(),
				node: 5,
				node_path: Some("root/collider".to_string()),
				shape: un_avatar_core::UnaDynamicsColliderShape::Capsule,
				radius: 0.08,
				height: 0.24,
				position: [0.0, 0.1, 0.0],
				rotation: [0.0, 0.0, 0.0, 1.0],
				inside_bounds: true,
			}];
			status.dynamics_constraint_refs = vec![crate::gpu::RuntimeDynamicsConstraintRefStatus {
				index: 0,
				source_kind: un_avatar_core::UnaDynamicsSourceKind::VrcPhysBone,
				source_id: "constraint:parent".to_string(),
				target_node: 4,
				target_path: Some("root/target".to_string()),
				source_nodes: vec![1, 2],
				source_paths: vec!["root/source-a".to_string(), "root/source-b".to_string()],
				constraint_type: "parent".to_string(),
				weight: 0.75,
			}];
			status.dynamics_constraint_ref_count = 3;
			status.dynamics_vrc_constraint_ref_count = 2;
			status.scene_node_constraint_count = 5;
			status.scene_parent_constraint_count = 4;
			status.scene_parent_constraint_source_count = 7;
			status.scene_parent_constraint_multi_source_count = 2;
			status.dynamics_limit_group_count = 4;
			status.dynamics_angle_limit_group_count = 3;
			status.dynamics_stretch_limit_group_count = 1;
			status.dynamics_grabbing_enabled_group_count = 2;
			status.dynamics_posing_enabled_group_count = 1;
			status.dynamics_warnings = runtime_dynamics_warnings(&status);
		}
		let mut stream = connect_runtime_status(address);
		let mut text = String::new();
		stream.read_to_string(&mut text).unwrap();

		let snapshot: serde_json::Value = serde_json::from_str(&text).unwrap();
		assert_eq!(snapshot.get("connected").and_then(|value| value.as_bool()), Some(true));
		assert_eq!(snapshot.get("protocol").and_then(|value| value.as_str()), Some("local-tcp-json-v2"));
		assert_eq!(
			snapshot.get("scene_state").and_then(|value| value.as_str()),
			Some(SCENE_STATE_STARTUP_PROGRESS)
		);
		assert_eq!(
			snapshot.get("active_wardrobe_set").and_then(|value| value.as_str()),
			Some("field_drape")
		);
		assert_eq!(snapshot.get("dynamics_contact_count").and_then(|value| value.as_u64()), Some(2));
		assert_eq!(
			snapshot.get("dynamics_vrc_contact_sender_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			snapshot.get("dynamics_vrc_contact_receiver_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			snapshot
				.get("dynamics_contact_parameter_declaration_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		let declarations = snapshot
			.get("contact_parameter_declarations")
			.and_then(|value| value.as_array())
			.expect("contact parameter declarations");
		assert_eq!(declarations.len(), 1);
		assert_eq!(
			declarations[0].get("owner_key").and_then(|value| value.as_str()),
			Some("contact:hand")
		);
		assert_eq!(
			declarations[0].get("parameter").and_then(|value| value.as_str()),
			Some("ContactHand")
		);
		assert_eq!(
			declarations[0].get("node_path").and_then(|value| value.as_str()),
			Some("root/receiver")
		);
		assert_eq!(
			snapshot.get("contact_parameter_emission_enabled").and_then(|value| value.as_bool()),
			Some(true)
		);
		assert_eq!(
			snapshot
				.get("dynamics_contact_parameter_emission_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			snapshot
				.get("dynamics_contact_parameter_emitted_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		let emissions = snapshot
			.get("contact_parameter_emissions")
			.and_then(|value| value.as_array())
			.expect("contact parameter emissions");
		assert_eq!(emissions.len(), 1);
		assert_eq!(emissions[0].get("parameter").and_then(|value| value.as_str()), Some("ContactHand"));
		assert_eq!(emissions[0].get("value").and_then(|value| value.as_f64()), Some(1.0));
		assert_eq!(emissions[0].get("emitted").and_then(|value| value.as_bool()), Some(true));
		assert_eq!(
			snapshot.get("dynamics_contact_probe_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			snapshot
				.get("dynamics_contact_probe_would_emit_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		let dynamics_groups = snapshot
			.get("dynamics_groups")
			.and_then(|value| value.as_array())
			.expect("dynamics groups");
		assert_eq!(dynamics_groups.len(), 1);
		assert_eq!(
			dynamics_groups[0].get("source_id").and_then(|value| value.as_str()),
			Some("physbone:hair")
		);
		assert_eq!(
			dynamics_groups[0].get("root_path").and_then(|value| value.as_str()),
			Some("root/hair")
		);
		assert_eq!(
			dynamics_groups[0].get("tip_path").and_then(|value| value.as_str()),
			Some("root/hair/tip")
		);
		assert_eq!(
			dynamics_groups[0].get("category").and_then(|value| value.as_str()),
			Some("secondary")
		);
		assert_eq!(
			dynamics_groups[0].get("effective_enabled").and_then(|value| value.as_bool()),
			Some(true)
		);
		assert_eq!(
			dynamics_groups[0].get("visual_target").and_then(|value| value.as_bool()),
			Some(true)
		);
		assert_eq!(
			dynamics_groups[0].get("skinned_joint_count").and_then(|value| value.as_u64()),
			Some(3)
		);
		assert_eq!(
			dynamics_groups[0].get("mesh_subtree_node_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			dynamics_groups[0].get("runtime_enabled_override").and_then(|value| value.as_bool()),
			Some(true)
		);
		assert_eq!(
			dynamics_groups[0].get("writeback_mode").and_then(|value| value.as_str()),
			Some("rotation_only")
		);
		assert_eq!(
			dynamics_groups[0]
				.get("translation_writeback_candidate_count")
				.and_then(|value| value.as_u64()),
			Some(0)
		);
		assert_eq!(
			dynamics_groups[0]
				.get("translation_writeback_target_count")
				.and_then(|value| value.as_u64()),
			Some(0)
		);
		assert_eq!(
			dynamics_groups[0].get("allow_grabbing").and_then(|value| value.as_bool()),
			Some(true)
		);
		assert_eq!(
			dynamics_groups[0].get("hit_radius_sample_count").and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(
			dynamics_groups[0].get("hit_radius_sample_min").and_then(|value| value.as_f64()),
			Some(0.02)
		);
		assert_eq!(
			dynamics_groups[0].get("hit_radius_sample_max").and_then(|value| value.as_f64()),
			Some(0.04)
		);
		let response_categories = snapshot
			.get("dynamics_response_categories")
			.and_then(|value| value.as_array())
			.expect("dynamics response categories");
		assert_eq!(response_categories.len(), 1);
		assert_eq!(
			response_categories[0].get("category").and_then(|value| value.as_str()),
			Some("hair")
		);
		assert_eq!(
			response_categories[0].get("average_rest_response").and_then(|value| value.as_f64()),
			Some(0.35)
		);
		assert_eq!(
			response_categories[0]
				.get("visual_target_group_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			response_categories[0]
				.get("visible_skinned_joint_count")
				.and_then(|value| value.as_u64()),
			Some(3)
		);
		assert_eq!(
			response_categories[0]
				.get("visible_mesh_subtree_node_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			response_categories[0]
				.get("matched_override_group_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			response_categories[0]
				.get("group_override_group_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			response_categories[0].get("min_rest_response").and_then(|value| value.as_f64()),
			Some(0.20)
		);
		assert_eq!(
			response_categories[0]
				.get("average_parent_motion_follow")
				.and_then(|value| value.as_f64()),
			Some(0.5)
		);
		assert_eq!(
			response_categories[0]
				.get("average_max_stretch_response")
				.and_then(|value| value.as_f64()),
			Some(0.25)
		);
		assert_eq!(
			response_categories[0]
				.get("average_stretch_motion_response")
				.and_then(|value| value.as_f64()),
			Some(0.6)
		);
		assert_eq!(
			response_categories[0]
				.get("average_orientation_follow")
				.and_then(|value| value.as_f64()),
			Some(0.17)
		);
		let response_groups = snapshot
			.get("dynamics_response_groups")
			.and_then(|value| value.as_array())
			.expect("dynamics response groups");
		assert_eq!(response_groups.len(), 1);
		assert_eq!(
			response_groups[0].get("source_id").and_then(|value| value.as_str()),
			Some("physbone:hair")
		);
		assert_eq!(
			response_groups[0]
				.get("matched_overrides")
				.and_then(|value| value.as_array())
				.and_then(|items| items.first())
				.and_then(|value| value.as_str()),
			Some("soft hair")
		);
		assert_eq!(
			response_groups[0].get("group_override_applied").and_then(|value| value.as_bool()),
			Some(true)
		);
		assert_eq!(
			response_groups[0]
				.get("invalid_match_regexes")
				.and_then(|value| value.as_array())
				.and_then(|items| items.first())
				.and_then(|value| value.as_str()),
			Some("broken regex: regex parse error")
		);
		assert_eq!(
			response_groups[0].get("average_bounce_response").and_then(|value| value.as_f64()),
			Some(0.2)
		);
		assert_eq!(
			response_groups[0].get("max_bounce_response").and_then(|value| value.as_f64()),
			Some(0.3)
		);
		assert_eq!(
			response_groups[0]
				.get("average_max_stretch_response")
				.and_then(|value| value.as_f64()),
			Some(0.25)
		);
		assert_eq!(
			response_groups[0]
				.get("average_stretch_motion_response")
				.and_then(|value| value.as_f64()),
			Some(0.6)
		);
		assert_eq!(
			response_groups[0]
				.get("average_shape_preservation")
				.and_then(|value| value.as_f64()),
			Some(0.34)
		);
		let interaction_hooks = snapshot
			.get("dynamics_interaction_hooks")
			.and_then(|value| value.as_array())
			.expect("dynamics interaction hooks");
		assert_eq!(interaction_hooks.len(), 1);
		assert_eq!(
			interaction_hooks[0].get("parameter").and_then(|value| value.as_str()),
			Some("HairPB")
		);
		assert_eq!(
			interaction_hooks[0].get("metadata_only").and_then(|value| value.as_bool()),
			Some(true)
		);
		let suffix_parameters = interaction_hooks[0]
			.get("suffix_parameters")
			.and_then(|value| value.as_array())
			.expect("suffix parameters");
		assert!(suffix_parameters.iter().any(|value| value.as_str() == Some("HairPB_IsGrabbed")));
		let dynamics_colliders = snapshot
			.get("dynamics_colliders")
			.and_then(|value| value.as_array())
			.expect("dynamics colliders");
		assert_eq!(dynamics_colliders.len(), 1);
		assert_eq!(
			dynamics_colliders[0].get("source_id").and_then(|value| value.as_str()),
			Some("physbone:hair")
		);
		assert_eq!(
			dynamics_colliders[0].get("node_path").and_then(|value| value.as_str()),
			Some("root/collider")
		);
		assert_eq!(dynamics_colliders[0].get("shape").and_then(|value| value.as_str()), Some("capsule"));
		assert_eq!(
			dynamics_colliders[0].get("inside_bounds").and_then(|value| value.as_bool()),
			Some(true)
		);
		let probes = snapshot
			.get("contact_probes")
			.and_then(|value| value.as_array())
			.expect("contact probes");
		assert_eq!(probes.len(), 1);
		assert_eq!(probes[0].get("parameter").and_then(|value| value.as_str()), Some("ContactHand"));
		assert_eq!(
			probes[0].get("receiver_node_path").and_then(|value| value.as_str()),
			Some("root/receiver")
		);
		assert_eq!(
			probes[0].get("sender_node_path").and_then(|value| value.as_str()),
			Some("root/sender")
		);
		assert_eq!(probes[0].get("would_emit").and_then(|value| value.as_bool()), Some(true));
		assert_eq!(
			snapshot.get("dynamics_constraint_ref_count").and_then(|value| value.as_u64()),
			Some(3)
		);
		let constraint_refs = snapshot
			.get("dynamics_constraint_refs")
			.and_then(|value| value.as_array())
			.expect("dynamics constraint refs");
		assert_eq!(constraint_refs.len(), 1);
		assert_eq!(
			constraint_refs[0].get("source_id").and_then(|value| value.as_str()),
			Some("constraint:parent")
		);
		assert_eq!(
			constraint_refs[0].get("constraint_type").and_then(|value| value.as_str()),
			Some("parent")
		);
		assert_eq!(
			constraint_refs[0].get("target_path").and_then(|value| value.as_str()),
			Some("root/target")
		);
		assert_eq!(
			snapshot.get("dynamics_vrc_constraint_ref_count").and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(
			snapshot.get("scene_node_constraint_count").and_then(|value| value.as_u64()),
			Some(5)
		);
		assert_eq!(
			snapshot.get("scene_parent_constraint_count").and_then(|value| value.as_u64()),
			Some(4)
		);
		assert_eq!(
			snapshot
				.get("scene_parent_constraint_source_count")
				.and_then(|value| value.as_u64()),
			Some(7)
		);
		assert_eq!(
			snapshot
				.get("scene_parent_constraint_multi_source_count")
				.and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(snapshot.get("dynamics_limit_group_count").and_then(|value| value.as_u64()), Some(4));
		assert_eq!(
			snapshot.get("dynamics_angle_limit_group_count").and_then(|value| value.as_u64()),
			Some(3)
		);
		assert_eq!(
			snapshot.get("dynamics_stretch_limit_group_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			snapshot
				.get("dynamics_rotation_translation_writeback_group_count")
				.and_then(|value| value.as_u64()),
			Some(0)
		);
		assert_eq!(
			snapshot
				.get("dynamics_translation_writeback_candidate_count")
				.and_then(|value| value.as_u64()),
			Some(0)
		);
		assert_eq!(
			snapshot
				.get("dynamics_translation_writeback_target_count")
				.and_then(|value| value.as_u64()),
			Some(0)
		);
		assert_eq!(
			snapshot
				.get("dynamics_stretch_translation_writeback_group_count")
				.and_then(|value| value.as_u64()),
			Some(0)
		);
		assert_eq!(
			snapshot
				.get("dynamics_stretch_translation_writeback_target_group_count")
				.and_then(|value| value.as_u64()),
			Some(0)
		);
		let dynamics_warnings = snapshot
			.get("dynamics_warnings")
			.and_then(|value| value.as_array())
			.expect("dynamics warnings");
		assert_eq!(dynamics_warnings.len(), 4);
		assert!(dynamics_warnings.iter().any(|warning| {
			warning
				.as_str()
				.is_some_and(|warning| warning.contains("dynamics stretch limits are supported as simulation stretch"))
		}));
		assert!(dynamics_warnings.iter().any(|warning| warning.as_str().is_some_and(|warning| {
			warning.contains("dynamics grabbing/posing interaction hooks without parameters are metadata-only in the current solver")
		})));
		assert!(dynamics_warnings.iter().any(|warning| {
			warning
				.as_str()
				.is_some_and(|warning| warning.contains("dynamics VRC constraint refs are metadata/reset refs only in the current solver"))
		}));
		assert!(dynamics_warnings.iter().any(|warning| {
			warning
				.as_str()
				.is_some_and(|warning| warning.contains("dynamics match override contains invalid regular expression"))
		}));
		assert_eq!(
			snapshot
				.get("dynamics_grabbing_enabled_group_count")
				.and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(
			snapshot.get("dynamics_posing_enabled_group_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert!(snapshot.get("active_asset_groups").is_none());
		let upload = snapshot.get("wardrobe_asset_upload").expect("wardrobe asset upload status");
		assert_eq!(
			upload.get("mode").and_then(|value| value.as_str()),
			Some("draw-scoped-resource-scoped")
		);
		assert_eq!(
			upload.get("total_draw_mesh_primitive_count").and_then(|value| value.as_u64()),
			Some(3)
		);
		assert_eq!(
			upload.get("resident_draw_mesh_primitive_count").and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(
			upload.get("inactive_draw_mesh_primitive_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload.get("total_draw_mesh_buffer_bytes").and_then(|value| value.as_u64()),
			Some(3000)
		);
		assert_eq!(
			upload.get("resident_draw_mesh_buffer_bytes").and_then(|value| value.as_u64()),
			Some(2000)
		);
		assert_eq!(
			upload.get("inactive_draw_mesh_buffer_bytes").and_then(|value| value.as_u64()),
			Some(1000)
		);
		assert_eq!(upload.get("total_image_texture_count").and_then(|value| value.as_u64()), Some(4));
		assert_eq!(upload.get("resident_image_texture_count").and_then(|value| value.as_u64()), Some(3));
		assert_eq!(upload.get("inactive_image_texture_count").and_then(|value| value.as_u64()), Some(1));
		assert_eq!(
			upload
				.get("draws_using_inactive_image_texture_count")
				.and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(
			upload
				.get("active_draws_using_inactive_image_texture_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload
				.get("inactive_image_textures_used_by_active_draw_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload
				.get("inactive_image_textures_used_by_active_draw")
				.and_then(|value| value.as_array())
				.map(|values| values.iter().filter_map(|value| value.as_u64()).collect::<Vec<_>>()),
			Some(vec![3])
		);
		assert_eq!(
			upload
				.get("active_draws_using_inactive_cube_texture_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload
				.get("inactive_cube_textures_used_by_active_draw_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload
				.get("inactive_cube_textures_used_by_active_draw")
				.and_then(|value| value.as_array())
				.map(|values| values.iter().filter_map(|value| value.as_u64()).collect::<Vec<_>>()),
			Some(vec![6])
		);
		assert_eq!(upload.get("total_material_slot_count").and_then(|value| value.as_u64()), Some(5));
		assert_eq!(upload.get("resident_material_slot_count").and_then(|value| value.as_u64()), Some(4));
		assert_eq!(upload.get("inactive_material_slot_count").and_then(|value| value.as_u64()), Some(1));
		assert_eq!(
			upload
				.get("active_draws_using_inactive_material_slot_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload
				.get("inactive_material_slots_used_by_active_draw_count")
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload
				.get("inactive_material_slots_used_by_active_draw")
				.and_then(|value| value.as_array())
				.map(|values| values.iter().filter_map(|value| value.as_u64()).collect::<Vec<_>>()),
			Some(vec![4])
		);
		assert_eq!(
			upload.get("pending_image_texture_upload_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload.get("pending_cube_texture_upload_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload.get("pending_material_slot_upload_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload.get("last_mesh_buffer_scoped_load_count").and_then(|value| value.as_u64()),
			Some(1)
		);
		assert_eq!(
			upload.get("last_mesh_buffer_scoped_unload_count").and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(upload.get("scoped_draw_supported").and_then(|value| value.as_bool()), Some(true));
		assert_eq!(upload.get("scoped_upload_supported").and_then(|value| value.as_bool()), Some(true));
		assert_eq!(upload.get("all_resident").and_then(|value| value.as_bool()), Some(false));
		assert_eq!(
			upload.get("active_residency_gaps_detected").and_then(|value| value.as_bool()),
			Some(true)
		);
		assert_eq!(
			upload.get("residency_gap_index_status_limit").and_then(|value| value.as_u64()),
			Some(64)
		);
		let parameter_definitions = snapshot
			.get("runtime_parameter_definitions")
			.and_then(|value| value.as_array())
			.expect("runtime parameter definitions");
		assert_eq!(parameter_definitions.len(), 1);
		assert_eq!(
			parameter_definitions[0].get("name").and_then(|value| value.as_str()),
			Some("Outfit")
		);
		let parameter_conflicts = snapshot
			.get("runtime_parameter_conflicts")
			.and_then(|value| value.as_array())
			.expect("runtime parameter conflicts");
		assert_eq!(parameter_conflicts.len(), 1);
		assert_eq!(
			parameter_conflicts[0].get("reason").and_then(|value| value.as_str()),
			Some("contact_transient_overlaps_action_parameter")
		);
		let wardrobe_actions = snapshot
			.get("wardrobe_actions")
			.and_then(|value| value.as_array())
			.expect("wardrobe actions");
		assert_eq!(wardrobe_actions.len(), 1);
		assert_eq!(
			wardrobe_actions[0].get("action_id").and_then(|value| value.as_str()),
			Some("wardrobe:field_drape")
		);
		assert_eq!(
			wardrobe_actions[0].get("label").and_then(|value| value.as_str()),
			Some("Field Drape")
		);
		assert_eq!(
			wardrobe_actions[0].get("set_id").and_then(|value| value.as_str()),
			Some("field_drape")
		);
		assert_eq!(
			wardrobe_actions[0].get("expression_menu_path").and_then(|value| value.as_str()),
			Some("Wardrobe/Field Drape")
		);
		assert_eq!(
			wardrobe_actions[0].get("parameter_name").and_then(|value| value.as_str()),
			Some("Outfit")
		);
		assert_eq!(
			wardrobe_actions[0].get("parameter_value").and_then(|value| value.as_f64()),
			Some(1.0)
		);
		let runtime_actions = snapshot
			.get("runtime_actions")
			.and_then(|value| value.as_array())
			.expect("runtime actions");
		assert_eq!(runtime_actions.len(), 1);
		assert_eq!(
			runtime_actions[0].get("action_id").and_then(|value| value.as_str()),
			Some("wardrobe:field_drape")
		);
		assert_eq!(
			runtime_actions[0].get("label").and_then(|value| value.as_str()),
			Some("Field Drape")
		);
		assert_eq!(
			runtime_actions[0].get("wardrobe_set_id").and_then(|value| value.as_str()),
			Some("field_drape")
		);
		assert_eq!(runtime_actions[0].get("effect_count").and_then(|value| value.as_u64()), Some(5));
		assert_eq!(
			runtime_actions[0]
				.get("condition_parameter_names")
				.and_then(|value| value.as_array())
				.and_then(|values| values.first())
				.and_then(|value| value.as_str()),
			Some("Outfit")
		);
		assert_eq!(
			runtime_actions[0].get("current_condition_state").and_then(|value| value.as_str()),
			Some("active")
		);
		assert_eq!(
			runtime_actions[0]
				.get("target_writes")
				.and_then(|value| value.as_array())
				.and_then(|values| values.first())
				.and_then(|value| value.get("owner_key"))
				.and_then(|value| value.as_str()),
			Some("action:wardrobe:field_drape")
		);
		assert_eq!(
			runtime_actions[0]
				.get("node_visibility_effects")
				.and_then(|value| value.as_array())
				.and_then(|values| values.first())
				.and_then(|value| value.get("path"))
				.and_then(|value| value.as_str()),
			Some("Avatar/Coat")
		);
		assert_eq!(
			runtime_actions[0]
				.get("material_property_effects")
				.and_then(|value| value.as_array())
				.and_then(|values| values.first())
				.and_then(|value| value.get("parameter"))
				.and_then(|value| value.as_str()),
			Some("_Color")
		);
		assert_eq!(
			runtime_actions[0]
				.get("material_slot_effects")
				.and_then(|value| value.as_array())
				.and_then(|values| values.first())
				.and_then(|value| value.get("material_name"))
				.and_then(|value| value.as_str()),
			Some("Coat")
		);
		assert_eq!(
			runtime_actions[0]
				.get("expression_weight_effects")
				.and_then(|value| value.as_array())
				.and_then(|values| values.first())
				.and_then(|value| value.get("name"))
				.and_then(|value| value.as_str()),
			Some("Smile")
		);
		assert_eq!(
			runtime_actions[0]
				.get("dynamics_enabled_effects")
				.and_then(|value| value.as_array())
				.and_then(|values| values.first())
				.and_then(|value| value.get("source_id"))
				.and_then(|value| value.as_str()),
			Some("physbone:hair")
		);
		assert_eq!(
			runtime_actions[0]
				.get("effect_kinds")
				.and_then(|value| value.get("node_visibility"))
				.and_then(|value| value.as_u64()),
			Some(1)
		);
		let action_collisions = snapshot
			.get("runtime_action_target_write_collisions")
			.and_then(|value| value.as_array())
			.expect("runtime action target write collisions");
		assert_eq!(action_collisions.len(), 1);
		assert_eq!(
			action_collisions[0].get("target_key").and_then(|value| value.as_str()),
			Some("Avatar/Coat")
		);
		let restore_readiness = snapshot
			.get("runtime_action_restore_readiness")
			.and_then(|value| value.as_array())
			.expect("runtime action restore readiness");
		assert_eq!(restore_readiness.len(), 1);
		assert_eq!(
			restore_readiness[0].get("reason").and_then(|value| value.as_str()),
			Some("baseline_not_captured")
		);
		let baseline_candidates = snapshot
			.get("runtime_action_restore_baseline_candidates")
			.and_then(|value| value.as_array())
			.expect("runtime action restore baseline candidates");
		assert_eq!(baseline_candidates.len(), 1);
		assert_eq!(
			baseline_candidates[0].get("baseline_value").and_then(|value| value.as_bool()),
			Some(true)
		);
		let capture_plan = snapshot
			.get("runtime_action_restore_baseline_capture_plan")
			.and_then(|value| value.as_array())
			.expect("runtime action restore baseline capture plan");
		assert_eq!(capture_plan.len(), 1);
		assert_eq!(
			capture_plan[0].get("target_key").and_then(|value| value.as_str()),
			Some("Avatar/Coat")
		);
		let apply_plan = snapshot
			.get("runtime_action_restore_apply_plan")
			.and_then(|value| value.as_array())
			.expect("runtime action restore apply plan");
		assert_eq!(apply_plan.len(), 1);
		assert_eq!(apply_plan[0].get("ready").and_then(|value| value.as_bool()), Some(true));
		let menu_action_candidates = snapshot
			.get("menu_action_candidates")
			.and_then(|value| value.as_array())
			.expect("menu action candidates");
		assert_eq!(menu_action_candidates.len(), 1);
		assert_eq!(
			menu_action_candidates[0]
				.get("menu_component_index")
				.and_then(|value| value.as_u64()),
			Some(2)
		);
		assert_eq!(
			menu_action_candidates[0].get("parameter_name").and_then(|value| value.as_str()),
			Some("Outfit")
		);
		assert_eq!(
			menu_action_candidates[0]
				.get("menu_path")
				.and_then(|value| value.as_array())
				.map(|values| values.iter().filter_map(|value| value.as_str()).collect::<Vec<_>>()),
			Some(vec!["Wardrobe"])
		);
		assert_eq!(
			menu_action_candidates[0]
				.get("wardrobe_set_ids")
				.and_then(|value| value.as_array())
				.map(|values| values.iter().filter_map(|value| value.as_str()).collect::<Vec<_>>()),
			Some(vec!["field_drape"])
		);
		let menu_wardrobe_candidates = snapshot
			.get("menu_wardrobe_candidates")
			.and_then(|value| value.as_array())
			.expect("menu wardrobe candidates");
		assert_eq!(menu_wardrobe_candidates.len(), 1);
		assert_eq!(
			menu_wardrobe_candidates[0].get("wardrobe_set_id").and_then(|value| value.as_str()),
			Some("field_drape")
		);
		assert!(snapshot.get("resolver_cache_key").is_none());
		assert!(snapshot.get("last_action_id").is_some_and(|value| value.is_null()));
		assert!(
			snapshot
				.get("control_capabilities")
				.and_then(|value| value.as_array())
				.is_some_and(|capabilities| capabilities.iter().any(|value| value.as_str() == Some("scene_state")))
		);
		assert!(
			snapshot
				.get("control_capabilities")
				.and_then(|value| value.as_array())
				.is_some_and(|capabilities| capabilities.iter().any(|value| value.as_str() == Some("set_wardrobe")))
		);
		assert!(
			snapshot
				.get("control_capabilities")
				.and_then(|value| value.as_array())
				.is_some_and(|capabilities| capabilities.iter().any(|value| value.as_str() == Some("set_parameter")))
		);
		assert!(
			snapshot
				.get("control_capabilities")
				.and_then(|value| value.as_array())
				.is_some_and(|capabilities| capabilities.iter().any(|value| value.as_str() == Some("set_dynamics_enabled")))
		);
		assert!(
			snapshot
				.get("control_capabilities")
				.and_then(|value| value.as_array())
				.is_some_and(|capabilities| capabilities.iter().any(|value| value.as_str() == Some("set_animator_profile")))
		);
	}

	#[test]
	fn standalone_runtime_bus_key_is_stable_for_manifest_path() {
		let first = standalone_runtime_bus_key_for_manifest(Path::new(r"C:\Users\example\Profiles\AvatarProfile.toml"));
		let second = standalone_runtime_bus_key_for_manifest(Path::new(r"C:/Users/example/profiles/avatarprofile.toml"));

		assert!(first.starts_with("un-avatar/runtime/standalone/"));
		assert_eq!(first, second);
	}

	#[test]
	fn runtime_status_stream_survives_snapshot_update() {
		let address = reserve_runtime_status_address();
		let status = start_runtime_status_server(address, &AvatarWindowOptions::default());
		let mut stream = connect_runtime_status(address);
		stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
		let mut update = status.lock().unwrap();
		stream.write_all(b"stream\n").unwrap();
		// Keep the snapshot busy while the client worker processes its first request.
		std::thread::sleep(Duration::from_millis(100));
		update.target_fps = 37.;
		drop(update);
		let mut reader = BufReader::new(stream);
		for _ in 0..2 {
			let mut line = String::new();
			assert!(reader.read_line(&mut line).unwrap() > 0);
			let snapshot: serde_json::Value = serde_json::from_str(&line).unwrap();
			assert_eq!(snapshot["target_fps"], 37.);
		}
	}

	#[test]
	fn runtime_status_server_streams_newline_json() {
		let address = reserve_runtime_status_address();
		let _status = start_runtime_status_server(address, &AvatarWindowOptions::default());
		let mut stream = connect_runtime_status(address);
		stream.write_all(b"stream\n").unwrap();
		let mut reader = BufReader::new(stream);
		let mut first = String::new();
		let mut second = String::new();
		reader.read_line(&mut first).unwrap();
		reader.read_line(&mut second).unwrap();

		let first_snapshot: serde_json::Value = serde_json::from_str(&first).unwrap();
		let second_snapshot: serde_json::Value = serde_json::from_str(&second).unwrap();
		assert_eq!(
			first_snapshot.get("protocol").and_then(|value| value.as_str()),
			Some("local-tcp-json-v2")
		);
		assert_eq!(
			second_snapshot.get("protocol").and_then(|value| value.as_str()),
			Some("local-tcp-json-v2")
		);
	}

	#[test]
	fn parses_legacy_shutdown_control_command() {
		assert!(matches!(
			parse_renderer_control_command("shutdown").unwrap(),
			RendererControlCommand::Shutdown
		));
	}

	#[test]
	fn parses_json_reset_camera_control_command() {
		assert!(matches!(
			parse_renderer_control_command(r#"{"command":"reset_camera"}"#).unwrap(),
			RendererControlCommand::ResetCamera
		));
	}

	#[test]
	fn parses_json_set_wardrobe_control_command() {
		let command = parse_renderer_control_command(r#"{"command":"set_wardrobe","set_id":"field_drape"}"#).unwrap();
		let RendererControlCommand::SetWardrobe { set_id } = command else {
			panic!("expected set_wardrobe command");
		};
		assert_eq!(set_id, "field_drape");
	}

	#[test]
	fn wardrobe_exit_camera_patch_moves_target_sideways_and_restore_patch_roundtrips() {
		let state = gpu::CameraStateSnapshot {
			target: [0.0, 1.2, 0.0],
			longitude_deg: 0.0,
			latitude_deg: 5.0,
			radius: 1.5,
			diagonal_fov_deg: 35.0,
		};
		let exit = wardrobe_exit_camera_patch(state);
		assert!(exit.target.unwrap()[0] > 1.0);
		assert!(exit.target.unwrap()[1] > state.target[1]);
		assert!(exit.radius.unwrap() < state.radius);

		let restore = camera_state_patch_from_snapshot(state);
		let restored = patched_camera_state(state, restore);
		assert_eq!(restored.target, state.target);
		assert_eq!(restored.longitude_deg, state.longitude_deg);
		assert_eq!(restored.latitude_deg, state.latitude_deg);
		assert_eq!(restored.radius, state.radius);
		assert_eq!(restored.diagonal_fov_deg, state.diagonal_fov_deg);
	}

	#[test]
	fn wardrobe_set_request_match_treats_empty_as_base() {
		assert!(wardrobe_set_request_matches_active(Some("base"), Some("base"), ""));
		assert!(wardrobe_set_request_matches_active(Some("base"), Some("base"), " \t "));
		assert!(wardrobe_set_request_matches_active(
			Some("field_drape"),
			Some("base"),
			" field_drape "
		));
		assert!(!wardrobe_set_request_matches_active(Some("field_drape"), Some("base"), ""));
		assert!(!wardrobe_set_request_matches_active(None, None, ""));
	}

	#[test]
	fn portrait_is_square_and_uses_top_of_cropped_avatar() {
		use super::{portrait_pixels, preview};
		let mut img = preview::PreviewImage::crop((0, 0), &[], 0, false);
		assert!(portrait_pixels(&img).is_none());
		img.size = (2, 4);
		img.rgba = [vec![255u8; 16], vec![0; 16]].concat();
		assert_eq!(portrait_pixels(&img).unwrap(), vec![255; 64 * 64 * 4]);
	}

	#[test]
	fn configured_window_icon_reapply_does_not_clear_to_default_icon() {
		let source = include_str!("lib.rs");
		let forbidden = ["set_window_icon", "(None)"].concat();
		assert!(
			!source.contains(&forbidden),
			"runtime icon refresh must not briefly clear to the Windows default taskbar icon"
		);
	}

	#[test]
	fn parses_json_set_animator_profile_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_animator_profile","actions":[{"id":"expression:angry","mode":"toggle","value":0.45,"transition_curve":"ease_out","transition_ms":250}],"bindings":[{"action_id":"expression:angry","kind":"keyboard","binding":"F12"},{"action_id":"expression:angry","kind":"midi_note","device":"Pad","channel":1,"note":36}]}"#,
		)
		.unwrap();
		let RendererControlCommand::SetAnimatorProfile { actions, bindings } = command else {
			panic!("expected set_animator_profile command");
		};
		assert_eq!(actions.len(), 1);
		assert_eq!(actions[0].id, "expression:angry");
		assert_eq!(actions[0].mode, "toggle");
		assert_eq!(actions[0].value, Some(0.45));
		assert_eq!(actions[0].transition_curve.as_deref(), Some("ease_out"));
		assert_eq!(actions[0].transition_ms, Some(250));
		assert_eq!(bindings.len(), 2);
		assert_eq!(bindings[0].binding.as_deref(), Some("F12"));
		assert_eq!(bindings[1].device.as_deref(), Some("Pad"));
		assert_eq!(bindings[1].channel, Some(1));
		assert_eq!(bindings[1].note, Some(36));
	}

	#[test]
	fn parses_json_set_input_bindings_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_input_bindings","wardrobe_bindings":[{"set_id":"","kind":"keyboard","binding":"F21"},{"set_id":"field_drape","kind":"keyboard","binding":"F22"}],"animator_bindings":[{"action_id":"expression:angry","kind":"keyboard","binding":"F23"}]}"#,
		)
		.unwrap();
		let RendererControlCommand::SetInputBindings {
			wardrobe_bindings,
			animator_bindings,
		} = command
		else {
			panic!("expected set_input_bindings command");
		};
		assert_eq!(wardrobe_bindings.len(), 2);
		assert_eq!(wardrobe_bindings[0].set_id, "");
		assert_eq!(wardrobe_bindings[0].binding.as_deref(), Some("F21"));
		assert_eq!(wardrobe_bindings[1].set_id, "field_drape");
		assert_eq!(animator_bindings.len(), 1);
		assert_eq!(animator_bindings[0].binding.as_deref(), Some("F23"));
	}

	#[test]
	fn parses_json_set_wardrobe_transition_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_wardrobe_transition","billboard_anchor":"spine","billboard_y_offset_mm":42.0}"#,
		)
		.unwrap();
		let RendererControlCommand::SetWardrobeTransition {
			billboard_anchor,
			billboard_y_offset_mm,
		} = command
		else {
			panic!("expected set_wardrobe_transition command");
		};
		assert_eq!(billboard_anchor, "spine");
		assert_eq!(billboard_y_offset_mm, 42.0);
	}

	#[test]
	fn parses_json_set_target_fps_control_command() {
		let command = parse_renderer_control_command(r#"{"command":"set_target_fps","target_fps":144}"#).unwrap();
		let RendererControlCommand::SetTargetFps { target_fps } = command else {
			panic!("expected set_target_fps command");
		};
		assert_eq!(target_fps, 144.0);
	}

	#[test]
	fn parses_json_activate_action_control_command() {
		let command = parse_renderer_control_command(r#"{"command":"activate_action","action_id":"wardrobe:field_drape"}"#).unwrap();
		let RendererControlCommand::ActivateAction {
			action_id,
			supervisor_command,
			expression_menu_path,
			menu_path,
			wardrobe_set_id,
			parameter_name,
			parameter_value,
		} = command
		else {
			panic!("expected activate_action command");
		};
		assert_eq!(action_id.as_deref(), Some("wardrobe:field_drape"));
		assert_eq!(supervisor_command, None);
		assert_eq!(expression_menu_path, None);
		assert_eq!(menu_path, None);
		assert_eq!(wardrobe_set_id, None);
		assert_eq!(parameter_name, None);
		assert_eq!(parameter_value, None);
	}

	#[test]
	fn parses_json_activate_action_control_command_by_expression_menu_path() {
		let command =
			parse_renderer_control_command(r#"{"command":"activate_action","expressionMenuPath":"Wardrobe/Field Drape"}"#).unwrap();
		let RendererControlCommand::ActivateAction {
			action_id,
			supervisor_command,
			expression_menu_path,
			menu_path,
			wardrobe_set_id,
			parameter_name,
			parameter_value,
		} = command
		else {
			panic!("expected activate_action command");
		};
		assert_eq!(action_id, None);
		assert_eq!(supervisor_command, None);
		assert_eq!(expression_menu_path.as_deref(), Some("Wardrobe/Field Drape"));
		assert_eq!(menu_path, None);
		assert_eq!(wardrobe_set_id, None);
		assert_eq!(parameter_name, None);
		assert_eq!(parameter_value, None);
	}

	#[test]
	fn parses_json_activate_action_control_command_by_parameter_value() {
		let command =
			parse_renderer_control_command(r#"{"command":"activate_action","parameterName":"JacketColor","parameterValue":1.0}"#).unwrap();
		let RendererControlCommand::ActivateAction {
			action_id,
			supervisor_command,
			expression_menu_path,
			menu_path,
			wardrobe_set_id,
			parameter_name,
			parameter_value,
		} = command
		else {
			panic!("expected activate_action command");
		};
		assert_eq!(action_id, None);
		assert_eq!(supervisor_command, None);
		assert_eq!(expression_menu_path, None);
		assert_eq!(menu_path, None);
		assert_eq!(wardrobe_set_id, None);
		assert_eq!(parameter_name.as_deref(), Some("JacketColor"));
		assert_eq!(parameter_value, Some(1.0));
	}

	#[test]
	fn parses_json_activate_action_control_command_by_menu_path() {
		let command =
			parse_renderer_control_command(r#"{"command":"activate_action","menuPath":"Wardrobe","wardrobeSetId":"field_drape"}"#).unwrap();
		let RendererControlCommand::ActivateAction {
			action_id,
			supervisor_command,
			expression_menu_path,
			menu_path,
			wardrobe_set_id,
			parameter_name,
			parameter_value,
		} = command
		else {
			panic!("expected activate_action command");
		};
		assert_eq!(action_id, None);
		assert_eq!(supervisor_command, None);
		assert_eq!(expression_menu_path, None);
		assert_eq!(menu_path.as_deref(), Some("Wardrobe"));
		assert_eq!(wardrobe_set_id.as_deref(), Some("field_drape"));
		assert_eq!(parameter_name, None);
		assert_eq!(parameter_value, None);
	}

	#[test]
	fn resolves_activate_action_from_menu_path() {
		let candidates = vec![
			crate::gpu::RuntimeMenuWardrobeCandidateStatus {
				menu_component_index: 1,
				menu_key: "component:1".to_string(),
				menu_path: vec!["Wardrobe".to_string()],
				menu_path_truncated: false,
				menu_label: Some("Wardrobe".to_string()),
				action_id: "wardrobe:field_drape".to_string(),
				wardrobe_set_id: "field_drape".to_string(),
				match_kind: "trigger".to_string(),
				inverted: false,
			},
			crate::gpu::RuntimeMenuWardrobeCandidateStatus {
				menu_component_index: 2,
				menu_key: "component:2".to_string(),
				menu_path: vec!["Helmet".to_string()],
				menu_path_truncated: false,
				menu_label: Some("Helmet".to_string()),
				action_id: "wardrobe:helmet".to_string(),
				wardrobe_set_id: "helmet".to_string(),
				match_kind: "trigger".to_string(),
				inverted: false,
			},
		];
		assert_eq!(
			resolve_activate_action_from_menu_path("Wardrobe/Field Drape", Some("field_drape"), &candidates).as_deref(),
			Ok("wardrobe:field_drape")
		);
		assert_eq!(
			resolve_activate_action_from_menu_path("Wardrobe", None, &candidates).as_deref(),
			Ok("wardrobe:field_drape")
		);
		assert!(resolve_activate_action_from_menu_path("Wardrobe", Some("field_drape"), &candidates).is_ok());
		assert!(resolve_activate_action_from_menu_path("Wardrobe", Some("missing"), &candidates).is_err());
	}

	#[test]
	fn parses_json_set_parameter_control_command() {
		let command =
			parse_renderer_control_command(r#"{"command":"set_parameter","parameterName":"JacketColor","parameterValue":1.0}"#).unwrap();
		let RendererControlCommand::SetParameter { name, value } = command else {
			panic!("expected set_parameter command");
		};
		assert_eq!(name, "JacketColor");
		assert_eq!(value, 1.0);
	}

	#[test]
	fn parses_motion_receiver_connection_without_breaking_automatic_default() {
		let automatic = parse_renderer_control_command(
			r#"{"command":"set_motion_receivers","unmotion_zenoh_enabled":true,"unmotion_zenoh_key":"un-motion/frame"}"#,
		)
		.unwrap();
		let RendererControlCommand::SetMotionReceivers {
			unmotion_zenoh_enabled,
			unmotion_zenoh_key,
			unmotion_zenoh_connect,
			..
		} = automatic
		else {
			panic!("expected set_motion_receivers command");
		};
		assert!(unmotion_zenoh_enabled);
		assert_eq!(unmotion_zenoh_key, "un-motion/frame");
		assert_eq!(unmotion_zenoh_connect, None);

		let direct = parse_renderer_control_command(
			r#"{"command":"set_motion_receivers","unmotion_zenoh_enabled":true,"unmotion_zenoh_key":"un-motion/frame","unmotion_zenoh_connect":"192.168.1.20:47447","unmotion_zenoh_subscriptions":[{"id":"un-motion/frame","lan_enabled":true,"host":"192.168.1.20","port":47447}]}"#,
		)
		.unwrap();
		let RendererControlCommand::SetMotionReceivers {
			unmotion_zenoh_connect,
			unmotion_zenoh_subscriptions,
			..
		} = direct
		else {
			panic!("expected set_motion_receivers command");
		};
		assert_eq!(unmotion_zenoh_connect.as_deref(), Some("192.168.1.20:47447"));
		assert_eq!(unmotion_zenoh_subscriptions.len(), 1);
		assert_eq!(unmotion_zenoh_subscriptions[0].id, "un-motion/frame");
	}

	#[test]
	fn parses_json_set_dynamics_enabled_control_command() {
		let command =
			parse_renderer_control_command(r#"{"command":"set_dynamics_enabled","sourceId":"physbone:hair","enabled":true}"#).unwrap();
		let RendererControlCommand::SetDynamicsEnabled { source_id, enabled } = command else {
			panic!("expected set_dynamics_enabled command");
		};
		assert_eq!(source_id, "physbone:hair");
		assert!(enabled);
	}

	#[test]
	fn parses_json_set_dynamics_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_dynamics","enabled":false,"bone_colliders":{"enabled":false},"physics":{"simulation_hz":120.0,"surface_constraints_enabled":false,"surface_constraint_topology_max_edge_distance_m":0.04,"surface_constraint_topology_max_mean_edge_distance_m":0.02,"surface_constraint_spatial_max_distance_m":0.01,"surface_constraint_topology_stiffness":0.25,"surface_constraint_spatial_stiffness":0.8,"surface_constraint_min_edge_count":4,"overrides":[{"category":"ears","rest_response_scale":1.7,"bounce_scale":0.4,"motion_coupling_scale":0.35}],"match_overrides":[{"name":"soft named parts","source_id_contains":["cape"],"source_id_regex":["(?i)ribbon"],"rest_response_scale":0.6,"bounce_scale":0.65,"motion_coupling_scale":0.3,"drag_scale":0.6}],"group_overrides":[{"sourceId":"physbone:ear-tip","rest_response_scale":0.4,"bounce_scale":0.8,"drag_scale":1.4}]}}"#,
		)
		.unwrap();
		let RendererControlCommand::SetDynamics {
			enabled,
			bone_colliders,
			physics_config,
		} = command
		else {
			panic!("expected set_dynamics command");
		};
		assert!(!enabled);
		assert!(!bone_colliders.enabled);
		let physics_config = physics_config.unwrap();
		assert_eq!(physics_config.simulation_hz, 120.0);
		assert!(!physics_config.surface_constraints_enabled);
		assert_eq!(physics_config.surface_constraint_topology_max_edge_distance_m, 0.04);
		assert_eq!(physics_config.surface_constraint_topology_max_mean_edge_distance_m, 0.02);
		assert_eq!(physics_config.surface_constraint_spatial_max_distance_m, 0.01);
		assert_eq!(physics_config.surface_constraint_topology_stiffness, 0.25);
		assert_eq!(physics_config.surface_constraint_spatial_stiffness, 0.8);
		assert_eq!(physics_config.surface_constraint_min_edge_count, 4);
		assert_eq!(physics_config.overrides[0].category, "ears");
		assert_eq!(physics_config.overrides[0].params.rest_response_scale, Some(1.7));
		assert_eq!(physics_config.overrides[0].params.bounce_scale, Some(0.4));
		assert_eq!(physics_config.overrides[0].params.motion_coupling_scale, Some(0.35));
		assert_eq!(physics_config.match_overrides.len(), 1);
		assert_eq!(physics_config.match_overrides[0].name, "soft named parts");
		assert_eq!(physics_config.match_overrides[0].source_id_contains, vec!["cape"]);
		assert_eq!(physics_config.match_overrides[0].source_id_regex, vec!["(?i)ribbon"]);
		assert_eq!(physics_config.match_overrides[0].params.rest_response_scale, Some(0.6));
		assert_eq!(physics_config.match_overrides[0].params.bounce_scale, Some(0.65));
		assert_eq!(physics_config.match_overrides[0].params.motion_coupling_scale, Some(0.3));
		assert_eq!(physics_config.match_overrides[0].params.drag_scale, Some(0.6));
		assert_eq!(physics_config.group_overrides.len(), 1);
		assert_eq!(physics_config.group_overrides[0].source_id, "physbone:ear-tip");
		assert_eq!(physics_config.group_overrides[0].params.rest_response_scale, Some(0.4));
		assert_eq!(physics_config.group_overrides[0].params.bounce_scale, Some(0.8));
		assert_eq!(physics_config.group_overrides[0].params.drag_scale, Some(1.4));
	}

	#[test]
	fn parses_json_set_camera_orbit_control_command() {
		let command = parse_renderer_control_command(r#"{"command":"set_camera_orbit","longitude":0.5,"radius":2.0}"#).unwrap();
		let RendererControlCommand::SetCameraOrbit {
			longitude,
			latitude,
			radius,
		} = command
		else {
			panic!("expected set_camera_orbit command");
		};
		assert_eq!(longitude, Some(0.5));
		assert_eq!(latitude, None);
		assert_eq!(radius, Some(2.0));
	}

	#[test]
	fn parses_json_set_camera_state_transition_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_camera_state","longitude_deg":180.0,"radius":3.5,"transition":{"duration_ms":320,"easing":"ease_out_cubic"}}"#,
		)
		.unwrap();
		let RendererControlCommand::SetCameraState {
			longitude_deg,
			radius,
			transition,
			..
		} = command
		else {
			panic!("expected set_camera_state command");
		};
		assert_eq!(longitude_deg, Some(180.0));
		assert_eq!(radius, Some(3.5));
		let transition = transition.expect("transition");
		assert_eq!(transition.duration_ms, 320);
		assert!(matches!(transition.easing, CameraTransitionEasing::EaseOutCubic));
		assert!(matches!(transition.mode, CameraTransitionMode::Queue));
	}

	#[test]
	fn parses_json_set_camera_state_replace_transition_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_camera_state","target":[0.0,1.25,0.0],"diagonal_fov_deg":45.0,"transition":{"duration_ms":320,"easing":"ease_out_cubic","mode":"replace"}}"#,
		)
		.unwrap();
		let RendererControlCommand::SetCameraState {
			target,
			diagonal_fov_deg,
			transition,
			..
		} = command
		else {
			panic!("expected set_camera_state command");
		};
		assert_eq!(target, Some([0.0, 1.25, 0.0]));
		assert_eq!(diagonal_fov_deg, Some(45.0));
		let transition = transition.expect("transition");
		assert!(matches!(transition.mode, CameraTransitionMode::Replace));
	}

	#[test]
	fn parses_and_validates_atomic_camera_effect() {
		let command = parse_renderer_control_command(
			r#"{"command":"camera_effect","pose":{"kind":"orbit","target_xyz":[0.49,1.15,0.26],"longitude_deg":235.0,"latitude_deg":1.0,"radius":0.88},"diagonal_fov_deg":42.0,"enter":{"duration_ms":450,"easing":"ease_in_out_cubic"},"hold_ms":5000,"leave":{"duration_ms":650,"easing":"ease_in_out_cubic"},"conflict_policy":"replace","return_to":"captured_at_start"}"#,
		)
		.unwrap();
		let RendererControlCommand::CameraEffect { request } = command else {
			panic!("expected camera_effect command");
		};
		let request = validate_camera_effect(request).unwrap();
		assert_eq!(request.hold_ms, Some(5000));
		assert!(matches!(request.conflict_policy, Some(CameraEffectConflictPolicy::Replace)));
		assert!(matches!(
			request.enter.and_then(|transition| transition.easing),
			Some(CameraTransitionEasing::EaseInOutCubic)
		));
	}

	#[test]
	fn camera_effect_accepts_partial_patch_and_resolves_defaults_from_captured_state() {
		let captured = gpu::CameraStateSnapshot {
			target: [0.2, 1.3, -0.1],
			longitude_deg: 150.0,
			latitude_deg: -4.0,
			radius: 1.7,
			diagonal_fov_deg: 63.0,
		};
		let request = serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
			"pose": { "kind": "orbit", "radius": 1.05 }
		}))
		.unwrap();
		let request = validate_camera_effect(request).unwrap();
		let target = camera_effect_target(captured, request);
		assert_eq!(target.target, captured.target);
		assert_eq!(target.longitude_deg, captured.longitude_deg);
		assert_eq!(target.latitude_deg, captured.latitude_deg);
		assert_eq!(target.radius, 1.05);
		assert_eq!(target.diagonal_fov_deg, captured.diagonal_fov_deg);
		assert_eq!(resolve_camera_effect_transition(request.enter, 450).duration_ms, 450);
		assert_eq!(request.hold_ms.unwrap_or(5_000), 5_000);
		assert!(matches!(
			request.conflict_policy.unwrap_or(CameraEffectConflictPolicy::Replace),
			CameraEffectConflictPolicy::Replace
		));
	}

	#[test]
	fn camera_effect_accepts_fov_only_and_partial_transitions() {
		let request = serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
			"diagonal_fov_deg": 48.0,
			"enter": { "easing": "none" },
			"leave": { "duration_ms": 0 }
		}))
		.unwrap();
		let request = validate_camera_effect(request).unwrap();
		let enter = resolve_camera_effect_transition(request.enter, 450);
		let leave = resolve_camera_effect_transition(request.leave, 650);
		assert_eq!(enter.duration_ms, 0);
		assert!(matches!(enter.easing, CameraTransitionEasing::None));
		assert_eq!(leave.duration_ms, 0);
		assert!(matches!(leave.easing, CameraTransitionEasing::EaseInOutCubic));
	}

	#[test]
	fn cartesian_camera_effect_allows_position_and_rotation_to_be_omitted_independently() {
		let captured = gpu::CameraStateSnapshot {
			target: [0.0, 1.0, 0.0],
			longitude_deg: 180.0,
			latitude_deg: 0.0,
			radius: 2.0,
			diagonal_fov_deg: 60.0,
		};
		let position_only = serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
			"pose": { "kind": "cartesian", "position_xyz": [1.0, 2.0, 3.0] }
		}))
		.unwrap();
		let position_target = camera_effect_target(captured, validate_camera_effect(position_only).unwrap());
		assert_eq!(position_target.longitude_deg, captured.longitude_deg);
		assert_eq!(position_target.latitude_deg, captured.latitude_deg);
		assert_eq!(position_target.target, [1.0, 2.0, 1.0]);

		let rotation_only = serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
			"pose": { "kind": "cartesian", "rotation_euler_deg": { "yaw": 90.0 } }
		}))
		.unwrap();
		let rotation_target = camera_effect_target(captured, validate_camera_effect(rotation_only).unwrap());
		assert_eq!(rotation_target.longitude_deg, 270.0);
		assert_eq!(rotation_target.latitude_deg, captured.latitude_deg);
		assert_eq!(rotation_target.radius, captured.radius);
		assert_eq!(rotation_target.diagonal_fov_deg, captured.diagonal_fov_deg);
	}

	#[test]
	fn camera_effect_ignore_preserves_ten_minute_deadline_and_original_return_state() {
		use super::enqueue_camera_effect_request;
		let request: CameraEffectRequest = serde_json::from_value(serde_json::json!({
			"diagonal_fov_deg": 28.0, "hold_ms": 600000,
			"enter": {"duration_ms": 1200, "easing": "ease_out_cubic"},
			"leave": {"duration_ms": 1200, "easing": "ease_out_cubic"},
			"conflict_policy": "ignore_if_active"
		}))
		.unwrap();
		validate_camera_effect(request).unwrap();
		let mut queue = std::collections::VecDeque::new();
		let mut active = None;
		assert!(enqueue_camera_effect_request(&mut active, &mut queue, request));
		let queued_request = CameraEffectRequest {
			conflict_policy: Some(CameraEffectConflictPolicy::Queue),
			..request
		};
		assert!(enqueue_camera_effect_request(&mut active, &mut queue, queued_request));
		assert_eq!(queue.len(), 2);
		let replacement = CameraEffectRequest {
			conflict_policy: Some(CameraEffectConflictPolicy::Replace),
			..request
		};
		assert!(enqueue_camera_effect_request(&mut active, &mut queue, replacement));
		assert_eq!(queue.len(), 1);
		assert!(!enqueue_camera_effect_request(&mut active, &mut queue, request));
		assert_eq!(queue.len(), 1);
		queue.pop_front();
		let captured = gpu::CameraStateSnapshot {
			target: [0.0, 1.0, 0.0],
			longitude_deg: 180.0,
			latitude_deg: 0.0,
			radius: 2.0,
			diagonal_fov_deg: 60.0,
		};
		let start = Instant::now();
		active = Some(ActiveCameraEffect {
			captured,
			target: camera_effect_target(captured, request),
			enter: resolve_camera_effect_transition(request.enter, 450),
			leave: resolve_camera_effect_transition(request.leave, 650),
			hold_ms: 600000,
			phase: CameraEffectPhase::Enter,
			phase_started_at: start,
		});
		assert!(!enqueue_camera_effect_request(&mut active, &mut queue, request));
		let (_, next) = advance_active_camera_effect(active.unwrap(), start + Duration::from_millis(1200));
		active = next;
		let hold_start = active.unwrap().phase_started_at;
		assert!(!enqueue_camera_effect_request(&mut active, &mut queue, request));
		assert_eq!(active.unwrap().phase_started_at, hold_start);
		let (_, next) = advance_active_camera_effect(active.unwrap(), start + Duration::from_millis(601199));
		assert_eq!(next.unwrap().phase, CameraEffectPhase::Hold);
		let (_, next) = advance_active_camera_effect(next.unwrap(), start + Duration::from_millis(601200));
		active = next;
		assert_eq!(active.unwrap().phase, CameraEffectPhase::Leave);
		assert!(!enqueue_camera_effect_request(&mut active, &mut queue, request));
		let (restored, next) = advance_active_camera_effect(active.unwrap(), start + Duration::from_millis(602400));
		assert_eq!(restored.diagonal_fov_deg, captured.diagonal_fov_deg);
		assert_eq!(restored.target, captured.target);
		active = next;
		assert!(active.is_none());
		assert!(queue.is_empty());
		assert!(enqueue_camera_effect_request(&mut active, &mut queue, request));
	}

	#[test]
	fn camera_effect_rejects_patch_without_camera_change() {
		let request = serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
			"pose": { "kind": "orbit" }
		}))
		.unwrap();
		assert!(validate_camera_effect(request).unwrap_err().contains("at least one"));
	}

	#[test]
	fn camera_effect_rejects_nonzero_roll_and_inconsistent_none_easing() {
		let parse = |roll: f32, duration_ms: u32| {
			serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
				"pose": {
					"kind": "cartesian",
					"position_xyz": [0.0, 1.0, 2.0],
					"rotation_euler_deg": { "yaw": 0.0, "pitch": 0.0, "roll": roll },
					"rotation_order": "yxz"
				},
				"diagonal_fov_deg": 42.0,
				"enter": { "duration_ms": duration_ms, "easing": "none" },
				"hold_ms": 100,
				"leave": { "duration_ms": 0, "easing": "none" },
				"conflict_policy": "queue",
				"return_to": "captured_at_start"
			}))
			.unwrap()
		};
		assert!(validate_camera_effect(parse(1.0, 0)).unwrap_err().contains("roll"));
		assert!(validate_camera_effect(parse(0.0, 10)).unwrap_err().contains("easing=none"));
	}

	#[test]
	fn cartesian_camera_effect_preserves_captured_focus_distance() {
		let captured = gpu::CameraStateSnapshot {
			target: [0.0, 1.0, 0.0],
			longitude_deg: 180.0,
			latitude_deg: 0.0,
			radius: 2.0,
			diagonal_fov_deg: 60.0,
		};
		let request = serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
			"pose": {
				"kind": "cartesian",
				"position_xyz": [1.0, 2.0, 3.0],
				"rotation_euler_deg": { "yaw": 0.0, "pitch": 0.0, "roll": 0.0 },
				"rotation_order": "yxz"
			},
			"diagonal_fov_deg": 42.0,
			"enter": { "duration_ms": 0, "easing": "none" },
			"hold_ms": 0,
			"leave": { "duration_ms": 0, "easing": "none" },
			"conflict_policy": "replace",
			"return_to": "captured_at_start"
		}))
		.unwrap();
		let target = camera_effect_target(captured, request);
		assert_eq!(target.target, [1.0, 2.0, 1.0]);
		assert_eq!(target.longitude_deg, 180.0);
		assert_eq!(target.latitude_deg, 0.0);
		assert_eq!(target.radius, 2.0);
	}

	#[test]
	fn atomic_camera_effect_enters_holds_and_restores_captured_state() {
		let captured = gpu::CameraStateSnapshot {
			target: [0.0, 1.0, 0.0],
			longitude_deg: 180.0,
			latitude_deg: 0.0,
			radius: 1.4,
			diagonal_fov_deg: 63.0,
		};
		let request = serde_json::from_value::<CameraEffectRequest>(serde_json::json!({
			"pose": { "kind": "orbit", "target_xyz": [0.5, 1.1, 0.2], "longitude_deg": 235.0, "latitude_deg": 1.0, "radius": 0.88 },
			"diagonal_fov_deg": 42.0,
			"enter": { "duration_ms": 100, "easing": "linear" },
			"hold_ms": 200,
			"leave": { "duration_ms": 100, "easing": "linear" },
			"conflict_policy": "queue",
			"return_to": "captured_at_start"
		}))
		.unwrap();
		let started_at = Instant::now();
		let target = camera_effect_target(captured, request);
		let active = ActiveCameraEffect {
			captured,
			target,
			enter: resolve_camera_effect_transition(request.enter, 450),
			hold_ms: request.hold_ms.unwrap_or(5_000),
			leave: resolve_camera_effect_transition(request.leave, 650),
			phase: CameraEffectPhase::Enter,
			phase_started_at: started_at,
		};
		let (mid_enter, active) = advance_active_camera_effect(active, started_at + Duration::from_millis(50));
		assert!((mid_enter.radius - 1.14).abs() < 0.001);
		let (_, active) = advance_active_camera_effect(active.unwrap(), started_at + Duration::from_millis(100));
		assert_eq!(active.unwrap().phase, CameraEffectPhase::Hold);
		let (_, active) = advance_active_camera_effect(active.unwrap(), started_at + Duration::from_millis(300));
		assert_eq!(active.unwrap().phase, CameraEffectPhase::Leave);
		let (restored, active) = advance_active_camera_effect(active.unwrap(), started_at + Duration::from_millis(400));
		assert!(active.is_none());
		assert_eq!(restored.target, captured.target);
		assert_eq!(restored.radius, captured.radius);
		assert_eq!(restored.diagonal_fov_deg, captured.diagonal_fov_deg);
	}

	#[test]
	fn unaa_z_camera_effect_requires_exact_identity_and_current_session() {
		let payload = serde_json::json!({
			"schema_version": 1,
			"kind": "app.command",
			"app_id": "un-avatar",
			"instance_id": "new-avatar-3",
			"command": "camera.effect",
			"args": {
				"target_session_id": "renderer-session-current",
				"pose": { "kind": "orbit", "target_xyz": [0.0, 1.0, 0.0], "longitude_deg": 180.0, "latitude_deg": 0.0, "radius": 0.8 },
				"diagonal_fov_deg": 42.0,
				"enter": { "duration_ms": 100, "easing": "linear" },
				"hold_ms": 500,
				"leave": { "duration_ms": 100, "easing": "linear" },
				"conflict_policy": "replace",
				"return_to": "captured_at_start"
			},
			"request_id": "unvac-test-1",
			"timeout_ms": 800,
			"issued_at": "2026-09-07T00:00:00Z"
		});
		let bytes = serde_json::to_vec(&payload).unwrap();
		assert!(parse_unaa_z_camera_effect(&bytes, "new-avatar-3", "renderer-session-current").is_ok());
		let mut partial = payload.clone();
		partial["args"] = serde_json::json!({
			"target_session_id": "renderer-session-current",
			"pose": { "kind": "orbit", "radius": 1.05 }
		});
		assert!(parse_unaa_z_camera_effect(&serde_json::to_vec(&partial).unwrap(), "new-avatar-3", "renderer-session-current").is_ok());
		assert_eq!(
			parse_unaa_z_camera_effect(&bytes, "other-avatar", "renderer-session-current")
				.unwrap_err()
				.1,
			"target_identity_mismatch"
		);
		assert_eq!(
			parse_unaa_z_camera_effect(&bytes, "new-avatar-3", "renderer-session-new")
				.unwrap_err()
				.1,
			"target_session_mismatch"
		);
	}

	#[test]
	fn unaa_z_snapshot_advertises_camera_effect_only_when_renderer_ready() {
		let opts = AvatarWindowOptions::default();
		let status = Arc::new(Mutex::new(initial_runtime_snapshot(&opts)));
		let before: serde_json::Value =
			serde_json::from_str(&unaa_z_snapshot_json("new-avatar-3", "session-1", "Kalt'sit Pseudo", &status)).unwrap();
		assert_eq!(before["ready"], false);
		{
			let mut status = status.lock().unwrap();
			status.connected = true;
			status.scene_state = SCENE_STATE_AVATAR_SCENE.to_string();
		}
		let ready: serde_json::Value =
			serde_json::from_str(&unaa_z_snapshot_json("new-avatar-3", "session-1", "Kalt'sit Pseudo", &status)).unwrap();
		assert_eq!(ready["app_id"], "un-avatar");
		assert_eq!(ready["instance_id"], "new-avatar-3");
		assert_eq!(ready["session_id"], "session-1");
		assert_eq!(ready["ready"], true);
		assert_eq!(ready["capabilities"], serde_json::json!(["renderer", "camera_control"]));
		assert_eq!(ready["commands"], serde_json::json!(["camera.effect"]));
	}

	#[test]
	fn parses_json_set_clear_color_control_command() {
		let command = parse_renderer_control_command(r#"{"command":"set_clear_color","r":1.2,"g":0.5,"b":-1.0,"a":0.25}"#).unwrap();
		let RendererControlCommand::SetClearColor { r, g, b, a } = command else {
			panic!("expected set_clear_color command");
		};
		assert_eq!(r, 1.2);
		assert_eq!(g, 0.5);
		assert_eq!(b, -1.0);
		assert_eq!(a, 0.25);
	}

	#[test]
	fn parses_json_set_spout_output_control_command() {
		let command =
			parse_renderer_control_command(r#"{"command":"set_spout_output","enabled":true,"name":"Live","width":1280,"height":720}"#)
				.unwrap();
		let RendererControlCommand::SetSpoutOutput {
			enabled,
			name,
			width,
			height,
		} = command
		else {
			panic!("expected set_spout_output command");
		};
		assert!(enabled);
		assert_eq!(name.as_deref(), Some("Live"));
		assert_eq!(width, Some(1280));
		assert_eq!(height, Some(720));
	}

	#[cfg(windows)]
	#[test]
	fn renderer_tray_window_preview_shows_preview_before_disabling_spout() {
		let events = super::renderer_tray_output_events(&super::renderer_tray::RendererTrayAction::SetWindowPreview).unwrap();
		assert_eq!(events.len(), 2);
		assert!(matches!(
			&events[0],
			RendererControlEvent::SetPreviewWindow {
				enabled: true,
				activate: true
			}
		));
		assert!(matches!(
			&events[1],
			RendererControlEvent::SetSpoutOutput {
				enabled: false,
				name: None,
				width: None,
				height: None
			}
		));
	}

	#[cfg(windows)]
	#[test]
	fn renderer_tray_spout_only_enables_spout_before_hiding_preview() {
		let events = super::renderer_tray_output_events(&super::renderer_tray::RendererTrayAction::SetSpoutOnly).unwrap();
		assert_eq!(events.len(), 2);
		assert!(matches!(
			&events[0],
			RendererControlEvent::SetSpoutOutput {
				enabled: true,
				name: None,
				width: None,
				height: None
			}
		));
		assert!(matches!(
			&events[1],
			RendererControlEvent::SetPreviewWindow {
				enabled: false,
				activate: false
			}
		));
	}

	#[test]
	fn parses_json_set_avatar_outline_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_avatar_outline","policy":"override","type":"silhouette","width":0.004,"color":[1.0,0.5,0.25],"lighting_mix":0.1,"roundness":0.75}"#,
		)
		.unwrap();
		let RendererControlCommand::SetAvatarOutline {
			policy,
			r#type,
			width,
			color,
			lighting_mix,
			roundness,
		} = command
		else {
			panic!("expected set_avatar_outline command");
		};
		assert_eq!(policy.as_deref(), Some("override"));
		assert_eq!(r#type.as_deref(), Some("silhouette"));
		assert_eq!(width, Some(0.004));
		assert_eq!(color, Some([1.0, 0.5, 0.25]));
		assert_eq!(lighting_mix, Some(0.1));
		assert_eq!(roundness, Some(0.75));
	}

	#[test]
	fn avatar_outline_control_accepts_legacy_mtoon_alias() {
		let current = Default::default();
		let next = avatar_outline_from_control(
			current,
			Some("override".to_string()),
			Some("mtoon".to_string()),
			Some(0.004),
			None,
			None,
			None,
		);
		assert_eq!(next.policy, AvatarOutlinePolicy::Override);
		assert_eq!(next.kind, AvatarOutlineKind::Geometry);
		assert_eq!(next.width, Some(0.004));
	}

	#[test]
	fn parses_json_set_environment_color_control_command() {
		let command =
			parse_renderer_control_command(
				r#"{"command":"set_environment_color","exposure":0.25,"contrast":1.2,"saturation":0.8,"look":"film","intensity":0.45,"temperature":0.2,"tint":-0.15}"#,
			)
				.unwrap();
		let RendererControlCommand::SetEnvironmentColor {
			exposure,
			contrast,
			saturation,
			look,
			intensity,
			temperature,
			tint,
		} = command
		else {
			panic!("expected set_environment_color command");
		};
		assert_eq!(exposure, Some(0.25));
		assert_eq!(contrast, Some(1.2));
		assert_eq!(saturation, Some(0.8));
		assert_eq!(look.as_deref(), Some("film"));
		assert_eq!(intensity, Some(0.45));
		assert_eq!(temperature, Some(0.2));
		assert_eq!(tint, Some(-0.15));
	}

	#[test]
	fn parses_json_set_bloom_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_bloom","enabled":true,"strength":0.4,"threshold":0.9,"radius":12.0,"quality":"high_quality"}"#,
		)
		.unwrap();
		let RendererControlCommand::SetBloom {
			enabled,
			strength,
			threshold,
			radius,
			quality,
		} = command
		else {
			panic!("expected set_bloom command");
		};
		assert_eq!(enabled, Some(true));
		assert_eq!(strength, Some(0.4));
		assert_eq!(threshold, Some(0.9));
		assert_eq!(radius, Some(12.0));
		assert_eq!(quality.as_deref(), Some("high_quality"));
	}

	#[test]
	fn parses_json_set_ssao_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_ssao","enabled":true,"strength":0.25,"radius":4.0,"bias":0.001,"range":0.03}"#,
		)
		.unwrap();
		let RendererControlCommand::SetSsao {
			enabled,
			strength,
			radius,
			bias,
			range,
		} = command
		else {
			panic!("expected set_ssao command");
		};
		assert_eq!(enabled, Some(true));
		assert_eq!(strength, Some(0.25));
		assert_eq!(radius, Some(4.0));
		assert_eq!(bias, Some(0.001));
		assert_eq!(range, Some(0.03));
	}

	#[test]
	fn parses_json_set_contact_shadow_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_contact_shadow","enabled":true,"strength":0.35,"radius":0.7,"softness":2.0,"height":0.02}"#,
		)
		.unwrap();
		let RendererControlCommand::SetContactShadow {
			enabled,
			strength,
			radius,
			softness,
			height,
		} = command
		else {
			panic!("expected set_contact_shadow command");
		};
		assert_eq!(enabled, Some(true));
		assert_eq!(strength, Some(0.35));
		assert_eq!(radius, Some(0.7));
		assert_eq!(softness, Some(2.0));
		assert_eq!(height, Some(0.02));
	}

	#[test]
	fn parses_json_set_window_control_command() {
		let command = parse_renderer_control_command(
			r#"{"command":"set_window","decorations":false,"transparent":true,"input_passthrough":true,"always_on_top":true,"width":960,"height":540}"#,
		)
		.unwrap();
		let RendererControlCommand::SetWindow {
			decorations,
			transparent,
			input_passthrough,
			always_on_top,
			minimized,
			width,
			height,
		} = command
		else {
			panic!("expected set_window command");
		};
		assert_eq!(decorations, Some(false));
		assert_eq!(transparent, Some(true));
		assert_eq!(input_passthrough, Some(true));
		assert_eq!(always_on_top, Some(true));
		assert_eq!(minimized, None);
		assert_eq!(width, Some(960));
		assert_eq!(height, Some(540));
	}

	#[test]
	fn parses_close_hotkey_aliases() {
		let hotkey = CloseHotkey::parse("Esc").unwrap().unwrap();
		assert_eq!(hotkey.key, "escape");
		assert!(!hotkey.control);
		assert!(!hotkey.shift);
		assert!(!hotkey.alt);
		assert!(!hotkey.super_key);
	}

	#[test]
	fn parses_modified_close_hotkey() {
		let hotkey = CloseHotkey::parse("Ctrl+Shift+Q").unwrap().unwrap();
		assert_eq!(hotkey.key, "q");
		assert!(hotkey.control);
		assert!(hotkey.shift);
		assert!(!hotkey.alt);
		assert!(!hotkey.super_key);
	}

	#[test]
	fn close_hotkey_matches_named_key() {
		use winit::keyboard::NamedKey;

		let hotkey = CloseHotkey::parse("Escape").unwrap().unwrap();
		assert!(hotkey.matches(&Key::Named(NamedKey::Escape), ModifiersState::default()));
	}

	#[test]
	fn close_hotkey_can_be_disabled() {
		assert!(CloseHotkey::parse("None").unwrap().is_none());
	}

	#[cfg(windows)]
	#[test]
	fn parses_wardrobe_windows_hotkey() {
		use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F21, VK_F22, VK_F23, VK_F24};
		let (mods, key) = parse_windows_hotkey("Ctrl+Alt+1").unwrap();
		assert_ne!(mods.0, 0);
		assert_eq!(key, u32::from(windows::Win32::UI::Input::KeyboardAndMouse::VK_1.0));
		for (binding, expected) in [("F21", VK_F21.0), ("F22", VK_F22.0), ("F23", VK_F23.0), ("F24", VK_F24.0)] {
			let (_, key) = parse_windows_hotkey(binding).unwrap();
			assert_eq!(
				key,
				u32::from(expected),
				"{binding} should map to its extended function virtual key"
			);
		}
		assert!(parse_windows_hotkey("Ctrl+Alt").is_err());
		assert!(parse_windows_hotkey("Ctrl+Alt+1+2").is_err());
	}

	#[cfg(windows)]
	#[test]
	fn wardrobe_hotkey_registration_keeps_base_set_binding() {
		let registrations = global_hotkey_registrations(
			&[WardrobeBindingOptions {
				set_id: String::new(),
				kind: WardrobeBindingKind::Keyboard,
				binding: "F21".to_string(),
				device: None,
				channel: None,
				note: None,
			}],
			&[],
		);
		assert_eq!(registrations.len(), 1);
		assert_eq!(
			registrations[0].virtual_key,
			u32::from(windows::Win32::UI::Input::KeyboardAndMouse::VK_F21.0)
		);
	}

	#[cfg(windows)]
	#[test]
	fn animator_hotkey_registration_accepts_extended_function_keys() {
		let registrations = global_hotkey_registrations(
			&[],
			&[
				crate::options::AnimatorActionBindingOptions {
					action_id: "expression:angry".to_string(),
					kind: WardrobeBindingKind::Keyboard,
					binding: "F23".to_string(),
					device: None,
					channel: None,
					note: None,
				},
				crate::options::AnimatorActionBindingOptions {
					action_id: "expression:joy".to_string(),
					kind: WardrobeBindingKind::Keyboard,
					binding: "F24".to_string(),
					device: None,
					channel: None,
					note: None,
				},
			],
		);
		assert_eq!(registrations.len(), 2);
		assert_eq!(
			registrations[0].virtual_key,
			u32::from(windows::Win32::UI::Input::KeyboardAndMouse::VK_F23.0)
		);
		assert_eq!(
			registrations[1].virtual_key,
			u32::from(windows::Win32::UI::Input::KeyboardAndMouse::VK_F24.0)
		);
	}

	#[test]
	fn parses_midi_note_down_and_up_events() {
		let down = parse_midi_note_event(&[0x90, 60, 100]).unwrap();
		assert_eq!(down.channel, 1);
		assert_eq!(down.note, 60);
		assert!(down.down);

		let up_from_note_on_zero = parse_midi_note_event(&[0x90, 60, 0]).unwrap();
		assert_eq!(up_from_note_on_zero.channel, 1);
		assert_eq!(up_from_note_on_zero.note, 60);
		assert!(!up_from_note_on_zero.down);

		let up = parse_midi_note_event(&[0x81, 61, 64]).unwrap();
		assert_eq!(up.channel, 2);
		assert_eq!(up.note, 61);
		assert!(!up.down);

		assert!(parse_midi_note_event(&[0xB0, 1, 127]).is_none());
	}
}
