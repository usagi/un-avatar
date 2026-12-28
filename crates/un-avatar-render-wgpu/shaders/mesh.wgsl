// メッシュ描画: 頂点は共通、フラグメントはシェーディング種別ごとに別エントリ＋別パイプライン（ランタイムのシェーディング分岐を避ける）。
//
// - fs_lit: LitLambert
// - fs_unlit: Unlit（ベース色のみ）
// - fs_toon: UNToon avatar toon shading. Source profiles are normalized into
//   feature-specialized pipelines by the renderer.

override UNTOON_FEATURE_MAIN_LAYERS: f32 = 1.0;
override UNTOON_FEATURE_ALPHA_MASK: f32 = 1.0;
override UNTOON_FEATURE_DISSOLVE: f32 = 1.0;
override UNTOON_FEATURE_PARALLAX: f32 = 1.0;
override UNTOON_FEATURE_ID_MASK: f32 = 1.0;
override UNTOON_FEATURE_UDIM_DISCARD: f32 = 1.0;
override UNTOON_FEATURE_AUDIO_LINK: f32 = 1.0;
override UNTOON_FEATURE_SHADOW_LAYERS: f32 = 1.0;
override UNTOON_FEATURE_MATCAP: f32 = 1.0;
override UNTOON_FEATURE_MATCAP_SECOND: f32 = 1.0;
override UNTOON_FEATURE_MATCAP_CUSTOM_NORMAL: f32 = 1.0;
override UNTOON_FEATURE_REFLECTION: f32 = 1.0;
override UNTOON_FEATURE_REFLECTION_CUBE: f32 = 1.0;
override UNTOON_FEATURE_ANISOTROPY: f32 = 1.0;
override UNTOON_FEATURE_RIM: f32 = 1.0;
override UNTOON_FEATURE_RIM_SHADE: f32 = 1.0;
override UNTOON_FEATURE_BACKLIGHT: f32 = 1.0;
override UNTOON_FEATURE_GLITTER: f32 = 1.0;
override UNTOON_FEATURE_EMISSION: f32 = 1.0;
override UNTOON_FEATURE_EMISSION_SECOND: f32 = 1.0;
override UNTOON_FEATURE_DISTANCE_FADE: f32 = 1.0;
override UNTOON_FEATURE_FUR: f32 = 1.0;
override UNTOON_FEATURE_GEM: f32 = 1.0;
override UNTOON_FEATURE_REFRACTION: f32 = 1.0;
override UNTOON_FEATURE_NORMAL_SECOND: f32 = 1.0;
override UNTOON_FEATURE_MTOON: f32 = 1.0;

struct Frame {
	view_proj: mat4x4<f32>,
	view: mat4x4<f32>,
	light_dir: vec4<f32>,
	camera_pos: vec4<f32>,
	light_color: vec4<f32>,
	ambient_color: vec4<f32>,
	sh_ar: vec4<f32>,
	sh_ag: vec4<f32>,
	sh_ab: vec4<f32>,
	sh_br: vec4<f32>,
	sh_bg: vec4<f32>,
	sh_bb: vec4<f32>,
	sh_c: vec4<f32>,
	time_params: vec4<f32>,
	audio_link_params: vec4<f32>,
	// x: on, y: texel in metres, z: texels across
	shadow_params: vec4<f32>,
	shadow_view_proj: mat4x4<f32>,
}

struct DrawTransform {
	model: mat4x4<f32>,
	object: mat4x4<f32>,
}

struct DrawMaterial {
	base_color: vec4<f32>,
	backface_color: vec4<f32>,
	params: vec4<f32>,
	shade_color: vec4<f32>,
	mtoon_params: vec4<f32>,
	shadow_params: vec4<f32>,
	shadow_ext_params: vec4<f32>,
	shadow_ao_params: vec4<f32>,
	shadow_ao_shift: vec4<f32>,
	shadow_ao_shift2: vec4<f32>,
	shadow_border_color: vec4<f32>,
	shadow2_color: vec4<f32>,
	shadow2_params: vec4<f32>,
	shadow3_color: vec4<f32>,
	shadow3_params: vec4<f32>,
	matcap_factor: vec4<f32>,
	matcap_params: vec4<f32>,
	matcap_ext_params: vec4<f32>,
	matcap_bump_params: vec4<f32>,
	matcap2_factor: vec4<f32>,
	matcap2_params: vec4<f32>,
	matcap2_ext_params: vec4<f32>,
	matcap2_bump_params: vec4<f32>,
	matcap_uv_params: vec4<f32>,
	matcap_uv_ext_params: vec4<f32>,
	reflection_color: vec4<f32>,
	reflection_control: vec4<f32>,
	reflection_params: vec4<f32>,
	reflection_ext_params: vec4<f32>,
	reflection_cube_color: vec4<f32>,
	anisotropy_params: vec4<f32>,
	anisotropy_ext_params: vec4<f32>,
	anisotropy2_params: vec4<f32>,
	anisotropy_width_params: vec4<f32>,
	gem_env_color: vec4<f32>,
	gem_params: vec4<f32>,
	gem_particle_color: vec4<f32>,
	specular_toon_params: vec4<f32>,
	rim_color: vec4<f32>,
	rim_params: vec4<f32>,
	rim_control: vec4<f32>,
	rim_ext_params: vec4<f32>,
	rim_indirect_color: vec4<f32>,
	rim_indirect_params: vec4<f32>,
	rim_indirect_ext_params: vec4<f32>,
	rim_shade_color: vec4<f32>,
	rim_shade_params: vec4<f32>,
	backlight_color: vec4<f32>,
	backlight_params: vec4<f32>,
	backlight_ext_params: vec4<f32>,
	backlight_shadow_params: vec4<f32>,
	backlight_color_uv_offset_scale: vec4<f32>,
	glitter_color: vec4<f32>,
	glitter_params1: vec4<f32>,
	glitter_params2: vec4<f32>,
	glitter_control: vec4<f32>,
	glitter_ext: vec4<f32>,
	glitter_ext2: vec4<f32>,
	glitter_ext3: vec4<f32>,
	glitter_color_uv_offset_scale: vec4<f32>,
	glitter_shape_uv_offset_scale: vec4<f32>,
	glitter_atlas: vec4<f32>,
	distance_fade: vec4<f32>,
	distance_fade_color: vec4<f32>,
	distance_fade_rim_color: vec4<f32>,
	distance_fade_params: vec4<f32>,
	dissolve_color: vec4<f32>,
	dissolve_params: vec4<f32>,
	dissolve_pos: vec4<f32>,
	dissolve_ext: vec4<f32>,
	dissolve_mask_uv_offset_scale: vec4<f32>,
	dissolve_noise_uv_offset_scale: vec4<f32>,
	dissolve_noise_uv_anim_params: vec4<f32>,
	parallax_params: vec4<f32>,
	parallax_uv_offset_scale: vec4<f32>,
	id_mask_params: vec4<f32>,
	id_mask_flags0: vec4<f32>,
	id_mask_flags1: vec4<f32>,
	id_mask_prior_flags0: vec4<f32>,
	id_mask_prior_flags1: vec4<f32>,
	id_mask_indices0: vec4<f32>,
	id_mask_indices1: vec4<f32>,
	udim_discard_params: vec4<f32>,
	udim_discard_row0: vec4<f32>,
	udim_discard_row1: vec4<f32>,
	udim_discard_row2: vec4<f32>,
	udim_discard_row3: vec4<f32>,
	emission_color: vec4<f32>,
	emission_params: vec4<f32>,
	emission_blink_params: vec4<f32>,
	emission_grad_params: vec4<f32>,
	emission2nd_color: vec4<f32>,
	emission2nd_params: vec4<f32>,
	emission2nd_blink_params: vec4<f32>,
	emission2nd_grad_params: vec4<f32>,
	emission2nd_ext_params: vec4<f32>,
	emission2nd_uv_offset_scale: vec4<f32>,
	emission2nd_uv_anim_params: vec4<f32>,
	emission_blend_mask_uv_offset_scale: vec4<f32>,
	emission_blend_mask_uv_anim_params: vec4<f32>,
	emission2nd_blend_mask_uv_offset_scale: vec4<f32>,
	emission2nd_blend_mask_uv_anim_params: vec4<f32>,
	audio_link_params: vec4<f32>,
	audio_link_default: vec4<f32>,
	audio_link_uv_params: vec4<f32>,
	audio_link_start: vec4<f32>,
	audio_link_ext: vec4<f32>,
	audio_link_vertex_params: vec4<f32>,
	audio_link_vertex_uv_params: vec4<f32>,
	audio_link_vertex_start: vec4<f32>,
	audio_link_vertex_strength: vec4<f32>,
	audio_link_mask_params: vec4<f32>,
	audio_link_mask_uv_offset_scale: vec4<f32>,
	audio_link_mask_uv_anim_params: vec4<f32>,
	audio_link_local_map_params: vec4<f32>,
	outline_color: vec4<f32>,
	outline_params: vec4<f32>,
	outline_lit_color: vec4<f32>,
	outline_lit_params: vec4<f32>,
	outline_ext_params: vec4<f32>,
	outline_tex_hsvg: vec4<f32>,
	alpha_mask_params: vec4<f32>,
	fur_params: vec4<f32>,
	fur_vector_params: vec4<f32>,
	fur_noise_params: vec4<f32>,
	fur_ext_params: vec4<f32>,
	fur_rim_color: vec4<f32>,
	fur_rim_params: vec4<f32>,
	alpha_ext_params: vec4<f32>,
	lighting_ext_params: vec4<f32>,
	rendering_ext_params: vec4<f32>,
	transparency_params: vec4<f32>,
	material_ext_params: vec4<f32>,
	light_direction_override: vec4<f32>,
	fake_shadow_vector: vec4<f32>,
	emissive_factor: vec4<f32>,
	uv_anim_params: vec4<f32>,
	uv_offset_scale: vec4<f32>,
	normal_uv_offset_scale: vec4<f32>,
	normal2nd_uv_offset_scale: vec4<f32>,
	normal2nd_scale_mask_uv_offset_scale: vec4<f32>,
	normal2nd_params: vec4<f32>,
	shade_uv_offset_scale: vec4<f32>,
	rim_uv_offset_scale: vec4<f32>,
	emission_uv_offset_scale: vec4<f32>,
	emission_uv_anim_params: vec4<f32>,
	reflection_color_uv_offset_scale: vec4<f32>,
	smoothness_uv_offset_scale: vec4<f32>,
	metallic_uv_offset_scale: vec4<f32>,
	anisotropy_tangent_uv_offset_scale: vec4<f32>,
	anisotropy_scale_mask_uv_offset_scale: vec4<f32>,
	anisotropy_shift_noise_uv_offset_scale: vec4<f32>,
	shadow_strength_mask_uv_offset_scale: vec4<f32>,
	shadow_border_mask_uv_offset_scale: vec4<f32>,
	shadow_blur_mask_uv_offset_scale: vec4<f32>,
	matcap_blend_mask_uv_offset_scale: vec4<f32>,
	matcap_tex_uv_offset_scale: vec4<f32>,
	matcap_bump_uv_offset_scale: vec4<f32>,
	matcap2_blend_mask_uv_offset_scale: vec4<f32>,
	matcap2_tex_uv_offset_scale: vec4<f32>,
	matcap2_bump_uv_offset_scale: vec4<f32>,
	alpha_mask_uv_offset_scale: vec4<f32>,
	main_color_adjust_params: vec4<f32>,
	main_gradation_params: vec4<f32>,
	main2nd_color: vec4<f32>,
	main2nd_params: vec4<f32>,
	main2nd_ext: vec4<f32>,
	main2nd_distance_fade: vec4<f32>,
	main2nd_decal_flags: vec4<f32>,
	main2nd_decal_transform: vec4<f32>,
	main2nd_decal_animation: vec4<f32>,
	main2nd_decal_sub_param: vec4<f32>,
	main2nd_uv_offset_scale: vec4<f32>,
	main2nd_blend_mask_uv_offset_scale: vec4<f32>,
	main2nd_dissolve_color: vec4<f32>,
	main2nd_dissolve_params: vec4<f32>,
	main2nd_dissolve_pos: vec4<f32>,
	main2nd_dissolve_ext: vec4<f32>,
	main2nd_dissolve_mask_uv_offset_scale: vec4<f32>,
	main2nd_dissolve_noise_uv_offset_scale: vec4<f32>,
	main2nd_dissolve_noise_uv_anim_params: vec4<f32>,
	main3rd_color: vec4<f32>,
	main3rd_params: vec4<f32>,
	main3rd_ext: vec4<f32>,
	main3rd_distance_fade: vec4<f32>,
	main3rd_decal_flags: vec4<f32>,
	main3rd_decal_transform: vec4<f32>,
	main3rd_decal_animation: vec4<f32>,
	main3rd_decal_sub_param: vec4<f32>,
	main3rd_uv_offset_scale: vec4<f32>,
	main3rd_blend_mask_uv_offset_scale: vec4<f32>,
	main3rd_dissolve_color: vec4<f32>,
	main3rd_dissolve_params: vec4<f32>,
	main3rd_dissolve_pos: vec4<f32>,
	main3rd_dissolve_ext: vec4<f32>,
	main3rd_dissolve_mask_uv_offset_scale: vec4<f32>,
	main3rd_dissolve_noise_uv_offset_scale: vec4<f32>,
	main3rd_dissolve_noise_uv_anim_params: vec4<f32>,
}

struct MorphU {
	target_count: u32,
	vertex_count: u32,
	_pad: vec2<u32>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var screen_tex: texture_2d<f32>;
@group(0) @binding(2) var screen_samp: sampler;
@group(0) @binding(3) var audio_link_tex: texture_2d<f32>;
@group(0) @binding(4) var received_shadow_tex: texture_depth_2d;
@group(1) @binding(0) var<uniform> drawt: DrawTransform;
@group(1) @binding(1) var tex: texture_2d<f32>;
@group(1) @binding(2) var base_samp: sampler;
@group(1) @binding(3) var shade_tex: texture_2d<f32>;
@group(1) @binding(4) var shading_shift_tex: texture_2d<f32>;
@group(1) @binding(5) var matcap_tex: texture_2d<f32>;
@group(1) @binding(6) var rim_tex: texture_2d<f32>;
@group(1) @binding(7) var emissive_tex: texture_2d<f32>;
@group(1) @binding(8) var outline_width_tex: texture_2d<f32>;
@group(1) @binding(9) var uv_anim_mask_tex: texture_2d<f32>;
@group(1) @binding(10) var<uniform> drawu: DrawMaterial;
@group(1) @binding(11) var normal_tex: texture_2d<f32>;
@group(1) @binding(12) var occlusion_tex: texture_2d<f32>;
@group(1) @binding(13) var reflection_tex: texture_cube<f32>;
@group(1) @binding(14) var shade_samp: sampler;
@group(1) @binding(15) var shading_shift_samp: sampler;
@group(1) @binding(16) var matcap_samp: sampler;
@group(1) @binding(17) var rim_samp: sampler;
@group(1) @binding(18) var emissive_samp: sampler;
@group(1) @binding(19) var outline_width_samp: sampler;
@group(1) @binding(20) var normal_samp: sampler;
@group(1) @binding(21) var occlusion_samp: sampler;
@group(1) @binding(22) var reflection_samp: sampler;
@group(1) @binding(23) var uv_anim_mask_samp: sampler;
@group(1) @binding(24) var shadow_border_mask_tex: texture_2d<f32>;
@group(1) @binding(25) var shadow_blur_mask_tex: texture_2d<f32>;
@group(1) @binding(26) var shadow_border_mask_samp: sampler;
@group(1) @binding(27) var shadow_blur_mask_samp: sampler;
@group(1) @binding(28) var reflection_color_tex: texture_2d<f32>;
@group(1) @binding(29) var smoothness_tex: texture_2d<f32>;
@group(1) @binding(30) var metallic_tex: texture_2d<f32>;
@group(1) @binding(31) var reflection_color_samp: sampler;
@group(1) @binding(32) var smoothness_samp: sampler;
@group(1) @binding(33) var metallic_samp: sampler;
@group(1) @binding(34) var matcap_blend_mask_tex: texture_2d<f32>;
@group(1) @binding(35) var matcap_blend_mask_samp: sampler;
@group(1) @binding(36) var alpha_mask_tex: texture_2d<f32>;
@group(1) @binding(37) var alpha_mask_samp: sampler;
@group(1) @binding(38) var matcap2_tex: texture_2d<f32>;
@group(1) @binding(39) var matcap2_blend_mask_tex: texture_2d<f32>;
@group(1) @binding(40) var outline_tex: texture_2d<f32>;
@group(1) @binding(41) var main2nd_tex: texture_2d<f32>;
@group(1) @binding(42) var main3rd_tex: texture_2d<f32>;
@group(1) @binding(43) var main2nd_blend_mask_tex: texture_2d<f32>;
@group(1) @binding(44) var main3rd_blend_mask_tex: texture_2d<f32>;
@group(1) @binding(45) var normal2nd_tex: texture_2d<f32>;
@group(1) @binding(46) var emission_gradation_tex: texture_2d<f32>;
@group(1) @binding(47) var main_gradation_tex: texture_2d<f32>;
@group(1) @binding(48) var emission2nd_tex: texture_2d<f32>;
@group(1) @binding(49) var emission2nd_blend_mask_tex: texture_2d<f32>;
@group(1) @binding(50) var emission2nd_gradation_tex: texture_2d<f32>;
@group(1) @binding(51) var anisotropy_tangent_tex: texture_2d<f32>;
@group(1) @binding(52) var anisotropy_scale_mask_tex: texture_2d<f32>;
@group(1) @binding(53) var anisotropy_shift_noise_tex: texture_2d<f32>;
@group(1) @binding(54) var emission_blend_mask_tex: texture_2d<f32>;
@group(1) @binding(55) var rim_shade_mask_tex: texture_2d<f32>;
@group(1) @binding(56) var backlight_color_tex: texture_2d<f32>;
@group(1) @binding(57) var shadow2_color_tex: texture_2d<f32>;
@group(1) @binding(58) var shadow3_color_tex: texture_2d<f32>;
@group(1) @binding(59) var fur_vector_tex: texture_2d<f32>;
@group(1) @binding(60) var fur_length_mask_tex: texture_2d<f32>;
@group(1) @binding(61) var fur_noise_mask_tex: texture_2d<f32>;
@group(1) @binding(62) var fur_mask_tex: texture_2d<f32>;
@group(1) @binding(63) var glitter_color_tex: texture_2d<f32>;
@group(1) @binding(64) var glitter_shape_tex: texture_2d<f32>;
@group(1) @binding(65) var dissolve_mask_tex: texture_2d<f32>;
@group(1) @binding(66) var dissolve_noise_mask_tex: texture_2d<f32>;
@group(1) @binding(67) var parallax_tex: texture_2d<f32>;
@group(1) @binding(68) var main2nd_dissolve_mask_tex: texture_2d<f32>;
@group(1) @binding(69) var main2nd_dissolve_noise_mask_tex: texture_2d<f32>;
@group(1) @binding(70) var main3rd_dissolve_mask_tex: texture_2d<f32>;
@group(1) @binding(71) var main3rd_dissolve_noise_mask_tex: texture_2d<f32>;
@group(1) @binding(72) var normal2nd_scale_mask_tex: texture_2d<f32>;
@group(1) @binding(73) var matcap_bump_tex: texture_2d<f32>;
@group(1) @binding(74) var matcap2_bump_tex: texture_2d<f32>;
@group(1) @binding(75) var main_color_adjust_mask_tex: texture_2d<f32>;
@group(1) @binding(76) var audio_link_mask_tex: texture_2d<f32>;
@group(1) @binding(77) var audio_link_local_map_tex: texture_2d<f32>;
@group(2) @binding(0) var<storage, read> bones: array<mat4x4<f32>>;
@group(3) @binding(0) var<uniform> morphu: MorphU;
@group(3) @binding(1) var<storage, read> morph_weights: array<f32>;
@group(3) @binding(2) var<storage, read> morph_deltas: array<vec4<f32>>;

struct VsIn {
	@location(0) pos: vec3<f32>,
	@location(1) norm: vec3<f32>,
	@location(2) tangent: vec4<f32>,
	@location(3) uv: vec2<f32>,
	@location(4) joints: vec4<u32>,
	@location(5) weights: vec4<f32>,
	@location(6) color: vec4<f32>,
	@location(7) uv1: vec2<f32>,
	@location(8) uv2: vec2<f32>,
	@location(9) uv3: vec2<f32>,
}

struct VsOut {
	@builtin(position) clip: vec4<f32>,
	@location(0) wn: vec3<f32>,
	@location(1) uv: vec2<f32>,
	@location(2) wp: vec3<f32>,
	@location(3) wt: vec4<f32>,
	@location(4) uv1: vec2<f32>,
	@location(5) uv2: vec2<f32>,
	@location(6) uv3: vec2<f32>,
	@location(7) @interpolate(flat) id_mask: vec4<f32>,
	@location(8) op: vec3<f32>,
}

struct FurVsOut {
	@builtin(position) clip: vec4<f32>,
	@location(0) wn: vec3<f32>,
	@location(1) uv: vec2<f32>,
	@location(2) wp: vec3<f32>,
	@location(3) wt: vec4<f32>,
	@location(4) uv1: vec2<f32>,
	@location(5) uv2: vec2<f32>,
	@location(6) uv3: vec2<f32>,
	@location(7) @interpolate(flat) id_mask: vec4<f32>,
	@location(8) op: vec3<f32>,
	@location(9) fur_layer: f32,
	@location(10) fur_alpha: f32,
	@location(11) fur_card_side: f32,
	@location(12) fur_uv0: vec2<f32>,
}

struct ComputeFurCardsVsIn {
	@location(0) position_layer: vec4<f32>,
	@location(1) normal_side: vec4<f32>,
	@location(2) uv: vec2<f32>,
	@location(3) fur_alpha: f32,
	@location(4) root_position: vec4<f32>,
	@location(5) pre_position: vec4<f32>,
}

fn mat3_upper(m: mat4x4<f32>) -> mat3x3<f32> {
	return mat3x3<f32>(m[0].xyz, m[1].xyz, m[2].xyz);
}

fn normal_matrix(m: mat4x4<f32>) -> mat3x3<f32> {
	let upper = mat3_upper(m);
	let c0 = upper[0];
	let c1 = upper[1];
	let c2 = upper[2];
	let det = dot(c0, cross(c1, c2));
	if (abs(det) <= 0.0000001) {
		return upper;
	}
	return mat3x3<f32>(cross(c1, c2), cross(c2, c0), cross(c0, c1)) * (1.0 / det);
}

fn object_negative_scale_sign() -> f32 {
	return select(1.0, -1.0, determinant(mat3_upper(drawt.model)) < 0.0);
}

const DBG_BIND_POSE_RIGID: u32 = 1u;

fn morphed_position_normal_tangent(pos_in: vec3<f32>, norm_in: vec3<f32>, tangent_in: vec3<f32>, vertex_index: u32) -> array<vec3<f32>, 3> {
	var pos = pos_in;
	var norm = norm_in;
	var tangent = tangent_in;
	if (vertex_index < morphu.vertex_count) {
		for (var morph_target = 0u; morph_target < morphu.target_count; morph_target = morph_target + 1u) {
			let weight = morph_weights[morph_target];
			if (abs(weight) > 0.000001) {
				let base = (morph_target * morphu.vertex_count + vertex_index) * 3u;
				pos = pos + morph_deltas[base].xyz * weight;
				norm = norm + morph_deltas[base + 1u].xyz * weight;
				tangent = tangent + morph_deltas[base + 2u].xyz * weight;
			}
		}
	}
	return array<vec3<f32>, 3>(pos, normalize(norm), normalize(tangent));
}

fn lil_texture_load_repeat(tex_in: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
	let dims = textureDimensions(tex_in);
	let xy = vec2<i32>(fract(uv) * vec2<f32>(dims));
	return textureLoad(tex_in, xy, 0);
}

fn lil_calc_audio_link_mask_uv(uv0: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>) -> vec2<f32> {
	var uv_mask = uv0;
	let mask_mode = drawu.audio_link_mask_params.x;
	if (mask_mode >= 0.5 && mask_mode < 1.5) {
		uv_mask = uv1;
	} else if (mask_mode >= 1.5 && mask_mode < 2.5) {
		uv_mask = uv2;
	} else if (mask_mode >= 2.5 && mask_mode < 3.5) {
		uv_mask = uv3;
	}
	return lil_calc_uv_scroll_rotate(uv_mask, drawu.audio_link_mask_uv_offset_scale, drawu.audio_link_mask_uv_anim_params);
}

fn lil_calc_audio_link_vertex_value(uv0: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>, pos: vec3<f32>) -> array<f32, 2> {
	var out_value = array<f32, 2>(0.0, 1.0);
	if (drawu.audio_link_params.x <= 0.5 || drawu.audio_link_vertex_params.x <= 0.5) {
		return out_value;
	}
	let mode = drawu.audio_link_vertex_params.y;
	var audio_link_x = drawu.audio_link_vertex_uv_params.y;
	var audio_link_y = drawu.audio_link_vertex_uv_params.w;
	var audio_link_mask = vec4<f32>(1.0);
	if (mode >= 0.5 && mode < 1.5) {
		audio_link_x = distance(pos, drawu.audio_link_vertex_start.xyz) * drawu.audio_link_vertex_uv_params.x + drawu.audio_link_vertex_uv_params.y;
	} else if (mode >= 1.5 && mode < 2.5) {
		let rotated = lil_rotate_uv(uv0, drawu.audio_link_vertex_uv_params.z);
		audio_link_x = rotated.x * drawu.audio_link_vertex_uv_params.x + drawu.audio_link_vertex_uv_params.y;
	} else if (mode >= 3.5 && mode < 4.5) {
		audio_link_mask = lil_texture_load_repeat(audio_link_mask_tex, lil_calc_audio_link_mask_uv(uv0, uv1, uv2, uv3));
		audio_link_x = audio_link_mask.r;
		audio_link_y = audio_link_mask.g;
	}
	out_value[1] = audio_link_mask.b;
	let fallback_value = drawu.audio_link_default.x - clamp(fract(frame.time_params.x * drawu.audio_link_default.z - audio_link_x) + drawu.audio_link_default.w, 0.0, 1.0) * drawu.audio_link_default.y * drawu.audio_link_default.x;
	out_value[0] = clamp(fallback_value, 0.0, 1.0);
	if (drawu.audio_link_vertex_params.z > 0.5) {
		let local_x = audio_link_x + fract(-frame.time_params.x * drawu.audio_link_local_map_params.x / 60.0 * drawu.audio_link_local_map_params.y) + drawu.audio_link_local_map_params.z;
		out_value[0] = lil_texture_load_repeat(audio_link_local_map_tex, vec2<f32>(local_x, audio_link_y)).r;
		return out_value;
	}
	if (frame.audio_link_params.x > 0.5) {
		let tex_x = i32(clamp(fract(audio_link_x), 0.0, 0.999) * f32(textureDimensions(audio_link_tex).x));
		let tex_y = i32(clamp(audio_link_y * 0.0625, 0.0, 0.999) * f32(textureDimensions(audio_link_tex).y));
		out_value[0] = textureLoad(audio_link_tex, vec2<i32>(tex_x, tex_y), 0).r;
	}
	out_value[0] = clamp(out_value[0], 0.0, 1.0);
	return out_value;
}

fn skinned_position_normal(v: VsIn, vertex_index: u32) -> VsOut {
	var o: VsOut;
	let morphed = morphed_position_normal_tangent(v.pos, v.norm, v.tangent.xyz, vertex_index);
	var pos = morphed[0];
	let norm = morphed[1];
	let tangent = morphed[2];
	let tangent_sign = select(1.0, -1.0, v.tangent.w < 0.0) * object_negative_scale_sign();
	let j0 = v.joints.x;
	let j1 = v.joints.y;
	let j2 = v.joints.z;
	let j3 = v.joints.w;
	let dbg = bitcast<u32>(drawu.params.w);
	if (dbg & DBG_BIND_POSE_RIGID) != 0u {
		var op = pos;
		var wp = drawt.model * vec4<f32>(pos, 1.0);
		let mn = normal_matrix(drawt.model) * norm;
		let audio_link_vertex = lil_calc_audio_link_vertex_value(v.uv, v.uv1, v.uv2, v.uv3, pos);
		if (audio_link_vertex[0] != 0.0 && audio_link_vertex[1] != 0.0) {
			let offset_os = norm * drawu.audio_link_vertex_strength.w + drawu.audio_link_vertex_strength.xyz;
			let offset_ws = mat3_upper(drawt.model) * offset_os;
			op = op + offset_os * audio_link_vertex[0] * audio_link_vertex[1];
			wp = vec4<f32>(wp.xyz + offset_ws * audio_link_vertex[0] * audio_link_vertex[1], wp.w);
		}
		let mt = mat3_upper(drawt.model) * tangent;
		o.wn = normalize(mn);
		o.uv = v.uv;
		o.uv1 = v.uv1;
		o.uv2 = v.uv2;
		o.uv3 = v.uv3;
		o.id_mask = lil_id_mask_vertex_state(v, vertex_index);
		o.op = op;
		o.wp = wp.xyz;
		o.wt = vec4<f32>(mt, tangent_sign);
		o.clip = frame.view_proj * wp;
		return o;
	}
	let m0 = bones[j0];
	let m1 = bones[j1];
	let m2 = bones[j2];
	let m3 = bones[j3];
	let p0 = m0 * vec4<f32>(pos, 1.0);
	let p1 = m1 * vec4<f32>(pos, 1.0);
	let p2 = m2 * vec4<f32>(pos, 1.0);
	let p3 = m3 * vec4<f32>(pos, 1.0);
	let local_p = v.weights.x * p0 + v.weights.y * p1 + v.weights.z * p2 + v.weights.w * p3;
	var op = local_p.xyz;
	var wp = drawt.model * local_p;

	let n0 = mat3_upper(m0) * norm;
	let n1 = mat3_upper(m1) * norm;
	let n2 = mat3_upper(m2) * norm;
	let n3 = mat3_upper(m3) * norm;
	let local_n = normalize(v.weights.x * n0 + v.weights.y * n1 + v.weights.z * n2 + v.weights.w * n3);
	let wn = normalize(normal_matrix(drawt.model) * local_n);
	let audio_link_vertex = lil_calc_audio_link_vertex_value(v.uv, v.uv1, v.uv2, v.uv3, pos);
	if (audio_link_vertex[0] != 0.0 && audio_link_vertex[1] != 0.0) {
		let offset_os = norm * drawu.audio_link_vertex_strength.w + drawu.audio_link_vertex_strength.xyz;
		let offset_local = v.weights.x * (mat3_upper(m0) * offset_os) + v.weights.y * (mat3_upper(m1) * offset_os) + v.weights.z * (mat3_upper(m2) * offset_os) + v.weights.w * (mat3_upper(m3) * offset_os);
		let offset_ws = mat3_upper(drawt.model) * offset_local;
		op = op + offset_local * audio_link_vertex[0] * audio_link_vertex[1];
		wp = vec4<f32>(wp.xyz + offset_ws * audio_link_vertex[0] * audio_link_vertex[1], wp.w);
	}
	let t0 = mat3_upper(m0) * tangent;
	let t1 = mat3_upper(m1) * tangent;
	let t2 = mat3_upper(m2) * tangent;
	let t3 = mat3_upper(m3) * tangent;
	let local_t = v.weights.x * t0 + v.weights.y * t1 + v.weights.z * t2 + v.weights.w * t3;
	let wt = mat3_upper(drawt.model) * local_t;

	o.wn = wn;
	o.uv = v.uv;
	o.uv1 = v.uv1;
	o.uv2 = v.uv2;
	o.uv3 = v.uv3;
	o.id_mask = lil_id_mask_vertex_state(v, vertex_index);
	o.op = op;
	o.wp = wp.xyz;
	o.wt = vec4<f32>(wt, tangent_sign);
	o.clip = frame.view_proj * wp;
	return o;
}

fn fur_vs_out_from_base(o: VsOut) -> FurVsOut {
	var out: FurVsOut;
	out.clip = o.clip;
	out.wn = o.wn;
	out.uv = o.uv;
	out.uv1 = o.uv1;
	out.uv2 = o.uv2;
	out.uv3 = o.uv3;
	out.id_mask = o.id_mask;
	out.op = o.op;
	out.wp = o.wp;
	out.wt = o.wt;
	out.fur_layer = 0.0;
	out.fur_alpha = 1.0;
	out.fur_card_side = 0.0;
	out.fur_uv0 = o.uv;
	return out;
}

fn normalize_or(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
	let len2 = dot(v, v);
	if len2 <= 0.0000001 {
		return fallback;
	}
	return v * inverseSqrt(len2);
}

fn normalize_or2(v: vec2<f32>, fallback: vec2<f32>) -> vec2<f32> {
	let len2 = dot(v, v);
	if len2 <= 0.0000001 {
		return fallback;
	}
	return v * inverseSqrt(len2);
}

fn lil_rotate_uv(uv: vec2<f32>, angle: f32) -> vec2<f32> {
	let s = sin(angle);
	let c = cos(angle);
	let centered = uv - vec2<f32>(0.5, 0.5);
	return vec2<f32>(
		centered.x * c - centered.y * s,
		centered.x * s + centered.y * c,
	) + vec2<f32>(0.5, 0.5);
}

fn lil_id_mask_range(mask_input: u32, flags0: vec4<f32>, flags1: vec4<f32>) -> bool {
	let vertex = f32(mask_input);
	let indices0 = round(drawu.id_mask_indices0);
	let indices1 = round(drawu.id_mask_indices1);
	let a0 = vertex - indices0.x;
	let a1 = vertex - indices0.y;
	let a2 = vertex - indices0.z;
	let a3 = vertex - indices0.w;
	let a4 = vertex - indices1.x;
	let a5 = vertex - indices1.y;
	let a6 = vertex - indices1.z;
	let a7 = vertex - indices1.w;
	let b0 = vec4<f32>(clamp(a0 + 1.0, 0.0, 1.0), clamp(a1 + 1.0, 0.0, 1.0), clamp(a2 + 1.0, 0.0, 1.0), clamp(a3 + 1.0, 0.0, 1.0)) *
		vec4<f32>(clamp(-a1, 0.0, 1.0), clamp(-a2, 0.0, 1.0), clamp(-a3, 0.0, 1.0), clamp(-a4, 0.0, 1.0));
	let b1 = vec4<f32>(clamp(a4 + 1.0, 0.0, 1.0), clamp(a5 + 1.0, 0.0, 1.0), clamp(a6 + 1.0, 0.0, 1.0), clamp(a7 + 1.0, 0.0, 1.0)) *
		vec4<f32>(clamp(-a5, 0.0, 1.0), clamp(-a6, 0.0, 1.0), clamp(-a7, 0.0, 1.0), 1.0);
	return dot(b0, flags0) + dot(b1, flags1) > 0.5;
}

fn lil_id_mask_bit(mask_input: u32, flags0: vec4<f32>, flags1: vec4<f32>) -> bool {
	let enable0 = u32(round(flags0.x)) + u32(round(flags0.y)) * 2u + u32(round(flags0.z)) * 4u + u32(round(flags0.w)) * 8u;
	let enable1 = u32(round(flags1.x)) * 16u + u32(round(flags1.y)) * 32u + u32(round(flags1.z)) * 64u + u32(round(flags1.w)) * 128u;
	let enable_mask = enable0 + enable1;
	return mask_input != 0u && (enable_mask & mask_input) == mask_input;
}

fn lil_id_mask_matches(mask_input: u32, flags0: vec4<f32>, flags1: vec4<f32>) -> bool {
	if drawu.id_mask_params.z > 0.5 {
		return lil_id_mask_bit(mask_input, flags0, flags1);
	}
	return lil_id_mask_range(mask_input, flags0, flags1);
}

fn lil_id_mask_vertex_state(v: VsIn, vertex_index: u32) -> vec4<f32> {
	if drawu.id_mask_params.x <= 0.5 {
		return vec4<f32>(1.0, 1.0, 0.0, 0.0);
	}
	var mask_input = vertex_index;
	if drawu.id_mask_params.y < 0.5 {
		mask_input = u32(max(round(v.uv.x), 0.0));
	} else if drawu.id_mask_params.y < 1.5 {
		mask_input = u32(max(round(v.uv1.x), 0.0));
	} else if drawu.id_mask_params.y < 2.5 {
		mask_input = u32(max(round(v.uv2.x), 0.0));
	} else if drawu.id_mask_params.y < 3.5 {
		mask_input = u32(max(round(v.uv3.x), 0.0));
	}
	let masked = lil_id_mask_matches(mask_input, drawu.id_mask_flags0, drawu.id_mask_flags1);
	if drawu.id_mask_params.w > 0.5 {
		let prior_masked = lil_id_mask_matches(mask_input, drawu.id_mask_prior_flags0, drawu.id_mask_prior_flags1);
		return vec4<f32>(select(1.0, 0.0, masked && prior_masked), select(0.0, 1.0, masked != prior_masked), select(0.0, 1.0, prior_masked), 0.0);
	}
	return vec4<f32>(select(1.0, 0.0, masked), 1.0, 0.0, 0.0);
}

@vertex
fn vs_main(v: VsIn, @builtin(vertex_index) vertex_index: u32) -> VsOut {
	var o = skinned_position_normal(v, vertex_index);
	if (drawu.material_ext_params.z > 0.5) {
		o.clip = o.clip - frame.view_proj * vec4<f32>(lil_fake_shadow_direction() * drawu.fake_shadow_vector.w, 0.0);
	}
	return o;
}

// The FakeShadow shader takes no light direction from the material, and leaves the probe's as it is.
fn lil_fake_shadow_direction() -> vec3<f32> {
	let main_light = frame.light_color.rgb * frame.light_color.w;
	let probe = select(vec3<f32>(0.0), (frame.sh_ar.xyz + frame.sh_ag.xyz + frame.sh_ab.xyz) * 0.333333, unity_sh_available());
	let light = normalize(frame.light_dir.xyz) * lil_light_direction_luminance(main_light)
		+ unity_sh_dir_to_untoon_dir(probe + vec3<f32>(0.001, 0.002, 0.001));
	let vector = unity_sh_dir_to_untoon_dir(drawu.fake_shadow_vector.xyz);
	let own = safe_normalize_or((drawt.object * vec4<f32>(vector, 0.0)).xyz, vec3<f32>(0.0)) * length(vector);
	return safe_normalize_or(normalize(light) + own, vec3<f32>(0.0, 1.0, 0.0));
}

fn unpack_fur_vector_map(texel: vec4<f32>, scale: f32) -> vec3<f32> {
	var n = vec3<f32>(texel.a * texel.r, texel.g, 1.0) * 2.0 - vec3<f32>(1.0);
	n.x = n.x * scale;
	n.y = n.y * scale;
	if (dot(n, n) < 0.000001) {
		return vec3<f32>(0.0, 0.0, 1.0);
	}
	n.z = sqrt(max(1.0 - min(dot(n.xy, n.xy), 1.0), 0.0));
	return n;
}

fn lil_blend_normal_ts(dst_normal: vec3<f32>, src_normal: vec3<f32>) -> vec3<f32> {
	return vec3<f32>(dst_normal.xy + src_normal.xy, dst_normal.z * src_normal.z);
}

// VRM 1.0 packs the outline width in green.
fn outline_width_mask(texel: vec4<f32>) -> f32 {
	let flags = bitcast<u32>(drawu.params.w);
	return select(texel.r, texel.g, (flags & MAT_MTOON) != 0u && (flags & MAT_MTOON_V0) == 0u);
}

// Moves a vertex sideways by a share of the picture's height. Past a certain distance the outline shrinks with the avatar.
fn mtoon_screen_outline(clip: vec4<f32>, n: vec3<f32>, width: f32) -> vec4<f32> {
	let row_x = vec3<f32>(frame.view_proj[0][0], frame.view_proj[1][0], frame.view_proj[2][0]);
	let row_y = vec3<f32>(frame.view_proj[0][1], frame.view_proj[1][1], frame.view_proj[2][1]);
	let scale_x = length(row_x);
	let scale_y = length(row_y);
	let clip_n = vec2<f32>(dot(row_x, n), dot(row_y, n));
	let dir = clip_n / max(length(clip_n), 0.000001);
	let toward = dot(vec3<f32>(frame.view[0][2], frame.view[1][2], frame.view[2][2]), n);
	let is_v0 = (bitcast<u32>(drawu.params.w) & MAT_MTOON_V0) != 0u;
	let side = clamp(1.0 - select(toward * toward, abs(toward), is_v0), 0.0, 1.0);
	let max_distance = select(scale_y, drawu.outline_ext_params.z, drawu.outline_ext_params.z > 0.0);
	let offset = dir * (2.0 * width * min(clip.w, max_distance) * side);
	return vec4<f32>(clip.x + offset.x * scale_x / max(scale_y, 0.000001), clip.y + offset.y, clip.zw);
}

@vertex
fn vs_outline(v: VsIn, @builtin(vertex_index) vertex_index: u32) -> VsOut {
	var o = skinned_position_normal(v, vertex_index);
	if (drawu.outline_params.x < 0.5 || drawu.outline_params.y <= 0.0) {
		return o;
	}
	let n = normalize(o.wn);
	let uv = animated_uv(o.uv);
	let mask = outline_width_mask(textureSampleLevel(outline_width_tex, outline_width_samp, uv, 0.0));
	if (drawu.outline_params.x >= 1.5) {
		o.clip = mtoon_screen_outline(o.clip, n, drawu.outline_params.y * mask);
		return o;
	}
	let distance_fix = mix(1.0, clamp(length(frame.camera_pos.xyz - o.wp), 0.0, 1.0), clamp(drawu.outline_ext_params.x, 0.0, 1.0));
	var width = drawu.outline_params.y * mask * distance_fix;
	var side = n;
	if (drawu.outline_ext_params.w > 1.5) {
		let written = v.color.rgb * 2.0 - 1.0;
		side = o.wt.xyz * written.x + cross(n, o.wt.xyz) * o.wt.w * written.y + n * written.z;
		width = width * v.color.a;
	} else if (drawu.outline_ext_params.w > 0.5) {
		width = width * v.color.r;
	}
	let wp = o.wp + side * width;
	let away = safe_normalize_or(wp - frame.camera_pos.xyz, vec3<f32>(0.0));
	o.clip = frame.view_proj * vec4<f32>(wp + away * drawu.outline_ext_params.y, 1.0);
	return o;
}

fn compute_fur_cards_vs(v: ComputeFurCardsVsIn, cutout_pre: bool) -> FurVsOut {
	var o: FurVsOut;
	let local_position = select(v.position_layer.xyz, v.pre_position.xyz, cutout_pre);
	let center_wp = (drawt.model * vec4<f32>(local_position, 1.0)).xyz;
	let wn = normalize_or(normal_matrix(drawt.model) * v.normal_side.xyz, vec3<f32>(0.0, 1.0, 0.0));
	let view_dir = normalize_or(frame.camera_pos.xyz - center_wp, vec3<f32>(0.0, 0.0, 1.0));
	let side_dir = normalize_or(cross(view_dir, wn), normalize_or(cross(vec3<f32>(0.0, 1.0, 0.0), wn), vec3<f32>(1.0, 0.0, 0.0)));
	let side_width = v.normal_side.w;
	let world_pos = center_wp + side_dir * side_width;
	let wp = vec4<f32>(world_pos, 1.0);
	o.clip = frame.view_proj * wp;
	o.wn = wn;
	o.uv = v.uv;
	o.uv1 = v.uv;
	o.uv2 = v.uv;
	o.uv3 = v.uv;
	o.id_mask = vec4<f32>(1.0, 1.0, 0.0, 0.0);
	o.op = local_position;
	o.wp = world_pos;
	o.wt = vec4<f32>(1.0, 0.0, 0.0, 1.0);
	o.fur_layer = clamp(v.position_layer.w, 0.0, 1.0);
	o.fur_alpha = 1.0 + clamp(v.fur_alpha, 0.0, 1.0);
	o.fur_card_side = select(0.0, select(-1.0, 1.0, side_width >= 0.0), abs(side_width) > 0.0000001);
	o.fur_uv0 = v.uv;
	return o;
}

@vertex
fn vs_compute_fur_cards(v: ComputeFurCardsVsIn) -> FurVsOut {
	return compute_fur_cards_vs(v, false);
}

@vertex
fn vs_compute_fur_cards_pre(v: ComputeFurCardsVsIn) -> FurVsOut {
	return compute_fur_cards_vs(v, true);
}

const DBG_SOLID_PRIM_COLOR: u32 = 2u;
const DBG_DISABLE_RIM: u32 = 4u;
const DBG_DISABLE_MATCAP: u32 = 16u;
const DBG_DISABLE_EMISSIVE: u32 = 32u;
const DBG_DISABLE_SHADE_COLOR: u32 = 64u;
const DBG_BASE_TEXTURE_ONLY: u32 = 128u;
const DBG_DISABLE_NORMAL_MAP: u32 = 256u;
const MAT_DOUBLE_SIDED: u32 = 512u;
const MAT_CULL_FRONT: u32 = 2048u;
const MAT_UNTOON_GEM_PROFILE: u32 = 8192u;
const MAT_UNTOON_REFRACTION_PROFILE: u32 = 16384u;
const MAT_UNTOON_ADDITIVE_BLEND: u32 = 32768u;
const MAT_LILTOON_SOURCE: u32 = 65536u;
const MAT_FUR_CULL_FRONT: u32 = 131072u;
const MAT_FUR_CULL_BACK: u32 = 262144u;
const MAT_MTOON: u32 = 524288u;
const MAT_MTOON_V0: u32 = 1048576u;

/// MASK（Lit/Unlit）: ゲートはテクスチャ α のみ。
fn mask_discard_lit_unlit(alb: vec3<f32>, a: f32, alpha_kind: f32, cutoff: f32) {
	_ = alb;
	if alpha_kind > 0.5 && alpha_kind < 1.5 {
		if a < cutoff {
			discard;
		}
	}
}

/// Toon MASK: VRoid clothing often leaves RGB in fully transparent texels, so gate on alpha only.
fn mask_discard_toon(alb: vec3<f32>, a: f32, alpha_kind: f32, cutoff: f32) {
	_ = alb;
	if alpha_kind > 0.5 && alpha_kind < 1.5 {
		if a < cutoff {
			discard;
		}
	}
}

fn liltoon_cutout_alpha(a: f32, alpha_kind: f32, cutoff: f32) -> f32 {
	if alpha_kind > 0.5 && alpha_kind < 1.5 {
		return clamp((a - cutoff) / max(fwidth(a), 0.0001) + 0.5, 0.0, 1.0);
	}
	return a;
}

fn liltoon_blend_discard(a: f32, alpha_kind: f32, cutoff: f32, enabled: bool) {
	// lilToon's transparent fragment path still performs clip(alpha - _Cutoff)
	// before blending. Without this, atlas edge alpha becomes unintended
	// see-through cloth instead of discarded texels.
	if enabled && alpha_kind > 1.5 {
		if a < cutoff {
			discard;
		}
	}
}

fn fragment_out_alpha(alpha_kind: f32, a: f32, base_color_a: f32) -> f32 {
	if alpha_kind > 1.5 {
		return clamp(a, 0.0, 1.0);
	}
	if alpha_kind > 0.5 && alpha_kind < 1.5 {
		return 1.0;
	}
	return base_color_a;
}

fn apply_lil_alpha_mask(a: f32, uv: vec2<f32>) -> f32 {
	let mode = i32(round(drawu.alpha_mask_params.x));
	if (mode <= 0) {
		return a;
	}
	let mask_uv = uv * drawu.alpha_mask_uv_offset_scale.zw + drawu.alpha_mask_uv_offset_scale.xy;
	let raw_mask = textureSample(alpha_mask_tex, alpha_mask_samp, mask_uv).r;
	let alpha_mask = clamp(raw_mask * drawu.alpha_mask_params.y + drawu.alpha_mask_params.z, 0.0, 1.0);
	if (mode == 1) {
		return alpha_mask;
	}
	if (mode == 2) {
		return a * alpha_mask;
	}
	if (mode == 3) {
		return clamp(a + alpha_mask, 0.0, 1.0);
	}
	if (mode == 4) {
		return clamp(a - alpha_mask, 0.0, 1.0);
	}
	return a;
}

fn fur_layer_alpha(uv: vec2<f32>, fur_uv0: vec2<f32>, layer: f32, length_mask: f32, card_side: f32, fur_cutout_pre: bool) -> f32 {
	if (length_mask > 1.0) {
		let compute_fur_cards_alpha = clamp(length_mask - 1.0, 0.0, 1.0);
		let center_alpha = pow(1.0 - clamp(abs(card_side), 0.0, 1.0), 1.65);
		let fur_mask = textureSample(fur_mask_tex, base_samp, uv).r;
		let layer01 = clamp(layer, 0.0, 1.0);
		let noise_uv = fur_uv0 * max(drawu.fur_noise_params.xy, vec2<f32>(0.0001, 0.0001)) + drawu.fur_noise_params.zw;
		let fur_noise_mask = textureSample(fur_noise_mask_tex, base_samp, noise_uv).r;
		let root_offset = drawu.fur_ext_params.z;
		let fur_layer_shift = layer01 - layer01 * root_offset + root_offset;
		let fur_layer_abs = abs(fur_layer_shift);
		let layer_alpha = select(
			clamp(fur_noise_mask - fur_layer_shift * fur_layer_abs * fur_layer_abs, 0.0, 1.0),
			clamp(fur_noise_mask - fur_layer_shift * fur_layer_abs * fur_layer_abs * fur_layer_abs + 0.25, 0.0, 1.0),
			fur_cutout_pre,
		);
		return compute_fur_cards_alpha * center_alpha * layer_alpha * fur_mask;
	}
	if (layer <= 0.0) {
		return 1.0;
	}
	let fur_mask = textureSample(fur_mask_tex, base_samp, uv).r;
	let noise_uv = fur_uv0 * max(drawu.fur_noise_params.xy, vec2<f32>(0.0001, 0.0001)) + drawu.fur_noise_params.zw;
	let fur_noise_mask = textureSample(fur_noise_mask_tex, base_samp, noise_uv).r;
	let root_offset = drawu.fur_ext_params.z;
	let fur_layer_shift = layer - layer * root_offset + root_offset;
	let fur_layer_abs = abs(fur_layer_shift);
	let fur_alpha = select(
		clamp(fur_noise_mask - fur_layer_shift * fur_layer_abs * fur_layer_abs, 0.0, 1.0),
		clamp(fur_noise_mask - fur_layer_shift * fur_layer_abs * fur_layer_abs * fur_layer_abs + 0.25, 0.0, 1.0),
		fur_cutout_pre,
	);
	return fur_alpha * fur_mask * clamp(length_mask, 0.0, 1.0);
}

fn fur_layer_ao(layer: f32, fur_uv0: vec2<f32>, fur_cutout_pre: bool) -> f32 {
	if (layer <= 0.0) {
		return 1.0;
	}
	let fur_ao = clamp(drawu.fur_ext_params.y, 0.0, 1.0);
	if (fur_cutout_pre) {
		let cutout_ao = fur_ao * clamp(1.0 - fwidth(layer), 0.0, 1.0);
		return layer * cutout_ao * 2.0 + 1.0 - cutout_ao;
	}
	let noise_uv = fur_uv0 * max(drawu.fur_noise_params.xy, vec2<f32>(0.0001, 0.0001)) + drawu.fur_noise_params.zw;
	let fur_noise_mask = textureSample(fur_noise_mask_tex, base_samp, noise_uv).r;
	return clamp(1.0 - fur_noise_mask + fur_noise_mask * layer, 0.0, 1.0) * fur_ao * 1.25 + 1.0 - fur_ao;
}

fn premultiply_when_blending(rgb: vec3<f32>, out_a: f32, alpha_kind: f32, premultiply: bool) -> vec3<f32> {
	if alpha_kind > 1.5 && premultiply {
		return rgb * clamp(out_a * max(drawu.alpha_mask_params.w, 0.0), 0.0, 1.0);
	}
	return rgb;
}

fn lil_apply_distance_fade(rgb: vec3<f32>, out_a: f32, wp: vec3<f32>, n: vec3<f32>, v: vec3<f32>, front_facing: bool) -> vec4<f32> {
	let fade_params = drawu.distance_fade;
	if abs(fade_params.z) <= 0.000001 {
		return vec4<f32>(rgb, out_a);
	}
	let denom = select(0.000001, fade_params.y - fade_params.x, abs(fade_params.y - fade_params.x) > 0.000001);
	let depth = length(frame.camera_pos.xyz - wp);
	var dist_fade = clamp((depth - fade_params.x) / denom, 0.0, 1.0);
	if abs(fade_params.w) <= 0.000001 {
		dist_fade = dist_fade * fade_params.z;
	} else {
		let facing = select(0.0, 1.0, front_facing);
		dist_fade = select(dist_fade * fade_params.z, fade_params.z, facing < (fade_params.w - 1.0));
	}
	var fade_color = drawu.distance_fade_color.rgb;
	if drawu.distance_fade_rim_color.a > 0.0 {
		let fade_rim = pow(clamp(1.0 - abs(dot(normalize(n), normalize(v))), 0.0, 1.0), max(drawu.distance_fade_params.y, 0.00001));
		fade_color = mix(fade_color, drawu.distance_fade_rim_color.rgb * rgb, fade_rim * drawu.distance_fade_rim_color.a);
	}
	if drawu.distance_fade_color.a < 0.0 {
		return vec4<f32>(mix(rgb, fade_color, dist_fade), out_a - dist_fade);
	}
	return vec4<f32>(
		mix(rgb, fade_color * drawu.distance_fade_color.a, dist_fade),
		mix(out_a, out_a * drawu.distance_fade_color.a, dist_fade),
	);
}

fn lil_apply_dissolve(alpha: f32, uv: vec2<f32>, wp: vec3<f32>, dissolve_active: f32, invert: f32) -> vec2<f32> {
	let params = vec4<f32>(round(drawu.dissolve_params.x), round(drawu.dissolve_params.y), drawu.dissolve_params.z, max(drawu.dissolve_params.w, 0.000001));
	if params.x <= 0.0 || dissolve_active <= 0.5 {
		return vec2<f32>(alpha, 0.0);
	}
	let dissolve_mask_uv = uv * drawu.dissolve_mask_uv_offset_scale.zw + drawu.dissolve_mask_uv_offset_scale.xy;
	let dissolve_mask_val = textureSample(dissolve_mask_tex, base_samp, dissolve_mask_uv).r;
	let dissolve_noise_uv = lil_calc_uv_scroll_rotate(uv, drawu.dissolve_noise_uv_offset_scale, drawu.dissolve_noise_uv_anim_params);
	let dissolve_noise = (textureSample(dissolve_noise_mask_tex, base_samp, dissolve_noise_uv).r - 0.5) * drawu.dissolve_ext.x * drawu.dissolve_ext.z;
	let has_noise = drawu.dissolve_ext.z > 0.5;
	var dissolve_mask = select(1.0, dissolve_mask_val, params.x == 1.0 && drawu.dissolve_ext.y > 0.5);
	var dissolve_alpha = 0.0;
	if params.x == 1.0 {
		let value = dissolve_mask + dissolve_noise;
		dissolve_alpha = 1.0 - clamp(abs(value - params.z) / params.w, 0.0, 1.0);
		dissolve_mask = select(0.0, 1.0, value > params.z);
	} else if params.x == 2.0 {
		let directional = select(lil_rotate_uv(uv, drawu.dissolve_pos.w).x, dot(uv, normalize_or2(drawu.dissolve_pos.xy, vec2<f32>(1.0, 0.0))) + dissolve_noise, has_noise);
		let shape_value = select(distance(uv, drawu.dissolve_pos.xy) + dissolve_noise, directional, params.y == 1.0);
		dissolve_mask = dissolve_mask * select(0.0, 1.0, shape_value > params.z);
		dissolve_alpha = 1.0 - clamp(abs(shape_value - params.z) / params.w, 0.0, 1.0);
	} else if params.x == 3.0 {
		let shape_value = select(distance(wp, drawu.dissolve_pos.xyz), dot(wp, normalize_or(drawu.dissolve_pos.xyz, vec3<f32>(1.0, 0.0, 0.0))), params.y == 1.0) + dissolve_noise;
		dissolve_mask = dissolve_mask * select(0.0, 1.0, shape_value > params.z);
		dissolve_alpha = 1.0 - clamp(abs(shape_value - params.z) / params.w, 0.0, 1.0);
	}
	let dissolve_alpha_mask = select(dissolve_mask, 1.0 - dissolve_mask, invert > 0.5);
	let edge_alpha = select(dissolve_alpha, 1.0 - dissolve_alpha, invert > 0.5);
	return vec2<f32>(alpha * dissolve_alpha_mask, edge_alpha);
}

fn lil_udim_discard(i: VsOut) -> bool {
	if drawu.udim_discard_params.x <= 0.5 {
		return false;
	}
	let udim = lil_select_uv(drawu.udim_discard_params.z, i.uv, i.uv1, i.uv2, i.uv3);
	let xmask = vec4<f32>(
		select(0.0, 1.0, udim.x >= 0.0 && udim.x < 1.0),
		select(0.0, 1.0, udim.x >= 1.0 && udim.x < 2.0),
		select(0.0, 1.0, udim.x >= 2.0 && udim.x < 3.0),
		select(0.0, 1.0, udim.x >= 3.0 && udim.x < 4.0),
	);
	var discarded = 0.0;
	discarded = discarded + select(0.0, dot(drawu.udim_discard_row0, xmask), udim.y >= 0.0 && udim.y < 1.0);
	discarded = discarded + select(0.0, dot(drawu.udim_discard_row1, xmask), udim.y >= 1.0 && udim.y < 2.0);
	discarded = discarded + select(0.0, dot(drawu.udim_discard_row2, xmask), udim.y >= 2.0 && udim.y < 3.0);
	discarded = discarded + select(0.0, dot(drawu.udim_discard_row3, xmask), udim.y >= 3.0 && udim.y < 4.0);
	let in_grid = udim.y >= 0.0 && udim.y < 4.0 && udim.x >= 0.0 && udim.x < 4.0;
	return in_grid && discarded > 0.001;
}

fn discard_invisible_transparent_zwrite(a: f32, alpha_kind: f32, transparent_zwrite: f32) {
	if alpha_kind > 1.5 && transparent_zwrite > 0.5 && a <= 0.001 {
		discard;
	}
}

fn discard_transparent_back_pass(a: f32, alpha_kind: f32) {
	// lilToon's FORWARD_BACK clips by _PreCutoff alone. _Cutoff belongs to the
	// main pass and _SubpassCutoff to the shadow caster.
	if alpha_kind > 1.5 && a < max(drawu.alpha_ext_params.z, 1.0 / 255.0) {
		discard;
	}
}

fn discard_by_cull_mode(front_facing: bool, flags: u32) {
	if front_facing && (flags & MAT_CULL_FRONT) != 0u {
		discard;
	}
	if !front_facing && (flags & MAT_DOUBLE_SIDED) == 0u && (flags & MAT_CULL_FRONT) == 0u {
		discard;
	}
}

fn discard_by_liltoon_cull_factor(front_facing: bool, cull_factor: f32) {
	if cull_factor < 0.5 {
		return;
	}
	if cull_factor < 1.5 {
		if front_facing {
			discard;
		}
		return;
	}
	if !front_facing {
		discard;
	}
}

fn face_normal(n: vec3<f32>, front_facing: bool, flags: u32) -> vec3<f32> {
	if front_facing || (flags & MAT_DOUBLE_SIDED) == 0u {
		return n;
	}
	return -n;
}

// lilToon culls fur shells and cards by _FurCull, not by the base pass's _Cull.
fn discard_by_fur_cull(front_facing: bool, flags: u32) {
	if (front_facing && (flags & MAT_FUR_CULL_FRONT) != 0u) || (!front_facing && (flags & MAT_FUR_CULL_BACK) != 0u) {
		discard;
	}
}

fn lil_ortho_normalize(tangent: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
	let projected = tangent - normal * dot(normal, tangent);
	let len = length(projected);
	return select(vec3<f32>(0.0, 1.0, 0.0), projected / len, len > 0.0001);
}

// lilToon's matcap position. lilToon works in Unity's left-handed world with V growing upward; here the world is
// right-handed and V grows downward, so the right vector, UV1 and the finished V are turned around. `uv_offset_scale`
// is written for a downward V, and lilToon's own offset is taken back out of it.
fn toon_matcap_uv(
	uv1: vec2<f32>,
	n: vec3<f32>,
	v: vec3<f32>,
	uv_offset_scale: vec4<f32>,
	blend_uv1: vec2<f32>,
	perspective: f32,
	z_rot_cancel: f32,
) -> vec2<f32> {
	let camera_dir = normalize_or(
		vec3<f32>(frame.view[0][2], frame.view[1][2], frame.view[2][2]),
		vec3<f32>(0.0, 0.0, 1.0),
	);
	let normal_vd = normalize_or(select(camera_dir, v, perspective >= 0.5), camera_dir);
	let camera_up = vec3<f32>(frame.view[0][1], frame.view[1][1], frame.view[2][1]);
	let bitangent_src = select(camera_up, vec3<f32>(0.0, 1.0, 0.0), z_rot_cancel >= 0.5);
	let bitangent = lil_ortho_normalize(bitangent_src, normal_vd);
	let tangent = cross(bitangent, normal_vd);
	var uv_mat = vec2<f32>(dot(tangent, n), dot(bitangent, n));
	uv_mat = mix(
		uv_mat,
		clamp(vec2<f32>(uv1.x, 1.0 - uv1.y), vec2<f32>(0.0), vec2<f32>(1.0)) * 2.0 - vec2<f32>(1.0),
		clamp(blend_uv1, vec2<f32>(0.0), vec2<f32>(1.0)),
	);
	let unity_offset = vec2<f32>(uv_offset_scale.x, 1.0 - uv_offset_scale.w - uv_offset_scale.y);
	uv_mat = uv_mat * uv_offset_scale.zw + unity_offset;
	return vec2<f32>(uv_mat.x, -uv_mat.y) * 0.5 + vec2<f32>(0.5, 0.5);
}

fn toon_reflection_uv(n: vec3<f32>, v: vec3<f32>) -> vec2<f32> {
	let r = normalize(reflect(-v, n));
	let u = atan2(r.z, r.x) * 0.15915494309189535 + 0.5;
	let vv = acos(clamp(r.y, -1.0, 1.0)) * 0.3183098861837907;
	return vec2<f32>(u, vv);
}

fn clip_to_screen_uv(clip: vec4<f32>) -> vec2<f32> {
	let ndc = clip.xy / max(clip.w, 0.000001);
	return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

// From the position in the world, because the small preview is drawn with the full-size copy.
fn screen_uv(world_pos: vec3<f32>) -> vec2<f32> {
	return clamp(clip_to_screen_uv(frame.view_proj * vec4<f32>(world_pos, 1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
}

fn screen_normal_offset(world_pos: vec3<f32>, normal: vec3<f32>, base_uv: vec2<f32>) -> vec2<f32> {
	let shifted_clip = frame.view_proj * vec4<f32>(world_pos + normalize(normal) * 0.05, 1.0);
	let projected = clip_to_screen_uv(shifted_clip) - base_uv;
	let fallback = vec2<f32>(normal.x, -normal.y) * 0.02;
	let use_fallback = length(projected) < 0.000001 || !all(projected == projected);
	return clamp(select(projected, fallback, use_fallback), vec2<f32>(-0.08), vec2<f32>(0.08));
}

fn liltoon_refraction_offset(normal: vec3<f32>) -> vec2<f32> {
	// lilToon Gem uses mul((float3x3)LIL_MATRIX_V, fd.N).xy for screen refraction.
	let view_normal = normalize((frame.view * vec4<f32>(normalize(normal), 0.0)).xyz);
	return view_normal.xy;
}

fn linearstep(edge0: f32, edge1: f32, x: f32) -> f32 {
	return clamp((x - edge0) / max(edge1 - edge0, 0.00001), 0.0, 1.0);
}

fn lil_tooning_scale(value: f32, border: f32, blur: f32) -> f32 {
	let aa_scale = max(drawu.alpha_ext_params.y, 0.0);
	let border_min = clamp(border - blur * 0.5, 0.0, 1.0);
	let border_max = clamp(border + blur * 0.5, 0.0, 1.0);
	let width = clamp(border_max - border_min + fwidth(value) * aa_scale, 0.0001, 1.0);
	return clamp((value - border_min) / width, 0.0, 1.0);
}

fn lil_tooning_scale_range(value: f32, border: f32, blur: f32, border_range: f32) -> f32 {
	let aa_scale = max(drawu.alpha_ext_params.y, 0.0);
	let border_min = clamp(border - blur * 0.5 - border_range, 0.0, 1.0);
	let border_max = clamp(border + blur * 0.5, 0.0, 1.0);
	let width = clamp(border_max - border_min + fwidth(value) * aa_scale, 0.0001, 1.0);
	return clamp((value - border_min) / width, 0.0, 1.0);
}

fn lil_tooning_no_saturate_scale(value: f32, border: f32, blur: f32, aa_scale: f32) -> f32 {
	let border_min = clamp(border - blur * 0.5, 0.0, 1.0);
	let border_max = clamp(border + blur * 0.5, 0.0, 1.0);
	let width = clamp(border_max - border_min + fwidth(value) * aa_scale, 0.0001, 1.0);
	return (value - border_min) / width;
}

fn lil_tooning_no_saturate_scale_range(value: f32, border: f32, blur: f32, border_range: f32, aa_scale: f32) -> f32 {
	let border_min = clamp(border - blur * 0.5 - border_range, 0.0, 1.0);
	let border_max = clamp(border + blur * 0.5, 0.0, 1.0);
	let width = clamp(border_max - border_min + fwidth(value) * aa_scale, 0.0001, 1.0);
	return (value - border_min) / width;
}

fn lil_blend_color(dst: vec3<f32>, src: vec3<f32>, src_a: f32, blend_mode: f32) -> vec3<f32> {
	let add = dst + src;
	let mul = dst * src;
	var out_col = src;
	if (blend_mode >= 0.5 && blend_mode < 1.5) {
		out_col = add;
	} else if (blend_mode >= 1.5 && blend_mode < 2.5) {
		out_col = max(add - mul, dst);
	} else if (blend_mode >= 2.5) {
		out_col = mul;
	}
	return mix(dst, out_col, clamp(src_a, 0.0, 1.0));
}

fn lil_blend_color3(dst: vec3<f32>, src: vec3<f32>, src_a: vec3<f32>, blend_mode: f32) -> vec3<f32> {
	let add = dst + src;
	let mul = dst * src;
	var out_col = src;
	if (blend_mode >= 0.5 && blend_mode < 1.5) {
		out_col = add;
	} else if (blend_mode >= 1.5 && blend_mode < 2.5) {
		out_col = max(add - mul, dst);
	} else if (blend_mode >= 2.5) {
		out_col = mul;
	}
	return mix(dst, out_col, clamp(src_a, vec3<f32>(0.0), vec3<f32>(1.0)));
}

fn lil_blend_weighted_color(dst: vec3<f32>, weighted_src: vec3<f32>, src_a: f32, blend_mode: f32) -> vec3<f32> {
	let a = clamp(src_a, 0.0, 1.0);
	let src = select(vec3<f32>(0.0, 0.0, 0.0), weighted_src / max(a, 0.00001), a > 0.00001);
	return lil_blend_color(dst, src, a, blend_mode);
}

fn lil_backface_visibility(backface_mask: f32, front_facing: bool) -> f32 {
	let backface_visible = 1.0 - step(0.000001, clamp(backface_mask, 0.0, 1.0));
	return select(backface_visible, 1.0, front_facing);
}

fn lil_flip_backface_normal(n: vec3<f32>, front_facing: bool, flip_backface_normal: f32) -> vec3<f32> {
	return select(n, -n, !front_facing && flip_backface_normal > 0.5);
}

// lilToon keeps the vertex normal on back faces unless _FlipNormal asks for the flip.
// Other double-sided materials always light the side being viewed.
fn toon_face_normal(n: vec3<f32>, front_facing: bool, flags: u32, flip_backface_normal: f32) -> vec3<f32> {
	let faced = select(face_normal(n, front_facing, flags), n, (flags & MAT_LILTOON_SOURCE) != 0u);
	return lil_flip_backface_normal(faced, front_facing, flip_backface_normal);
}

// The normal that lilToon calls origN: never flipped.
fn toon_origin_normal(n: vec3<f32>, front_facing: bool, flags: u32, flip_backface_normal: f32) -> vec3<f32> {
	return select(toon_face_normal(n, front_facing, flags, flip_backface_normal), n, (flags & MAT_LILTOON_SOURCE) != 0u);
}

fn lil_shadow_border_ao_mask(mask: vec3<f32>) -> vec3<f32> {
	return clamp(
		vec3<f32>(
			mask.r * drawu.shadow_ao_shift.x + drawu.shadow_ao_shift.y,
			mask.g * drawu.shadow_ao_shift.z + drawu.shadow_ao_shift.w,
			mask.b * drawu.shadow_ao_shift2.x + drawu.shadow_ao_shift2.y,
		),
		vec3<f32>(0.0),
		vec3<f32>(1.0),
	);
}

fn lil_shadow_apply_pre_ao(value: f32, mask: f32, post_ao: bool) -> f32 {
	return select(value * mask, value, post_ao);
}

fn lil_shadow_apply_post_ao(value: f32, mask: f32, post_ao: bool) -> f32 {
	return select(value, value * mask, post_ao);
}

fn lil_apply_rim_shade(lit: vec3<f32>, geometry_n: vec3<f32>, n: vec3<f32>, v: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
	if (drawu.rim_shade_params.x <= 0.5) {
		return lit;
	}
	let rim_shade_n = mix(geometry_n, n, clamp(drawu.rim_ext_params.w, 0.0, 1.0));
	let rim_shade_raw = pow(clamp(1.0 - abs(dot(rim_shade_n, v)), 0.0, 1.0), max(drawu.rim_shade_params.w, 0.00001));
	let rim_shade_mask = textureSample(rim_shade_mask_tex, rim_samp, uv).r;
	let rim_shade = lil_tooning_scale(
		rim_shade_raw,
		clamp(drawu.rim_shade_params.y, 0.0, 1.0),
		clamp(drawu.rim_shade_params.z, 0.0, 1.0)
	) * rim_shade_mask * clamp(drawu.rim_shade_color.a, 0.0, 1.0);
	return mix(lit, lit * drawu.rim_shade_color.rgb, rim_shade);
}

struct GlitterVoronoi {
	near: vec4<f32>,
	nearoffset: vec2<f32>,
}

fn lil_glitter_hash(cell: vec2<f32>) -> vec3<f32> {
	let h = dot(cell, vec2<f32>(12.9898, 78.233));
	return fract(sin(vec3<f32>(h, h, h)) * vec3<f32>(46203.4357, 21091.5327, 35771.1966));
}

fn lil_nsq_distance(a: vec2<f32>, b: vec2<f32>) -> f32 {
	let d = a - b;
	return dot(d, d);
}

fn lil_glitter_voronoi(pos: vec2<f32>, scale_randomize: f32) -> GlitterVoronoi {
	let q = floor(pos);
	let noise0 = lil_glitter_hash(q);
	let noise1 = lil_glitter_hash(q + vec2<f32>(1.0, 0.0));
	let noise2 = lil_glitter_hash(q + vec2<f32>(0.0, 1.0));
	let noise3 = lil_glitter_hash(q + vec2<f32>(1.0, 1.0));
	let fracpos = fract(pos).xyxy + vec4<f32>(0.5, 0.5, -0.5, -0.5);
	var dist4 = vec4<f32>(
		lil_nsq_distance(fracpos.xy, noise0.xy),
		lil_nsq_distance(fracpos.zy, noise1.xy),
		lil_nsq_distance(fracpos.xw, noise2.xy),
		lil_nsq_distance(fracpos.zw, noise3.xy),
	);
	dist4 = mix(dist4, dist4 / max(vec4<f32>(noise0.z, noise1.z, noise2.z, noise3.z), vec4<f32>(0.001)), clamp(scale_randomize, 0.0, 1.0));

	let nearoffset0 = select(vec3<f32>(1.0, 0.0, dist4.y), vec3<f32>(0.0, 0.0, dist4.x), dist4.x < dist4.y);
	let nearoffset1 = select(vec3<f32>(1.0, 1.0, dist4.w), vec3<f32>(0.0, 1.0, dist4.z), dist4.z < dist4.w);
	let nearoffset = select(nearoffset1.xy, nearoffset0.xy, nearoffset0.z < nearoffset1.z);
	let near0 = select(vec4<f32>(noise1, dist4.y), vec4<f32>(noise0, dist4.x), dist4.x < dist4.y);
	let near1 = select(vec4<f32>(noise3, dist4.w), vec4<f32>(noise2, dist4.z), dist4.z < dist4.w);
	return GlitterVoronoi(select(near1, near0, near0.w < near1.w), nearoffset);
}

fn lil_select_uv(mode: f32, uv0: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>) -> vec2<f32> {
	if (mode < 0.5) {
		return uv0;
	}
	if (mode < 1.5) {
		return uv1;
	}
	if (mode < 2.5) {
		return uv2;
	}
	return uv3;
}

fn lil_select_layer_uv(mode: f32, uv0: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>, uv_mat: vec2<f32>) -> vec2<f32> {
	if (mode < 3.5) {
		return lil_select_uv(mode, uv0, uv1, uv2, uv3);
	}
	return uv_mat;
}

fn lil_select_emission_uv(mode: f32, uv0: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>, uv_rim: vec2<f32>) -> vec2<f32> {
	if (mode < 3.5) {
		return lil_select_uv(mode, uv0, uv1, uv2, uv3);
	}
	return uv_rim;
}

fn lil_is_in_0_to_1_scalar(value_in: f32, nv: f32) -> f32 {
	let value = 0.5 - abs(value_in - 0.5);
	return clamp(value / clamp(fwidth(value), 0.0001, max(nv, 0.0001)), 0.0, 1.0);
}

fn lil_is_in_0_to_1(uv: vec2<f32>, nv: f32) -> f32 {
	return lil_is_in_0_to_1_scalar(uv.x, nv) * lil_is_in_0_to_1_scalar(uv.y, nv);
}

fn lil_calc_atlas_animation_uv(uv: vec2<f32>, decal_animation: vec4<f32>, decal_sub_param: vec4<f32>) -> vec2<f32> {
	if decal_animation.x <= 0.0 || decal_animation.y <= 0.0 || decal_animation.z <= 0.0 {
		return uv;
	}
	var out_uv = mix(vec2<f32>(uv.x, 1.0 - uv.y), vec2<f32>(0.5, 0.5), clamp(decal_sub_param.z, 0.0, 1.0));
	let anim_time = select(decal_animation.z, floor(frame.time_params.x * decal_animation.w) % decal_animation.z, decal_animation.w != 0.0);
	let offset = vec2<f32>(anim_time % decal_animation.x, floor(anim_time / decal_animation.x));
	out_uv = (out_uv + offset) * decal_sub_param.xy / max(decal_animation.xy, vec2<f32>(1.0, 1.0));
	out_uv.y = 1.0 - out_uv.y;
	return out_uv;
}

fn lil_calc_decal_uv(uv: vec2<f32>, uv_st: vec4<f32>, angle: f32, flags: vec4<f32>, transform: vec4<f32>, is_right_hand: bool) -> vec2<f32> {
	var out_uv = uv;
	if flags.w > 0.5 {
		out_uv.x = abs(out_uv.x - 0.5) + 0.5;
	}
	out_uv = out_uv * uv_st.zw + uv_st.xy;
	if transform.z > 0.5 && uv.x < 0.5 {
		out_uv.x = 1.0 - out_uv.x;
	}
	if transform.y > 0.5 && is_right_hand {
		out_uv.x = 1.0 - out_uv.x;
	}
	if flags.y > 0.5 && is_right_hand {
		out_uv.x = -1.0;
	}
	if flags.z > 0.5 && !is_right_hand {
		out_uv.x = -1.0;
	}
	out_uv = (out_uv - uv_st.xy) / max(abs(uv_st.zw), vec2<f32>(0.0001, 0.0001));
	out_uv = lil_rotate_uv(out_uv, angle);
	return out_uv * uv_st.zw + uv_st.xy;
}

struct LayerSubTexUv {
	sample_uv: vec2<f32>,
	alpha_mask: f32,
}

fn lil_layer_sub_tex_uv(uv: vec2<f32>, uv_st: vec4<f32>, flags: vec4<f32>, transform: vec4<f32>, decal_animation: vec4<f32>, decal_sub_param: vec4<f32>, nv: f32, is_right_hand: bool) -> LayerSubTexUv {
	if flags.x <= 0.5 {
		return LayerSubTexUv(uv * uv_st.zw + uv_st.xy, 1.0);
	}
	let decal_uv = lil_calc_decal_uv(uv, uv_st, transform.x, flags, transform, is_right_hand);
	let sample_uv = lil_calc_atlas_animation_uv(decal_uv, decal_animation, decal_sub_param);
	return LayerSubTexUv(sample_uv, lil_is_in_0_to_1(decal_uv, clamp(nv - 0.05, 0.0, 1.0)));
}

fn lil_calc_glitter(uv: vec2<f32>, normal: vec3<f32>, view_dir: vec3<f32>, camera_dir: vec3<f32>, light_dir: vec3<f32>) -> vec3<f32> {
	let scale = max(abs(drawu.glitter_params1.xy), vec2<f32>(0.0001, 0.0001));
	let pos_raw = uv * scale;
	let dd = fwidth(pos_raw);
	let random_cell = floor(pos_raw / max(floor(dd + vec2<f32>(3.0, 3.0)), vec2<f32>(1.0, 1.0)));
	let factor = fract(sin(dot(random_cell, vec2<f32>(12.9898, 78.233))) * 46203.4357) + 0.5;
	let factor2 = floor(dd + vec2<f32>(factor * 0.5, factor * 0.5));
	let pos = pos_raw / max(vec2<f32>(1.0, 1.0), factor2) + scale * factor2;
	let voronoi = lil_glitter_voronoi(pos, drawu.glitter_ext2.y);
	let nearest = voronoi.near;
	let unity_time_x = frame.time_params.x * 0.05;
	let time_seed = unity_time_x * drawu.glitter_params2.x;
	var glitter_normal = abs(fract(nearest.xyz * 14.274 + vec3<f32>(time_seed)) * 2.0 - vec3<f32>(1.0));
	glitter_normal = normalize_or(glitter_normal * 2.0 - vec3<f32>(1.0), normal);
	let sensitivity = max(drawu.glitter_ext.x, 0.0001);
	let contrast = max(drawu.glitter_params1.w, 0.0);
	var glitter = dot(glitter_normal, normalize_or(camera_dir, view_dir));
	glitter = abs(fract(glitter * sensitivity + sensitivity) - 0.5) * 4.0 - 1.0;
	glitter = clamp(1.0 - (glitter * contrast + contrast), 0.0, 1.0);
	glitter = pow(glitter, max(drawu.glitter_control.w, 0.0001));
	let size = max(drawu.glitter_params1.z, 0.0);
	glitter = glitter * clamp((size - nearest.w) / max(fwidth(nearest.w), 0.0001), 0.0, 1.0);
	let half_dir = normalize_or(view_dir + light_dir * drawu.glitter_params2.z, normal);
	let nh = clamp(dot(normal, half_dir), 0.0, 1.0);
	glitter = glitter * clamp(nh * drawu.glitter_params2.y + 1.0 - drawu.glitter_params2.y, 0.0, 1.0);
	var glitter_color = glitter - glitter * fract(nearest.xyz * 278.436) * clamp(drawu.glitter_params2.w, 0.0, 1.0);
	if (drawu.glitter_ext3.y > 0.5) {
		var mask_uv = pos - floor(pos) - voronoi.nearoffset + vec2<f32>(0.5, 0.5) - nearest.xy;
		mask_uv = mask_uv / max(drawu.glitter_params1.z, 0.0001) * drawu.glitter_shape_uv_offset_scale.zw + drawu.glitter_shape_uv_offset_scale.xy;
		if (drawu.glitter_ext3.z > 0.5) {
			let angle = nearest.z * 785.238;
			let si = sin(angle);
			let co = cos(angle);
			mask_uv = vec2<f32>(mask_uv.x * co - mask_uv.y * si, mask_uv.x * si + mask_uv.y * co);
		}
		let random_scale = mix(1.0, inverseSqrt(max(nearest.z, 0.001)), clamp(drawu.glitter_ext2.y, 0.0, 1.0));
		mask_uv = mask_uv * random_scale + vec2<f32>(0.5, 0.5);
		let in_bounds = mask_uv.x == clamp(mask_uv.x, 0.0, 1.0) && mask_uv.y == clamp(mask_uv.y, 0.0, 1.0);
		let atlas = max(drawu.glitter_atlas.xy, vec2<f32>(1.0, 1.0));
		mask_uv = (mask_uv + floor(nearest.xy * atlas)) / atlas;
		let mipfactor = 0.125 / max(drawu.glitter_params1.z, 0.0001) * atlas * drawu.glitter_shape_uv_offset_scale.zw * random_scale;
		let shape_tex = textureSampleGrad(glitter_shape_tex, base_samp, mask_uv, abs(dpdx(pos)) * mipfactor.x, abs(dpdy(pos)) * mipfactor.y);
		glitter_color = glitter_color * shape_tex.rgb * select(0.0, shape_tex.a, in_bounds);
	}
	return glitter_color;
}

fn fresnel_lerp(specular: vec3<f32>, grazing_term: f32, nv: f32) -> vec3<f32> {
	let f = pow(clamp(1.0 - nv, 0.0, 1.0), 5.0);
	return mix(specular, vec3<f32>(grazing_term), f);
}

fn lil_gsaa_smoothness(smoothness: f32, normal_ws: vec3<f32>, strength: f32) -> f32 {
	let dx = abs(dpdx(normal_ws));
	let dy = abs(dpdy(normal_ws));
	let dxy = max(dot(dx, dx), dot(dy, dy));
	let roughness_gsaa = dxy / (dxy * 5.0 + 0.002) * max(strength, 0.0);
	return min(smoothness, clamp(1.0 - roughness_gsaa, 0.0, 1.0));
}

fn lil_reflection_mip(perceptual_roughness: f32) -> f32 {
	let p = clamp(perceptual_roughness, 0.0, 1.0);
	return p * (10.2 - 4.2 * p);
}

fn fresnel_term(f0: vec3<f32>, cos_a: f32) -> vec3<f32> {
	let a = 1.0 - clamp(cos_a, 0.0, 1.0);
	return f0 + (vec3<f32>(1.0) - f0) * a * a * a * a * a;
}

fn rgb_to_hsv(c: vec3<f32>) -> vec3<f32> {
	let k = vec4<f32>(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
	let p = mix(vec4<f32>(c.bg, k.wz), vec4<f32>(c.gb, k.xy), select(0.0, 1.0, c.b < c.g));
	let q = mix(vec4<f32>(p.xyw, c.r), vec4<f32>(c.r, p.yzx), select(0.0, 1.0, p.x < c.r));
	let d = q.x - min(q.w, q.y);
	let e = 0.0000001;
	return vec3<f32>(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}

fn hsv_to_rgb(c: vec3<f32>) -> vec3<f32> {
	let p = abs(fract(c.xxx + vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - vec3<f32>(3.0));
	return c.z * mix(vec3<f32>(1.0), clamp(p - vec3<f32>(1.0), vec3<f32>(0.0), vec3<f32>(1.0)), c.y);
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
	let low = c * 12.92;
	let high = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
	return select(high, low, c <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
	let low = c / 12.92;
	let high = pow(max((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(0.0)), vec3<f32>(2.4));
	return select(high, low, c <= vec3<f32>(0.04045));
}

fn lil_tone_correction(color: vec3<f32>, p: vec4<f32>) -> vec3<f32> {
	if (abs(p.x) + abs(p.y - 1.0) + abs(p.z - 1.0) + abs(p.w - 1.0) < 0.000001) {
		return color;
	}
	var hsv = rgb_to_hsv(pow(abs(color), vec3<f32>(p.w)));
	hsv.x = hsv.x + p.x;
	hsv.y = clamp(hsv.y * p.y, 0.0, 1.0);
	hsv.z = clamp(hsv.z * p.z, 0.0, 1.0);
	return hsv_to_rgb(hsv);
}

fn apply_main_color_adjustments(color: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
	let main_color_adjust_mask = textureSample(main_color_adjust_mask_tex, base_samp, uv).r;
	if (main_color_adjust_mask <= 0.000001) {
		return color;
	}
	let adjusted = apply_main_gradation(lil_tone_correction(color, drawu.main_color_adjust_params));
	return mix(color, adjusted, clamp(main_color_adjust_mask, 0.0, 1.0));
}

fn apply_main_gradation(color: vec3<f32>) -> vec3<f32> {
	let strength = clamp(drawu.main_gradation_params.x * drawu.main_gradation_params.y, 0.0, 1.0);
	if (strength <= 0.000001) {
		return color;
	}
	let c = linear_to_srgb(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)));
	let mapped_srgb = vec3<f32>(
		textureSample(main_gradation_tex, base_samp, vec2<f32>(c.r, 0.5)).r,
		textureSample(main_gradation_tex, base_samp, vec2<f32>(c.g, 0.5)).g,
		textureSample(main_gradation_tex, base_samp, vec2<f32>(c.b, 0.5)).b
	);
	let mapped = srgb_to_linear(mapped_srgb);
	return mix(color, mapped, strength);
}

fn apply_lil_main_layer_alpha(base_a: f32, layer_a: f32, alpha_mode: f32) -> f32 {
	if (alpha_mode < 0.5) {
		return base_a;
	}
	if (alpha_mode < 1.5) {
		return layer_a;
	}
	if (alpha_mode < 2.5) {
		return base_a * layer_a;
	}
	if (alpha_mode < 3.5) {
		return clamp(base_a + layer_a, 0.0, 1.0);
	}
	return clamp(base_a - layer_a, 0.0, 1.0);
}

fn apply_lil_layer_distance_fade(layer_a: f32, fade: vec4<f32>, depth: f32) -> f32 {
	if abs(fade.z) <= 0.000001 {
		return layer_a;
	}
	let denom = select(0.000001, fade.y - fade.x, abs(fade.y - fade.x) > 0.000001);
	let fade_alpha = clamp((depth - fade.x) / denom, 0.0, 1.0);
	return mix(layer_a, layer_a * fade_alpha, clamp(fade.z, 0.0, 1.0));
}

fn apply_lil_layer_cull(layer_a: f32, cull: f32, front_facing: bool) -> f32 {
	if (cull > 0.5 && cull < 1.5 && front_facing) || (cull > 1.5 && !front_facing) {
		return 0.0;
	}
	return layer_a;
}

struct MainLayerResult {
	col: vec4<f32>,
	dissolve_emission: vec3<f32>,
	second_unlit: vec4<f32>,
	third_unlit: vec4<f32>,
}

fn lil_apply_layer_dissolve(alpha: f32, uv: vec2<f32>, wp: vec3<f32>, params_in: vec4<f32>, pos: vec4<f32>, mask_val_in: f32, mask_enabled: f32, noise: f32, has_noise: bool) -> vec2<f32> {
	let params = vec4<f32>(round(params_in.x), round(params_in.y), params_in.z, max(params_in.w, 0.000001));
	if params.x <= 0.0 {
		return vec2<f32>(alpha, 0.0);
	}
	var dissolve_mask = select(1.0, mask_val_in, params.x == 1.0 && mask_enabled > 0.5);
	var dissolve_alpha = 0.0;
	if params.x == 1.0 {
		let value = dissolve_mask + noise;
		dissolve_alpha = 1.0 - clamp(abs(value - params.z) / params.w, 0.0, 1.0);
		dissolve_mask = select(0.0, 1.0, value > params.z);
	} else if params.x == 2.0 {
		let directional = select(lil_rotate_uv(uv, pos.w).x, dot(uv, normalize_or2(pos.xy, vec2<f32>(1.0, 0.0))) + noise, has_noise);
		let shape_value = select(distance(uv, pos.xy) + noise, directional, params.y == 1.0);
		dissolve_mask = dissolve_mask * select(0.0, 1.0, shape_value > params.z);
		dissolve_alpha = 1.0 - clamp(abs(shape_value - params.z) / params.w, 0.0, 1.0);
	} else if params.x == 3.0 {
		let shape_value = select(distance(wp, pos.xyz), dot(wp, normalize_or(pos.xyz, vec3<f32>(1.0, 0.0, 0.0))), params.y == 1.0) + noise;
		dissolve_mask = dissolve_mask * select(0.0, 1.0, shape_value > params.z);
		dissolve_alpha = 1.0 - clamp(abs(shape_value - params.z) / params.w, 0.0, 1.0);
	}
	return vec2<f32>(alpha * dissolve_mask, dissolve_alpha);
}

fn apply_lil_main_layers(base: vec4<f32>, uv: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>, uv_mat: vec2<f32>, wp: vec3<f32>, nv: f32, is_right_hand: bool, front_facing: bool, enabled: bool, audio_link_value: f32) -> MainLayerResult {
	var out_col = base;
	var dissolve_emission = vec3<f32>(0.0);
	var second_unlit = vec4<f32>(0.0);
	var third_unlit = vec4<f32>(0.0);
	let depth = length(frame.camera_pos.xyz - wp);
	if (drawu.main2nd_params.x > 0.5) {
		let layer_uv_raw = lil_select_layer_uv(drawu.main2nd_ext.x, uv, uv1, uv2, uv3, uv_mat);
		let layer_uv = lil_layer_sub_tex_uv(layer_uv_raw, drawu.main2nd_uv_offset_scale, drawu.main2nd_decal_flags, drawu.main2nd_decal_transform, drawu.main2nd_decal_animation, drawu.main2nd_decal_sub_param, nv, is_right_hand);
		let layer = textureSample(main2nd_tex, base_samp, layer_uv.sample_uv) * drawu.main2nd_color;
		var layer_alpha = layer.a * layer_uv.alpha_mask * textureSample(main2nd_blend_mask_tex, base_samp, uv).r;
		if (enabled) {
			let dissolve_mask_uv = uv * drawu.main2nd_dissolve_mask_uv_offset_scale.zw + drawu.main2nd_dissolve_mask_uv_offset_scale.xy;
			let dissolve_noise_uv = lil_calc_uv_scroll_rotate(uv, drawu.main2nd_dissolve_noise_uv_offset_scale, drawu.main2nd_dissolve_noise_uv_anim_params);
			let dissolve_noise = (textureSample(main2nd_dissolve_noise_mask_tex, base_samp, dissolve_noise_uv).r - 0.5) * drawu.main2nd_dissolve_ext.x * drawu.main2nd_dissolve_ext.z;
			let dissolve_result = lil_apply_layer_dissolve(
				layer_alpha,
				uv,
				wp,
				drawu.main2nd_dissolve_params,
				drawu.main2nd_dissolve_pos,
				textureSample(main2nd_dissolve_mask_tex, base_samp, dissolve_mask_uv).r,
				drawu.main2nd_dissolve_ext.y,
				dissolve_noise,
				drawu.main2nd_dissolve_ext.z > 0.5
			);
			layer_alpha = dissolve_result.x;
			dissolve_emission = dissolve_emission + drawu.main2nd_dissolve_color.rgb * dissolve_result.y;
		}
		layer_alpha = apply_lil_layer_distance_fade(layer_alpha, drawu.main2nd_distance_fade, depth);
		layer_alpha = apply_lil_layer_cull(layer_alpha, drawu.main2nd_ext.y, front_facing);
		layer_alpha = layer_alpha * mix(1.0, audio_link_value, clamp(drawu.audio_link_ext.z, 0.0, 1.0));
		second_unlit = vec4<f32>(layer.rgb, layer_alpha * (1.0 - clamp(drawu.main2nd_params.y, 0.0, 1.0)));
		let out_alpha = apply_lil_main_layer_alpha(out_col.a, layer_alpha, drawu.main2nd_params.z);
		let out_rgb = lil_blend_color(out_col.rgb, layer.rgb, layer_alpha * drawu.main2nd_params.y, drawu.main2nd_params.w);
		out_col = vec4<f32>(out_rgb, out_alpha);
	}
	if (drawu.main3rd_params.x > 0.5) {
		let layer_uv_raw = lil_select_layer_uv(drawu.main3rd_ext.x, uv, uv1, uv2, uv3, uv_mat);
		let layer_uv = lil_layer_sub_tex_uv(layer_uv_raw, drawu.main3rd_uv_offset_scale, drawu.main3rd_decal_flags, drawu.main3rd_decal_transform, drawu.main3rd_decal_animation, drawu.main3rd_decal_sub_param, nv, is_right_hand);
		let layer = textureSample(main3rd_tex, base_samp, layer_uv.sample_uv) * drawu.main3rd_color;
		var layer_alpha = layer.a * layer_uv.alpha_mask * textureSample(main3rd_blend_mask_tex, base_samp, uv).r;
		if (enabled) {
			let dissolve_mask_uv = uv * drawu.main3rd_dissolve_mask_uv_offset_scale.zw + drawu.main3rd_dissolve_mask_uv_offset_scale.xy;
			let dissolve_noise_uv = lil_calc_uv_scroll_rotate(uv, drawu.main3rd_dissolve_noise_uv_offset_scale, drawu.main3rd_dissolve_noise_uv_anim_params);
			let dissolve_noise = (textureSample(main3rd_dissolve_noise_mask_tex, base_samp, dissolve_noise_uv).r - 0.5) * drawu.main3rd_dissolve_ext.x * drawu.main3rd_dissolve_ext.z;
			let dissolve_result = lil_apply_layer_dissolve(
				layer_alpha,
				uv,
				wp,
				drawu.main3rd_dissolve_params,
				drawu.main3rd_dissolve_pos,
				textureSample(main3rd_dissolve_mask_tex, base_samp, dissolve_mask_uv).r,
				drawu.main3rd_dissolve_ext.y,
				dissolve_noise,
				drawu.main3rd_dissolve_ext.z > 0.5
			);
			layer_alpha = dissolve_result.x;
			dissolve_emission = dissolve_emission + drawu.main3rd_dissolve_color.rgb * dissolve_result.y;
		}
		layer_alpha = apply_lil_layer_distance_fade(layer_alpha, drawu.main3rd_distance_fade, depth);
		layer_alpha = apply_lil_layer_cull(layer_alpha, drawu.main3rd_ext.y, front_facing);
		layer_alpha = layer_alpha * mix(1.0, audio_link_value, clamp(drawu.audio_link_ext.w, 0.0, 1.0));
		third_unlit = vec4<f32>(layer.rgb, layer_alpha * (1.0 - clamp(drawu.main3rd_params.y, 0.0, 1.0)));
		let out_alpha = apply_lil_main_layer_alpha(out_col.a, layer_alpha, drawu.main3rd_params.z);
		let out_rgb = lil_blend_color(out_col.rgb, layer.rgb, layer_alpha * drawu.main3rd_params.y, drawu.main3rd_params.w);
		out_col = vec4<f32>(out_rgb, out_alpha);
	}
	return MainLayerResult(out_col, dissolve_emission, second_unlit, third_unlit);
}

fn animated_uv(uv: vec2<f32>) -> vec2<f32> {
	let base_uv = uv * drawu.uv_offset_scale.zw + drawu.uv_offset_scale.xy;
	let speed = drawu.uv_anim_params.xyz;
	if (abs(speed.x) + abs(speed.y) + abs(speed.z) < 0.000001) {
		return base_uv;
	}
	let mask_texel = textureSampleLevel(uv_anim_mask_tex, uv_anim_mask_samp, base_uv, 0.0);
	let flags = bitcast<u32>(drawu.params.w);
	let is_mtoon = (flags & MAT_MTOON) != 0u;
	// VRM 1.0 packs the mask in blue. MToon slows the motion by the mask instead of blending two places.
	let mask = select(mask_texel.r, mask_texel.b, is_mtoon && (flags & MAT_MTOON_V0) == 0u);
	let t = frame.time_params.x * select(1.0, mask, is_mtoon);
	var out_uv = base_uv + speed.xy * t;
	let angle = speed.z * t;
	let s = sin(angle);
	let c = cos(angle);
	let centered = out_uv - vec2<f32>(0.5, 0.5);
	out_uv = vec2<f32>(centered.x * c - centered.y * s, centered.x * s + centered.y * c) + vec2<f32>(0.5, 0.5);
	return mix(base_uv, out_uv, select(clamp(mask, 0.0, 1.0), 1.0, is_mtoon));
}

fn main_uv_without_animation(uv: vec2<f32>) -> vec2<f32> {
	return uv * drawu.uv_offset_scale.zw + drawu.uv_offset_scale.xy;
}

fn lil_calc_uv_scroll_rotate(uv: vec2<f32>, offset_scale: vec4<f32>, scroll_rotate: vec4<f32>) -> vec2<f32> {
	var out_uv = uv * offset_scale.zw + offset_scale.xy;
	let angle = scroll_rotate.z + scroll_rotate.w * frame.time_params.x;
	let s = sin(angle);
	let c = cos(angle);
	let centered = out_uv - vec2<f32>(0.5, 0.5);
	out_uv = vec2<f32>(centered.x * c - centered.y * s, centered.x * s + centered.y * c) + vec2<f32>(0.5, 0.5);
	return out_uv + fract(scroll_rotate.xy * frame.time_params.x);
}

fn lil_calc_blink(blink: vec4<f32>) -> f32 {
	var out_blink = sin(frame.time_params.x * blink.z + blink.w) * 0.5 + 0.5;
	if (blink.y > 0.5) {
		out_blink = round(out_blink);
	}
	return mix(1.0, out_blink, clamp(blink.x, 0.0, 1.0));
}

fn lil_calc_audio_link_value(nv: f32, uv0: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>, op: vec3<f32>) -> f32 {
	if (drawu.audio_link_params.x <= 0.5) {
		return 1.0;
	}
	let mode = drawu.audio_link_params.y;
	var audio_link_x = drawu.audio_link_uv_params.y;
	var audio_link_y = drawu.audio_link_uv_params.w;
	var audio_link_mask = vec4<f32>(1.0);
	if (mode >= 0.5 && mode < 1.5) {
		audio_link_x = drawu.audio_link_uv_params.x - nv * drawu.audio_link_uv_params.x + drawu.audio_link_uv_params.y;
	} else if (mode >= 1.5 && mode < 2.5) {
		let rotated = lil_rotate_uv(uv0, drawu.audio_link_uv_params.z);
		audio_link_x = rotated.x * drawu.audio_link_uv_params.x + drawu.audio_link_uv_params.y;
	} else if (mode >= 2.5 && mode < 4.5) {
		let uv_mask = lil_calc_audio_link_mask_uv(uv0, uv1, uv2, uv3);
		audio_link_mask = textureSample(audio_link_mask_tex, base_samp, uv_mask);
		if (mode < 3.5) {
			audio_link_x = audio_link_mask.r;
			audio_link_y = audio_link_mask.g;
		} else {
			audio_link_x = fract(audio_link_mask.g * 2.0);
			audio_link_y = 4.5 / 4.0 + floor(audio_link_mask.g * 2.0) / 4.0;
		}
	} else if (mode >= 4.5 && mode < 5.5) {
		audio_link_x = distance(op, drawu.audio_link_start.xyz) * drawu.audio_link_uv_params.x + drawu.audio_link_uv_params.y;
	}
	var value = 1.0;
	if (mode >= 3.5 && mode < 4.5) {
		let default_y = audio_link_mask.r * 4.0 + drawu.audio_link_default.w;
		let default_val = sin(frame.time_params.x * drawu.audio_link_default.z - audio_link_mask.g * drawu.audio_link_default.y) * drawu.audio_link_default.x * drawu.audio_link_uv_params.x + drawu.audio_link_default.x * drawu.audio_link_uv_params.x;
		value = select(0.0, 1.0, select(default_val > default_y, abs(default_val - default_y) < drawu.audio_link_uv_params.w, drawu.audio_link_uv_params.w < 1.0));
	} else {
		value = drawu.audio_link_default.x - clamp(fract(frame.time_params.x * drawu.audio_link_default.z - audio_link_x) + drawu.audio_link_default.w, 0.0, 1.0) * drawu.audio_link_default.y * drawu.audio_link_default.x;
	}
	if (drawu.audio_link_vertex_params.z > 0.5) {
		let local_x = audio_link_x + fract(-frame.time_params.x * drawu.audio_link_local_map_params.x / 60.0 * drawu.audio_link_local_map_params.y) + drawu.audio_link_local_map_params.z;
		value = textureSample(audio_link_local_map_tex, base_samp, vec2<f32>(local_x, audio_link_y)).r;
	} else if (frame.audio_link_params.x > 0.5) {
		let audio_tex = textureSample(audio_link_tex, screen_samp, vec2<f32>(fract(audio_link_x), audio_link_y * 0.0625));
		if (mode >= 3.5 && mode < 4.5) {
			let audio_val = audio_tex.b * drawu.audio_link_uv_params.x * mix(drawu.audio_link_uv_params.y, drawu.audio_link_uv_params.z, audio_link_mask.g);
			value = select(0.0, 1.0, select(audio_val > audio_link_mask.r, abs(audio_val - audio_link_mask.r) < drawu.audio_link_uv_params.w, drawu.audio_link_uv_params.w < 1.0));
		} else {
			value = audio_tex.r;
		}
	}
	return clamp(value, 0.0, 1.0) * audio_link_mask.b;
}

fn lil_parallax_offset(n: vec3<f32>, tangent_in: vec4<f32>, v: vec3<f32>) -> vec2<f32> {
	let tangent_ortho = tangent_in.xyz - n * dot(n, tangent_in.xyz);
	let t = normalize(tangent_ortho);
	let b = normalize(cross(n, t)) * tangent_in.w;
	let view_ts = vec3<f32>(dot(v, t), dot(v, b), max(dot(v, n), 0.0001));
	return view_ts.xy / (view_ts.z + 0.5);
}

fn lil_parallax_view_ts(n: vec3<f32>, tangent_in: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
	let tangent_ortho = tangent_in.xyz - n * dot(n, tangent_in.xyz);
	let t = normalize(tangent_ortho);
	let b = normalize(cross(n, t)) * tangent_in.w;
	return vec3<f32>(dot(v, t), dot(v, b), max(dot(v, n), 0.0001));
}

fn lil_apply_parallax(uv: vec2<f32>, n: vec3<f32>, tangent_in: vec4<f32>, v: vec3<f32>, enabled: bool) -> vec2<f32> {
	if (!enabled || drawu.parallax_params.x <= 0.5) {
		return uv;
	}
	let scale = drawu.parallax_params.z;
	if (abs(scale) <= 0.000001) {
		return uv;
	}
	let view_ts = lil_parallax_view_ts(n, tangent_in, v);
	let parallax_offset = view_ts.xy / (view_ts.z + 0.5);
	let parallax_map_uv = uv * drawu.parallax_uv_offset_scale.zw + drawu.parallax_uv_offset_scale.xy;
	if (drawu.parallax_params.y <= 0.5) {
		let height = (textureSampleLevel(parallax_tex, base_samp, parallax_map_uv, 0.0).r - drawu.parallax_params.w) * scale;
		return uv + height * parallax_offset;
	}

	var ray_pos = vec3<f32>(parallax_map_uv, 1.0) + (1.0 - drawu.parallax_params.w) * scale * view_ts;
	let ray_step_unscaled = -view_ts;
	var ray_step = vec3<f32>(ray_step_unscaled.xy * drawu.parallax_uv_offset_scale.zw, ray_step_unscaled.z);
	let step_count = min(max(u32(abs(scale) * 400.0), 1u), 64u);
	ray_step = ray_step / vec3<f32>(f32(step_count), f32(step_count), max(abs(scale) * f32(step_count), 0.0001));
	var prev_height = 0.0;
	var height = 0.0;
	for (var step = 0u; step < step_count; step = step + 1u) {
		prev_height = height;
		ray_pos = ray_pos + ray_step;
		height = textureSampleLevel(parallax_tex, base_samp, ray_pos.xy, 0.0).r;
		if (height >= ray_pos.z) {
			break;
		}
	}
	let prev_pos = ray_pos.xy - ray_step.xy;
	let next_delta = height - ray_pos.z;
	let prev_delta = prev_height - ray_pos.z + ray_step.z;
	let denom = next_delta - prev_delta;
	let weight = select(clamp(next_delta / denom, 0.0, 1.0), 0.0, abs(denom) <= 0.000001);
	let pom_uv = mix(ray_pos.xy, prev_pos, weight);
	return uv + (pom_uv - parallax_map_uv);
}

fn lil_unpack_normal_scale(packed: vec4<f32>, scale: f32) -> vec3<f32> {
	var tn = vec3<f32>(packed.a * packed.r, packed.g, 0.0) * 2.0 - vec3<f32>(1.0, 1.0, 0.0);
	tn.x = tn.x * scale;
	tn.y = tn.y * scale;
	tn.z = sqrt(1.0 - clamp(dot(tn.xy, tn.xy), 0.0, 1.0));
	return tn;
}

fn normal_mapped(n_in: vec3<f32>, tangent_in: vec4<f32>, uv: vec2<f32>, uv1: vec2<f32>, uv2: vec2<f32>, uv3: vec2<f32>, scale: f32) -> vec3<f32> {
	let n = normalize(n_in);
	if (abs(scale) < 0.000001) {
		return n;
	}
	let normal_uv = uv * drawu.normal_uv_offset_scale.zw + drawu.normal_uv_offset_scale.xy;
	var tn = lil_unpack_normal_scale(textureSample(normal_tex, normal_samp, normal_uv), scale);
	if (UNTOON_FEATURE_NORMAL_SECOND > 0.5 && drawu.normal2nd_params.x > 0.5) {
		let normal2nd_base_uv = lil_select_uv(drawu.normal2nd_params.z, uv, uv1, uv2, uv3);
		let normal2nd_uv = normal2nd_base_uv * drawu.normal2nd_uv_offset_scale.zw + drawu.normal2nd_uv_offset_scale.xy;
		let normal2nd_scale_mask_uv = uv * drawu.normal2nd_scale_mask_uv_offset_scale.zw + drawu.normal2nd_scale_mask_uv_offset_scale.xy;
		let scale_mask = textureSample(normal2nd_scale_mask_tex, base_samp, normal2nd_scale_mask_uv).r;
		let tn2 = lil_unpack_normal_scale(textureSample(normal2nd_tex, normal_samp, normal2nd_uv), drawu.normal2nd_params.y * scale_mask);
		tn = vec3<f32>(tn.xy + tn2.xy, tn.z * tn2.z);
	}
	tn = normalize(tn);

	let tangent_ortho = tangent_in.xyz - n * dot(n, tangent_in.xyz);
	let t = normalize(tangent_ortho);
	let b = normalize(cross(n, t)) * tangent_in.w;
	return normalize(t * tn.x + b * tn.y + n * tn.z);
}

fn custom_normal_mapped(
	n_in: vec3<f32>,
	tangent_in: vec4<f32>,
	uv: vec2<f32>,
	uv_offset_scale: vec4<f32>,
	scale: f32,
	which: f32,
) -> vec3<f32> {
	let n = normalize(n_in);
	let map_uv = uv * uv_offset_scale.zw + uv_offset_scale.xy;
	let packed = select(
		textureSample(matcap_bump_tex, normal_samp, map_uv),
		textureSample(matcap2_bump_tex, normal_samp, map_uv),
		which > 0.5,
	);
	var tn = lil_unpack_normal_scale(packed, scale);
	tn = normalize(tn);
	let tangent_ortho = tangent_in.xyz - n * dot(n, tangent_in.xyz);
	let t = normalize(tangent_ortho);
	let b = normalize(cross(n, t)) * tangent_in.w;
	return normalize(t * tn.x + b * tn.y + n * tn.z);
}

fn liltoon_custom_matcap_normal(
	n_in: vec3<f32>,
	tangent_in: vec4<f32>,
	uv: vec2<f32>,
	uv_offset_scale: vec4<f32>,
	scale: f32,
	which: f32,
	front_facing: bool,
	flags: u32,
	flip_backface_normal: f32,
	gem_backface_normal: bool,
	v: vec3<f32>,
) -> vec3<f32> {
	let mapped = custom_normal_mapped(n_in, tangent_in, uv, uv_offset_scale, scale, which);
	let flipped = toon_face_normal(mapped, front_facing, flags, flip_backface_normal);
	return select(flipped, normalize(flipped - v * 0.2), gem_backface_normal);
}

struct AnisotropyBasis {
	normal: vec3<f32>,
	tangent: vec3<f32>,
	bitangent: vec3<f32>,
	amount: f32,
	shift_noise: f32,
	enabled: f32,
}

fn lil_anisotropy_basis(n: vec3<f32>, tangent_in: vec4<f32>, uv: vec2<f32>, v: vec3<f32>) -> AnisotropyBasis {
	if (UNTOON_FEATURE_ANISOTROPY <= 0.5) {
		return AnisotropyBasis(n, n, n, 0.0, 0.0, 0.0);
	}
	let enabled = clamp(drawu.anisotropy_params.x, 0.0, 1.0);
	if (enabled <= 0.000001) {
		return AnisotropyBasis(n, n, n, 0.0, 0.0, 0.0);
	}
	let base_tangent = normalize(tangent_in.xyz - n * dot(n, tangent_in.xyz));
	let base_bitangent = normalize(cross(n, base_tangent)) * tangent_in.w;
	let tangent_uv = uv * drawu.anisotropy_tangent_uv_offset_scale.zw + drawu.anisotropy_tangent_uv_offset_scale.xy;
	var tangent_sample = textureSample(anisotropy_tangent_tex, normal_samp, tangent_uv).xyz * 2.0 - vec3<f32>(1.0, 1.0, 1.0);
	if (dot(tangent_sample, tangent_sample) < 0.000001) {
		tangent_sample = vec3<f32>(1.0, 0.0, 0.0);
	}
	var aniso_t = normalize(base_tangent * tangent_sample.x + base_bitangent * tangent_sample.y + n * tangent_sample.z);
	aniso_t = normalize(aniso_t - n * dot(n, aniso_t));
	let aniso_b = normalize(cross(n, aniso_t)) * tangent_in.w;
	let scale_uv = uv * drawu.anisotropy_scale_mask_uv_offset_scale.zw + drawu.anisotropy_scale_mask_uv_offset_scale.xy;
	let scale_mask = textureSample(anisotropy_scale_mask_tex, base_samp, scale_uv).r;
	let anisotropy = drawu.anisotropy_params.y * scale_mask;
	let aniso_direction = select(aniso_t, aniso_b, anisotropy > 0.0);
	let aniso_direction_ortho = lil_ortho_normalize(aniso_direction, v);
	let aniso_n = normalize(mix(n, aniso_direction_ortho, clamp(abs(anisotropy), 0.0, 1.0)));
	let noise_uv = uv * drawu.anisotropy_shift_noise_uv_offset_scale.zw + drawu.anisotropy_shift_noise_uv_offset_scale.xy;
	let shift_noise = textureSample(anisotropy_shift_noise_tex, base_samp, noise_uv).r - 0.5;
	return AnisotropyBasis(aniso_n, aniso_t, aniso_b, clamp(anisotropy, -1.0, 1.0), shift_noise, enabled);
}

fn authored_occlusion(uv: vec2<f32>, dbg: u32) -> f32 {
	if ((dbg & 1024u) == 0u) {
		return 1.0;
	}
	let strength = clamp(drawu.rim_color.w, 0.0, 2.0);
	let sample = textureSample(occlusion_tex, occlusion_samp, uv).r;
	return clamp(mix(1.0, sample, strength), 0.0, 1.0);
}

fn lil_correct_light_color(raw: vec3<f32>) -> vec3<f32> {
	let min_limit = max(drawu.lighting_ext_params.x, 0.0);
	let max_limit = max(drawu.lighting_ext_params.y, min_limit);
	let limited = clamp(raw, vec3<f32>(min_limit, min_limit, min_limit), vec3<f32>(max_limit, max_limit, max_limit));
	let gray = dot(limited, vec3<f32>(0.33333334, 0.33333334, 0.33333334));
	let monochrome = mix(limited, vec3<f32>(gray, gray, gray), clamp(drawu.lighting_ext_params.z, 0.0, 1.0));
	return mix(monochrome, vec3<f32>(1.0), clamp(drawu.rendering_ext_params.z, 0.0, 1.0));
}

fn lil_direct_light_color() -> vec3<f32> {
	return lil_correct_light_color(frame.light_color.rgb * frame.light_color.w);
}

fn lil_light_direction_luminance(rgb: vec3<f32>) -> f32 {
	return dot(rgb, vec3<f32>(0.0396819152, 0.45802179, 0.00609653955));
}

fn safe_normalize_or(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
	let len2 = dot(v, v);
	if (len2 > 0.00000001) {
		return v * inverseSqrt(len2);
	}
	return fallback;
}

fn unity_sh_dir_to_untoon_dir(n: vec3<f32>) -> vec3<f32> {
	return vec3<f32>(-n.x, n.y, n.z);
}

fn liltoon_light_direction(base_dir: vec3<f32>) -> vec3<f32> {
	let main_light = frame.light_color.rgb * frame.light_color.w;
	let main_dir = base_dir * lil_light_direction_luminance(main_light);
	let sh9_dir_unity = (frame.sh_ar.xyz + frame.sh_ag.xyz + frame.sh_ab.xyz) * 0.333333;
	let sh9_dir_abs_unity = vec3<f32>(sh9_dir_unity.x, abs(sh9_dir_unity.y), sh9_dir_unity.z);
	let sh9_dir = select(vec3<f32>(0.0), unity_sh_dir_to_untoon_dir(sh9_dir_abs_unity), unity_sh_available());
	let custom_dir = unity_sh_dir_to_untoon_dir(drawu.light_direction_override.xyz);
	let merged = main_dir + sh9_dir + custom_dir;
	return safe_normalize_or(merged, base_dir);
}

fn unity_sh_available() -> bool {
	let sum =
		dot(abs(frame.sh_ar), vec4<f32>(1.0)) +
		dot(abs(frame.sh_ag), vec4<f32>(1.0)) +
		dot(abs(frame.sh_ab), vec4<f32>(1.0)) +
		dot(abs(frame.sh_br), vec4<f32>(1.0)) +
		dot(abs(frame.sh_bg), vec4<f32>(1.0)) +
		dot(abs(frame.sh_bb), vec4<f32>(1.0)) +
		// Unity packs 27 coefficients. SHC.w is padding set to 1 even for an empty probe.
		dot(abs(frame.sh_c.rgb), vec3<f32>(1.0));
	return sum > 0.0000001;
}

fn untoon_dir_to_unity_sh_dir(n: vec3<f32>) -> vec3<f32> {
	return vec3<f32>(-n.x, n.y, n.z);
}

fn unity_sh_l0_l2(n_unity: vec3<f32>) -> vec3<f32> {
	let v_b = n_unity.xyzz * n_unity.yzzx;
	return vec3<f32>(
		frame.sh_ar.w + dot(frame.sh_br, v_b),
		frame.sh_ag.w + dot(frame.sh_bg, v_b),
		frame.sh_ab.w + dot(frame.sh_bb, v_b),
	) + frame.sh_c.rgb * (n_unity.x * n_unity.x - n_unity.y * n_unity.y);
}

fn unity_openlit_sh_l1(n_unity: vec3<f32>) -> vec3<f32> {
	return vec3<f32>(
		dot(frame.sh_ar.xyz, n_unity),
		dot(frame.sh_ag.xyz, n_unity),
		dot(frame.sh_ab.xyz, n_unity),
	);
}

fn unity_openlit_sh_direct(n_un: vec3<f32>) -> vec3<f32> {
	let n_unity = untoon_dir_to_unity_sh_dir(n_un);
	return unity_sh_l0_l2(n_unity) + unity_openlit_sh_l1(n_unity);
}

fn unity_openlit_sh_indirect(n_un: vec3<f32>) -> vec3<f32> {
	let n_unity = untoon_dir_to_unity_sh_dir(n_un);
	let sh_dir_unity = safe_normalize_or(frame.sh_ar.xyz + frame.sh_ag.xyz + frame.sh_ab.xyz, n_unity);
	let indirect_dir_unity = select(sh_dir_unity, n_unity, !unity_sh_available());
	return unity_sh_l0_l2(n_unity) + unity_openlit_sh_l1(indirect_dir_unity);
}

fn liltoon_raw_light_color(light_dir_un: vec3<f32>) -> vec3<f32> {
	let main_light = frame.light_color.rgb * frame.light_color.w;
	let sh_direct_proxy = select(frame.ambient_color.rgb * frame.ambient_color.w, unity_openlit_sh_direct(light_dir_un), unity_sh_available());
	return main_light + sh_direct_proxy;
}

fn liltoon_light_color(light_dir_un: vec3<f32>) -> vec3<f32> {
	return lil_correct_light_color(liltoon_raw_light_color(light_dir_un));
}

fn liltoon_indirect_light_color(light_dir_un: vec3<f32>) -> vec3<f32> {
	let fallback = frame.ambient_color.rgb * frame.ambient_color.w;
	let indirect = select(fallback, unity_openlit_sh_indirect(light_dir_un), unity_sh_available());
	return clamp(indirect, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn liltoon_environment_reflection(perceptual_roughness: f32) -> vec3<f32> {
	let ambient = frame.ambient_color.rgb * frame.ambient_color.w;
	let main_light = frame.light_color.rgb * frame.light_color.w;
	let env = max(ambient + main_light * 0.18, vec3<f32>(0.04));
	let roughness_fade = mix(1.0, 0.72, clamp(perceptual_roughness, 0.0, 1.0));
	return lil_correct_light_color(env) * roughness_fade;
}

// --- MToon ---
// VRM 0.x follows `VRM/MToon` and VRM 1.0 follows `VRMC_materials_mtoon`, both as UniVRM draws them.
// UN Avatar's lights may add up to more than 1. Both kinds are then dimmed together, so that the lit side shows the
// surface's own color and the shaded side keeps its contrast instead of both going white.

fn mtoon_ambient(n: vec3<f32>, equalization: f32) -> vec3<f32> {
	if (!unity_sh_available()) {
		return frame.ambient_color.rgb * frame.ambient_color.w;
	}
	let up = vec3<f32>(0.0, 1.0, 0.0);
	let toward = untoon_dir_to_unity_sh_dir(n);
	let facing = max(unity_sh_l0_l2(toward) + unity_openlit_sh_l1(toward), vec3<f32>(0.0));
	let above = max(unity_sh_l0_l2(up) + unity_openlit_sh_l1(up), vec3<f32>(0.0));
	let below = max(unity_sh_l0_l2(-up) + unity_openlit_sh_l1(-up), vec3<f32>(0.0));
	return mix(facing, (above + below) * 0.5, equalization);
}

fn mtoon_attenuate_light_color(light: vec3<f32>) -> vec3<f32> {
	return mix(light, vec3<f32>(max(light.r, max(light.g, light.b))), drawu.mtoon_params.w);
}

// 1 on the lit side and 0 on the shaded side.
fn mtoon_shade_rate(ndl: f32, uv: vec2<f32>, is_v0: bool) -> f32 {
	let texel = textureSample(shading_shift_tex, shading_shift_samp, uv).r;
	let graded = (ndl * 0.5 + 0.5) * (1.0 - drawu.mtoon_params.z * (1.0 - texel)) * 2.0 - 1.0;
	let value = select(ndl + texel * drawu.mtoon_params.z, graded, is_v0) + 1.0 - 2.0 * drawu.shadow_params.z;
	// A boundary narrower than a pixel is widened to one, so that it does not crawl.
	let width = max(2.0 * drawu.shadow_params.w, max(fwidth(value), 0.00001));
	return clamp(value / width + 0.5, 0.0, 1.0);
}

// 0.x turns a normal that looks away from the viewer, whichever side of the surface is drawn. Judging by the side alone
// lights up the inside of clothes with the rim.
fn mtoon_v0_normal(n: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
	return select(-n, n, dot(v, n) >= 0.0);
}

fn mtoon_matcap_uv(n: vec3<f32>, v: vec3<f32>, is_v0: bool) -> vec2<f32> {
	let camera_up = vec3<f32>(frame.view[0][1], frame.view[1][1], frame.view[2][1]);
	let up_hint = select(vec3<f32>(0.0, 1.0, 0.0), camera_up, is_v0);
	let right = safe_normalize_or(cross(up_hint, v), vec3<f32>(1.0, 0.0, 0.0));
	let up = cross(v, right);
	return vec2<f32>(dot(right, n), -dot(up, n)) * 0.5 + 0.5;
}

fn mtoon_color(base: vec3<f32>, uv: vec2<f32>, n: vec3<f32>, v: vec3<f32>, is_outline: bool) -> vec3<f32> {
	let flags = bitcast<u32>(drawu.params.w);
	let is_v0 = (flags & MAT_MTOON_V0) != 0u;
	let l = normalize(frame.light_dir.xyz);
	let sun = mtoon_attenuate_light_color(frame.light_color.rgb * frame.light_color.w);
	let around = mtoon_attenuate_light_color(mtoon_ambient(n, drawu.mtoon_params.y));
	let total = sun + around;
	let exposure = 1.0 / max(1.0, max(total.r, max(total.g, total.b)));
	let direct = sun * exposure;
	let ambient = around * exposure;
	let rate = mtoon_shade_rate(dot(n, l), uv, is_v0);
	let shade_texel = textureSample(shade_tex, shade_samp, uv).rgb * drawu.shade_color.rgb;
	let shade = select(shade_texel, base, (flags & DBG_DISABLE_SHADE_COLOR) != 0u);
	var color = min(mix(shade, base, rate) * direct + base * ambient, base);
	// 0.x keeps rims, matcaps and emission off the outline.
	if (is_outline && is_v0) {
		return color;
	}
	let rim_ambient = select(mtoon_ambient(n, 0.0) * exposure, ambient, is_v0);
	let rim_light = mix(vec3<f32>(1.0), min(direct + rim_ambient, vec3<f32>(1.0)), clamp(drawu.rim_control.z, 0.0, 1.0));
	let rim_texel = textureSample(rim_tex, rim_samp, uv).rgb;
	var rim = vec3<f32>(0.0);
	if ((flags & DBG_DISABLE_RIM) == 0u && drawu.rim_params.w > 0.0) {
		let edge = clamp(1.0 - dot(n, v) + drawu.mtoon_params.x, 0.0, 1.0);
		rim = pow(edge, max(drawu.rim_params.z, 0.00001)) * drawu.rim_color.rgb;
	}
	var matcap = vec3<f32>(0.0);
	let matcap_texel = textureSample(matcap_tex, matcap_samp, mtoon_matcap_uv(n, v, is_v0)).rgb;
	if ((flags & DBG_DISABLE_MATCAP) == 0u && drawu.matcap_params.x > 0.0) {
		matcap = matcap_texel * drawu.matcap_factor.rgb;
	}
	if (is_v0) {
		color = color + rim * rim_light * rim_texel + matcap;
	} else {
		color = color + (rim + matcap) * rim_light * rim_texel;
	}
	let emission_texel = textureSample(emissive_tex, emissive_samp, uv).rgb;
	if ((flags & DBG_DISABLE_EMISSIVE) == 0u && drawu.emission_params.x > 0.0) {
		color = color + emission_texel * drawu.emission_color.rgb;
	}
	return color;
}

@fragment
fn fs_lit(i: VsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
	let dbg = bitcast<u32>(drawu.params.w);
	discard_by_cull_mode(front_facing, dbg);
	let uv = animated_uv(i.uv);
	let samp_tex = textureSample(tex, base_samp, uv);
	let main_rgb = apply_main_color_adjustments(samp_tex.rgb, uv);
	let main_layers = apply_lil_main_layers(vec4<f32>(main_rgb * drawu.base_color.rgb, samp_tex.a * drawu.base_color.a), uv, i.uv1, i.uv2, i.uv3, uv, i.wp, 1.0, false, front_facing, false, 1.0);
	let main_col = main_layers.col;
	let a = apply_lil_alpha_mask(main_col.a, uv);
	let alpha_kind = drawu.params.y;
	let cutoff = drawu.params.z;
	mask_discard_lit_unlit(main_col.rgb, a, alpha_kind, cutoff);
	discard_invisible_transparent_zwrite(a, alpha_kind, drawu.outline_params.w);
	let out_a = fragment_out_alpha(alpha_kind, a, drawu.base_color.a);
	let base = select(main_col.rgb, drawu.base_color.rgb, (dbg & DBG_SOLID_PRIM_COLOR) != 0u);
	let l = normalize(frame.light_dir.xyz);
	let normal_scale = select(drawu.shade_color.w, 0.0, (dbg & DBG_DISABLE_NORMAL_MAP) != 0u);
	let n = face_normal(normal_mapped(i.wn, i.wt, i.uv, i.uv1, i.uv2, i.uv3, normal_scale), front_facing, dbg);
	let ndl = max(dot(n, l), 0.0);
	let ambient = frame.ambient_color.rgb * (frame.ambient_color.w * 0.57);
	let direct = lil_direct_light_color() * (0.8 * ndl);
	let lit = base * (ambient + direct) * authored_occlusion(uv, dbg);
	return vec4<f32>(lit, out_a);
}

@fragment
fn fs_unlit(i: VsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
	let dbg = bitcast<u32>(drawu.params.w);
	discard_by_cull_mode(front_facing, dbg);
	let uv = animated_uv(i.uv);
	let samp_tex = textureSample(tex, base_samp, uv);
	let main_rgb = apply_main_color_adjustments(samp_tex.rgb, uv);
	let main_layers = apply_lil_main_layers(vec4<f32>(main_rgb * drawu.base_color.rgb, samp_tex.a * drawu.base_color.a), uv, i.uv1, i.uv2, i.uv3, uv, i.wp, 1.0, false, front_facing, false, 1.0);
	let main_col = main_layers.col;
	let a = apply_lil_alpha_mask(main_col.a, uv);
	let alpha_kind = drawu.params.y;
	let cutoff = drawu.params.z;
	mask_discard_lit_unlit(main_col.rgb, a, alpha_kind, cutoff);
	discard_invisible_transparent_zwrite(a, alpha_kind, drawu.outline_params.w);
	let out_a = fragment_out_alpha(alpha_kind, a, drawu.base_color.a);
	let base = select(main_col.rgb, drawu.base_color.rgb, (dbg & DBG_SOLID_PRIM_COLOR) != 0u);
	return vec4<f32>(base, out_a);
}

fn toon_fragment(i: VsOut, raster_front_facing: bool, use_transparent_prepass: bool, fur_layer: f32, fur_alpha_in: f32, fur_card_side: f32, fur_cutout_pre: bool, fur_uv0: vec2<f32>) -> vec4<f32> {
	let dbg = bitcast<u32>(drawu.params.w);
	let is_untoon_gem_profile = (dbg & MAT_UNTOON_GEM_PROFILE) != 0u && UNTOON_FEATURE_GEM > 0.5;
	let is_untoon_refraction_profile = (dbg & MAT_UNTOON_REFRACTION_PROFILE) != 0u && UNTOON_FEATURE_REFRACTION > 0.5;
	let is_untoon_additive_blend = (dbg & MAT_UNTOON_ADDITIVE_BLEND) != 0u;
	if use_transparent_prepass {
		discard_by_liltoon_cull_factor(raster_front_facing, drawu.alpha_ext_params.w);
	} else if fur_layer > 0.0 {
		discard_by_fur_cull(raster_front_facing, dbg);
	} else {
		discard_by_cull_mode(raster_front_facing, dbg);
	}
	// lilToon's fur pass has no facing input: both sides are shaded as the front.
	let front_facing = raster_front_facing || fur_layer > 0.0;
	// The gem pass flips back faces whatever _FlipNormal says.
	let flip_backface_normal = select(drawu.material_ext_params.x, 1.0, is_untoon_gem_profile && (dbg & MAT_LILTOON_SOURCE) != 0u);
	if UNTOON_FEATURE_UDIM_DISCARD > 0.5 && lil_udim_discard(i) {
		discard;
	}
	let v = normalize(frame.camera_pos.xyz - i.wp);
	let geometry_n_faced_pre = toon_face_normal(normalize(i.wn), front_facing, dbg, flip_backface_normal);
	let parallax_n = toon_origin_normal(normalize(i.wn), front_facing, dbg, flip_backface_normal);
	let uv = lil_apply_parallax(animated_uv(i.uv), parallax_n, i.wt, v, UNTOON_FEATURE_PARALLAX > 0.5);
	let layer_uv_mat = toon_matcap_uv(
		i.uv1,
		geometry_n_faced_pre,
		v,
		vec4<f32>(0.0, 0.0, 1.0, 1.0),
		vec2<f32>(0.0, 0.0),
		drawu.matcap_uv_params.x,
		drawu.matcap_uv_params.y,
	);
	let layer_nv = clamp(dot(geometry_n_faced_pre, v), 0.0, 1.0);
	let samp_tex = textureSample(tex, base_samp, uv);
	let main_rgb = apply_main_color_adjustments(samp_tex.rgb, uv);
	var audio_link_value = 1.0;
	if (UNTOON_FEATURE_AUDIO_LINK > 0.5) {
		audio_link_value = lil_calc_audio_link_value(layer_nv, uv, i.uv1, i.uv2, i.uv3, i.op);
	}
	let main_layers = apply_lil_main_layers(vec4<f32>(main_rgb * drawu.base_color.rgb, samp_tex.a * drawu.base_color.a), uv, i.uv1, i.uv2, i.uv3, layer_uv_mat, i.wp, layer_nv, i.wt.w > 0.0, front_facing, UNTOON_FEATURE_MAIN_LAYERS > 0.5, audio_link_value);
	let main_col = main_layers.col;
	var a = main_col.a;
	if (UNTOON_FEATURE_ALPHA_MASK > 0.5) {
		a = apply_lil_alpha_mask(a, uv);
	}
	if UNTOON_FEATURE_ID_MASK > 0.5 {
		a = a * i.id_mask.x;
	}
	let dissolve_result = lil_apply_dissolve(a, uv, i.wp, i.id_mask.y, i.id_mask.z);
	if UNTOON_FEATURE_DISSOLVE > 0.5 {
		a = dissolve_result.x;
	}
	let fur_alpha = fur_layer_alpha(uv, fur_uv0, fur_layer, fur_alpha_in, fur_card_side, fur_cutout_pre);
	if (fur_layer > 0.0 && fur_alpha <= 0.015) {
		discard;
	}
	let alpha_kind = drawu.params.y;
	let cutoff = drawu.params.z;
	let is_fur_pass = fur_layer > 0.0;
	if (is_fur_pass && (alpha_kind > 0.5 && alpha_kind < 1.5 || fur_cutout_pre)) {
		if (a * fur_alpha <= 0.4) {
			discard;
		}
	} else if (alpha_kind > 0.5 && alpha_kind < 1.5) {
		if (liltoon_cutout_alpha(a, alpha_kind, cutoff) <= 0.0) {
			discard;
		}
	} else {
		mask_discard_toon(main_col.rgb, a, alpha_kind, cutoff);
	}
	if (!is_fur_pass && !use_transparent_prepass) {
		liltoon_blend_discard(a, alpha_kind, cutoff, !is_untoon_gem_profile);
	}
	if use_transparent_prepass {
		discard_transparent_back_pass(a, alpha_kind);
	}
	discard_invisible_transparent_zwrite(a, alpha_kind, drawu.outline_params.w);
	var out_a = fragment_out_alpha(alpha_kind, a, drawu.base_color.a) * fur_alpha;
	if (is_fur_pass && (alpha_kind > 0.5 && alpha_kind < 1.5 || fur_cutout_pre)) {
		out_a = clamp(a * fur_alpha * 5.0 - 2.0, 0.0, 1.0);
	} else if (alpha_kind > 0.5 && alpha_kind < 1.5) {
		out_a = liltoon_cutout_alpha(a, alpha_kind, cutoff) * fur_alpha;
	}
	let liltoon_apply_effect_transparency = alpha_kind > 1.5 && !is_untoon_refraction_profile;
	let compute_fur = fur_layer > 0.0 && fur_alpha_in > 1.0;
	if (fur_layer > 0.0) {
		if (fur_cutout_pre || alpha_kind > 0.5 && alpha_kind < 1.5) {
			if (out_a <= 0.0) {
				discard;
			}
		} else {
			if (out_a <= max(cutoff, 1.0 / 255.0)) {
				discard;
			}
		}
	}
	let base = select(main_col.rgb, drawu.base_color.rgb, (dbg & DBG_SOLID_PRIM_COLOR) != 0u) * fur_layer_ao(fur_layer, fur_uv0, fur_cutout_pre);
	if ((dbg & DBG_BASE_TEXTURE_ONLY) != 0u) {
		// 診断用: shading / GI / matcap / rim / emissive / shade_term を全てスキップして base のみ。
		// リングがまだ残るならテクスチャ自身（モデル制作者が描いた肌グラデ）かメッシュ重なり由来。
		return vec4<f32>(premultiply_when_blending(max(base, vec3<f32>(0.0, 0.0, 0.0)), out_a, alpha_kind, !compute_fur && !fur_cutout_pre && !is_untoon_additive_blend), out_a);
	}
	let normal_scale = select(drawu.shade_color.w, 0.0, (dbg & DBG_DISABLE_NORMAL_MAP) != 0u || is_fur_pass);
	let geometry_n_faced = toon_origin_normal(normalize(i.wn), front_facing, dbg, flip_backface_normal);
	let n_faced = toon_face_normal(normal_mapped(i.wn, i.wt, uv, i.uv1, i.uv2, i.uv3, normal_scale), front_facing, dbg, flip_backface_normal);
	if (UNTOON_FEATURE_MTOON > 0.5 && (dbg & MAT_MTOON) != 0u && !is_fur_pass) {
		var mtoon_n = n_faced;
		if ((dbg & MAT_MTOON_V0) != 0u) {
			mtoon_n = mtoon_v0_normal(normal_mapped(i.wn, i.wt, uv, i.uv1, i.uv2, i.uv3, normal_scale), v);
		}
		return vec4<f32>(premultiply_when_blending(mtoon_color(base, uv, mtoon_n, v, false), out_a, alpha_kind, !is_untoon_additive_blend), out_a);
	}
	let base_l = normalize(frame.light_dir.xyz);
	let l = liltoon_light_direction(base_l);
	let gem_backface_normal = is_untoon_gem_profile && !front_facing;
	let geometry_n = select(geometry_n_faced, normalize(geometry_n_faced - v * 0.2), gem_backface_normal && (dbg & MAT_LILTOON_SOURCE) == 0u);
	let n = select(n_faced, normalize(n_faced - v * 0.2), gem_backface_normal);
	let lil_light_color = liltoon_light_color(l);
	let effect_light_color = lil_light_color;
	let shadow_n = normalize(mix(geometry_n, n, clamp(drawu.shadow_ext_params.w, 0.0, 1.0)));
	let shadow2_n = normalize(mix(geometry_n, n, clamp(drawu.shadow2_params.z, 0.0, 1.0)));
	let shadow3_n = normalize(mix(geometry_n, n, clamp(drawu.shadow3_params.z, 0.0, 1.0)));
	let parallax_offset = lil_parallax_offset(n, i.wt, v);
	let gem_view = v;
	let anisotropy_basis = lil_anisotropy_basis(n, i.wt, uv, v);
	let anisotropy_n = anisotropy_basis.normal;
	let lil_indirect_light_color = liltoon_indirect_light_color(l);

	let backface_shadow = select(1.0 - clamp(drawu.material_ext_params.y, 0.0, 1.0), 1.0, front_facing);
	let light_attenuation = received_light(i.wp, normalize(i.wn));
	let calculated_shadow = clamp(light_attenuation + distance(l, base_l), 0.0, 1.0);
	var shading: f32;
	var lil_shadowmix = 1.0;
	if (UNTOON_FEATURE_SHADOW_LAYERS > 0.5 && drawu.shadow_params.x > 0.5) {
		let shadow_border_mask = lil_shadow_border_ao_mask(textureSample(shadow_border_mask_tex, shadow_border_mask_samp, uv).rgb);
		let shadow_blur_mask = textureSample(shadow_blur_mask_tex, shadow_blur_mask_samp, uv).rgb;
		let shadow_post_ao = drawu.shadow_ao_params.x > 0.5;
		let shadow_strength_mask = textureSample(shading_shift_tex, shading_shift_samp, uv);
		let shadow_mask_type = drawu.shadow_ao_params.y;
		var primary_value = dot(shadow_n, l) * 0.5 + 0.5;
		if shadow_mask_type >= 1.5 {
			let face_right = normalize_or((drawt.object * vec4<f32>(1.0, 0.0, 0.0, 0.0)).xyz, vec3<f32>(1.0, 0.0, 0.0));
			var face_forward = (drawt.object * vec4<f32>(0.0, 0.0, 1.0, 0.0)).xyz;
			face_forward.y = face_forward.y * drawu.shadow_ao_params.w;
			face_forward = normalize_or(face_forward, vec3<f32>(0.0, 0.0, 1.0));
			var face_light = l;
			face_light.y = face_light.y * drawu.shadow_ao_params.w;
			face_light = normalize_or(face_light, l);
			let sdf = select(shadow_strength_mask.r, shadow_strength_mask.g, dot(l.xz, face_right.xz) < 0.0);
			let sdf_value = clamp(dot(face_light, face_forward) * 0.5 + sdf * 0.5 + 0.25, 0.0, 1.0);
			primary_value = mix(sdf_value, primary_value, shadow_strength_mask.b);
		}
		primary_value = primary_value * mix(1.0, calculated_shadow, drawu.material_ext_params.w);
		let lil_shadow_value = lil_shadow_apply_pre_ao(primary_value, shadow_border_mask.r, shadow_post_ao);
		let shadow_aa_scale = select(max(drawu.alpha_ext_params.y, 0.0), 0.0, shadow_mask_type >= 1.5);
		let lil_shadow_raw = lil_tooning_no_saturate_scale(
			lil_shadow_value,
			clamp(drawu.shadow_params.z, 0.0, 1.0),
			clamp(drawu.shadow_params.w * shadow_blur_mask.r, 0.0, 1.0),
			shadow_aa_scale,
		);
		let raw_lil_shadow = clamp(lil_shadow_apply_post_ao(lil_shadow_raw, shadow_border_mask.r, shadow_post_ao), 0.0, 1.0) * backface_shadow;
		lil_shadowmix = raw_lil_shadow;
		var lil_shadow = raw_lil_shadow;
		var primary_strength_mask = shadow_strength_mask.r;
		if shadow_mask_type >= 0.5 && shadow_mask_type < 1.5 {
			let flat_normal = normalize_or((drawt.object * vec4<f32>(0.0, 0.25, 1.0, 0.0)).xyz, vec3<f32>(0.0, 0.25, 1.0));
			let flat_shadow = clamp(
				(dot(flat_normal, l) + drawu.shadow_ao_params.z) / max(drawu.shadow_ao_params.w, 0.000001),
				0.0,
				1.0,
			) * mix(1.0, calculated_shadow, drawu.material_ext_params.w);
			lil_shadow = mix(flat_shadow, lil_shadow, shadow_strength_mask.r);
			primary_strength_mask = 1.0;
		} else if shadow_mask_type >= 1.5 {
			primary_strength_mask = shadow_strength_mask.a;
		}
		shading = mix(1.0, lil_shadow, clamp(drawu.shadow_params.y * primary_strength_mask, 0.0, 1.0));
	} else {
		shading = 1.0;
		lil_shadowmix = shading;
	}
	let disable_shade_color = (dbg & DBG_DISABLE_SHADE_COLOR) != 0u;
	let shade_texel = textureSample(shade_tex, shade_samp, uv);
	let lil_shadow_term_raw = mix(base, shade_texel.rgb, clamp(shade_texel.a, 0.0, 1.0)) * drawu.shade_color.rgb;
	let shade_term_raw = select(base, lil_shadow_term_raw, UNTOON_FEATURE_SHADOW_LAYERS > 0.5);
	let shade_term = select(shade_term_raw, base, disable_shade_color);
	var lit: vec3<f32>;
	if (UNTOON_FEATURE_SHADOW_LAYERS > 0.5 && drawu.shadow_params.x > 0.5) {
		let direct_col = base * lil_light_color;
		var indirect_col = shade_term;
		let shadow_border_mask = lil_shadow_border_ao_mask(textureSample(shadow_border_mask_tex, shadow_border_mask_samp, uv).rgb);
		let shadow_blur_mask = textureSample(shadow_blur_mask_tex, shadow_blur_mask_samp, uv).rgb;
		let shadow_strength_mask = textureSample(shading_shift_tex, shading_shift_samp, uv);
		let shadow_post_ao = drawu.shadow_ao_params.x > 0.5;
		let shadow_mask_type = drawu.shadow_ao_params.y;
		var primary_source = dot(shadow_n, l) * 0.5 + 0.5;
		var shadow2_source = dot(shadow2_n, l) * 0.5 + 0.5;
		var shadow3_source = dot(shadow3_n, l) * 0.5 + 0.5;
		if shadow_mask_type >= 1.5 {
			let face_right = normalize_or((drawt.object * vec4<f32>(1.0, 0.0, 0.0, 0.0)).xyz, vec3<f32>(1.0, 0.0, 0.0));
			var face_forward = (drawt.object * vec4<f32>(0.0, 0.0, 1.0, 0.0)).xyz;
			face_forward.y = face_forward.y * drawu.shadow_ao_params.w;
			face_forward = normalize_or(face_forward, vec3<f32>(0.0, 0.0, 1.0));
			var face_light = l;
			face_light.y = face_light.y * drawu.shadow_ao_params.w;
			face_light = normalize_or(face_light, l);
			let sdf = select(shadow_strength_mask.r, shadow_strength_mask.g, dot(l.xz, face_right.xz) < 0.0);
			let sdf_value = clamp(dot(face_light, face_forward) * 0.5 + sdf * 0.5 + 0.25, 0.0, 1.0);
			primary_source = mix(sdf_value, primary_source, shadow_strength_mask.b);
			shadow2_source = mix(sdf_value, shadow2_source, shadow_strength_mask.b);
			shadow3_source = mix(sdf_value, shadow3_source, shadow_strength_mask.b);
		}
		primary_source = primary_source * mix(1.0, calculated_shadow, drawu.material_ext_params.w);
		shadow2_source = shadow2_source * mix(1.0, calculated_shadow, drawu.shadow2_params.w);
		shadow3_source = shadow3_source * mix(1.0, calculated_shadow, drawu.shadow3_params.w);
		let shadow_aa_scale = select(max(drawu.alpha_ext_params.y, 0.0), 0.0, shadow_mask_type >= 1.5);
		let shadow2_value = lil_shadow_apply_pre_ao(shadow2_source, shadow_border_mask.g, shadow_post_ao);
		let shadow2_color_texel = textureSample(shadow2_color_tex, shade_samp, uv);
		let shadow2_color = mix(base, shadow2_color_texel.rgb, clamp(shadow2_color_texel.a, 0.0, 1.0)) * drawu.shadow2_color.rgb;
		let shadow2_raw = lil_tooning_no_saturate_scale(
			shadow2_value,
			clamp(drawu.shadow2_params.x, 0.0, 1.0),
			clamp(drawu.shadow2_params.y * shadow_blur_mask.g, 0.0, 1.0),
			shadow_aa_scale,
		);
		var shadow2 = clamp(lil_shadow_apply_post_ao(shadow2_raw, shadow_border_mask.g, shadow_post_ao), 0.0, 1.0) * backface_shadow;
		if shadow_mask_type >= 0.5 && shadow_mask_type < 1.5 {
			let flat_normal = normalize_or((drawt.object * vec4<f32>(0.0, 0.25, 1.0, 0.0)).xyz, vec3<f32>(0.0, 0.25, 1.0));
			let flat_shadow = clamp(
				(dot(flat_normal, l) + drawu.shadow_ao_params.z) / max(drawu.shadow_ao_params.w, 0.000001),
				0.0,
				1.0,
			) * mix(1.0, calculated_shadow, drawu.material_ext_params.w);
			shadow2 = mix(flat_shadow, shadow2, shadow_strength_mask.r);
		}
		let shadow2_strength = clamp((1.0 - shadow2) * drawu.shadow2_color.a, 0.0, 1.0);
		indirect_col = mix(indirect_col, shadow2_color, shadow2_strength);
		let shadow3_value = lil_shadow_apply_pre_ao(shadow3_source, shadow_border_mask.b, shadow_post_ao);
		let shadow3_color_texel = textureSample(shadow3_color_tex, shade_samp, uv);
		let shadow3_color = mix(base, shadow3_color_texel.rgb, clamp(shadow3_color_texel.a, 0.0, 1.0)) * drawu.shadow3_color.rgb;
		let shadow3_raw = lil_tooning_no_saturate_scale(
			shadow3_value,
			clamp(drawu.shadow3_params.x, 0.0, 1.0),
			clamp(drawu.shadow3_params.y * shadow_blur_mask.b, 0.0, 1.0),
			shadow_aa_scale,
		);
		var shadow3 = clamp(lil_shadow_apply_post_ao(shadow3_raw, shadow_border_mask.b, shadow_post_ao), 0.0, 1.0) * backface_shadow;
		if shadow_mask_type >= 0.5 && shadow_mask_type < 1.5 {
			let flat_normal = normalize_or((drawt.object * vec4<f32>(0.0, 0.25, 1.0, 0.0)).xyz, vec3<f32>(0.0, 0.25, 1.0));
			let flat_shadow = clamp(
				(dot(flat_normal, l) + drawu.shadow_ao_params.z) / max(drawu.shadow_ao_params.w, 0.000001),
				0.0,
				1.0,
			) * mix(1.0, calculated_shadow, drawu.material_ext_params.w);
			shadow3 = mix(flat_shadow, shadow3, shadow_strength_mask.r);
		}
		let shadow3_strength = clamp((1.0 - shadow3) * drawu.shadow3_color.a, 0.0, 1.0);
		indirect_col = mix(indirect_col, shadow3_color, shadow3_strength);
		indirect_col = mix(indirect_col, indirect_col * base, clamp(drawu.shadow_ext_params.y, 0.0, 1.0));
		indirect_col = indirect_col * lil_light_color;
		indirect_col = mix(
			indirect_col,
			base,
			clamp(lil_indirect_light_color * drawu.shadow_ext_params.z, vec3<f32>(0.0), vec3<f32>(1.0)),
		);
		indirect_col = min(indirect_col, direct_col);
		let border_mix_raw = lil_tooning_no_saturate_scale_range(
			lil_shadow_apply_pre_ao(primary_source, shadow_border_mask.r, shadow_post_ao),
			clamp(drawu.shadow_params.z, 0.0, 1.0),
			clamp(drawu.shadow_params.w * shadow_blur_mask.r, 0.0, 1.0),
			clamp(drawu.shadow_ext_params.x, 0.0, 1.0),
			shadow_aa_scale,
		);
		var border_mix = clamp(lil_shadow_apply_post_ao(border_mix_raw, shadow_border_mask.r, shadow_post_ao), 0.0, 1.0) * backface_shadow;
		if shadow_mask_type >= 0.5 && shadow_mask_type < 1.5 {
			let flat_normal = normalize_or((drawt.object * vec4<f32>(0.0, 0.25, 1.0, 0.0)).xyz, vec3<f32>(0.0, 0.25, 1.0));
			let flat_shadow = clamp(
				(dot(flat_normal, l) + drawu.shadow_ao_params.z) / max(drawu.shadow_ao_params.w, 0.000001),
				0.0,
				1.0,
			) * mix(1.0, calculated_shadow, drawu.material_ext_params.w);
			border_mix = mix(flat_shadow, border_mix, shadow_strength_mask.r);
		}
		indirect_col = mix(indirect_col, direct_col, border_mix * drawu.shadow_border_color.rgb);
		lit = mix(indirect_col, direct_col, shading) * authored_occlusion(uv, dbg);
	} else {
		let direct_color = mix(shade_term, base, shading) * lil_light_color;
		lit = direct_color * authored_occlusion(uv, dbg);
	}
	if (!is_untoon_gem_profile) {
		lit = min(lit, base * max(drawu.lighting_ext_params.y, drawu.lighting_ext_params.x));
	}
	if (UNTOON_FEATURE_MAIN_LAYERS > 0.5 && !is_untoon_gem_profile) {
		if drawu.main2nd_params.x > 0.5 {
			lit = lil_blend_color(lit, main_layers.second_unlit.rgb, main_layers.second_unlit.a, drawu.main2nd_params.w);
		}
		if drawu.main3rd_params.x > 0.5 {
			lit = lil_blend_color(lit, main_layers.third_unlit.rgb, main_layers.third_unlit.a, drawu.main3rd_params.w);
		}
	}
	if (is_untoon_gem_profile) {
		lit = base * clamp(abs(dot(n, v)), 0.0, 1.0) * 0.75;
	}
	lit = select(lit, lil_apply_rim_shade(lit, geometry_n, n, v, uv), UNTOON_FEATURE_RIM_SHADE > 0.5 && !is_untoon_gem_profile && !is_fur_pass);

	let disable_matcap = (dbg & DBG_DISABLE_MATCAP) != 0u;
	let disable_rim = (dbg & DBG_DISABLE_RIM) != 0u;
	if (is_fur_pass) {
		lit = lil_apply_rim_shade(lit, geometry_n, n, v, uv);
		if (!disable_rim) {
			let fur_rim_raw = pow(clamp(1.0 - abs(dot(normalize(n), v)), 0.0, 1.0), max(drawu.fur_rim_params.x, 0.00001));
			let inv_lighting = clamp(vec3<f32>(1.0) / max(lil_direct_light_color() + frame.ambient_color.rgb * frame.ambient_color.w, vec3<f32>(0.25)), vec3<f32>(1.0), vec3<f32>(4.0));
			let fur_rim_anti_light = mix(1.0, dot(inv_lighting, vec3<f32>(1.0 / 3.0)), clamp(drawu.fur_rim_params.y, 0.0, 1.0));
			lit = lit + clamp(fur_layer, 0.0, 1.0) * fur_rim_raw * fur_rim_anti_light * drawu.fur_rim_color.rgb * lil_direct_light_color();
		}
		return vec4<f32>(premultiply_when_blending(max(lit, vec3<f32>(0.0, 0.0, 0.0)), out_a, alpha_kind, !compute_fur && !fur_cutout_pre && !is_untoon_additive_blend), out_a);
	}
	var specular = vec3<f32>(0.0, 0.0, 0.0);
	var specular_blend = vec3<f32>(0.0, 0.0, 0.0);
	var authored_reflection = vec3<f32>(0.0, 0.0, 0.0);
	var authored_reflection_blend = vec3<f32>(0.0, 0.0, 0.0);
	var authored_reflection_env = vec3<f32>(0.0, 0.0, 0.0);
	let half_vec = normalize(l + v);
	let specular_base_n = mix(geometry_n, n, clamp(drawu.specular_toon_params.w, 0.0, 1.0));
	let reflection_base_n = mix(geometry_n, n, clamp(drawu.reflection_params.w, 0.0, 1.0));
	let specular_anisotropy = clamp(drawu.anisotropy_params.z * anisotropy_basis.enabled, 0.0, 1.0);
	let reflection_anisotropy = clamp(drawu.anisotropy_params.z * anisotropy_basis.enabled, 0.0, 1.0);
	let specular_n = select(specular_base_n, normalize(mix(specular_base_n, anisotropy_n, specular_anisotropy)), specular_anisotropy > 0.0);
	let reflection_n = select(reflection_base_n, normalize(mix(reflection_base_n, anisotropy_n, reflection_anisotropy)), reflection_anisotropy > 0.0);
	let reflection_dir = normalize(reflect(-v, reflection_n));
	let reflection_fresnel = pow(clamp(1.0 - dot(reflection_n, v), 0.0, 1.0), 2.0);
	var reflection_metallic = 0.0;
	if (UNTOON_FEATURE_REFLECTION > 0.5 && !is_untoon_gem_profile && drawu.reflection_control.x > 0.5) {
		let reflection_color_uv = uv * drawu.reflection_color_uv_offset_scale.zw + drawu.reflection_color_uv_offset_scale.xy;
		let smoothness_uv = uv * drawu.smoothness_uv_offset_scale.zw + drawu.smoothness_uv_offset_scale.xy;
		let metallic_uv = uv * drawu.metallic_uv_offset_scale.zw + drawu.metallic_uv_offset_scale.xy;
		let reflection_color_texel = textureSample(reflection_color_tex, reflection_color_samp, reflection_color_uv);
		var smoothness = clamp(drawu.reflection_params.x * textureSample(smoothness_tex, smoothness_samp, smoothness_uv).r, 0.0, 1.0);
		smoothness = lil_gsaa_smoothness(smoothness, n, drawu.rendering_ext_params.x);
		let metallic = clamp(drawu.reflection_params.y * textureSample(metallic_tex, metallic_samp, metallic_uv).r, 0.0, 1.0);
		reflection_metallic = metallic;
		let base_perceptual_roughness = clamp(1.0 - smoothness, 0.0, 1.0);
		let aniso_perceptual_roughness = clamp(1.2 - abs(anisotropy_basis.amount), 0.0, 1.0);
		let perceptual_roughness = mix(base_perceptual_roughness, aniso_perceptual_roughness, clamp(drawu.anisotropy_params.z * anisotropy_basis.enabled, 0.0, 1.0));
		let roughness = perceptual_roughness * perceptual_roughness;
		let reflectance = clamp(drawu.reflection_params.z, 0.0, 1.0);
		let specular_color = mix(vec3<f32>(reflectance, reflectance, reflectance), base, metallic);
		let nh = max(dot(specular_n, half_vec), 0.0);
		let nv_spec = max(dot(specular_n, v), 0.0);
		let nl_spec = max(dot(specular_n, l), 0.0);
		let lh = max(dot(l, half_vec), 0.0);
		var specular_reflect = vec3<f32>(0.0);
		let is_anisotropy_specular = anisotropy_basis.enabled > 0.5 && drawu.anisotropy_params.z > 0.5;
		if (drawu.specular_toon_params.x > 0.5 && !is_anisotropy_specular) {
			let toon_specular = pow(nh, 1.0 / max(roughness, 0.0004));
			let specular_shape = lil_tooning_scale(
				toon_specular,
				clamp(drawu.specular_toon_params.y, 0.0, 1.0),
				clamp(drawu.specular_toon_params.z, 0.0, 1.0)
			);
			specular_reflect = vec3<f32>(specular_shape);
		} else if (is_anisotropy_specular) {
			let shift1 = anisotropy_basis.shift_noise * drawu.anisotropy_ext_params.z + drawu.anisotropy_ext_params.y;
			let shift2 = anisotropy_basis.shift_noise * drawu.anisotropy2_params.y + drawu.anisotropy2_params.x;
			let roughness_t = max(roughness * (1.0 + anisotropy_basis.amount), 0.002);
			let roughness_b = max(roughness * (1.0 - anisotropy_basis.amount), 0.002);
			let tv = dot(anisotropy_basis.tangent, v);
			let bv = dot(anisotropy_basis.bitangent, v);
			let tl = dot(anisotropy_basis.tangent, l);
			let bl = dot(anisotropy_basis.bitangent, l);
			let lambda_v = nl_spec * length(vec3<f32>(roughness_t * tv, roughness_b * bv, nv_spec));
			let lambda_l = nv_spec * length(vec3<f32>(roughness_t * tl, roughness_b * bl, nl_spec));
			let roughness_t1 = roughness_t * drawu.anisotropy_width_params.x;
			let roughness_b1 = roughness_b * drawu.anisotropy_width_params.y;
			let roughness_t2 = roughness_t * drawu.anisotropy_width_params.z;
			let roughness_b2 = roughness_b * drawu.anisotropy_width_params.w;
			let t1 = normalize(anisotropy_basis.tangent - specular_n * shift1);
			let b1 = normalize(anisotropy_basis.bitangent - specular_n * shift1);
			let t2 = normalize(anisotropy_basis.tangent - specular_n * shift2);
			let b2 = normalize(anisotropy_basis.bitangent - specular_n * shift2);
			let th1 = dot(t1, half_vec);
			let bh1 = dot(b1, half_vec);
			let th2 = dot(t2, half_vec);
			let bh2 = dot(b2, half_vec);
			let r1 = roughness_t1 * roughness_b1;
			let r2 = roughness_t2 * roughness_b2;
			let v1 = vec3<f32>(th1 * roughness_b1, bh1 * roughness_t1, nh * r1);
			let v2 = vec3<f32>(th2 * roughness_b2, bh2 * roughness_t2, nh * r2);
			let w1 = r1 / max(dot(v1, v1), 0.0000001);
			let w2 = r2 / max(dot(v2, v2), 0.0000001);
			let ggx = r1 * w1 * w1 * drawu.anisotropy_ext_params.w + r2 * w2 * w2 * drawu.anisotropy2_params.z;
			let smith_joint_ggx = 0.5 / (lambda_v + lambda_l + 0.00001);
			let specular_term = smith_joint_ggx * ggx * nl_spec;
			if (drawu.specular_toon_params.x > 0.5) {
				specular_reflect = vec3<f32>(lil_tooning_scale(specular_term, 0.5, 0.0));
			} else {
				specular_reflect = specular_term * fresnel_term(specular_color, lh);
			}
		} else {
			let roughness2 = max(roughness, 0.002);
			let lambda_v = nl_spec * (nv_spec * (1.0 - roughness2) + roughness2);
			let lambda_l = nv_spec * (nl_spec * (1.0 - roughness2) + roughness2);
			let r2 = roughness2 * roughness2;
			let d = (nh * r2 - nh) * nh + 1.0;
			let ggx = r2 / (d * d + 0.0000001);
			let smith_joint_ggx = 0.5 / (lambda_v + lambda_l + 0.00001);
			let specular_term = smith_joint_ggx * ggx * nl_spec;
			specular_reflect = specular_term * fresnel_term(specular_color, lh);
		}
		specular_reflect = specular_reflect * lil_shadowmix * light_attenuation;
		specular = specular_reflect * effect_light_color;
		specular_blend = specular_reflect;
		let reflection_lighting = mix(
			vec3<f32>(1.0, 1.0, 1.0),
			effect_light_color,
			clamp(drawu.reflection_ext_params.x, 0.0, 1.0),
		);
		let reflection_lod = lil_reflection_mip(perceptual_roughness);
		let fallback_env = liltoon_environment_reflection(perceptual_roughness);
		var source_cube_env = fallback_env;
		if (UNTOON_FEATURE_REFLECTION_CUBE > 0.5) {
			source_cube_env = textureSampleLevel(reflection_tex, reflection_samp, reflection_dir, reflection_lod).rgb;
		}
		let uses_source_cube = drawu.rendering_ext_params.y > 0.5 && UNTOON_FEATURE_REFLECTION_CUBE > 0.5;
		let cube_tint = mix(vec3<f32>(1.0, 1.0, 1.0), drawu.reflection_cube_color.rgb, clamp(drawu.reflection_cube_color.a, 0.0, 1.0));
		let env = select(fallback_env, source_cube_env * cube_tint * reflection_lighting, uses_source_cube);
		authored_reflection_env = env;
		let one_minus_reflectivity = 0.96 - metallic * 0.96;
		let grazing_term = clamp(smoothness + (1.0 - one_minus_reflectivity), 0.0, 1.0);
		let surface_reduction = 1.0 / (roughness * roughness + 1.0);
		authored_reflection = env * surface_reduction * fresnel_lerp(specular_color, grazing_term, max(dot(n, v), 0.0));
		authored_reflection_blend = authored_reflection * select(1.0, a, is_untoon_refraction_profile);
	} else if (is_untoon_gem_profile && UNTOON_FEATURE_GEM > 0.5) {
		let smoothness_uv = uv * drawu.smoothness_uv_offset_scale.zw + drawu.smoothness_uv_offset_scale.xy;
		var smoothness = clamp(drawu.reflection_params.x * textureSample(smoothness_tex, smoothness_samp, smoothness_uv).r, 0.0, 1.0);
		smoothness = lil_gsaa_smoothness(smoothness, n, drawu.rendering_ext_params.x);
		let perceptual_roughness = clamp(1.0 - smoothness, 0.0, 1.0);
		let roughness = perceptual_roughness * perceptual_roughness;
		let cube_tint = drawu.reflection_cube_color.rgb;
		let gem_reflection_lighting = mix(
			vec3<f32>(1.0, 1.0, 1.0),
			effect_light_color,
			clamp(drawu.reflection_ext_params.x, 0.0, 1.0),
		);
		let gem_reflection_dir = normalize(reflect(-v, n));
		let gem_env_lod = lil_reflection_mip(perceptual_roughness);
		let nv_particle = clamp(abs(dot(n, gem_view)), 0.0, 1.0);
		let nv_view = clamp(abs(dot(n, v)), 0.0, 1.0);
		let inv_nv = 1.0 - nv_particle;
		let chroma = clamp(drawu.gem_params.y, 0.0, 1.0);
		let gem_n_g = normalize(n + v * inv_nv * chroma);
		let gem_n_b = normalize(n + v * inv_nv * chroma * 2.0);
		let env_base = textureSampleLevel(reflection_tex, reflection_samp, gem_reflection_dir, gem_env_lod).rgb;
		let env_r = env_base.r;
		let env_g = select(env_base.g, textureSampleLevel(reflection_tex, reflection_samp, normalize(reflect(-v, gem_n_g)), gem_env_lod).g, !front_facing);
		let env_b = select(env_base.b, textureSampleLevel(reflection_tex, reflection_samp, normalize(reflect(-v, gem_n_b)), gem_env_lod).b, !front_facing);
		var env = vec3<f32>(env_r, env_g, env_b) * cube_tint * gem_reflection_lighting;
		let contrast = max(drawu.reflection_ext_params.y, 0.0001);
		env = pow(clamp(env, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(contrast)) * contrast * drawu.gem_env_color.rgb;
		let env_luma = dot(env, vec3<f32>(1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0));
		env = mix(vec3<f32>(env_luma), env, clamp(1.0 / contrast, 0.0, 1.0));
		env = select(env * base * nv_view, env, front_facing);
		let one_minus_reflectivity = 0.96;
		let grazing_term = clamp(smoothness + (1.0 - one_minus_reflectivity), 0.0, 1.0);
		let surface_reduction = 1.0 / (roughness * roughness + 1.0);
		let reflectance = vec3<f32>(clamp(drawu.reflection_params.z, 0.0, 1.0));
		let particle_loop = drawu.gem_params.z;
		let particle_1 = step(0.5, fract(nv_particle * particle_loop));
		let particle_2 = step(0.5, fract(abs(dot(n, normalize(gem_view.yzx))) * particle_loop));
		let particle_3 = step(0.5, fract(abs(dot(n, normalize(gem_view.zxy))) * particle_loop));
		let particle = select(particle_1 * particle_2 * particle_3, 0.0, particle_loop <= 0.0);
		let particle_color = select(vec3<f32>(1.0) + particle * drawu.gem_particle_color.rgb, vec3<f32>(1.0), front_facing);
		authored_reflection = (surface_reduction * fresnel_lerp(reflectance, grazing_term, nv_view) + vec3<f32>(0.5)) * 0.5 * particle_color * env;
	}
	var rim = vec3<f32>(0.0, 0.0, 0.0);
	var rim_blend = 0.0;
	let lil_effect_shadowmix = select(lil_shadowmix, clamp(dot(n, l), 0.0, 1.0), is_untoon_gem_profile);
	if (!disable_rim && UNTOON_FEATURE_RIM > 0.5) {
		let rim_uv = uv * drawu.rim_uv_offset_scale.zw + drawu.rim_uv_offset_scale.xy;
		if (drawu.rim_params.w > 0.0) {
			let rim_tex_color = textureSample(rim_tex, rim_samp, rim_uv);
			var rim_color = drawu.rim_color.rgb * rim_tex_color.rgb;
			let rim_indirect_color = drawu.rim_indirect_color.rgb * rim_tex_color.rgb;
			rim_color = mix(rim_color, rim_color * base, clamp(drawu.rim_control.y, 0.0, 1.0));
			let rim_light_mul = mix(vec3<f32>(1.0, 1.0, 1.0), effect_light_color, clamp(drawu.rim_control.z, 0.0, 1.0));
			let rim_n = normalize(mix(geometry_n, n, clamp(drawu.rim_ext_params.y, 0.0, 1.0)));
			let rim_raw = pow(clamp(1.0 - abs(dot(rim_n, v)), 0.0, 1.0), max(drawu.rim_params.z, 0.00001));
			let ln_raw = clamp(dot(rim_n, l) * 0.5 + 0.5, 0.0, 1.0);
			let rim_dir_strength = clamp(drawu.rim_indirect_params.x, 0.0, 1.0);
			let dir_range = clamp(drawu.rim_indirect_params.y, -1.0, 1.0);
			let ln_dir = clamp((ln_raw + dir_range) / max(1.0 + dir_range, 0.00001), 0.0, 1.0);
			let rim_dir_raw = mix(rim_raw, rim_raw * ln_dir, rim_dir_strength);
			let rim_factor = lil_tooning_scale(rim_dir_raw, clamp(drawu.rim_params.x, 0.0, 1.0), clamp(drawu.rim_params.y, 0.0, 1.0));
			let lit_rim_color = rim_color * rim_light_mul;
			let rim_alpha = clamp(drawu.rim_control.x * rim_tex_color.a, 0.0, 1.0);
			let rim_shadow = mix(1.0, lil_effect_shadowmix, clamp(drawu.rim_ext_params.x, 0.0, 1.0));
			let rim_backface = lil_backface_visibility(drawu.rim_ext_params.z, front_facing);
			let rim_transparency = mix(1.0, a, select(clamp(drawu.transparency_params.z, 0.0, 1.0), 0.0, !liltoon_apply_effect_transparency));
			let rim_direct_blend = clamp(rim_factor * rim_alpha * rim_shadow * rim_backface * rim_transparency, 0.0, 1.0);
			rim = lit_rim_color * rim_direct_blend;
			rim_blend = max(rim_blend, rim_direct_blend);
			let indir_range = clamp(drawu.rim_indirect_params.z, -1.0, 1.0);
			let ln_indir = clamp((1.0 - ln_raw + indir_range) / max(1.0 + indir_range, 0.00001), 0.0, 1.0);
			let indir_raw = rim_raw * ln_indir * rim_dir_strength;
			let indir_factor = lil_tooning_scale(
				indir_raw,
				clamp(drawu.rim_indirect_params.w, 0.0, 1.0),
				clamp(drawu.rim_indirect_ext_params.x, 0.0, 1.0)
			);
			let rim_indirect_alpha = clamp(drawu.rim_params.w * drawu.rim_indirect_color.a * rim_tex_color.a, 0.0, 1.0);
			let rim_indirect_blend = clamp(indir_factor * rim_indirect_alpha * rim_shadow * rim_backface * rim_transparency, 0.0, 1.0);
			rim = rim + rim_indirect_color * rim_light_mul * rim_indirect_blend;
			rim_blend = max(rim_blend, rim_indirect_blend);
		}
	}
	if (UNTOON_FEATURE_BACKLIGHT > 0.5 && !is_untoon_gem_profile && drawu.backlight_params.x > 0.5) {
		let backlight_n = mix(geometry_n, n, clamp(drawu.backlight_params.z, 0.0, 1.0));
		// lilToon's fd.hl uses the camera direction (headV) in a mono view.
		let backlight_factor = pow(clamp(-dot(v, l) * 0.5 + 0.5, 0.0, 1.0), max(drawu.backlight_params.w, 0.00001));
		let backlight_ln_dir = safe_normalize_or(l - v * clamp(drawu.backlight_ext_params.z, 0.0, 1.0), vec3<f32>(0.0));
		let backlight_ln_raw = dot(backlight_ln_dir, backlight_n) * 0.5 + 0.5;
		let backlight_ln = lil_tooning_scale(
			backlight_ln_raw,
			clamp(drawu.backlight_ext_params.x, 0.0, 1.0),
			clamp(drawu.backlight_ext_params.y, 0.0, 1.0)
		) * select(1.0, calculated_shadow, drawu.backlight_shadow_params.x > 0.5);
		let backlight_backface = lil_backface_visibility(drawu.backlight_ext_params.w, front_facing);
		let backlight_color_uv = uv * drawu.backlight_color_uv_offset_scale.zw + drawu.backlight_color_uv_offset_scale.xy;
		let backlight_color_sample = textureSample(backlight_color_tex, base_samp, backlight_color_uv);
		let authored_backlight_color = drawu.backlight_color * backlight_color_sample;
		let backlight = clamp(backlight_factor * backlight_ln, 0.0, 1.0) * backlight_backface * clamp(authored_backlight_color.a, 0.0, 1.0);
		let backlight_color = mix(authored_backlight_color.rgb, authored_backlight_color.rgb * base, clamp(drawu.backlight_params.y, 0.0, 1.0));
		lit = lit + backlight * backlight_color * effect_light_color;
	}
	let lil_premultiplied_before_effects = alpha_kind > 1.5 && !is_untoon_additive_blend;
	let lil_premultiply_alpha_boost = clamp(out_a * max(drawu.alpha_mask_params.w, 0.0), 0.0, 1.0);
	lit = mix(lit, lit * lil_premultiply_alpha_boost, select(0.0, 1.0, lil_premultiplied_before_effects));
	if (is_untoon_refraction_profile && UNTOON_FEATURE_REFRACTION > 0.5) {
		let refraction_strength = drawu.gem_params.x;
		if (abs(refraction_strength) > 0.00001) {
			let refraction_fresnel = pow(clamp(1.0 - max(dot(n, v), 0.0), 0.0, 1.0), max(drawu.reflection_ext_params.z, 0.0001));
			let base_screen_uv = screen_uv(i.wp);
			let screen_offset = liltoon_refraction_offset(n) * refraction_strength * refraction_fresnel;
			var refract_color = textureSample(screen_tex, screen_samp, clamp(base_screen_uv + screen_offset, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
			refract_color = refract_color * drawu.gem_particle_color.rgb;
			if (drawu.gem_params.y > 0.5) {
				refract_color = refract_color * base;
			}
			lit = mix(refract_color, lit, clamp(a, 0.0, 1.0));
			out_a = 1.0;
		}
	}
	if (UNTOON_FEATURE_REFLECTION > 0.5 || UNTOON_FEATURE_MATCAP > 0.5 || UNTOON_FEATURE_MATCAP_SECOND > 0.5 || UNTOON_FEATURE_RIM > 0.5 || UNTOON_FEATURE_GEM > 0.5) {
		let reflection_color_uv = uv * drawu.reflection_color_uv_offset_scale.zw + drawu.reflection_color_uv_offset_scale.xy;
		let reflection_color_texel = textureSample(reflection_color_tex, reflection_color_samp, reflection_color_uv);
		let reflection_apply_transparency = select(clamp(drawu.transparency_params.w, 0.0, 1.0), 0.0, !liltoon_apply_effect_transparency);
		let reflection_transparency = mix(1.0, a, reflection_apply_transparency);
		let reflection_color_alpha = clamp(drawu.reflection_color.a * reflection_color_texel.a * reflection_transparency, 0.0, 1.0);
		lit = lit - reflection_metallic * lit;
		let reflection_tint = drawu.reflection_color.rgb * reflection_color_texel.rgb;
		let reflection_light_tint = reflection_tint * effect_light_color;
		lit = lil_blend_color3(lit, reflection_light_tint, specular_blend * reflection_color_alpha * drawu.reflection_control.y, drawu.reflection_control.w);
		if (is_untoon_gem_profile) {
			let refraction_strength = drawu.gem_params.x;
			let refraction_fresnel = pow(clamp(1.0 - abs(dot(n, v)), 0.0, 1.0), max(drawu.reflection_ext_params.z, 0.0001));
			let base_screen_uv = screen_uv(i.wp);
			let screen_offset = liltoon_refraction_offset(n) * refraction_fresnel;
			let chroma = clamp(drawu.gem_params.y, 0.0, 1.0);
			let refract_r = textureSample(screen_tex, screen_samp, clamp(base_screen_uv + screen_offset * refraction_strength, vec2<f32>(0.0), vec2<f32>(1.0))).r;
			let refract_g = textureSample(screen_tex, screen_samp, clamp(base_screen_uv + screen_offset * (refraction_strength + chroma), vec2<f32>(0.0), vec2<f32>(1.0))).g;
			let refract_b = textureSample(screen_tex, screen_samp, clamp(base_screen_uv + screen_offset * (refraction_strength + chroma * 2.0), vec2<f32>(0.0), vec2<f32>(1.0))).b;
			let contrast = max(drawu.reflection_ext_params.y, 0.0001);
			var refract_color = pow(clamp(vec3<f32>(refract_r, refract_g, refract_b), vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(contrast)) * contrast;
			let refract_luma = dot(refract_color, vec3<f32>(1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0));
			refract_color = mix(vec3<f32>(refract_luma), refract_color, clamp(1.0 / contrast, 0.0, 1.0));
			lit = lit * refract_color;
			lit = lit + authored_reflection;
		} else {
			if (is_untoon_refraction_profile && drawu.reflection_control.x > 0.5 && drawu.reflection_control.z > 0.0) {
				let refraction_reflection_mix = clamp(a + (1.0 - a) * pow(clamp(abs(dot(reflection_n, v)), 0.0, 1.0), abs(drawu.gem_params.x) * 0.5 + 0.25), 0.0, 1.0);
				lit = mix(authored_reflection_env, lit, refraction_reflection_mix);
			}
			lit = lil_blend_color3(lit, reflection_tint, authored_reflection_blend * reflection_color_alpha * drawu.reflection_control.z, drawu.reflection_control.w);
		}
		if (!disable_matcap) {
			if (UNTOON_FEATURE_MATCAP > 0.5 && drawu.matcap_params.x > 0.0) {
				var matcap_base_n = mix(geometry_n, n, clamp(drawu.matcap_ext_params.x, 0.0, 1.0));
				if (UNTOON_FEATURE_MATCAP_CUSTOM_NORMAL > 0.5 && drawu.matcap_bump_params.x > 0.5) {
					matcap_base_n = liltoon_custom_matcap_normal(i.wn, i.wt, uv, drawu.matcap_bump_uv_offset_scale, drawu.matcap_bump_params.y, 0.0, front_facing, dbg, flip_backface_normal, gem_backface_normal, v);
				}
				let matcap_anisotropy = clamp(drawu.anisotropy_params.w * anisotropy_basis.enabled, 0.0, 1.0);
				let matcap_n = normalize(select(matcap_base_n, mix(matcap_base_n, anisotropy_n, matcap_anisotropy), matcap_anisotropy > 0.0));
				let matcap_uv = toon_matcap_uv(i.uv1, matcap_n, v, drawu.matcap_tex_uv_offset_scale, drawu.matcap_uv_ext_params.xy, drawu.matcap_uv_params.x, drawu.matcap_uv_params.y);
				let matcap_tex_color = textureSampleLevel(matcap_tex, matcap_samp, matcap_uv, max(drawu.matcap_ext_params.z, 0.0));
				let matcap_raw = drawu.matcap_factor.rgb * matcap_tex_color.rgb;
				let lit_matcap = mix(matcap_raw, matcap_raw * effect_light_color, clamp(drawu.matcap_params.z, 0.0, 1.0));
				let albedo_matcap = mix(lit_matcap, lit_matcap * base, clamp(drawu.matcap_params.y, 0.0, 1.0));
				let matcap_blend_mask_uv = uv * drawu.matcap_blend_mask_uv_offset_scale.zw + drawu.matcap_blend_mask_uv_offset_scale.xy;
				let matcap_blend_mask = textureSample(matcap_blend_mask_tex, matcap_blend_mask_samp, matcap_blend_mask_uv).rgb;
				let matcap_shadow = mix(1.0, lil_effect_shadowmix, clamp(drawu.matcap_ext_params.y, 0.0, 1.0));
				let matcap_backface = lil_backface_visibility(drawu.matcap_ext_params.w, front_facing);
				let matcap_transparency = mix(1.0, a, select(clamp(drawu.transparency_params.x, 0.0, 1.0), 0.0, !liltoon_apply_effect_transparency));
				let matcap_blend = clamp(drawu.matcap_params.x * matcap_tex_color.a * matcap_blend_mask * drawu.matcap_factor.w * matcap_shadow * matcap_backface * matcap_transparency, vec3<f32>(0.0), vec3<f32>(1.0));
				lit = lil_blend_color3(lit, albedo_matcap, matcap_blend, drawu.matcap_params.w);
			}
			if (UNTOON_FEATURE_MATCAP_SECOND > 0.5 && drawu.matcap2_params.x > 0.0) {
				var matcap2_base_n = mix(geometry_n, n, clamp(drawu.matcap2_ext_params.x, 0.0, 1.0));
				if (UNTOON_FEATURE_MATCAP_CUSTOM_NORMAL > 0.5 && drawu.matcap2_bump_params.x > 0.5) {
					matcap2_base_n = liltoon_custom_matcap_normal(i.wn, i.wt, uv, drawu.matcap2_bump_uv_offset_scale, drawu.matcap2_bump_params.y, 1.0, front_facing, dbg, flip_backface_normal, gem_backface_normal, v);
				}
				let matcap2_anisotropy = clamp(drawu.anisotropy_ext_params.x * anisotropy_basis.enabled, 0.0, 1.0);
				let matcap2_n = select(matcap2_base_n, normalize(mix(matcap2_base_n, anisotropy_n, matcap2_anisotropy)), matcap2_anisotropy > 0.0);
				let matcap2_uv = toon_matcap_uv(i.uv1, matcap2_n, v, drawu.matcap2_tex_uv_offset_scale, drawu.matcap_uv_ext_params.zw, drawu.matcap_uv_params.z, drawu.matcap_uv_params.w);
				let matcap2_tex_color = textureSampleLevel(matcap2_tex, matcap_samp, matcap2_uv, max(drawu.matcap2_ext_params.z, 0.0));
				let matcap2_lighting = mix(vec3<f32>(1.0, 1.0, 1.0), effect_light_color, clamp(drawu.matcap2_params.z, 0.0, 1.0));
				let matcap2_raw = drawu.matcap2_factor.rgb * matcap2_tex_color.rgb * matcap2_lighting;
				let matcap2_albedo = mix(matcap2_raw, matcap2_raw * base, clamp(drawu.matcap2_params.y, 0.0, 1.0));
				let matcap2_blend_mask_uv = uv * drawu.matcap2_blend_mask_uv_offset_scale.zw + drawu.matcap2_blend_mask_uv_offset_scale.xy;
				let matcap2_blend_mask = textureSample(matcap2_blend_mask_tex, matcap_blend_mask_samp, matcap2_blend_mask_uv).rgb;
				let matcap2_shadow = mix(1.0, lil_effect_shadowmix, clamp(drawu.matcap2_ext_params.y, 0.0, 1.0));
				let matcap2_backface = lil_backface_visibility(drawu.matcap2_ext_params.w, front_facing);
				let matcap2_transparency = mix(1.0, a, select(clamp(drawu.transparency_params.y, 0.0, 1.0), 0.0, !liltoon_apply_effect_transparency));
				let matcap2_blend = clamp(drawu.matcap2_params.x * drawu.matcap2_factor.a * matcap2_tex_color.a * matcap2_blend_mask * matcap2_shadow * matcap2_backface * matcap2_transparency, vec3<f32>(0.0), vec3<f32>(1.0));
				lit = lil_blend_color3(lit, matcap2_albedo, matcap2_blend, drawu.matcap2_params.w);
			}
		}
		if (UNTOON_FEATURE_RIM > 0.5) {
			lit = lil_blend_weighted_color(lit, rim, rim_blend, drawu.rim_control.w);
		}
	} else {
		if (!disable_matcap && UNTOON_FEATURE_MATCAP > 0.5) {
			var matcap_base_n = mix(geometry_n, n, clamp(drawu.matcap_ext_params.x, 0.0, 1.0));
			if (UNTOON_FEATURE_MATCAP_CUSTOM_NORMAL > 0.5 && drawu.matcap_bump_params.x > 0.5) {
				matcap_base_n = liltoon_custom_matcap_normal(i.wn, i.wt, uv, drawu.matcap_bump_uv_offset_scale, drawu.matcap_bump_params.y, 0.0, front_facing, dbg, flip_backface_normal, gem_backface_normal, v);
			}
			let matcap_anisotropy = clamp(drawu.anisotropy_params.w * anisotropy_basis.enabled, 0.0, 1.0);
			let matcap_n = normalize(select(matcap_base_n, mix(matcap_base_n, anisotropy_n, matcap_anisotropy), matcap_anisotropy > 0.0));
			let matcap_uv = toon_matcap_uv(i.uv1, matcap_n, v, drawu.matcap_tex_uv_offset_scale, drawu.matcap_uv_ext_params.xy, drawu.matcap_uv_params.x, drawu.matcap_uv_params.y);
			let matcap_tex_color = textureSampleLevel(matcap_tex, matcap_samp, matcap_uv, max(drawu.matcap_ext_params.z, 0.0));
			let matcap_raw = drawu.matcap_factor.rgb * matcap_tex_color.rgb;
			if (drawu.matcap_params.x > 0.0) {
				let lit_matcap = mix(matcap_raw, matcap_raw * effect_light_color, clamp(drawu.matcap_params.z, 0.0, 1.0));
				let albedo_matcap = mix(lit_matcap, lit_matcap * base, clamp(drawu.matcap_params.y, 0.0, 1.0));
				let matcap_blend_mask_uv = uv * drawu.matcap_blend_mask_uv_offset_scale.zw + drawu.matcap_blend_mask_uv_offset_scale.xy;
				let matcap_blend_mask = textureSample(matcap_blend_mask_tex, matcap_blend_mask_samp, matcap_blend_mask_uv).rgb;
				let matcap_shadow = mix(1.0, shading, clamp(drawu.matcap_ext_params.y, 0.0, 1.0));
				let matcap_backface = lil_backface_visibility(drawu.matcap_ext_params.w, front_facing);
				let matcap_transparency = mix(1.0, a, clamp(drawu.transparency_params.x, 0.0, 1.0));
				let matcap_blend = clamp(drawu.matcap_params.x * matcap_tex_color.a * matcap_blend_mask * drawu.matcap_factor.w * matcap_shadow * matcap_backface * matcap_transparency, vec3<f32>(0.0), vec3<f32>(1.0));
				lit = lil_blend_color3(lit, albedo_matcap, matcap_blend, drawu.matcap_params.w);
			} else {
				lit = lit + matcap_raw * drawu.matcap_factor.w;
			}
			if (UNTOON_FEATURE_MATCAP_SECOND > 0.5 && drawu.matcap2_params.x > 0.0) {
				var matcap2_base_n = mix(geometry_n, n, clamp(drawu.matcap2_ext_params.x, 0.0, 1.0));
				if (UNTOON_FEATURE_MATCAP_CUSTOM_NORMAL > 0.5 && drawu.matcap2_bump_params.x > 0.5) {
					matcap2_base_n = liltoon_custom_matcap_normal(i.wn, i.wt, uv, drawu.matcap2_bump_uv_offset_scale, drawu.matcap2_bump_params.y, 1.0, front_facing, dbg, flip_backface_normal, gem_backface_normal, v);
				}
				let matcap2_anisotropy = clamp(drawu.anisotropy_ext_params.x * anisotropy_basis.enabled, 0.0, 1.0);
				let matcap2_n = select(matcap2_base_n, normalize(mix(matcap2_base_n, anisotropy_n, matcap2_anisotropy)), matcap2_anisotropy > 0.0);
				let matcap2_uv = toon_matcap_uv(i.uv1, matcap2_n, v, drawu.matcap2_tex_uv_offset_scale, drawu.matcap_uv_ext_params.zw, drawu.matcap_uv_params.z, drawu.matcap_uv_params.w);
				let matcap2_tex_color = textureSampleLevel(matcap2_tex, matcap_samp, matcap2_uv, max(drawu.matcap2_ext_params.z, 0.0));
				let matcap2_lighting = mix(vec3<f32>(1.0, 1.0, 1.0), effect_light_color, clamp(drawu.matcap2_params.z, 0.0, 1.0));
				let matcap2_raw = drawu.matcap2_factor.rgb * matcap2_tex_color.rgb * matcap2_lighting;
				let matcap2_albedo = mix(matcap2_raw, matcap2_raw * base, clamp(drawu.matcap2_params.y, 0.0, 1.0));
				let matcap2_blend_mask_uv = uv * drawu.matcap2_blend_mask_uv_offset_scale.zw + drawu.matcap2_blend_mask_uv_offset_scale.xy;
				let matcap2_blend_mask = textureSample(matcap2_blend_mask_tex, matcap_blend_mask_samp, matcap2_blend_mask_uv).rgb;
				let matcap2_shadow = mix(1.0, shading, clamp(drawu.matcap2_ext_params.y, 0.0, 1.0));
				let matcap2_backface = lil_backface_visibility(drawu.matcap2_ext_params.w, front_facing);
				let matcap2_transparency = mix(1.0, a, clamp(drawu.transparency_params.y, 0.0, 1.0));
				let matcap2_blend = clamp(drawu.matcap2_params.x * drawu.matcap2_factor.a * matcap2_tex_color.a * matcap2_blend_mask * matcap2_shadow * matcap2_backface * matcap2_transparency, vec3<f32>(0.0), vec3<f32>(1.0));
				lit = lil_blend_color3(lit, matcap2_albedo, matcap2_blend, drawu.matcap2_params.w);
			}
		}
		lit = lit + specular + authored_reflection;
		lit = lit + rim;
	}
	if (fur_layer > 0.0 && !disable_rim) {
		let fur_rim_raw = pow(clamp(1.0 - abs(dot(normalize(n), v)), 0.0, 1.0), max(drawu.fur_rim_params.x, 0.00001));
		let inv_lighting = clamp(vec3<f32>(1.0) / max(lil_direct_light_color() + frame.ambient_color.rgb * frame.ambient_color.w, vec3<f32>(0.25)), vec3<f32>(1.0), vec3<f32>(4.0));
		let fur_rim_anti_light = mix(1.0, dot(inv_lighting, vec3<f32>(1.0 / 3.0)), clamp(drawu.fur_rim_params.y, 0.0, 1.0));
		lit = lit + clamp(fur_layer, 0.0, 1.0) * fur_rim_raw * fur_rim_anti_light * drawu.fur_rim_color.rgb * lil_direct_light_color();
	}

	if (UNTOON_FEATURE_GLITTER > 0.5 && drawu.glitter_control.x > 0.5) {
		let glitter_n = normalize(mix(geometry_n, n, clamp(drawu.glitter_control.z, 0.0, 1.0)));
		let glitter_uv = lil_select_uv(drawu.glitter_ext2.z, uv, i.uv1, uv, uv);
		let glitter_color_uv_raw = lil_select_uv(drawu.glitter_ext2.w, uv, i.uv1, i.uv2, i.uv3);
		let glitter_color_uv = glitter_color_uv_raw * drawu.glitter_color_uv_offset_scale.zw + drawu.glitter_color_uv_offset_scale.xy;
		let glitter_camera_front = normalize_or(frame.camera_pos.xyz, v);
		let glitter_view = normalize_or(mix(glitter_camera_front, v, clamp(drawu.glitter_ext3.x, 0.0, 1.0)), v);
		let glitter_camera = normalize_or(mix(glitter_camera_front, v, clamp(drawu.glitter_ext3.x, 0.0, 1.0)), v);
		let glitter_proc = lil_calc_glitter(glitter_uv, glitter_n, glitter_view, glitter_camera, l);
		let glitter_color_texel = textureSample(glitter_color_tex, base_samp, glitter_color_uv);
		var glitter_color = drawu.glitter_color.rgb * glitter_color_texel.rgb * glitter_proc;
		glitter_color = mix(glitter_color, glitter_color * base, clamp(drawu.glitter_control.y, 0.0, 1.0));
		var glitter_alpha = clamp(drawu.glitter_color.a * glitter_color_texel.a, 0.0, 1.0);
		glitter_alpha = mix(glitter_alpha, glitter_alpha * out_a, select(clamp(drawu.glitter_ext.w, 0.0, 1.0), 0.0, !liltoon_apply_effect_transparency));
		glitter_alpha = glitter_alpha * lil_backface_visibility(drawu.glitter_ext2.x, front_facing);
		glitter_alpha = mix(glitter_alpha, glitter_alpha * lil_effect_shadowmix, clamp(drawu.glitter_ext.z, 0.0, 1.0));
		let glitter_lit = mix(glitter_color, glitter_color * effect_light_color, clamp(drawu.glitter_ext.y, 0.0, 1.0));
		lit = lit + glitter_lit * glitter_alpha;
	}

	let disable_emissive = (dbg & DBG_DISABLE_EMISSIVE) != 0u;
	if (!disable_emissive && UNTOON_FEATURE_EMISSION > 0.5) {
		let uv_rim = vec2<f32>(abs(dot(n, v)));
		let emission_uv_base = lil_select_emission_uv(drawu.emission_uv_anim_params.w, uv, i.uv1, i.uv2, i.uv3, uv_rim);
		let emission_uv = lil_calc_uv_scroll_rotate(emission_uv_base, drawu.emission_uv_offset_scale, drawu.emission_uv_anim_params) + parallax_offset * drawu.emission_grad_params.w;
		let emission_tex_color = textureSample(emissive_tex, emissive_samp, emission_uv);
		var emission_color = drawu.emission_color.rgb * emission_tex_color.rgb;
		let emission_mask_uv = lil_calc_uv_scroll_rotate(uv, drawu.emission_blend_mask_uv_offset_scale, drawu.emission_blend_mask_uv_anim_params);
		let emission_mask = textureSample(emission_blend_mask_tex, emissive_samp, emission_mask_uv).r;
		if (drawu.emission_grad_params.x > 0.5) {
			let grad_u = fract(drawu.emission_grad_params.y * frame.time_params.x + audio_link_value * drawu.audio_link_params.w);
			emission_color = emission_color * textureSample(emission_gradation_tex, emissive_samp, vec2<f32>(grad_u, 0.5)).rgb;
		}
		let inv_lighting = clamp(vec3<f32>(1.0) / max(lil_direct_light_color() + frame.ambient_color.rgb * frame.ambient_color.w, vec3<f32>(0.25)), vec3<f32>(1.0), vec3<f32>(4.0));
		emission_color = mix(emission_color, emission_color * inv_lighting, clamp(drawu.emission_grad_params.z, 0.0, 1.0));
		emission_color = mix(emission_color, emission_color * base, clamp(drawu.emission_params.y, 0.0, 1.0));
		let emission_transparency = select(1.0, out_a, liltoon_apply_effect_transparency);
		let emission_blink = lil_calc_blink(drawu.emission_blink_params);
		let emission_audio = mix(1.0, audio_link_value, clamp(drawu.audio_link_params.z, 0.0, 1.0));
		let emission_blend = clamp(drawu.emission_params.x * drawu.emission_params.z * emission_blink * emission_mask * drawu.emission_color.a * emission_tex_color.a * emission_audio * emission_transparency, 0.0, 1.0);
		lit = lil_blend_color(lit, emission_color, emission_blend, drawu.emission_params.w);
		if (UNTOON_FEATURE_EMISSION_SECOND > 0.5 && drawu.emission2nd_params.x > 0.5) {
			let emission2nd_uv_base = lil_select_emission_uv(drawu.emission2nd_uv_anim_params.w, uv, i.uv1, i.uv2, i.uv3, uv_rim);
			let emission2nd_uv = lil_calc_uv_scroll_rotate(emission2nd_uv_base, drawu.emission2nd_uv_offset_scale, drawu.emission2nd_uv_anim_params) + parallax_offset * drawu.emission2nd_ext_params.x;
			let emission2nd_mask_uv = lil_calc_uv_scroll_rotate(uv, drawu.emission2nd_blend_mask_uv_offset_scale, drawu.emission2nd_blend_mask_uv_anim_params);
			let emission2nd_sample = textureSample(emission2nd_tex, emissive_samp, emission2nd_uv) * drawu.emission2nd_color * textureSample(emission2nd_blend_mask_tex, emissive_samp, emission2nd_mask_uv);
			var emission2nd_rgb_work = emission2nd_sample.rgb;
			if (drawu.emission2nd_grad_params.x > 0.5) {
				let grad_u = fract(drawu.emission2nd_grad_params.y * frame.time_params.x + audio_link_value * drawu.audio_link_ext.y);
				emission2nd_rgb_work = emission2nd_rgb_work * textureSample(emission2nd_gradation_tex, emissive_samp, vec2<f32>(grad_u, 0.5)).rgb;
			}
			emission2nd_rgb_work = mix(emission2nd_rgb_work, emission2nd_rgb_work * inv_lighting, clamp(drawu.emission2nd_grad_params.z, 0.0, 1.0));
			let emission2nd_rgb = mix(emission2nd_rgb_work, emission2nd_rgb_work * base, clamp(drawu.emission2nd_params.y, 0.0, 1.0));
			let emission2nd_blink = lil_calc_blink(drawu.emission2nd_blink_params);
			let emission2nd_audio = mix(1.0, audio_link_value, clamp(drawu.audio_link_ext.x, 0.0, 1.0));
			let emission2nd_blend = clamp(drawu.emission2nd_params.x * drawu.emission2nd_params.z * emission2nd_blink * emission2nd_sample.a * emission2nd_audio * emission_transparency, 0.0, 1.0);
			lit = lil_blend_color(lit, emission2nd_rgb, emission2nd_blend, drawu.emission2nd_params.w);
		}
	}
	if UNTOON_FEATURE_DISSOLVE > 0.5 {
		lit = lit + drawu.dissolve_color.rgb * dissolve_result.y + main_layers.dissolve_emission;
	}
	if !front_facing {
		lit = mix(lit, drawu.backface_color.rgb * effect_light_color, clamp(drawu.backface_color.a, 0.0, 1.0));
	}
	let distance_faded = select(vec4<f32>(lit, out_a), lil_apply_distance_fade(lit, out_a, i.wp, n, v, front_facing), UNTOON_FEATURE_DISTANCE_FADE > 0.5);
	let final_a = clamp(distance_faded.a, 0.0, 1.0);
	return vec4<f32>(
		premultiply_when_blending(max(distance_faded.rgb, vec3<f32>(0.0, 0.0, 0.0)), final_a, alpha_kind, !compute_fur && !fur_cutout_pre && !is_untoon_additive_blend && !lil_premultiplied_before_effects),
		final_a,
	);
}

// How much of the main light reaches a point: 1 in the open, 0 behind another part of the avatar.
fn received_light(wp: vec3<f32>, n: vec3<f32>) -> f32 {
	if (frame.shadow_params.x < 0.5 || drawu.backlight_shadow_params.y < 0.5) {
		return 1.0;
	}
	let l = normalize(frame.light_dir.xyz);
	let texel = frame.shadow_params.y;
	let side = select(-n, n, dot(n, l) >= 0.0);
	let seen = frame.shadow_view_proj * vec4<f32>(wp + (side + l) * texel * 1.5, 1.0);
	let size = frame.shadow_params.z;
	let place = (seen.xy * vec2<f32>(0.5, -0.5) + 0.5) * size - 0.5;
	if (any(place < vec2<f32>(1.0)) || any(place > vec2<f32>(size - 3.0)) || seen.z > 1.0) {
		return 1.0;
	}
	// The mean over 3 x 3 texels around the point.
	let corner = vec2<i32>(floor(place));
	let part = fract(place);
	let wx = vec4<f32>(1.0 - part.x, 1.0, 1.0, part.x);
	let wy = vec4<f32>(1.0 - part.y, 1.0, 1.0, part.y);
	var lit = 0.0;
	for (var y = 0; y < 4; y = y + 1) {
		for (var x = 0; x < 4; x = x + 1) {
			let nearest = textureLoad(received_shadow_tex, corner + vec2<i32>(x - 1, y - 1), 0);
			lit = lit + select(0.0, wx[x] * wy[y], seen.z <= nearest);
		}
	}
	return lit / 9.0;
}

@fragment
fn fs_shadow_caster(i: VsOut, @builtin(front_facing) front_facing: bool) {
	discard_by_cull_mode(front_facing, bitcast<u32>(drawu.params.w));
	let alpha_kind = drawu.params.y;
	let uv = animated_uv(i.uv);
	let a = apply_lil_alpha_mask(textureSample(tex, base_samp, uv).a * drawu.base_color.a, uv) * i.id_mask.x;
	// lilToon thins the shadow of see-through parts with a dither; half is where it turns solid.
	if (i.id_mask.x <= 0.0 || (alpha_kind > 0.5 && a < max(drawu.params.z, select(0.0, 0.5, alpha_kind > 1.5)))) {
		discard;
	}
}

@fragment
fn fs_toon(i: VsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
	if (drawu.material_ext_params.z > 0.5) {
		discard_by_cull_mode(front_facing, bitcast<u32>(drawu.params.w));
		return textureSample(tex, base_samp, animated_uv(i.uv)) * drawu.base_color;
	}
	return toon_fragment(i, front_facing, false, 0.0, 1.0, 0.0, false, i.uv);
}

@fragment
fn fs_toon_gem_pre(i: VsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
	let dbg = bitcast<u32>(drawu.params.w);
	discard_by_cull_mode(front_facing, dbg);
	return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}

@fragment
fn fs_fur_toon(i: FurVsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
	var base: VsOut;
	base.clip = i.clip;
	base.wn = i.wn;
	base.uv = i.uv;
	base.uv1 = i.uv1;
	base.uv2 = i.uv2;
	base.uv3 = i.uv3;
	base.id_mask = i.id_mask;
	base.op = i.op;
	base.wp = i.wp;
	base.wt = i.wt;
	return toon_fragment(base, front_facing, false, i.fur_layer, i.fur_alpha, i.fur_card_side, false, i.fur_uv0);
}

@fragment
fn fs_fur_toon_pre(i: FurVsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
	var base: VsOut;
	base.clip = i.clip;
	base.wn = i.wn;
	base.uv = i.uv;
	base.uv1 = i.uv1;
	base.uv2 = i.uv2;
	base.uv3 = i.uv3;
	base.id_mask = i.id_mask;
	base.op = i.op;
	base.wp = i.wp;
	base.wt = i.wt;
	return toon_fragment(base, front_facing, false, i.fur_layer, i.fur_alpha, i.fur_card_side, true, i.fur_uv0);
}

@fragment
fn fs_outline(i: VsOut) -> @location(0) vec4<f32> {
	let dbg = bitcast<u32>(drawu.params.w);
	if i.id_mask.x <= 0.0 || (UNTOON_FEATURE_UDIM_DISCARD > 0.5 && lil_udim_discard(i)) {
		discard;
	}
	let uv = animated_uv(i.uv);
	let samp_tex = textureSample(tex, base_samp, uv);
	let mask = outline_width_mask(textureSample(outline_width_tex, outline_width_samp, uv));
	if (mask <= 0.001) {
		discard;
	}
	let outline_sample = textureSample(outline_tex, base_samp, uv);
	let n = normalize(i.wn);
	if (UNTOON_FEATURE_MTOON > 0.5 && (dbg & MAT_MTOON) != 0u) {
		mask_discard_toon(samp_tex.rgb, apply_lil_alpha_mask(samp_tex.a * drawu.base_color.a, uv), drawu.params.y, drawu.params.z);
		// 0.x lights the outline as the surface it surrounds, 1.0 as the far side that is really drawn.
		let v = normalize(frame.camera_pos.xyz - i.wp);
		let outline_n = select(-n, -mtoon_v0_normal(n, v), (dbg & MAT_MTOON_V0) != 0u);
		let surface = mtoon_color(samp_tex.rgb * drawu.base_color.rgb, uv, outline_n, v, true);
		let mtoon_outline = drawu.outline_color.rgb * mix(vec3<f32>(1.0), surface, clamp(drawu.outline_params.z, 0.0, 1.0));
		return vec4<f32>(mtoon_outline, clamp(drawu.outline_color.a * outline_sample.a, 0.0, 1.0));
	}
	let alpha_kind = drawu.params.y;
	var a = 1.0;
	if (alpha_kind > 0.5) {
		a = apply_lil_alpha_mask(outline_sample.a * drawu.outline_color.a, uv);
		if (a < drawu.params.z) {
			discard;
		}
	}
	let l = liltoon_light_direction(normalize(frame.light_dir.xyz));
	let col = lil_tone_correction(outline_sample.rgb, drawu.outline_tex_hsvg);
	let seen_n = safe_normalize_or(vec3<f32>((frame.view * vec4<f32>(n, 0.0)).xy, 0.0), vec3<f32>(0.0));
	let seen_l = safe_normalize_or(vec3<f32>((frame.view * vec4<f32>(l, 0.0)).xy, 0.0), vec3<f32>(0.0));
	let ndotl = dot(seen_n, seen_l) * 0.5 + 0.5;
	let lit_factor = clamp(ndotl * drawu.outline_lit_params.x + drawu.outline_lit_params.y, 0.0, 1.0) * clamp(drawu.outline_lit_color.a, 0.0, 1.0)
		* select(1.0, received_light(i.wp, n), drawu.outline_lit_params.w > 0.5);
	let lit_color = mix(drawu.outline_lit_color.rgb, col * drawu.outline_lit_color.rgb, clamp(drawu.outline_lit_params.z, 0.0, 1.0));
	let painted = mix(col * drawu.outline_color.rgb, lit_color, lit_factor);
	let color = mix(painted, painted * liltoon_light_color(l), clamp(drawu.outline_params.z, 0.0, 1.0));
	return vec4<f32>(select(color, color * a, alpha_kind > 1.5), a);
}

@fragment
fn fs_toon_backpass(i: VsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
	return toon_fragment(i, front_facing, true, 0.0, 1.0, 0.0, false, i.uv);
}
