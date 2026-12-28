// The nearest of the samples, so that thin parts are not lost.
@group(0) @binding(0) var depth_tex: texture_depth_multisampled_2d;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
	return vec4<f32>(f32(vi & 1u) * 4.0 - 1.0, f32(vi >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
	let coord = vec2<i32>(at.xy);
	var depth = 1.0;
	for (var i = 0; i < i32(textureNumSamples(depth_tex)); i = i + 1) {
		depth = min(depth, textureLoad(depth_tex, coord, i));
	}
	return depth;
}
