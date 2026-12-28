struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    camera_pos: vec4<f32>,
}
@group(0) @binding(0) var<uniform> globals: Globals;
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) emission: vec3<f32>,
}
@vertex
fn vs_main(@builtin(vertex_index) vi:u32, @location(0) center:vec4<f32>, @location(1) color:vec4<f32>, @location(2) emission:vec3<f32>) -> VsOut {
    let corners = array<vec2<f32>,6>(vec2(-1.,-1.),vec2(1.,-1.),vec2(-1.,1.),vec2(-1.,1.),vec2(1.,-1.),vec2(1.,1.));
    let xy = corners[vi];
    let inv = globals.inv_view_proj;
    let world = center.xyz + 0.5 * center.w * (normalize(inv[0].xyz)*xy.x + normalize(inv[1].xyz)*xy.y);
    return VsOut(globals.view_proj * vec4(world,1.),xy,color,emission);
}
@group(1) @binding(0) var mask: texture_2d<f32>;
@group(1) @binding(1) var mask_sampler: sampler;
@fragment
fn fs_main(v:VsOut) -> @location(0) vec4<f32> {
    // The same linear mask gates transparency and additive emission.
    let m = textureSample(mask,mask_sampler,v.local*0.5+0.5).r;
    let a = m * v.color.a;
    return vec4((v.color.rgb+v.emission*m)*a,a);
}
