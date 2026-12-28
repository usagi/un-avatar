struct Globals {
    view_proj: mat4x4<f32>,
}
@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var picture_sampler: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) emission: vec3<f32>,
    // Below this opacity nothing is drawn. Negative when the material does not cut.
    @location(3) cutoff: f32,
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) extra: vec4<f32>,
) -> VsOut {
    return VsOut(globals.view_proj * vec4(position, 1.0), uv, color, extra.xyz, extra.w);
}

fn shade(v: VsOut) -> vec4<f32> {
    let c = textureSample(picture, picture_sampler, v.uv) * v.color;
    if v.cutoff >= 0.0 && c.a < v.cutoff {
        discard;
    }
    return vec4(c.rgb + v.emission, saturate(c.a));
}

@fragment
fn fs_over(v: VsOut) -> @location(0) vec4<f32> {
    let c = shade(v);
    return vec4(c.rgb * c.a, c.a);
}

@fragment
fn fs_solid(v: VsOut) -> @location(0) vec4<f32> {
    return vec4(shade(v).rgb, 1.0);
}

// The picture already carries its opacity.
@fragment
fn fs_ready(v: VsOut) -> @location(0) vec4<f32> {
    return shade(v);
}

// Light that is added covers a transparent window only as far as it shines.
@fragment
fn fs_add(v: VsOut) -> @location(0) vec4<f32> {
    let c = shade(v);
    let rgb = c.rgb * c.a;
    return vec4(rgb, saturate(max(rgb.r, max(rgb.g, rgb.b))));
}

@fragment
fn fs_add_ready(v: VsOut) -> @location(0) vec4<f32> {
    let rgb = shade(v).rgb;
    return vec4(rgb, saturate(max(rgb.r, max(rgb.g, rgb.b))));
}
