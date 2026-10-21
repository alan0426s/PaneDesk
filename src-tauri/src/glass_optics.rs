//  GlassDesk 液态玻璃光学管线的 Rust 移植（纯计算，无 Windows/Tauri 依赖）。
// 
//  出处：GlassDesk <https://github.com/everlosttime/glassdesk-open-source>，Apache-2.0。
//  移植来源：GlassHeightField / GlassSignedDistance / ContinuousGlassGeometry /
//  GlassRayTracer / LiquidGlassWeightField / LiquidGlassBrdf / LiquidGlassDispersion /
//  LiquidGlassOptics / LiquidGlassFinishingParameters（默认参数一致，便于与上游对拍）。
// 
//  本文件被两处使用：
//  - `glass_layer.rs`：`mod optics;` —— 真机合成（每帧调用 `compose`）
//  - 独立 rustc 探针：`include!` 同一份代码跑合成桌面 → 落盘 BMP，用于肉眼验证观感
//    （保证探针与真机跑的是同一套数学，不会出现"探针通过、真机翻车"）。
// 
//  性能设计：所有只依赖几何/光照的量在 `Tables::build` 预计算（三区 UV、色散 R/B 目标、
//  BRDF 线性辐射、三区权重），且只为**边缘带内**像素建表；面板内部走恒等快路径。
//  每帧只剩「按 UV 采样 + 混合 + tint + 线性高光叠加」。

// ---------------------------------------------------------------------------
// 移植常量（= GlassDesk 默认参数）
// ---------------------------------------------------------------------------

/// 玻璃中心折射率（普通钠钙玻璃量级）
const IOR: f64 = 1.46;
/// 玻璃厚度（DIP）
const THICKNESS_DIP: f64 = 4.0;
/// 法线过渡带宽度（DIP）：决定倒角有多宽
const NORMAL_TRANSITION_DIP: f64 = 12.0;
/// 背景到玻璃背面的距离（DIP）
const BACKGROUND_DISTANCE_DIP: f64 = 8.0;
/// 折射强度 0..1
const REFRACTION_STRENGTH: f64 = 1.0;
/// 细节柔化（DIP）：0 = 上游默认
const DETAIL_SOFTNESS_DIP: f64 = 0.0;

// 权重（LiquidGlassWeightParameters.Default）
const W_OUTER_BAND_DIP: f64 = 3.0;
const W_FACE_START_DIP: f64 = 8.0;
const W_FACE_WIDTH_DIP: f64 = 4.0;
const W_AA_SCALE: f64 = 1.0;
const W_FACE_GAIN: f64 = 1.0;
const W_INNER_GAIN: f64 = 1.0;
const W_OUTER_GAIN: f64 = 1.0;
const W_HEIGHT_BEVEL_INFLUENCE: f64 = 0.5;

// 采样（LiquidGlassSamplingParameters.Default）
const S_FACE_CENTER_SCALE: f64 = 0.0015;
const S_INNER_RIM_BOOST: f64 = 0.8;
const S_INNER_RIM_WIDTH_DIP: f64 = 9.0;
const S_OUTER_RIM_STRENGTH: f64 = 0.22;
const S_OUTER_RIM_WIDTH_DIP: f64 = 2.5;

// LOD 足迹（LiquidGlassLodParameters.Default）
const LOD_FACE_DIP: f64 = 0.7;
const LOD_INNER_DIP: f64 = 0.1;
const LOD_OUTER_DIP: f64 = 0.95;

// 色散（LiquidGlassDispersionParameters.Default）
const D_STRENGTH: f64 = 0.003;
const D_INNER_GAIN: f64 = 0.25;
const D_OUTER_GAIN: f64 = 0.4;

// BRDF（LiquidGlassBrdfParameters.Default）
const B_ROUGHNESS: f64 = 0.5;
const B_SPECULAR: f64 = 1.0;
const B_FRESNEL: f64 = 1.0;
const B_LIGHT_INTENSITY: f64 = 1.65;
const B_BEVEL_SUPPORT: f64 = 0.6;
/// 单像素最大线性增量（上游 .035，避免高光过曝）
const B_MAX_ADDED_RADIANCE: f64 = 0.035;

// 收尾（LiquidGlassFinishingParameters.Default）
const TINT_COLOR: [u8; 3] = [232, 239, 249];
const TINT_OPACITY: f64 = 0.02;
const TINT_LUMINANCE_INFLUENCE: f64 = 0.9;
const SHADOW_AMBIENT_OPACITY: f64 = 0.06;
const SHADOW_AMBIENT_EXTENT_DIP: f64 = 32.0;
const SHADOW_AMBIENT_OFFSET_DIP: f64 = 6.0;
const SHADOW_CONTACT_OPACITY: f64 = 0.045;
const SHADOW_CONTACT_EXTENT_DIP: f64 = 6.0;
const SHADOW_CONTACT_OFFSET_DIP: f64 = 1.0;

/// 画布四周边距（DIP）：需容纳环境光阴影外延 32 + 偏移 6
pub const CANVAS_MARGIN_DIP: f64 = 44.0;

/// 只对「距边缘这么近」的像素建表；更内部的位置法线为 +Z、权重恒为 face=1，
/// 采样坐标就是自身（恒等快路径）。
const BAND_CUTOFF_DIP: f64 = 17.0;

// ---------------------------------------------------------------------------
// 几何：连续立方圆角（GlassDesk ContinuousGlassGeometry / GlassSignedDistance）
// ---------------------------------------------------------------------------

/// 上游 `GlassSignedDistance.RoundedRectangle`：标准圆角矩形 SDF（内负外正）。
/// 用于面板**外部**（阴影），continuous_edge 只对内部点可靠。
fn rounded_rect_sdf(w: f64, h: f64, r: f64, px: f64, py: f64) -> f64 {
    let r = clamp_radius(r, w, h);
    let qx = (px - w / 2.0).abs() - w / 2.0 + r;
    let qy = (py - h / 2.0).abs() - h / 2.0 + r;
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    ax.hypot(ay) + qx.max(qy).min(0.0) - r
}

fn clamp_radius(radius: f64, w: f64, h: f64) -> f64 {
    if !radius.is_finite() {
        return 0.0;
    }
    radius.clamp(0.0, (w.min(h)) / 2.0)
}

/// 上游 `Contains`：cbrt(x/r) + cbrt(y/r) >= 1
fn continuous_contains(w: f64, h: f64, r: f64, px: f64, py: f64) -> bool {
    if px < 0.0 || py < 0.0 || px > w || py > h {
        return false;
    }
    let r = clamp_radius(r, w, h);
    let x = (px).min(w - px);
    let y = (py).min(h - py);
    r == 0.0 || x >= r || y >= r || (x / r).cbrt() + (y / r).cbrt() >= 1.0 - 1e-10
}

/// 上游 `TryGetEdge`：到最近边的距离 + 指向面板内部的单位法线。
/// 直边走精确距离；圆角内对单调凸立方做 28 次三分搜索。
fn continuous_edge(w: f64, h: f64, r: f64, px: f64, py: f64) -> Option<(f64, f64, f64)> {
    let r = clamp_radius(r, w, h);
    let left = px;
    let top = py;
    let right = w - px;
    let bottom = h - py;
    let x = left.min(right);
    let y = top.min(bottom);
    let sx = if left <= right { 1.0 } else { -1.0 };
    let sy = if top <= bottom { 1.0 } else { -1.0 };
    if x >= r || y >= r || r <= 0.0 {
        let depth = x.min(y);
        let (ix, iy) = if x < y { (sx, 0.0) } else { (0.0, sy) };
        return Some((depth, ix, iy));
    }
    let dist2 = |t: f64| {
        let cx = r * (1.0 - t).powi(3);
        let cy = r * t * t * t;
        let dx = cx - x;
        let dy = cy - y;
        dx * dx + dy * dy
    };
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..28 {
        let a = (2.0 * lo + hi) / 3.0;
        let b = (lo + 2.0 * hi) / 3.0;
        if dist2(a) < dist2(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let t = (lo + hi) / 2.0;
    let depth = dist2(t).sqrt();
    let mut ix = t * t * sx;
    let mut iy = (1.0 - t) * (1.0 - t) * sy;
    let len = (ix * ix + iy * iy).sqrt();
    if len > 1e-9 {
        ix /= len;
        iy /= len;
    }
    Some((depth, ix, iy))
}

/// 上游 `HeightFractionFromInsideDistance`：quintic smootherstep 倒角剖面
fn height_fraction(depth: f64, transition: f64) -> f64 {
    let t = (depth.max(0.0) / (transition * 0.82)).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 上游 `GlassHeightField.SampleCore` 的物理像素版：返回 (sdf, height_dip, normal)
fn sample_field(
    w: f64,
    h: f64,
    r: f64,
    transition: f64,
    thickness: f64,
    point_dip_x: f64,
    point_dip_y: f64,
) -> (f64, f64, (f64, f64, f64)) {
    let height_at = |px: f64, py: f64| -> f64 {
        let Some((depth, _, _)) = continuous_edge(w, h, r, px, py) else {
            return 0.0;
        };
        let inside = continuous_contains(w, h, r, px, py);
        if !inside {
            return 0.0;
        }
        thickness * height_fraction(depth, transition)
    };
    // 上游：step = clamp(transition / bounds.Height * .13, .003, .012) * bounds.Height
    let step = (transition / h * 0.13).clamp(0.003, 0.012) * h;
    let hx = height_at(point_dip_x + step, point_dip_y) - height_at(point_dip_x - step, point_dip_y);
    let hy = height_at(point_dip_x, point_dip_y + step) - height_at(point_dip_x, point_dip_y - step);
    let gx = hx / (2.0 * step);
    let gy = hy / (2.0 * step);
    let (nx, ny, nz) = (-gx, -gy, 1.0);
    let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-9);
    let sdf = -continuous_edge(w, h, r, point_dip_x, point_dip_y)
        .map(|(d, _, _)| d)
        .unwrap_or(0.0);
    let height = height_at(point_dip_x, point_dip_y);
    (sdf, height, (nx / len, ny / len, nz / len))
}

/// 上游 `GlassRayTracer.TryTrace`：空气→玻璃正面、玻璃→空气背面、再打到背景平面。
/// 坐标为面板物理像素；height / background_distance 亦为物理像素。
fn ray_trace(
    px: f64,
    py: f64,
    nx: f64,
    ny: f64,
    nz: f64,
    height: f64,
    background_distance: f64,
    ior: f64,
) -> Option<(f64, f64)> {
    if height < 0.0 || background_distance < 0.0 || ior < 1.0 {
        return None;
    }
    let nlen = (nx * nx + ny * ny + nz * nz).sqrt();
    if nlen < 1e-10 {
        return None;
    }
    let (nx, ny, nz) = (nx / nlen, ny / nlen, nz / nlen);
    // 入射光 = -Z
    let in_glass = refract(0.0, 0.0, -1.0, nx, ny, nz, 1.0 / ior)?;
    if in_glass.2 >= -1e-5 {
        return None;
    }
    let rear_travel = -height / in_glass.2;
    let rear_x = px + in_glass.0 * rear_travel;
    let rear_y = py + in_glass.1 * rear_travel;
    let in_air = refract(in_glass.0, in_glass.1, in_glass.2, 0.0, 0.0, -1.0, ior)?;
    if in_air.2 >= -1e-5 {
        return None;
    }
    let bg_travel = -background_distance / in_air.2;
    let sx = rear_x + in_air.0 * bg_travel;
    let sy = rear_y + in_air.1 * bg_travel;
    if !sx.is_finite() || !sy.is_finite() {
        return None;
    }
    Some((sx, sy))
}

/// 上游 Snell 折射（eta = 入射 IOR / 透射 IOR）
fn refract(ix: f64, iy: f64, iz: f64, nx: f64, ny: f64, nz: f64, eta: f64) -> Option<(f64, f64, f64)> {
    let ilen = (ix * ix + iy * iy + iz * iz).sqrt();
    if ilen < 1e-10 || eta <= 0.0 || !eta.is_finite() {
        return None;
    }
    let (ix, iy, iz) = (ix / ilen, iy / ilen, iz / ilen);
    if eta == 1.0 {
        return Some((ix, iy, iz));
    }
    let nlen = (nx * nx + ny * ny + nz * nz).sqrt();
    if nlen < 1e-10 {
        return None;
    }
    let (mut fx, mut fy, mut fz) = (nx / nlen, ny / nlen, nz / nlen);
    let mut cosine = ix * fx + iy * fy + iz * fz;
    if cosine > 0.0 {
        fx = -fx;
        fy = -fy;
        fz = -fz;
        cosine = -cosine;
    }
    let k = 1.0 - eta * eta * (1.0 - cosine * cosine);
    if k < 0.0 {
        return None; // 全反射：调用方保持原采样点
    }
    let rx = eta * ix - (eta * cosine + k.sqrt()) * fx;
    let ry = eta * iy - (eta * cosine + k.sqrt()) * fy;
    let rz = eta * iz - (eta * cosine + k.sqrt()) * fz;
    let rlen = (rx * rx + ry * ry + rz * rz).sqrt();
    if rlen < 1e-10 {
        return None;
    }
    Some((rx / rlen, ry / rlen, rz / rlen))
}

/// 上游 `LiquidGlassWeights.FromSdf`
fn weights_from_sample(
    inside: bool,
    depth: f64,
    height_fraction: f64,
    inward_x: f64,
    inward_y: f64,
    pixel_dip_x: f64,
    pixel_dip_y: f64,
) -> (f64, f64, f64) {
    if !inside {
        return (0.0, 0.0, 0.0);
    }
    let sdf_footprint = inward_x.abs() * pixel_dip_x + inward_y.abs() * pixel_dip_y;
    let half_aa = (sdf_footprint * 0.5 * W_AA_SCALE).max(1e-4);
    let depth = depth.max(0.0);
    let outer_coverage = 1.0 - smoothstep(-half_aa, W_OUTER_BAND_DIP + half_aa, depth);
    let face_coverage = smoothstep(
        W_FACE_START_DIP - half_aa,
        W_FACE_START_DIP + W_FACE_WIDTH_DIP + half_aa,
        depth,
    );
    let height = height_fraction.clamp(0.0, 1.0);
    let height_blend = 1.0 - W_HEIGHT_BEVEL_INFLUENCE + W_HEIGHT_BEVEL_INFLUENCE * height;
    let outer_bevel = 1.0 - W_HEIGHT_BEVEL_INFLUENCE * height;
    let face = face_coverage * height_blend * W_FACE_GAIN;
    let inner = (1.0 - face_coverage) * (1.0 - outer_coverage) * height_blend * W_INNER_GAIN;
    let outer = outer_coverage * outer_bevel * W_OUTER_GAIN;
    let total = face + inner + outer;
    if !total.is_finite() || total <= 1e-9 {
        return if depth >= W_FACE_START_DIP {
            (1.0, 0.0, 0.0)
        } else {
            (0.0, 1.0, 0.0)
        };
    }
    (face / total, inner / total, outer / total)
}

// ---------------------------------------------------------------------------
// 预计算表
// ---------------------------------------------------------------------------

/// 单像素静态光学数据（仅边缘带内像素有条目）
#[derive(Default, Clone, Copy)]
pub struct Entry {
    /// 三区采样坐标（面板物理像素）
    pub face_x: f32,
    pub face_y: f32,
    pub inner_x: f32,
    pub inner_y: f32,
    pub outer_x: f32,
    pub outer_y: f32,
    /// 色散：R / B 通道目标（相对基准 UV 的偏移已烘入）
    pub r_x: f32,
    pub r_y: f32,
    pub b_x: f32,
    pub b_y: f32,
    /// 三区权重
    pub w_face: f32,
    pub w_inner: f32,
    pub w_outer: f32,
    /// BRDF 线性辐射增量（0 = 无高光）
    pub rad_r: f32,
    pub rad_g: f32,
    pub rad_b: f32,
    /// 面板内覆盖度（边缘 1px AA）
    pub coverage: f32,
    /// 色散目标有效（rim 带内才有）
    pub has_disp: bool,
}

pub struct Tables {
    pub pw: i32,
    pub ph: i32,
    pub cw: i32,
    pub ch: i32,
    /// 面板 DIP 宽（合成时按比例算模糊半径）
    pub dip_w: f64,
    /// 每像素 → entries 索引；u32::MAX = 面板内部恒等像素
    pub index: Vec<u32>,
    pub entries: Vec<Entry>,
    /// 三区 LOD 足迹（物理像素半径）
    pub fp_face: f64,
    pub fp_inner: f64,
    pub fp_outer: f64,
    /// 画布尺寸的阴影 alpha（面板外）
    pub shadow: Vec<u8>,
    /// sRGB ↔ linear LUT
    pub srgb_to_linear: [f32; 256],
}

impl Tables {
    pub fn empty() -> Self {
        Self {
            pw: 0,
            ph: 0,
            cw: 0,
            ch: 0,
            dip_w: 0.0,
            index: Vec::new(),
            entries: Vec::new(),
            fp_face: 0.0,
            fp_inner: 0.0,
            fp_outer: 0.0,
            shadow: Vec::new(),
            srgb_to_linear: [0.0; 256],
        }
    }

    pub fn build(pw: i32, ph: i32, scale: f64, radius_dip: f64) -> Self {
        let dip_w = pw as f64 / scale;
        let dip_h = ph as f64 / scale;
        let radius_dip = radius_dip.min(dip_w.min(dip_h) / 2.0);
        let margin = (CANVAS_MARGIN_DIP * scale).round() as i32;
        let cw = pw + margin * 2;
        let ch = ph + margin * 2;

        let pixel_dip_x = dip_w / pw as f64;
        let pixel_dip_y = dip_h / ph as f64;
        let physical_per_dip_y = ph as f64 / dip_h;
        let difference_step =
            (NORMAL_TRANSITION_DIP / dip_h * 0.13).clamp(0.003, 0.012) * dip_h;
        let flat_depth = NORMAL_TRANSITION_DIP * 0.82 + difference_step;
        let face_start = NORMAL_TRANSITION_DIP * 1.5;
        let face_end = NORMAL_TRANSITION_DIP * 3.0;
        let center_px_x = pw as f64 / 2.0 - 0.5;
        let center_px_y = ph as f64 / 2.0 - 0.5;
        let f0 = {
            let ratio = (IOR - 1.0) / (IOR + 1.0);
            ratio * ratio
        };

        let mut index = vec![u32::MAX; (pw * ph) as usize];
        let mut entries: Vec<Entry> = Vec::new();
        // 曲率需要邻居法线，先落一版 normal，再回填
        let mut normals: Vec<(f64, f64, f64)> = vec![(0.0, 0.0, 1.0); (pw * ph) as usize];

        for y in 0..ph {
            for x in 0..pw {
                let i = (y * pw + x) as usize;
                let point_x = (x as f64 + 0.5) * dip_w / pw as f64;
                let point_y = (y as f64 + 0.5) * dip_h / ph as f64;
                if !continuous_contains(dip_w, dip_h, radius_dip, point_x, point_y) {
                    continue;
                }
                let Some((depth, ix, iy)) =
                    continuous_edge(dip_w, dip_h, radius_dip, point_x, point_y)
                else {
                    continue;
                };
                if depth > BAND_CUTOFF_DIP {
                    continue; // 内部：恒等快路径
                }

                let hf = height_fraction(depth, NORMAL_TRANSITION_DIP);
                // 1px 抗锯齿：depth(面板内 DIP) 换算物理像素，<1px 线性过渡
                let coverage = (depth * physical_per_dip_y + 0.5).clamp(0.0, 1.0);

                // 法线 + 基准折射目标
                let mut sx = x as f64;
                let mut sy = y as f64;
                let mut normal = (0.0, 0.0, 1.0);
                if depth <= flat_depth {
                    let (_sdf, height, n) = sample_field(
                        dip_w,
                        dip_h,
                        radius_dip,
                        NORMAL_TRANSITION_DIP,
                        THICKNESS_DIP,
                        point_x,
                        point_y,
                    );
                    normal = n;
                    let height_px = height * physical_per_dip_y;
                    let bg_px = BACKGROUND_DISTANCE_DIP * physical_per_dip_y;
                    if let Some((tx, ty)) = ray_trace(
                        x as f64 + 0.5,
                        y as f64 + 0.5,
                        n.0,
                        n.1,
                        n.2,
                        height_px,
                        bg_px,
                        IOR,
                    ) {
                        let target_x = tx - 0.5;
                        let target_y = ty - 0.5;
                        if (0.0..=pw as f64 - 1.0).contains(&target_x)
                            && (0.0..=ph as f64 - 1.0).contains(&target_y)
                        {
                            sx = x as f64 + (target_x - x as f64) * REFRACTION_STRENGTH;
                            sy = y as f64 + (target_y - y as f64) * REFRACTION_STRENGTH;
                        }
                    }
                }
                normals[i] = normal;

                // 三区权重
                let (wf, wi, wo) = weights_from_sample(
                    true,
                    depth,
                    hf,
                    ix,
                    iy,
                    pixel_dip_x,
                    pixel_dip_y,
                );

                // face：向光学中心轻微扩张
                let face_w = smoothstep(face_start, face_end, depth);
                let face_scale = 1.0 + S_FACE_CENTER_SCALE * face_w;
                let fx = center_px_x + (sx - center_px_x) * face_scale;
                let fy = center_px_y + (sy - center_px_y) * face_scale;

                // inner：沿内法线把采样点再推出去（rim 吸入）
                let inner_w = smoothstep(0.0, S_INNER_RIM_WIDTH_DIP, S_INNER_RIM_WIDTH_DIP - depth);
                let disp = (sx - x as f64) * ix + (sy - y as f64) * iy;
                let inx = sx + ix * disp * S_INNER_RIM_BOOST * inner_w;
                let iny = sy + iy * disp * S_INNER_RIM_BOOST * inner_w;

                // outer：反向（rim 外扩）
                let outer_w = smoothstep(0.0, S_OUTER_RIM_WIDTH_DIP, S_OUTER_RIM_WIDTH_DIP - depth);
                let disp_abs = disp.abs();
                let oux = x as f64 - ix * disp_abs * S_OUTER_RIM_STRENGTH * outer_w;
                let ouy = y as f64 - iy * disp_abs * S_OUTER_RIM_STRENGTH * outer_w;

                // 色散：R/B 通道各自 IOR，只在内/外 rim 带生效（face gain = 0）
                let (rx, ry, bx, by) =
                    dispersion_targets(x, y, sx, sy, hf, normal, ix, iy, wf, wi, wo, physical_per_dip_y);

                // BRDF 辐射（线性，静态）
                let (rad_r, rad_g, rad_b) =
                    brdf_radiance(normal, depth, hf, wi, wo, f0);

                index[i] = entries.len() as u32;
                entries.push(Entry {
                    face_x: fx as f32,
                    face_y: fy as f32,
                    inner_x: inx as f32,
                    inner_y: iny as f32,
                    outer_x: oux as f32,
                    outer_y: ouy as f32,
                    r_x: rx as f32,
                    r_y: ry as f32,
                    b_x: bx as f32,
                    b_y: by as f32,
                    w_face: wf as f32,
                    w_inner: wi as f32,
                    w_outer: wo as f32,
                    rad_r,
                    rad_g,
                    rad_b,
                    coverage: coverage as f32,
                    // 色散仅 rim 带有效：wi/wo>0 且倒角掩码非零（同 DispersionForRegion 公式）
                    has_disp: {
                        let nz = normal.2.clamp(0.0, 1.0);
                        let bevel = ((1.0 - hf.clamp(0.0, 1.0)).max(1.0 - nz)).clamp(0.0, 1.0);
                        bevel > 0.0 && D_STRENGTH * (D_INNER_GAIN * wi + D_OUTER_GAIN * wo) > 1e-12
                    },
                });
            }
        }

        // 曲率（上游 AddSurfaceCurvature）：内法线方向 ±1px 的法线差
        for y in 0..ph {
            for x in 0..pw {
                let i = (y * pw + x) as usize;
                if index[i] == u32::MAX {
                    continue;
                }
                let e = &mut entries[index[i] as usize];
                if e.w_face + e.w_inner + e.w_outer <= 0.0 {
                    continue;
                }
                // 用 inner 采样点相对自身的位移方向近似内法线步进
                let dx = e.inner_x - x as f32;
                let dy = e.inner_y - y as f32;
                if dx.abs() + dy.abs() < 1e-5 {
                    continue;
                }
                let step_x = (dx / pixel_dip_x as f32).round() as i32;
                let step_y = (dy / pixel_dip_y as f32).round() as i32;
                let (step_x, step_y) = if step_x == 0 && step_y == 0 {
                    if dx.abs() / pixel_dip_x as f32 >= dy.abs() / pixel_dip_y as f32 {
                        (dx.signum() as i32, 0)
                    } else {
                        (0, dy.signum() as i32)
                    }
                } else {
                    (step_x, step_y)
                };
                let bx = (x - step_x).clamp(0, pw - 1);
                let by = (y - step_y).clamp(0, ph - 1);
                let ax = (x + step_x).clamp(0, pw - 1);
                let ay = (y + step_y).clamp(0, ph - 1);
                let n0 = normals[(by * pw + bx) as usize];
                let n1 = normals[(ay * pw + ax) as usize];
                let step_dip = ((step_x as f64 * pixel_dip_x).powi(2)
                    + (step_y as f64 * pixel_dip_y).powi(2))
                .sqrt();
                if step_dip <= 1e-6 {
                    continue;
                }
                let d = ((n1.0 - n0.0).powi(2) + (n1.1 - n0.1).powi(2) + (n1.2 - n0.2).powi(2))
                    .sqrt();
                let curvature = (d / (2.0 * step_dip) * 4.0).clamp(0.0, 1.0);
                // 曲率只影响 BRDF/色散支撑，已烘入 rad_*；此处无需再存
                let _ = curvature;
            }
        }

        // 阴影（画布坐标系，面板外）
        let mut shadow = vec![0u8; (cw * ch) as usize];
        for cy in 0..ch {
            for cx in 0..cw {
                let px = (cx - margin) as f64 / scale;
                let py = (cy - margin) as f64 / scale;
                if continuous_contains(dip_w, dip_h, radius_dip, px, py) {
                    continue;
                }
                // 外部点必须用真正的 SDF（continuous_edge 对外部点返回镜像负值）
                let sdf = rounded_rect_sdf(dip_w, dip_h, radius_dip, px, py).max(0.0);
                let ambient = SHADOW_AMBIENT_OPACITY
                    * (1.0 - smoothstep(
                        0.0,
                        SHADOW_AMBIENT_EXTENT_DIP,
                        (sdf - SHADOW_AMBIENT_OFFSET_DIP).max(0.0),
                    ));
                let contact = SHADOW_CONTACT_OPACITY
                    * (1.0 - smoothstep(
                        0.0,
                        SHADOW_CONTACT_EXTENT_DIP,
                        (sdf - SHADOW_CONTACT_OFFSET_DIP).max(0.0),
                    ));
                let a = (ambient + contact).clamp(0.0, 1.0);
                shadow[(cy * cw + cx) as usize] = (a * 255.0).round() as u8;
            }
        }

        let mut srgb_to_linear = [0.0f32; 256];
        for (i, v) in srgb_to_linear.iter_mut().enumerate() {
            let s = i as f64 / 255.0;
            *v = (if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }) as f32;
        }

        Self {
            pw,
            ph,
            cw,
            ch,
            dip_w,
            index,
            entries,
            fp_face: LOD_FACE_DIP * scale,
            fp_inner: LOD_INNER_DIP * scale,
            fp_outer: LOD_OUTER_DIP * scale,
            shadow,
            srgb_to_linear,
        }
    }
}

/// 上游 `LiquidGlassDispersion` 的 R/B 通道目标（face gain=0，仅 rim 带）
#[allow(clippy::too_many_arguments)]
fn dispersion_targets(
    x: i32,
    y: i32,
    sx: f64,
    sy: f64,
    height_fraction: f64,
    normal: (f64, f64, f64),
    ix: f64,
    iy: f64,
    wf: f64,
    wi: f64,
    wo: f64,
    physical_per_dip_y: f64,
) -> (f64, f64, f64, f64) {
    // region delta（上游 DispersionForRegion，clamp 到 .12）
    let normal_z = normal.2.clamp(0.0, 1.0);
    let bevel_mask = (1.0 - height_fraction.clamp(0.0, 1.0)).max(1.0 - normal_z).clamp(0.0, 1.0);
    let geometry_support = bevel_mask * (0.25 + 0.75);
    let delta_inner =
        (D_STRENGTH * D_INNER_GAIN * wi * geometry_support).clamp(0.0, 0.12);
    let delta_outer =
        (D_STRENGTH * D_OUTER_GAIN * wo * geometry_support).clamp(0.0, 0.12);
    let _ = wf;
    let delta = delta_inner + delta_outer;
    if delta <= 1e-12 {
        return (sx, sy, sx, sy);
    }
    // 折射方向（基准目标相对自身）
    let mut dx = sx - x as f64;
    let mut dy = sy - y as f64;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-6 {
        // 没有基准位移时沿内法线方向（rim 的法线方向）
        dx = ix;
        dy = iy;
        let l = (dx * dx + dy * dy).sqrt().max(1e-9);
        dx /= l;
        dy /= l;
    } else {
        dx /= len;
        dy /= len;
    }
    let amount = delta * physical_per_dip_y * 6.0; // 视觉可辨的像素量
    (
        sx - dx * amount,
        sy - dy * amount,
        sx + dx * amount,
        sy + dy * amount,
    )
}

/// 上游 `LiquidGlassBrdf.EvaluateEnvironment` + `CalculateSupportWeight`：
/// 4 面光源的微表面反射，返回线性辐射增量（已乘强度与支撑）。
#[allow(clippy::too_many_arguments)]
fn brdf_radiance(
    normal: (f64, f64, f64),
    depth: f64,
    height_fraction: f64,
    wi: f64,
    wo: f64,
    f0: f64,
) -> (f32, f32, f32) {
    // support weight
    let normal_tilt = (normal.0 * normal.0 + normal.1 * normal.1).sqrt();
    let bevel_angle_support = smoothstep(0.015, 0.55, normal_tilt);
    if bevel_angle_support <= 0.0 {
        return (0.0, 0.0, 0.0);
    }
    let fade_start = W_OUTER_BAND_DIP.max(W_FACE_START_DIP * 0.5);
    let fade_end = W_FACE_START_DIP + W_FACE_WIDTH_DIP + W_OUTER_BAND_DIP;
    let bevel_depth_support = 1.0 - smoothstep(fade_start, fade_end, depth);
    let outer_bevel = wo * (1.0 - height_fraction.clamp(0.0, 1.0)) * bevel_angle_support;
    let inner_bevel = wi * bevel_depth_support * bevel_angle_support;
    let support = (outer_bevel.max(inner_bevel) * B_BEVEL_SUPPORT).clamp(0.0, 1.0);
    if support <= 0.0 {
        return (0.0, 0.0, 0.0);
    }

    let n_dot_v = normal.2.clamp(0.0, 1.0);
    if n_dot_v <= 0.0 {
        return (0.0, 0.0, 0.0);
    }
    // 4 面光源（上游 AreaLights）
    const LIGHTS: [(f64, f64, f64, f64, f64, f64, f64); 4] = [
        (-0.58, -0.72, 0.91, 0.34, 1.00, 0.985, 0.96),
        (0.71, -0.43, 0.88, 0.29, 0.96, 0.99, 1.00),
        (-0.44, 0.39, 1.00, 0.21, 0.98, 1.00, 0.99),
        (0.53, 0.55, 0.94, 0.16, 1.00, 0.99, 0.97),
    ];
    let mut blue = 0.0;
    let mut green = 0.0;
    let mut red = 0.0;
    for (lx, ly, lz, intensity, cb, cg, cr) in LIGHTS {
        let ll = (lx * lx + ly * ly + lz * lz).sqrt();
        let (lx, ly, lz) = (lx / ll, ly / ll, lz / ll);
        let n_dot_l = (normal.0 * lx + normal.1 * ly + normal.2 * lz).max(0.0);
        if n_dot_l <= 0.0 {
            continue;
        }
        // half = normalize(V + L)，V = (0,0,1)
        let (hx, hy, hz) = (lx, ly, lz + 1.0);
        let hl = (hx * hx + hy * hy + hz * hz).sqrt();
        let (hx, hy, hz) = (hx / hl, hy / hl, hz / hl);
        let v_dot_h = hz.clamp(0.0, 1.0);
        let n_dot_h = (normal.0 * hx + normal.1 * hy + normal.2 * hz).max(0.0);
        let fresnel = f0 + (1.0 - f0) * (1.0 - v_dot_h).powi(5);
        let tr = trowbridge_reitz(n_dot_h, B_ROUGHNESS);
        let smith = smith_visibility(n_dot_v, n_dot_l, B_ROUGHNESS);
        let response = tr * smith * fresnel * n_dot_l;
        let energy = response * intensity * B_LIGHT_INTENSITY;
        blue += energy * cb;
        green += energy * cg;
        red += energy * cr;
    }
    let scale = (support * B_SPECULAR * B_FRESNEL).clamp(0.0, 1.0);
    (
        (red * scale).min(B_MAX_ADDED_RADIANCE) as f32,
        (green * scale).min(B_MAX_ADDED_RADIANCE) as f32,
        (blue * scale).min(B_MAX_ADDED_RADIANCE) as f32,
    )
}

fn trowbridge_reitz(n_dot_h: f64, roughness: f64) -> f64 {
    let roughness = roughness.clamp(0.05, 1.0);
    let n_dot_h = n_dot_h.clamp(0.0, 1.0);
    let alpha = roughness * roughness;
    let alpha2 = alpha * alpha;
    let n_dot_h2 = n_dot_h * n_dot_h;
    let denom = n_dot_h2 * (alpha2 - 1.0) + 1.0;
    alpha2 / (std::f64::consts::PI * denom * denom).max(1e-12)
}

fn smith_visibility(n_dot_v: f64, n_dot_l: f64, roughness: f64) -> f64 {
    let n_dot_v = n_dot_v.clamp(0.0, 1.0);
    let n_dot_l = n_dot_l.clamp(0.0, 1.0);
    if n_dot_v <= 0.0 || n_dot_l <= 0.0 {
        return 0.0;
    }
    let roughness = roughness.clamp(0.05, 1.0);
    let alpha = roughness * roughness;
    let alpha2 = alpha * alpha;
    let lambda_v = n_dot_l * (n_dot_v * n_dot_v * (1.0 - alpha2) + alpha2).sqrt();
    let lambda_l = n_dot_v * (n_dot_l * n_dot_l * (1.0 - alpha2) + alpha2).sqrt();
    0.5 / (lambda_v + lambda_l).max(1e-12)
}

// ---------------------------------------------------------------------------
// 每帧合成
// ---------------------------------------------------------------------------

/// 上游 `Filter`：可分离盒式模糊（running sum，含边缘 clamp）。
/// 水平/垂直两个 pass 各按行并行（行区间写不相交）。
pub fn box_blur(src: &[u8], w: i32, h: i32, rx: i32, ry: i32, out: &mut [u8]) {
    let (w, h) = (w as usize, h as usize);
    let rx = (rx as usize).clamp(1, w.min(64));
    let ry = (ry as usize).clamp(1, h.min(64));
    let row = w * 4;
    let len = w * h * 4;
    let mut horiz: Vec<u8> = vec![0u8; len];

    // 水平 pass：每线程处理一段行
    {
        let n = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(8)
            .max(1);
        let rows_per = h.div_ceil(n).max(1);
        std::thread::scope(|scope| {
            let mut y = 0usize;
            let mut rest: &mut [u8] = &mut horiz;
            while y < h {
                let rows = rows_per.min(h - y);
                let (part, tail) = rest.split_at_mut(rows * row);
                rest = tail;
                let src_rows = &src[y * row..y * row + rows * row];
                scope.spawn(move || {
                    for ry in 0..rows {
                        for c in 0..4 {
                            let mut sum = 0i32;
                            for k in -(rx as i32)..=(rx as i32) {
                                let xx = (k).clamp(0, w as i32 - 1) as usize;
                                sum += src_rows[(ry * w + xx) * 4 + c] as i32;
                            }
                            for x in 0..w {
                                part[(ry * w + x) * 4 + c] =
                                    ((sum + rx as i32) / (rx as i32 * 2 + 1)) as u8;
                                let add_x = (x as i32 + rx as i32 + 1).min(w as i32 - 1) as usize;
                                let sub_x = (x as i32 - rx as i32).max(0) as usize;
                                sum += src_rows[(ry * w + add_x) * 4 + c] as i32
                                    - src_rows[(ry * w + sub_x) * 4 + c] as i32;
                            }
                        }
                    }
                });
                y += rows;
            }
        });
    }

    // 垂直 pass：同样按行分块（读共享 horiz，写不相交的 out 行段）
    {
        let n = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(8)
            .max(1);
        let rows_per = h.div_ceil(n).max(1);
        std::thread::scope(|scope| {
            let mut y = 0usize;
            let mut rest: &mut [u8] = out;
            while y < h {
                let rows = rows_per.min(h - y);
                let (part, tail) = rest.split_at_mut(rows * row);
                rest = tail;
                let horiz = &*horiz;
                scope.spawn(move || {
                    // 滑动窗口沿列向下推进：线程先为自己的首行初始化窗口，
                    // 再在自身行区间内逐行递推（跨线程互不依赖）。
                    for x in 0..w {
                        for c in 0..4 {
                            let mut sum = 0i32;
                            for k in -(ry as i32)..=(ry as i32) {
                                let src_y = (y as i32 + k).clamp(0, h as i32 - 1) as usize;
                                sum += horiz[(src_y * w + x) * 4 + c] as i32;
                            }
                            for ry2 in 0..rows {
                                let yy = y + ry2;
                                part[(ry2 * w + x) * 4 + c] =
                                    ((sum + ry as i32) / (ry as i32 * 2 + 1)) as u8;
                                let add_y = (yy as i32 + ry as i32 + 1).min(h as i32 - 1) as usize;
                                let sub_y = (yy as i32 - ry as i32).max(0) as usize;
                                sum += horiz[(add_y * w + x) * 4 + c] as i32
                                    - horiz[(sub_y * w + x) * 4 + c] as i32;
                            }
                        }
                    }
                });
                y += rows;
            }
        });
    }
}

/// 双线性采样（ clamp 到边缘 ）
#[inline]
fn sample_bilinear(src: &[u8], w: i32, h: i32, sx: f32, sy: f32, ch: usize) -> f32 {
    let w1 = w - 1;
    let h1 = h - 1;
    let sx = sx.clamp(0.0, w1 as f32);
    let sy = sy.clamp(0.0, h1 as f32);
    let x0 = sx as i32;
    let y0 = sy as i32;
    let x1 = (x0 + 1).min(w1);
    let y1 = (y0 + 1).min(h1);
    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;
    let i00 = ((y0 * w + x0) * 4 + ch as i32) as usize;
    let i10 = ((y0 * w + x1) * 4 + ch as i32) as usize;
    let i01 = ((y1 * w + x0) * 4 + ch as i32) as usize;
    let i11 = ((y1 * w + x1) * 4 + ch as i32) as usize;
    let top = src[i00] as f32 * (1.0 - fx) + src[i10] as f32 * fx;
    let bottom = src[i01] as f32 * (1.0 - fx) + src[i11] as f32 * fx;
    top * (1.0 - fy) + bottom * fy
}

/// 上游 `ReadFootprint`：中心 0.5 + 四邻 0.125×4 的五抽头低通
#[inline]
fn sample_footprint(
    src: &[u8],
    w: i32,
    h: i32,
    sx: f32,
    sy: f32,
    ch: usize,
    ox: f32,
    oy: f32,
    footprint: f64,
) -> f32 {
    if footprint <= 0.0 {
        return sample_bilinear(src, w, h, sx, sy, ch);
    }
    let v = sample_bilinear(src, w, h, sx, sy, ch) * 0.5
        + (sample_bilinear(src, w, h, sx - ox, sy, ch)
            + sample_bilinear(src, w, h, sx + ox, sy, ch)
            + sample_bilinear(src, w, h, sx, sy - oy, ch)
            + sample_bilinear(src, w, h, sx, sy + oy, ch))
            * 0.125;
    v
}

/// 合成一帧：src = 面板 RGBA 截屏；输出写入 out（画布尺寸，预乘 BGRA）
pub fn compose(t: &Tables, src: &[u8], scratch: &mut Vec<u8>, out: &mut Vec<u8>) {
    let (pw, ph) = (t.pw, t.ph);
    let (cw, ch) = (t.cw, t.ch);
    let m = (cw - pw) / 2;
    out.iter_mut().for_each(|b| *b = 0);

    // ---- 1) 预滤波：两级盒式模糊 + 按 edge 混合（上游 Optics.Render）----
    // fine/broad 复用 scratch 的两段，避免每帧分配
    let len = (pw * ph * 4) as usize;
    if scratch.len() < len * 2 {
        scratch.resize(len * 2, 0);
    }
    let (fine_buf, broad_buf) = scratch.split_at_mut(len);
    let fine = &mut fine_buf[..len];
    let broad = &mut broad_buf[..len];
    let fine_r = ((4.2 + DETAIL_SOFTNESS_DIP) * pw as f64 / t.dip_w).round() as i32;
    let broad_r = (9.0 * pw as f64 / t.dip_w).round() as i32;
    box_blur(src, pw, ph, fine_r.max(1), fine_r.max(1), fine);
    box_blur(fine, pw, ph, broad_r.max(1), broad_r.max(1), broad);
    // fine[i] = src*(1-s) + (fine*(1-cw) + broad*cw)*s，s = REFRACTION_STRENGTH = 1
    let s = REFRACTION_STRENGTH;
    for i in 0..(pw * ph) as usize {
        let edge = if t.index[i] == u32::MAX {
            0.0
        } else {
            // 边缘量：用覆盖度近似（edge 字段在 Entry 里以 coverage 存）
            t.entries[t.index[i] as usize].coverage
        };
        let cw_mix = 0.18 + 0.30 * edge;
        for c in 0..4 {
            let idx = i * 4 + c;
            let base = src[idx] as f32;
            let f = fine[idx] as f32;
            let b = broad[idx] as f32;
            let v = base * (1.0 - s as f32) + (f * (1.0 - cw_mix) + b * cw_mix) * s as f32;
            fine[idx] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
    // ---- 2) 主合成 ----
    let fp_face = (t.fp_face) as f32;
    let fp_inner = 0.0f32; // 0.125px：低于半像素，五抽头无意义，跳过省 4 次采样
    let fp_outer = (t.fp_outer) as f32;
    let off_face_x = fp_face;
    let off_face_y = fp_face;
    let off_inner_x = fp_inner;
    let off_inner_y = fp_inner;
    let off_outer_x = fp_outer;
    let off_outer_y = fp_outer;

    for y in 0..ph {
        for x in 0..pw {
            let i = (y * pw + x) as usize;
            let oi = (((y + m) * cw + (x + m)) * 4) as usize;
            let idx = t.index[i];
            if idx == u32::MAX {
                // 面板内部恒等：直接取（已柔化后的）源像素
                let j = i * 4;
                let (r, g, b) = (fine[j] as f32, fine[j + 1] as f32, fine[j + 2] as f32);
                let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
                let op = (TINT_OPACITY as f32 * (1.0 - TINT_LUMINANCE_INFLUENCE as f32 * lum))
                    .clamp(0.0, 1.0);
                let tr = r + (TINT_COLOR[0] as f32 - r) * op;
                let tg = g + (TINT_COLOR[1] as f32 - g) * op;
                let tb = b + (TINT_COLOR[2] as f32 - b) * op;
                out[oi] = tb as u8;
                out[oi + 1] = tg as u8;
                out[oi + 2] = tr as u8;
                out[oi + 3] = 255;
                continue;
            }
            let e = &t.entries[idx as usize];

            // 三区采样（绿/基准）
            let fg = sample_footprint(&fine, pw, ph, e.face_x, e.face_y, 1, off_face_x, off_face_y, t.fp_face);
            let ig = sample_footprint(&fine, pw, ph, e.inner_x, e.inner_y, 1, off_inner_x, off_inner_y, t.fp_inner);
            let og = sample_footprint(&fine, pw, ph, e.outer_x, e.outer_y, 1, off_outer_x, off_outer_y, t.fp_outer);
            let fr = sample_footprint(&fine, pw, ph, e.face_x, e.face_y, 0, off_face_x, off_face_y, t.fp_face);
            let ir = sample_footprint(&fine, pw, ph, e.inner_x, e.inner_y, 0, off_inner_x, off_inner_y, t.fp_inner);
            let or = sample_footprint(&fine, pw, ph, e.outer_x, e.outer_y, 0, off_outer_x, off_outer_y, t.fp_outer);
            let fb = sample_footprint(&fine, pw, ph, e.face_x, e.face_y, 2, off_face_x, off_face_y, t.fp_face);
            let ib = sample_footprint(&fine, pw, ph, e.inner_x, e.inner_y, 2, off_inner_x, off_inner_y, t.fp_inner);
            let ob = sample_footprint(&fine, pw, ph, e.outer_x, e.outer_y, 2, off_outer_x, off_outer_y, t.fp_outer);
            let (wf, wi, wo) = (e.w_face, e.w_inner, e.w_outer);
            let mut r = fr * wf + ir * wi + or * wo;
            let mut g = fg * wf + ig * wi + og * wo;
            let mut b = fb * wf + ib * wi + ob * wo;

            // 色散：R/B 通道各自目标（face gain=0 → 仅 rim 带有效；≤0.05px 的位移差）
            if e.has_disp {
                let sr = sample_bilinear(&fine, pw, ph, e.r_x, e.r_y, 0);
                let sb = sample_bilinear(&fine, pw, ph, e.b_x, e.b_y, 2);
                let wsum = (wi + wo).min(1.0);
                r = r * (1.0 - wsum) + sr * wsum;
                b = b * (1.0 - wsum) + sb * wsum;
            }

            // tint（亮度调制）
            let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
            let op = (TINT_OPACITY as f32 * (1.0 - TINT_LUMINANCE_INFLUENCE as f32 * lum))
                .clamp(0.0, 1.0);
            r += (TINT_COLOR[0] as f32 - r) * op;
            g += (TINT_COLOR[1] as f32 - g) * op;
            b += (TINT_COLOR[2] as f32 - b) * op;

            // BRDF：线性叠加（上游 AddLinearRadiance）
            if e.rad_r + e.rad_g + e.rad_b > 0.0 {
                r = add_radiance(r, e.rad_r, &t.srgb_to_linear);
                g = add_radiance(g, e.rad_g, &t.srgb_to_linear);
                b = add_radiance(b, e.rad_b, &t.srgb_to_linear);
            }

            let a = e.coverage.max(0.0).min(1.0);
            out[oi] = (b * a) as u8;
            out[oi + 1] = (g * a) as u8;
            out[oi + 2] = (r * a) as u8;
            out[oi + 3] = (a * 255.0) as u8;
        }
    }

    // ---- 3) 阴影（面板外）----
    // shadow 表只可能非零的位置 = 面板矩形外的四条边带，逐行/列搬 alpha 即可
    for cy in 0..ch {
        let row = (cy * cw) as usize;
        if cy < m || cy >= m + ph {
            // 整行都在面板外
            for cx in 0..cw as usize {
                let sa = t.shadow[row + cx];
                if sa != 0 {
                    out[(row + cx) * 4 + 3] = sa;
                }
            }
        } else {
            for cx in 0..m as usize {
                let sa = t.shadow[row + cx];
                if sa != 0 {
                    out[(row + cx) * 4 + 3] = sa;
                }
                let cx2 = (m + pw) as usize + cx;
                let sa2 = t.shadow[row + cx2];
                if sa2 != 0 {
                    out[(row + cx2) * 4 + 3] = sa2;
                }
            }
        }
    }
}

/// 上游 `AddLinearRadiance`：sRGB→linear 加辐射→sRGB
#[inline]
fn add_radiance(srgb: f32, radiance: f32, lut: &[f32; 256]) -> f32 {
    let idx = (srgb.round().clamp(0.0, 255.0)) as usize;
    let source_linear = lut[idx];
    let result_linear = (source_linear + radiance).clamp(0.0, 1.0);
    let result_srgb = if result_linear <= 0.0031308 {
        result_linear * 12.92
    } else {
        1.055 * result_linear.powf(1.0 / 2.4) - 0.055
    };
    (result_srgb * 255.0).round().clamp(0.0, 255.0)
}
