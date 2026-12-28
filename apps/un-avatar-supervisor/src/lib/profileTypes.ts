import type { SettingSummaryLabelData } from "./profileLabels";
import type { LightingDiagramSource } from "./profileDiagrams";
import type { CameraDiagramSource } from "./profileDiagrams";
import type { PrimaryMotionSource } from "./rendererTypes";
import type { DynamicsCategoryOverrideSetting, DynamicsGroupOverrideSetting, DynamicsMatchOverrideSetting } from "./dynamicsPresets";

export type ProfileSettingValue = boolean | string | number | string[] | number[] | Record<string, unknown>[] | null;

export type UnmotionZenohSubscriptionSetting = {
	id: string;
	lan_enabled: boolean;
	host: string | null;
	port: number;
};

export type TextureCompressionPreference = "source" | "auto" | "high_quality" | "small" | "gpu_native";

export type TextureCompressionMode = "source" | "balanced" | "memory" | "compat";

export type TextureCompressionAdvanced = {
	face: TextureCompressionPreference;
	eyes: TextureCompressionPreference;
	clothing: TextureCompressionPreference;
	normal: TextureCompressionPreference;
	occlusion: TextureCompressionPreference;
	emissive: TextureCompressionPreference;
	generic_color: TextureCompressionPreference;
	data: TextureCompressionPreference;
};

export type ProfileSectionId =
	| "identity"
	| "avatar"
	| "quality"
	| "lighting"
	| "look"
	| "window"
	| "camera"
	| "motion"
	| "physics"
	| "output";

export type RenderQualityRecommendation = "light" | "balanced" | "quality";
export type LookRecommendation = "natural" | "clear" | "pop" | "soft";
export type CameraTargetPreset = "face" | "neck" | "chest";
export type CameraLensPreset = 10 | 16 | 35 | 70 | 200;
export type SpoutResolutionPreset = "720p" | "1080p" | "1440p" | "4k";
export type OutputModePreset = "window_preview" | "spout2_preview" | "spout2_only";
export type PreviewWindowPreset = "compact" | "half_hd" | "hd";
export type AudioLinkSource = "none" | "input_device";

export type QualitySetting = {
	target_fps: number;
	aa: string;
	texture_resolution_limit: string;
	texture_compression: TextureCompressionMode;
	mipmap_filter: string;
	render_backend: string;
	block_compression_encoder: string;
	block_compression_cpu_threads: number;
	processed_texture_cache: boolean;
	skin_tone_matching: boolean;
	texture_compression_advanced: TextureCompressionAdvanced;
	debug_disable_rim_lighting: boolean;
	debug_force_shading_shift_zero: boolean;
	debug_disable_matcap: boolean;
	debug_disable_emissive: boolean;
	debug_disable_shade_color: boolean;
	debug_disable_normal_map: boolean;
	debug_base_texture_only: boolean;
	debug_zero_morphs: boolean;
	debug_vertex_pick_diagnostics: boolean;
};

export type LightingSetting = LightingDiagramSource & {
	lighting_environment_enabled: boolean;
	lighting_environment_color: [number, number, number];
	lighting_environment_intensity: number;
	lighting_directional_enabled: boolean;
	lighting_directional_color: [number, number, number];
	lighting_directional_intensity: number;
};

export type CameraSetting = CameraDiagramSource & {
	camera_locked: boolean;
	camera_target: [number, number, number] | null;
	camera_longitude_deg: number | null;
	camera_latitude_deg: number | null;
	camera_radius: number | null;
	camera_diagonal_fov_deg: number | null;
	window_width: number | null;
	window_height: number | null;
};

export type ProfileLaunchSetting = SettingSummaryLabelData & {
	id: string;
	name: string;
	icon_path: string | null;
	avatar_path: string | null;
};

export type RendererReadySetting = Pick<
	AvatarSetting,
	"name" | "icon_path" | "avatar_path" | "render_backend" | "texture_resolution_limit"
> &
	SettingSummaryLabelData;

export type AvatarSetting = ProfileLaunchSetting & {
	revision?: string;
	created_at: string;
	sort_order: number;
	storage: "seed" | "user";
	manifest_path: string;
	wardrobe_set: string | null;
	wardrobe_billboard_anchor: "head" | "neck" | "spine" | string;
	wardrobe_billboard_y_offset_mm: number;
	wardrobe_shortcuts: WardrobeShortcutSetting[];
	wardrobe_bindings: WardrobeBindingSetting[];
	animator_actions: AnimatorActionSetting[];
	animator_bindings: AnimatorBindingSetting[];
	motion_vmc_enabled: boolean;
	motion_unmotion_enabled: boolean;
	unmotion_zenoh_key: string | null;
	unmotion_zenoh_connect: string | null;
	unmotion_zenoh_subscriptions: UnmotionZenohSubscriptionSetting[];
	arm_pose_mode: "off" | "desk" | "gamepad";
	arm_pose_height: number;
	arm_pose_depth: number;
	arm_pose_elbow: number;
	arm_pose_roll: number;
	arm_pose_pitch: number;
	arm_pose_width: number;
	lip_sync_enabled: boolean;
	lip_sync_device: string | null;
	lip_sync_gain: number;
	audio_link_source: AudioLinkSource;
	audio_link_input_device_id: string | null;
	audio_link_input_device_name_hint: string | null;
	look_at_enabled: boolean;
	look_at_clamp_deg: number | null;
	primary_motion_source: PrimaryMotionSource;
	dynamics_enabled: boolean;
	contact_parameter_emission: boolean;
	dynamics_physics_configured: boolean;
	dynamics_simulation_hz: number;
	dynamics_substeps: number;
	dynamics_surface_constraints_enabled: boolean;
	dynamics_surface_constraint_topology_max_edge_distance_m: number;
	dynamics_surface_constraint_topology_max_mean_edge_distance_m: number;
	dynamics_surface_constraint_spatial_max_distance_m: number;
	dynamics_surface_constraint_topology_stiffness: number;
	dynamics_surface_constraint_spatial_stiffness: number;
	dynamics_surface_constraint_min_edge_count: number;
	dynamics_category_overrides: DynamicsCategoryOverrideSetting[];
	dynamics_match_overrides: DynamicsMatchOverrideSetting[];
	dynamics_collider_augment_overrides: DynamicsColliderAugmentOverrideSetting[];
	dynamics_group_overrides: DynamicsGroupOverrideSetting[];
	dynamics_mesh_cloth_assist: DynamicsMeshClothAssistSetting | null;
	apply_vmc_root_translation: boolean;
	camera_target: [number, number, number] | null;
	camera_longitude_deg: number | null;
	camera_latitude_deg: number | null;
	camera_radius: number | null;
	camera_diagonal_fov_deg: number | null;
	spout_enabled: boolean;
	spout_name: string | null;
	spout_width: number | null;
	spout_height: number | null;
	target_fps: number;
	aa: string;
	texture_resolution_limit: string;
	texture_compression: TextureCompressionMode;
	mipmap_filter: string;
	render_backend: string;
	block_compression_encoder: string;
	block_compression_cpu_threads: number;
	texture_compression_advanced: TextureCompressionAdvanced;
	processed_texture_cache: boolean;
	skin_tone_matching: boolean;
	background_color: [number, number, number];
	minimized: boolean;
	input_passthrough: boolean;
	show_axes: boolean;
	show_bone_colliders: boolean;
	bone_colliders_enabled: boolean;
	bone_collider_head: number;
	bone_collider_neck_chest: number;
	bone_collider_torso: number;
	bone_collider_upper_arms: number;
	bone_collider_lower_arms: number;
	bone_collider_hands: number;
	debug_disable_mtoon_outlines: boolean;
	debug_disable_rim_lighting: boolean;
	debug_force_shading_shift_zero: boolean;
	debug_disable_matcap: boolean;
	debug_disable_emissive: boolean;
	debug_disable_shade_color: boolean;
	debug_disable_normal_map: boolean;
	debug_base_texture_only: boolean;
	debug_zero_morphs: boolean;
	debug_vertex_pick_diagnostics: boolean;
	outline_policy: string;
	outline_type: string;
	outline_width: number | null;
	outline_color: [number, number, number] | null;
	outline_lighting_mix: number | null;
	outline_roundness: number | null;
	lighting_environment_enabled: boolean;
	lighting_environment_color: [number, number, number];
	lighting_environment_intensity: number;
	lighting_directional_enabled: boolean;
	lighting_directional_color: [number, number, number];
	lighting_directional_intensity: number;
	lighting_directional_azimuth_deg: number;
	lighting_directional_elevation_deg: number;
	lighting_directional_follow_camera_yaw: boolean;
	lighting_directional_follow_camera_pitch: boolean;
	color_exposure: number;
	color_contrast: number;
	color_saturation: number;
	color_look: string;
	color_look_intensity: number;
	color_temperature: number;
	color_tint: number;
	bloom_enabled: boolean;
	bloom_strength: number;
	bloom_threshold: number;
	bloom_radius: number;
	bloom_quality: string;
	ssao_enabled: boolean;
	ssao_strength: number;
	ssao_radius: number;
	ssao_bias: number;
	ssao_range: number;
	contact_shadow_enabled: boolean;
	contact_shadow_strength: number;
	contact_shadow_radius: number;
	contact_shadow_softness: number;
	contact_shadow_height: number;
	camera_locked: boolean;
	window_width: number;
	window_height: number;
	window_x: number | null;
	window_y: number | null;
	allow_multiple_renderers: boolean;
	gpu_adapter: string;
	notes: string | null;
	group: string;
	scene_cache_fingerprint: string;
	scene_cache_prewarmed_fingerprint: string | null;
	scene_cache_prewarmed_at: string | null;
};

export type DynamicsMeshClothAssistSetting = {
	enabled: boolean;
	body_dominance_threshold: number;
	min_existing_dynamic_weight: number;
	seed_missing_dynamic_influence: boolean;
	max_assist_weight: number;
	mesh_path_contains: string[];
};

export type DynamicsColliderAugmentOverrideSetting = {
	name: string;
	source_id_contains: string[];
	collider_path_contains: string[];
};

export type AnimatorActionMode = "off" | "toggle" | "one_shot";

export type AnimatorActionSetting = {
	id: string;
	mode: AnimatorActionMode;
	value?: number | null;
	transition_curve?: string | null;
	transition_ms?: number | null;
};

export type AnimatorBindingSetting = {
	action_id: string;
	kind: WardrobeBindingKind;
	binding?: string | null;
	device?: string | null;
	channel?: number | null;
	note?: number | null;
};

export type WardrobeShortcutSetting = {
	set_id: string;
	shortcut: string;
};

export type WardrobeBindingKind = "keyboard" | "midi_note";

export type WardrobeBindingSetting = {
	set_id: string;
	kind: WardrobeBindingKind;
	binding?: string | null;
	device?: string | null;
	channel?: number | null;
	note?: number | null;
};

export type UnavatarAnimatorActionCandidate = {
	id: string;
	label: string;
	controller: string;
	layer: string;
	state_path: string;
	effect_count: number;
	condition_count: number;
	selected_mode: AnimatorActionMode;
};

export type UnavatarAnimatorActionPage = {
	available: boolean;
	total_count: number;
	matched_count: number;
	selected_count: number;
	offset: number;
	limit: number;
	candidates: UnavatarAnimatorActionCandidate[];
	error?: string | null;
};

export type SpoutOutputSetting = Pick<
	AvatarSetting,
	"spout_enabled" | "spout_name" | "spout_width" | "spout_height" | "minimized" | "window_width" | "window_height"
>;

export type IdentitySetting = Pick<
	AvatarSetting,
	"name" | "group" | "icon_path" | "avatar_path" | "allow_multiple_renderers" | "gpu_adapter" | "render_backend" | "notes"
>;

export type GpuAdapterOption = {
	value: string;
	label: string;
	name: string;
	device_type: string;
	vendor: number;
	device: number;
};

export type WardrobeSetOption = {
	id: string;
	name: string;
};

export type UnavatarWardrobeOptions = {
	available: boolean;
	base_label: string;
	sets: WardrobeSetOption[];
	error?: string | null;
};

export type AvatarFileSetting = Pick<
	AvatarSetting,
	| "avatar_path"
	| "manifest_path"
	| "wardrobe_set"
	| "wardrobe_billboard_anchor"
	| "wardrobe_billboard_y_offset_mm"
	| "wardrobe_shortcuts"
	| "wardrobe_bindings"
	| "animator_actions"
	| "animator_bindings"
>;

export type WindowSetting = Pick<
	AvatarSetting,
	| "decorations"
	| "transparent"
	| "background_color"
	| "input_passthrough"
	| "always_on_top"
	| "minimized"
	| "show_axes"
	| "show_bone_colliders"
	| "window_width"
	| "window_height"
	| "window_x"
	| "window_y"
>;

export type MotionSetting = Pick<
	AvatarSetting,
	| "motion_unmotion_enabled"
	| "unmotion_zenoh_key"
	| "unmotion_zenoh_connect"
	| "unmotion_zenoh_subscriptions"
	| "motion_vmc_enabled"
	| "arm_pose_mode"
	| "arm_pose_height"
	| "arm_pose_depth"
	| "arm_pose_elbow"
	| "arm_pose_roll"
	| "arm_pose_pitch"
	| "arm_pose_width"
	| "lip_sync_enabled"
	| "lip_sync_device"
	| "lip_sync_gain"
	| "audio_link_source"
	| "audio_link_input_device_id"
	| "audio_link_input_device_name_hint"
	| "vmc_address"
	| "vmc_port"
	| "look_at_enabled"
	| "look_at_clamp_deg"
	| "dynamics_enabled"
	| "contact_parameter_emission"
	| "dynamics_category_overrides"
	| "dynamics_match_overrides"
	| "dynamics_collider_augment_overrides"
	| "dynamics_group_overrides"
	| "dynamics_mesh_cloth_assist"
	| "dynamics_surface_constraints_enabled"
	| "dynamics_surface_constraint_topology_max_edge_distance_m"
	| "dynamics_surface_constraint_topology_max_mean_edge_distance_m"
	| "dynamics_surface_constraint_spatial_max_distance_m"
	| "dynamics_surface_constraint_topology_stiffness"
	| "dynamics_surface_constraint_spatial_stiffness"
	| "dynamics_surface_constraint_min_edge_count"
	| "apply_vmc_root_translation"
	| "bone_colliders_enabled"
	| "bone_collider_head"
	| "bone_collider_neck_chest"
	| "bone_collider_torso"
	| "bone_collider_upper_arms"
	| "bone_collider_lower_arms"
	| "bone_collider_hands"
>;
