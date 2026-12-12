@group(1) @binding(0) var depth_tex: texture_depth_2d;
@group(1) @binding(1) var raw_ao: texture_2d<f32>;

fn view_pos(px_in: vec2<i32>) -> vec3<f32> {
    let dims = vec2<i32>(G.screen.xy);
    let px = clamp(px_in, vec2<i32>(0), dims - vec2<i32>(1));
    let d = textureLoad(depth_tex, px, 0);
    let uv = (vec2<f32>(px) + 0.5) * G.screen.zw;
    let v = G.inv_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return v.xyz / v.w;
}

@fragment
fn fs_ssao(@builtin(position) frag: vec4<f32>) -> @location(0) f32 {
    let px = vec2<i32>(frag.xy);
    let d0 = textureLoad(depth_tex, px, 0);
    if (d0 >= 1.0) { return 1.0; }
    let p = view_pos(px);
    let pr = view_pos(px + vec2<i32>(1, 0));
    let pl = view_pos(px + vec2<i32>(-1, 0));
    let pu = view_pos(px + vec2<i32>(0, -1));
    let pd = view_pos(px + vec2<i32>(0, 1));
    let dx = select(p - pl, pr - p, abs(pr.z - p.z) < abs(pl.z - p.z));
    let dy = select(p - pu, pd - p, abs(pd.z - p.z) < abs(pu.z - p.z));
    var n = normalize(cross(dx, dy));
    if (dot(n, p) > 0.0) { n = -n; }
    let helper = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.9);
    let t = normalize(cross(helper, n));
    let b = cross(n, t);
    let noise = fract(52.9829189 * fract(dot(frag.xy, vec2<f32>(0.06711056, 0.00583715))));
    let radius = G.misc.z;
    let bias = radius * 0.04;
    var occ = 0.0;
    for (var i = 0; i < 14; i = i + 1) {
        let u = (f32(i) + 0.5) / 14.0;
        let phi = f32(i) * 2.39996 + noise * 6.2832;
        let local = vec3<f32>(sqrt(u) * cos(phi), sqrt(u) * sin(phi), sqrt(1.0 - u));
        let sc = mix(0.2, 1.0, u * u);
        let s = p + (t * local.x + b * local.y + n * local.z) * radius * sc;
        let c = G.proj * vec4<f32>(s, 1.0);
        let ndc = c.xy / c.w;
        let suv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        let sp = vec2<i32>(suv * G.screen.xy);
        let sz = view_pos(sp).z;
        let rc = smoothstep(0.0, 1.0, radius / max(abs(p.z - sz), 1e-5));
        if (sz >= s.z + bias) { occ = occ + rc; }
    }
    let ao = 1.0 - occ / 14.0;
    return clamp(pow(ao, 1.6), 0.0, 1.0);
}

@fragment
fn fs_blur(@builtin(position) frag: vec4<f32>) -> @location(0) f32 {
    let px = vec2<i32>(frag.xy);
    let d0 = textureLoad(depth_tex, px, 0);
    let c0 = textureLoad(raw_ao, px, 0).r;
    if (d0 >= 1.0) { return 1.0; }
    let z0 = view_pos(px).z;
    let dims = vec2<i32>(G.screen.xy);
    var sum = 0.0;
    var wsum = 0.0;
    for (var j = -2; j <= 2; j = j + 1) {
        for (var i = -2; i <= 2; i = i + 1) {
            let q = clamp(px + vec2<i32>(i, j), vec2<i32>(0), dims - vec2<i32>(1));
            let z = view_pos(q).z;
            let w = select(0.0, 1.0, abs(z - z0) < G.misc.z * 0.6);
            sum = sum + textureLoad(raw_ao, q, 0).r * w;
            wsum = wsum + w;
        }
    }
    return select(c0, sum / wsum, wsum > 0.5);
}
