struct Part {
    color: vec4<f32>,
    params: vec4<f32>,  // roughness, metallic, specular scale, kind (0 plastic 1 matte 2 metal 3 glass 4 wood)
    misc: vec4<f32>,    // id, highlight (0 none, 1 hover, 2 selected), 1 = never clipped, hatch direction (1 = flipped)
    size: vec4<f32>,    // part bounding sphere: centre xyz, radius
    model: mat4x4<f32>, // per-part world transform (motion)
    cap: vec4<f32>,     // cap quad extent in section-plane coords: u min, u max, v min, v max
}
@group(1) @binding(0) var<uniform> P: Part;
@group(2) @binding(0) var shadow_tex: texture_depth_2d;
@group(2) @binding(1) var shadow_samp: sampler_comparison;
@group(2) @binding(2) var ao_tex: texture_2d<f32>;
@group(2) @binding(3) var lin_samp: sampler;

const PI: f32 = 3.14159265;

fn clipped_by(w: vec3<f32>, eps: f32) -> bool {
    return G.sec_flags.x > 0.5 && P.misc.z < 0.5 && dot(w, G.sec_n.xyz) > G.sec_n.w + eps;
}
fn clipped(w: vec3<f32>) -> bool {
    return clipped_by(w, 0.0);
}

struct MeshOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) wpos: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) opos: vec3<f32>,
}

@vertex
fn vs_mesh(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>) -> MeshOut {
    var o: MeshOut;
    let w = P.model * vec4<f32>(p, 1.0);
    o.pos = G.view_proj * w;
    o.wpos = w.xyz;
    o.n = (P.model * vec4<f32>(n, 0.0)).xyz;
    o.opos = p;
    return o;
}

// Cap quad: the part's cross-section rectangle lying in the section plane.
@vertex
fn vs_cap(@builtin(vertex_index) vi: u32) -> MeshOut {
    var c = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    let q = c[vi];
    let u = mix(P.cap.x, P.cap.y, q.x);
    let v = mix(P.cap.z, P.cap.w, q.y);
    let w = G.sec_n.xyz * G.sec_n.w + G.sec_u.xyz * u + G.sec_v.xyz * v;
    var o: MeshOut;
    o.pos = G.view_proj * vec4<f32>(w, 1.0);
    o.wpos = w;
    o.n = G.sec_n.xyz;
    o.opos = w;
    return o;
}

// Stencil marking passes: only the clip test, so counts cover the clipped solid.
@fragment
fn fs_clip(in: MeshOut) {
    if (clipped(in.wpos)) { discard; }
}
@fragment
fn fs_clip_id(in: MeshOut) -> @location(0) u32 {
    if (clipped(in.wpos)) { discard; }
    return 0u;
}
@fragment
fn fs_clip_col(in: MeshOut) -> @location(0) vec4<f32> {
    if (clipped(in.wpos)) { discard; }
    return vec4<f32>(0.0);
}
@fragment
fn fs_cap_shadow(in: MeshOut) {
}

@vertex
fn vs_ground(@builtin(vertex_index) vi: u32) -> MeshOut {
    var c = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let q = c[vi];
    let w = vec3<f32>(G.scene.x + q.x * G.ground.y, G.scene.y + q.y * G.ground.y, G.ground.x);
    var o: MeshOut;
    o.pos = G.view_proj * vec4<f32>(w, 1.0);
    o.wpos = w;
    o.n = vec3<f32>(0.0, 0.0, 1.0);
    o.opos = w;
    return o;
}

@fragment
fn fs_pre(in: MeshOut) -> @location(0) u32 {
    if (clipped(in.wpos)) { discard; }
    return u32(P.misc.x + 0.5);
}
@fragment
fn fs_cap_pre(in: MeshOut) -> @location(0) u32 {
    return u32(P.misc.x + 0.5);
}

// ---------------------------------------------------------------- background
@fragment
fn fs_bg(in: FsOut) -> @location(0) vec4<f32> {
    let t = clamp(in.uv.y, 0.0, 1.0);
    var c = mix(G.bg_top, G.bg_bot, t);
    let q = in.uv * 2.0 - 1.0;
    let vig = 1.0 - 0.10 * dot(q, q) * 0.5;
    return vec4<f32>(c.rgb * vig, c.a);
}

// ---------------------------------------------------------------- shading helpers
fn tone(c: vec3<f32>) -> vec3<f32> {
    let x = c * 1.0;
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn shadow_at(wpos: vec3<f32>, n: vec3<f32>) -> f32 {
    if (G.flags.x < 0.5) { return 1.0; }
    let lp = G.light_vp * vec4<f32>(wpos + n * G.misc.w * 2.0, 1.0);
    let uv = vec2<f32>(lp.x * 0.5 + 0.5, 0.5 - lp.y * 0.5);
    let z = lp.z - G.shadow.y;
    let inside = uv.x > 0.02 && uv.x < 0.98 && uv.y > 0.02 && uv.y < 0.98 && z < 1.0 && z > 0.0;
    var s = 0.0;
    let st = G.shadow.x * 1.5;
    for (var j = -1; j <= 2; j = j + 1) {
        for (var i = -1; i <= 2; i = i + 1) {
            let o = (vec2<f32>(f32(i), f32(j)) - 0.5) * st;
            s = s + textureSampleCompare(shadow_tex, shadow_samp, uv + o, z);
        }
    }
    return select(1.0, s / 16.0, inside);
}

fn ao_at(frag: vec4<f32>) -> f32 {
    if (G.flags.y < 0.5) { return 1.0; }
    let uv = frag.xy * G.screen.zw;
    return textureSampleLevel(ao_tex, lin_samp, uv, 0.0).r;
}

fn env(d: vec3<f32>, rough: f32) -> vec3<f32> {
    let sky = vec3<f32>(0.42, 0.47, 0.56);
    let hor = vec3<f32>(0.30, 0.32, 0.36);
    let gr = vec3<f32>(0.11, 0.115, 0.125);
    var c = mix(gr, hor, smoothstep(-0.45, 0.05, d.z));
    c = mix(c, sky, smoothstep(0.0, 0.9, d.z));
    let sharp = mix(90.0, 5.0, rough);
    c = c + vec3<f32>(1.0, 0.96, 0.9) * 1.8 * pow(max(dot(d, G.key_dir.xyz), 0.0), sharp);
    c = c + vec3<f32>(0.75, 0.85, 1.0) * 0.9 * pow(max(dot(d, G.fill_dir.xyz), 0.0), sharp);
    c = c + vec3<f32>(1.0) * 1.2 * pow(max(dot(d, G.rim_dir.xyz), 0.0), sharp);
    return c;
}

fn light_term(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, f0: vec3<f32>, rough: f32) -> vec4<f32> {
    // returns (spec rgb, NL)
    let h = normalize(v + l);
    let nl = max(dot(n, l), 0.0);
    let nv = max(dot(n, v), 1e-3);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let a = max(rough * rough, 0.002);
    let a2 = a * a;
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let D = a2 / (PI * dd * dd);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let G2 = (nl / (nl * (1.0 - k) + k)) * (nv / (nv * (1.0 - k) + k));
    let F = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let spec = D * G2 * F / max(4.0 * nl * nv, 1e-3);
    return vec4<f32>(spec * nl, nl);
}

fn hash1(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.5453);
}

fn vnoise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(mix(hash1(i), hash1(i + vec3<f32>(1.0, 0.0, 0.0)), u.x),
                mix(hash1(i + vec3<f32>(0.0, 1.0, 0.0)), hash1(i + vec3<f32>(1.0, 1.0, 0.0)), u.x), u.y);
    let b = mix(mix(hash1(i + vec3<f32>(0.0, 0.0, 1.0)), hash1(i + vec3<f32>(1.0, 0.0, 1.0)), u.x),
                mix(hash1(i + vec3<f32>(0.0, 1.0, 1.0)), hash1(i + vec3<f32>(1.0, 1.0, 1.0)), u.x), u.y);
    return mix(a, b, u.z);
}

@fragment
fn fs_mesh(in: MeshOut, @builtin(front_facing) ff: bool) -> @location(0) vec4<f32> {
    if (clipped(in.wpos)) { discard; }
    var n = normalize(in.n);
    if (!ff) { n = -n; }
    let v = select(normalize(G.cam_pos.xyz - in.wpos), G.view_dir.xyz, G.cam_pos.w > 0.5);
    let kind = P.params.w;
    var rough = P.params.x;
    let metal = P.params.y;
    var base = P.color.rgb;
    if (kind > 3.5) {
        // wood: rings around the X axis, wobbled by noise
        let s = 1.0 / max(P.size.w, 1e-4);
        let q = (in.opos - P.size.xyz) * s;
        let w = vnoise(q * vec3<f32>(1.5, 5.0, 5.0)) * 0.5 + vnoise(q * 17.0) * 0.12;
        let r = length(q.yz) * 7.0 + w * 2.0;
        let g = 0.5 + 0.5 * sin(r * 6.2832);
        let fine = vnoise(vec3<f32>(q.x * 2.0, q.y * 40.0, q.z * 40.0));
        base = base * (0.84 + 0.22 * g + 0.05 * fine);
    }
    let hl = P.misc.y;
    if (hl > 1.5) {
        base = mix(base, vec3<f32>(0.10, 0.36, 0.95), 0.30);
    } else if (hl > 0.5) {
        base = mix(base, vec3<f32>(1.0), 0.16);
    }
    let translucent = kind > 2.5 && kind < 3.5 || P.color.a < 0.98;
    let nv = max(dot(n, v), 1e-3);
    let albedo = base * (1.0 - metal);
    let f0 = mix(vec3<f32>(0.04 * P.params.z), base, metal);

    let sh = shadow_at(in.wpos, n);
    let ao = ao_at(in.pos);

    let kl = light_term(n, v, G.key_dir.xyz, f0, rough);
    let fl = light_term(n, v, G.fill_dir.xyz, f0, rough);
    let rl = light_term(n, v, G.rim_dir.xyz, f0, rough);
    let key_c = vec3<f32>(1.0, 0.96, 0.90) * 2.5 * sh;
    let fill_c = vec3<f32>(0.78, 0.86, 1.0) * 1.0;
    let rim_c = vec3<f32>(1.0, 1.0, 1.0) * 1.3;

    let hemi = mix(vec3<f32>(0.11, 0.105, 0.10), vec3<f32>(0.30, 0.33, 0.38), n.z * 0.5 + 0.5);
    var diff = albedo * (hemi * ao + (key_c * kl.w + fill_c * fl.w + rim_c * rl.w) / PI);
    let r = reflect(-v, n);
    let fenv = f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * pow(1.0 - nv, 5.0);
    // floor on the reflected environment so side faces of metal never go black
    let env_c = max(env(r, rough), hemi * 1.4);
    var spc = (key_c * kl.rgb + fill_c * fl.rgb + rim_c * rl.rgb) + env_c * fenv * ao * (0.55 + 0.45 * sh);
    if (hl > 1.5) {
        spc = spc + vec3<f32>(0.08, 0.22, 0.6) * pow(1.0 - nv, 3.0);
    }

    if (translucent) {
        var a0 = P.color.a;
        if (kind > 2.5 && kind < 3.5) { a0 = min(a0, 0.22); }
        let fres = pow(1.0 - nv, 3.0);
        let a = clamp(a0 + (1.0 - a0) * fres * 0.6 + dot(spc, vec3<f32>(0.33)) * 0.3, 0.0, 1.0);
        let rgb = diff * a0 + spc;
        return vec4<f32>(tone(rgb), a);
    }
    return vec4<f32>(tone(diff + spc), 1.0);
}

// ---------------------------------------------------------------- section cap
@fragment
fn fs_cap(in: MeshOut) -> @location(0) vec4<f32> {
    var n = normalize(in.n);
    let v = select(normalize(G.cam_pos.xyz - in.wpos), G.view_dir.xyz, G.cam_pos.w > 0.5);
    if (dot(n, v) < 0.0) { n = -n; }
    var base = P.color.rgb * 0.84;
    let hl = P.misc.y;
    if (hl > 1.5) {
        base = mix(base, vec3<f32>(0.10, 0.36, 0.95), 0.30);
    } else if (hl > 0.5) {
        base = mix(base, vec3<f32>(1.0), 0.16);
    }
    if (G.sec_flags.z > 0.5) {
        let period = G.misc.x * 4.5;
        let sgn = select(1.0, -1.0, P.misc.w > 0.5);
        let t = (in.pos.x + sgn * in.pos.y) / (period * 1.41421);
        let d = abs(fract(t) - 0.5);
        let fw = max(fwidth(t), 1e-4);
        let line = 1.0 - smoothstep(0.05 - fw, 0.05 + fw, d);
        base = base * (1.0 - 0.42 * line);
    }
    let sh = shadow_at(in.wpos, n);
    let ao = ao_at(in.pos);
    let kl = max(dot(n, G.key_dir.xyz), 0.0);
    let fl = max(dot(n, G.fill_dir.xyz), 0.0);
    let rl = max(dot(n, G.rim_dir.xyz), 0.0);
    let key_c = vec3<f32>(1.0, 0.96, 0.90) * 2.5 * sh;
    let fill_c = vec3<f32>(0.78, 0.86, 1.0) * 1.0;
    let rim_c = vec3<f32>(1.0, 1.0, 1.0) * 1.3;
    let hemi = mix(vec3<f32>(0.11, 0.105, 0.10), vec3<f32>(0.30, 0.33, 0.38), n.z * 0.5 + 0.5);
    let diff = base * (hemi * ao + (key_c * kl + fill_c * fl + rim_c * rl) / PI);
    return vec4<f32>(tone(diff), 1.0);
}

// ---------------------------------------------------------------- ground
fn grid_line(p: vec2<f32>, spacing: f32) -> f32 {
    let c = p / spacing;
    let fw = max(fwidth(c), vec2<f32>(1e-5));
    let d = abs(fract(c - 0.5) - 0.5) / fw;
    let line = 1.0 - min(min(d.x, d.y) * 1.6, 1.0);
    let m = max(fw.x, fw.y);
    return line * (1.0 - smoothstep(0.2, 0.45, m));
}

@fragment
fn fs_ground(in: MeshOut) -> @location(0) vec4<f32> {
    let p = in.wpos.xy;
    let lm = grid_line(p, G.ground.z);
    let lM = grid_line(p, G.ground.z * 10.0);
    let sh = shadow_at(in.wpos, in.n);
    let ao = ao_at(in.pos);
    let d = length(p - G.scene.xy) / G.scene.w;
    let fade = 1.0 - smoothstep(1.5, 4.2, d);
    let gfade = 1.0 - smoothstep(2.6, 4.8, d);
    let shade = clamp((1.0 - sh) * 0.50 + (1.0 - ao) * 0.65, 0.0, 0.85) * gfade;
    let line = clamp((lm * 0.22 + lM * 0.50) * G.ground.w * fade * 0.40, 0.0, 1.0);
    let light = G.shadow.w > 0.5;
    let line_col = select(vec3<f32>(0.22), vec3<f32>(0.10), light);
    if (G.flags.w > 0.5) {
        // transparent backdrop: only shadow and grid are drawn, premultiplied
        let a = 1.0 - (1.0 - shade) * (1.0 - line);
        let rgb = line_col * line * (1.0 - shade * 0.0);
        return vec4<f32>(rgb, a);
    }
    var gc = G.bg_bot.rgb * select(1.18, 0.97, light);
    gc = mix(gc, line_col, line);
    gc = gc * (1.0 - shade);
    return vec4<f32>(gc * gfade, gfade);
}

// ---------------------------------------------------------------- edges
struct EdgeOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) col: vec4<f32>,
    @location(1) wpos: vec3<f32>,
}

@vertex
fn vs_edge(@builtin(vertex_index) vi: u32, @location(0) a: vec3<f32>, @location(1) b: vec3<f32>) -> EdgeOut {
    var o: EdgeOut;
    let wa = P.model * vec4<f32>(a, 1.0);
    let wb = P.model * vec4<f32>(b, 1.0);
    var ca = G.view_proj * wa;
    var cb = G.view_proj * wb;
    if (ca.z < 0.0 && cb.z < 0.0) {
        o.pos = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        o.col = vec4<f32>(0.0);
        o.wpos = vec3<f32>(0.0);
        return o;
    }
    if (ca.z < 0.0) {
        ca = ca + (cb - ca) * (-ca.z / (cb.z - ca.z));
    } else if (cb.z < 0.0) {
        cb = cb + (ca - cb) * (-cb.z / (ca.z - cb.z));
    }
    let half_px = vec2<f32>(0.5 * G.screen.x, 0.5 * G.screen.y);
    let sa = ca.xy / ca.w * half_px;
    let sb = cb.xy / cb.w * half_px;
    var dir = sb - sa;
    let len = length(dir);
    dir = select(vec2<f32>(1.0, 0.0), dir / max(len, 1e-6), len > 1e-4);
    let nrm = vec2<f32>(-dir.y, dir.x);
    var ends = array<f32, 6>(0.0, 1.0, 1.0, 0.0, 1.0, 0.0);
    var sides = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let e = ends[vi];
    let s = sides[vi];
    let hl = P.misc.y;
    var width = G.misc.x;
    if (hl > 1.5) { width = width * 1.8; } else if (hl > 0.5) { width = width * 1.3; }
    if (P.misc.z > 0.5) { width = width * 1.7; }
    let hw = width * 0.5;
    var c = mix(ca, cb, e);
    let off_px = nrm * s * hw + dir * (e * 2.0 - 1.0) * hw;
    c = vec4<f32>(c.xy + off_px / half_px * c.w, c.z - G.misc.y * c.w, c.w);
    o.pos = c;
    var col = mix(vec3<f32>(0.015), P.color.rgb * 0.18, 0.5);
    if (G.shadow.w > 0.5) { col = col * 0.7; } else { col = col + vec3<f32>(0.01); }
    if (hl > 1.5) { col = vec3<f32>(0.05, 0.28, 0.95); } else if (hl > 0.5) { col = vec3<f32>(0.35, 0.55, 0.9); }
    o.col = vec4<f32>(col, 1.0);
    o.wpos = mix(wa.xyz, wb.xyz, e);
    return o;
}

@fragment
fn fs_edge(in: EdgeOut) -> @location(0) vec4<f32> {
    if (clipped_by(in.wpos, G.scene.w * 2e-4)) { discard; }
    return in.col;
}
