//! 桌面组件的「占用矩形」采集 + 落位入口（Tauri 胶水层，算法见 `place` 模块）。
//!
//! 关键点：占用矩形取自**真实窗口**（`outer_position` / `outer_size`），窗口级尺寸
//! 天然包含 GUTTER 透明留白 —— 留白照样吃鼠标，必须一起避让。`cells.json` 里
//! visible 但窗口还没建出来的（启动竞态）用配置补齐。

use std::collections::HashSet;

use tauri::{AppHandle, Manager};

use crate::place::{place_or_cascade, Rect};

/// 这个 label 是不是「桌面常驻组件」（占桌面位置、要参与避让）
fn is_desktop_widget(label: &str) -> bool {
    if label.starts_with("cell-") || label.starts_with("memo-") {
        return true;
    }
    match label {
        "clock" | "pay-widget" | "trash" | "todo-card" => return true,
        _ => {}
    }
    // Dock：dock / dock1 / dock2…；排除 dock-tip / dock-menu / dock-preview 这类瞬态窗
    label == "dock"
        || (label.starts_with("dock") && label.chars().skip(4).all(|c| c.is_ascii_digit()))
}

/// 桌面上所有已被占用的窗口矩形（逻辑 px）
pub fn occupied(app: &AppHandle) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    let mut covered: HashSet<String> = HashSet::new();

    for (label, win) in app.webview_windows() {
        if !is_desktop_widget(&label) {
            continue;
        }
        if !win.is_visible().unwrap_or(true) {
            continue;
        }
        let (Ok(p), Ok(sz)) = (win.outer_position(), win.outer_size()) else {
            continue;
        };
        let sf = win.scale_factor().unwrap_or(1.0).max(0.1);
        out.push(Rect {
            x: p.x as f64 / sf,
            y: p.y as f64 / sf,
            w: sz.width as f64 / sf,
            h: sz.height as f64 / sf,
        });
        covered.insert(label);
    }

    // 配置里 visible 但窗口还没建出来的格子：也当占用，避免启动竞态叠一起
    for c in crate::cells::load(app).cells.iter().filter(|c| c.visible) {
        let lbl = crate::cells::label(&c.id);
        if covered.contains(&lbl) {
            continue;
        }
        let g = crate::cells::gutter_of(c);
        out.push(Rect {
            x: c.x - g,
            y: c.y - g,
            w: c.w + g * 2.0,
            h: c.h + g * 2.0,
        });
    }
    out
}

/// 给「卡片坐标」体系用（格子 / 工作激励：配置里存的是可见卡片左上角）。
/// 返回卡片左上角，内部按「卡片 + 2*gutter」的窗口尺寸避让。
pub fn place_card(app: &AppHandle, card_w: f64, card_h: f64, gutter: f64) -> (f64, f64) {
    let (x, y) = place_window(app, card_w + gutter * 2.0, card_h + gutter * 2.0);
    (x + gutter, y + gutter)
}

/// 给「窗口坐标」体系用（时钟等：配置里存的就是窗口左上角）。
pub fn place_window(app: &AppHandle, win_w: f64, win_h: f64) -> (f64, f64) {
    let (wa_x, wa_y, wa_w, wa_h) = crate::cells::work_area(app);
    let wa = Rect {
        x: wa_x,
        y: wa_y,
        w: wa_w,
        h: wa_h,
    };
    place_or_cascade(win_w, win_h, wa, &occupied(app))
}
