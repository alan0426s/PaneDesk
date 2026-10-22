//! 桌面挂件拖动对齐（吸附）。
//!
//! 备忘录 / 时钟 / 系统监控共用：拖动时吸附到**工作区边缘**和**其他挂件的边缘**
//! （左缘 / 右缘 / 贴目标左右侧 ±SPACING），三者互相之间也能对齐。
//! 思路与 DeskBox 的 WidgetSnapCalculator 一致。
//!
//! 注意：这是「移动中」的实时吸附（由各窗口的 *_drag_move 命令高频调用），
//! 落盘仍在拖动结束的 *_save_pos / memo_drag_end。

use tauri::Manager;

/// 与目标保持的间距（CSS 逻辑 px）
const SPACING: f64 = 8.0;
/// 吸附 engages 的距离：|v - 候选| ≤ 该值才吸
const ENGAGE: f64 = 16.0;
/// memo 收起态凸起宽度；宽小于 2×TAB_W 的 memo 窗口视为收起态，跳过不对齐
const TAB_W: f64 = 14.0;

/// 可参与对齐的挂件窗口 label
fn alignable(label: &str) -> bool {
    label.starts_with("memo-")
        || label.starts_with("cell-")
        || label == "clock"
        || label == "sysmon"
}

/// 窗口比可见卡片大的一圈留白（投影空间）。桌面格子的窗口含 `cells::GUTTER`，
/// 吸附必须按「可见卡片」算，否则两个格子对齐后会多出 2×GUTTER 的视觉空隙。
fn gutter_of(label: &str) -> f64 {
    if label.starts_with("cell-") {
        crate::cells::GUTTER
    } else if label.starts_with("memo-") {
        crate::memo::PAD
    } else if label == "sysmon" {
        crate::sysmon::PAD
    } else {
        0.0
    }
}

fn primary_scale(app: &tauri::AppHandle) -> f64 {
    app.primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0)
        .max(0.1)
}

/// 计算吸附后的位置（逻辑 px）。`exclude` 是正在拖动的窗口 label；
/// `w/h` 是该窗口的逻辑尺寸。
pub fn snapped_position(
    app: &tauri::AppHandle,
    exclude: &str,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> (f64, f64) {
    let Some(monitor) = app.primary_monitor().ok().flatten() else {
        return (x, y);
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor().max(0.1);
    let (wa_x, wa_y) = (area.position.x as f64 / scale, area.position.y as f64 / scale);
    let (wa_w, wa_h) = (area.size.width as f64 / scale, area.size.height as f64 / scale);

    // 自身也按可见卡片算
    let sp = gutter_of(exclude);
    let (sx, sy) = (x + sp, y + sp);
    let (sw, sh) = ((w - sp * 2.0).max(1.0), (h - sp * 2.0).max(1.0));

    // 其他挂件矩形（逻辑 px，已去掉各自留白）；收起态 memo（细条）跳过
    let mut others: Vec<(f64, f64, f64, f64)> = Vec::new();
    for (label, wnd) in app.webview_windows() {
        if label == exclude || !alignable(&label) {
            continue;
        }
        if let (Ok(p), Ok(s)) = (wnd.outer_position(), wnd.outer_size()) {
            let op = gutter_of(&label);
            let ow = s.width as f64 / scale - op * 2.0;
            if label.starts_with("memo-") && ow < TAB_W * 2.0 {
                continue;
            }
            others.push((
                p.x as f64 / scale + op,
                p.y as f64 / scale + op,
                ow,
                s.height as f64 / scale - op * 2.0,
            ));
        }
    }

    let mut cx: Vec<f64> = vec![wa_x, wa_x + wa_w - sw];
    let mut cy: Vec<f64> = vec![wa_y, wa_y + wa_h - sh];
    for (ox, oy, ow, oh) in &others {
        cx.push(*ox); // 左缘对齐
        cx.push(ox + ow + SPACING); // 贴目标右侧 + 间距
        cx.push(ox - sw - SPACING); // 贴目标左侧 - 间距
        cx.push(ox + ow - sw); // 右缘对齐
        cy.push(*oy);
        cy.push(oy + oh + SPACING);
        cy.push(oy - sh - SPACING);
        cy.push(oy + oh - sh);
    }
    let snap = |v: f64, cands: &[f64]| -> f64 {
        let mut best: Option<f64> = None;
        for c in cands {
            if (v - c).abs() <= ENGAGE
                && best
                    .map(|b| (v - b).abs() > (v - c).abs())
                    .unwrap_or(true)
            {
                best = Some(*c);
            }
        }
        best.unwrap_or(v)
    };
    // 候选是按卡片算的，返回前换算回窗口坐标
    (snap(sx, &cx) - sp, snap(sy, &cy) - sp)
}

/// 把窗口移到吸附后的位置（物理 px 换算在这里做）
pub fn move_snapped(app: &tauri::AppHandle, exclude: &str, x: f64, y: f64, w: f64, h: f64) {
    let (nx, ny) = snapped_position(app, exclude, x, y, w, h);
    let scale = primary_scale(app);
    if let Some(win) = app.get_webview_window(exclude) {
        let _ = win.set_position(tauri::PhysicalPosition::new(
            (nx * scale).round() as i32,
            (ny * scale).round() as i32,
        ));
    }
}
