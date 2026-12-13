struct Globals {
    view_proj: mat4x4<f32>,
    proj: mat4x4<f32>,
    inv_proj: mat4x4<f32>,
    light_vp: mat4x4<f32>,
    cam_pos: vec4<f32>,   // xyz eye, w = 1 for ortho
    view_dir: vec4<f32>,  // toward the camera
    key_dir: vec4<f32>,   // toward the light
    fill_dir: vec4<f32>,
    rim_dir: vec4<f32>,
    screen: vec4<f32>,    // w, h, 1/w, 1/h
    scene: vec4<f32>,     // center xyz, radius
    ground: vec4<f32>,    // z, half extent, grid spacing, grid on
    flags: vec4<f32>,     // shadows, ao, edges, transparent
    bg_top: vec4<f32>,
    bg_bot: vec4<f32>,
    misc: vec4<f32>,      // edge width px, edge ndc depth bias, ao radius, shadow texel (world)
    shadow: vec4<f32>,    // 1/shadow size, shadow depth bias, ground on, light theme
    sec_n: vec4<f32>,     // section plane: unit normal xyz, offset
    sec_u: vec4<f32>,     // in-plane axes (cap quads)
    sec_v: vec4<f32>,
    sec_flags: vec4<f32>, // enabled, caps, hatch, 0
}
@group(0) @binding(0) var<uniform> G: Globals;

struct FsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> FsOut {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: FsOut;
    o.pos = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, 1.0 - y);
    return o;
}
