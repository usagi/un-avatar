struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    camera_pos: vec4<f32>,
}
@group(0) @binding(0) var<uniform> globals: Globals;

struct VsOut {
    // Both passes must agree on the depth to the last bit.
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
}

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>) -> VsOut {
    return VsOut(globals.view_proj * vec4(position, 1.0), normal, color, position);
}

@fragment
fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    let view = normalize(globals.camera_pos.xyz - v.world);
    var n = normalize(v.normal);
    n = select(-n, n, dot(n, view) >= 0.0);
    let light = normalize(globals.light_dir.xyz + vec3(0.0, 1e-5, 0.0));
    // Soft light from the scene's direction, over a little from above.
    let lit = 0.62 + 0.26 * smoothstep(-0.4, 0.7, dot(n, light)) + 0.12 * n.y;
    let edge = pow(1.0 - saturate(dot(n, view)), 3.0) * 0.12;
    return vec4((v.color.rgb * lit + edge) * v.color.a, v.color.a);
}
