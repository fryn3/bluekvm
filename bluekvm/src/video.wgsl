// GPU conversion from captured YCbCr to native RGB, followed by scaling into the display viewport.

// A single triangle covers the viewport.
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// ---------- convert ----------

struct Convert {
    size: vec2<f32>,  // Source dimensions.
    gray: f32,        // One for grayscale video.
    _pad: f32,
}

@group(0) @binding(0) var y_tex: texture_2d<f32>;
@group(0) @binding(1) var cb_tex: texture_2d<f32>;
@group(0) @binding(2) var cr_tex: texture_2d<f32>;
@group(0) @binding(3) var chroma: sampler;
@group(0) @binding(4) var<uniform> c: Convert;

@fragment
fn fs_convert(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let luma = textureLoad(y_tex, vec2<i32>(pos.xy), 0).r * 255.0;
    var cb = 0.0;
    var cr = 0.0;
    if (c.gray < 0.5) {
        // Sample chroma at cell centers so bilinear reconstruction agrees with the CPU reference.
        let uv = pos.xy / c.size;
        cb = textureSampleLevel(cb_tex, chroma, uv, 0.0).r * 255.0 - 128.0;
        cr = textureSampleLevel(cr_tex, chroma, uv, 0.0).r * 255.0 - 128.0;
    }
    // Full-range JFIF samples and BT.601 conversion coefficients.
    let rgb = vec3<f32>(
        luma + 1.402 * cr,
        luma - 0.344136 * cb - 0.714136 * cr,
        luma + 1.772 * cb,
    );
    return vec4<f32>(clamp(rgb / 255.0, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// ---------- scale ----------

struct Scale {
    src: vec2<f32>,     // Source dimensions.
    dst: vec2<f32>,     // Destination image size.
    origin: vec2<f32>,  // Image origin in window pixels.
    mode: u32,          // Modes are native, area reduction, bicubic enlargement and bilinear enlargement.
    light: f32,         // Brightness multiplier for dimming paused video.
}

@group(0) @binding(0) var rgb: texture_2d<f32>;
@group(0) @binding(1) var<uniform> s: Scale;
@group(0) @binding(2) var linear: sampler;

fn texel(x: i32, y: i32) -> vec3<f32> {
    let last = vec2<i32>(s.src) - vec2<i32>(1);
    return textureLoad(rgb, clamp(vec2<i32>(x, y), vec2<i32>(0), last), 0).rgb;
}

// Weight every source pixel by its overlap with the destination footprint.
fn area(o: vec2<f32>) -> vec3<f32> {
    let k = s.src / s.dst;
    let a = o * k;
    let b = a + k;
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var y = i32(floor(a.y)); f32(y) < b.y; y++) {
        let wy = min(f32(y + 1), b.y) - max(f32(y), a.y);
        for (var x = i32(floor(a.x)); f32(x) < b.x; x++) {
            let w = (min(f32(x + 1), b.x) - max(f32(x), a.x)) * wy;
            sum += texel(x, y) * w;
            weight += w;
        }
    }
    return sum / weight;
}

// Keys cubic kernel with OpenCV's coefficient of −0.75.
fn cubic(t: f32) -> vec4<f32> {
    let A = -0.75;
    let x0 = t + 1.0;
    let w0 = ((A * x0 - 5.0 * A) * x0 + 8.0 * A) * x0 - 4.0 * A;
    let w1 = ((A + 2.0) * t - (A + 3.0)) * t * t + 1.0;
    let u = 1.0 - t;
    let w2 = ((A + 2.0) * u - (A + 3.0)) * u * u + 1.0;
    return vec4<f32>(w0, w1, w2, 1.0 - w0 - w1 - w2);
}

// Combine neighboring samples to evaluate a 4 × 4 bicubic filter with nine bilinear lookups.
fn bicubic(o: vec2<f32>) -> vec3<f32> {
    let p = (o + 0.5) * (s.src / s.dst) - 0.5;
    let i = floor(p);
    let f = p - i;
    let wx = cubic(f.x);
    let wy = cubic(f.y);
    let mx = wx.y + wx.z;
    let my = wy.y + wy.z;
    // Offset indices by half a pixel to address sample centers.
    let x = (vec3<f32>(i.x - 1.0, i.x + wx.z / mx, i.x + 2.0) + 0.5) / s.src.x;
    let y = (vec3<f32>(i.y - 1.0, i.y + wy.z / my, i.y + 2.0) + 0.5) / s.src.y;
    let kx = vec3<f32>(wx.x, mx, wx.w);
    let ky = vec3<f32>(wy.x, my, wy.w);
    var sum = vec3<f32>(0.0);
    for (var b = 0; b < 3; b++) {
        var row = vec3<f32>(0.0);
        for (var a = 0; a < 3; a++) {
            row += textureSampleLevel(rgb, linear, vec2<f32>(x[a], y[b]), 0.0).rgb * kx[a];
        }
        sum += row * ky[b];
    }
    return sum;
}

@fragment
fn fs_scale(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let o = floor(pos.xy - s.origin);  // Destination image pixel.
    var color: vec3<f32>;
    if (s.mode == 0u) {
        color = texel(i32(o.x), i32(o.y));
    } else if (s.mode == 1u) {
        color = area(o);
    } else if (s.mode == 2u) {
        color = bicubic(o);
    } else {
        // Use the hardware linear sampler for economical scaling.
        color = textureSampleLevel(rgb, linear, (o + 0.5) / s.dst, 0.0).rgb;
    }
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)) * s.light, 1.0);
}
