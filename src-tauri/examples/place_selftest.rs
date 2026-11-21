//! 落位算法自检（不含 Tauri）。`cargo run --example place_selftest`
//!
//! 1. 用当前真实的 cells.json 回放桌面占用，验证新组件找位后确实不重叠；
//! 2. 随机障碍组：只要暴力扫描能扫出空位，`place()` 就必须也能给出位置
//!    （反向不要求——`place()` 是候选点搜索，可能比 4px 栅格更精确）。

#[path = "../src/place.rs"]
mod place;

use place::{place, place_or_cascade, Rect, MARGIN};

fn gutter_of_kind(kind: &str) -> f64 {
    // 与 cells::frameless_kind 保持一致
    if matches!(kind, "weather" | "album" | "wave") {
        0.0
    } else {
        14.0
    }
}

fn hit(c: &Rect, obs: &[Rect]) -> bool {
    obs.iter().any(|o| c.overlaps(o, MARGIN))
}

fn brute(w: f64, h: f64, wa: Rect, obs: &[Rect]) -> Option<(f64, f64)> {
    let mut y = wa.y + MARGIN;
    while y + h <= wa.bottom() - MARGIN + 0.01 {
        let mut x = wa.x + MARGIN;
        while x + w <= wa.right() - MARGIN + 0.01 {
            let c = Rect { x, y, w, h };
            if !hit(&c, obs) {
                return Some((x, y));
            }
            x += 4.0;
        }
        y += 4.0;
    }
    None
}

/// 极简 LCG，避免引第三方 rand
struct Lcg(u64);
impl Lcg {
    fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + self.next_f64() * (hi - lo)
    }
}

fn main() {
    let wa = Rect {
        x: 0.0,
        y: 0.0,
        w: 2560.0,
        h: 1440.0,
    };

    // ---------- 1. 回放真实桌面 ----------
    let path = std::env::var("APPDATA")
        .map(|p| format!("{p}\\com.desk.app\\cells.json"))
        .unwrap_or_default();
    let mut obs: Vec<Rect> = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(cells) = v.get("cells").and_then(|c| c.as_array()) {
                for c in cells {
                    if c.get("visible").and_then(|x| x.as_bool()) != Some(true) {
                        continue;
                    }
                    let kind = c.get("kind").and_then(|x| x.as_str()).unwrap_or("");
                    let g = gutter_of_kind(kind);
                    let (x, y, w, h) = (
                        c["x"].as_f64().unwrap_or(0.0),
                        c["y"].as_f64().unwrap_or(0.0),
                        c["w"].as_f64().unwrap_or(0.0),
                        c["h"].as_f64().unwrap_or(0.0),
                    );
                    obs.push(Rect {
                        x: x - g,
                        y: y - g,
                        w: w + g * 2.0,
                        h: h + g * 2.0,
                    });
                }
            }
        }
    }
    println!("真实桌面占用 {} 个窗口矩形：", obs.len());
    for o in &obs {
        println!("  ({:.0},{:.0}) {:.0}×{:.0}", o.x, o.y, o.w, o.h);
    }

    let cases: [(&str, f64, f64, f64); 4] = [
        ("整理格子 320×440", 320.0, 440.0, 14.0),
        ("天气 252×394", 252.0, 394.0, 0.0),
        ("相册 360×203", 360.0, 203.0, 0.0),
        ("倒数日 223×167", 223.0, 167.0, 14.0),
    ];
    let mut ok = true;
    for (name, cw, ch, g) in cases {
        let (w, h) = (cw + g * 2.0, ch + g * 2.0);
        let got = place(w, h, wa, &obs, MARGIN);
        match got {
            Some((x, y)) => {
                let c = Rect { x, y, w, h };
                let bad = hit(&c, &obs) || x < wa.x || y < wa.y || x + w > wa.right() || y + h > wa.bottom();
                println!(
                    "  {name}: 落点窗口 ({x:.0},{y:.0}) 卡片 ({:.0},{:.0}) {}",
                    x + g,
                    y + g,
                    if bad { "❌ 重叠/越界" } else { "✅ 不重叠" }
                );
                ok &= !bad;
            }
            None => {
                let b = brute(w, h, wa, &obs);
                println!("  {name}: 找不到位置（暴力扫描 {:?}）", b);
                ok &= b.is_none();
            }
        }
    }

    // ---------- 2. 随机对照 ----------
    let mut rng = Lcg(0x5EED_1234_ABCD);
    let mut fail = 0;
    for i in 0..300 {
        let n = 2 + (rng.next_f64() * 7.0) as usize;
        let mut set: Vec<Rect> = Vec::new();
        for _ in 0..n {
            let w = rng.range(120.0, 520.0);
            let h = rng.range(100.0, 460.0);
            let x = rng.range(0.0, 2560.0 - w);
            let y = rng.range(0.0, 1440.0 - h);
            set.push(Rect { x, y, w, h });
        }
        let w = rng.range(180.0, 420.0);
        let h = rng.range(120.0, 400.0);
        let by_brute = brute(w, h, wa, &set);
        let by_place = place(w, h, wa, &set, MARGIN);
        if by_brute.is_some() && by_place.is_none() {
            fail += 1;
            println!("  ❌ 第 {i} 组：暴力有空位 {by_brute:?}，算法说没有");
        }
        if let Some((x, y)) = by_place {
            let c = Rect { x, y, w, h };
            if hit(&c, &set) {
                fail += 1;
                println!("  ❌ 第 {i} 组：算法给出的位置重叠");
            }
        }
    }
    println!("随机对照 300 组：{}", if fail == 0 { "✅ 全部通过" } else { "❌ 有失败" });

    // ---------- 3. 真满：级联兜底仍在工作区内 ----------
    let full: Vec<Rect> = vec![Rect { x: 0.0, y: 0.0, w: 2560.0, h: 1440.0 }];
    let (x, y) = place_or_cascade(320.0, 440.0, wa, &full);
    let inside = x >= 0.0 && y >= 0.0 && x + 320.0 <= 2560.0 && y + 440.0 <= 1440.0;
    println!(
        "全屏占满时兜底落点 ({x:.0},{y:.0}) {}",
        if inside { "✅ 仍在工作区" } else { "❌ 越界" }
    );

    let passed = ok && fail == 0 && inside;
    println!("\n{}", if passed { "ALL PASS" } else { "SOME FAILED" });
    if !passed {
        std::process::exit(1);
    }
}
