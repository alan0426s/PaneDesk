//! 落位算法（纯函数，不碰 Tauri，方便用 example 探针实测）。
//!
//! 以前的 `cells::find_free_spot` 只在「按新卡片尺寸切出来的网格」上试位置，
//! 尺寸各异的组件组合时明显有缝也会漏，最后 `return (right, top)` 直接压在
//! 已有卡片上。这里换成真碰撞搜索：候选 x 落在 `工作区左缘` 或某个障碍的右缘，
//! 候选 y 同理。任意无重叠位置都能「贴边滑动」到一个候选点上，所以只要屏幕真有
//! 能放下的空隙就一定找得到，找不到才是真满。

/// 逻辑 px 矩形（**窗口级**，含 GUTTER）
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 两个窗口之间至少留的空隙（逻辑 px）。
/// 卡片之间实际间距 = MARGIN + 2 * GUTTER（14）= 36px，邻窗的透明边框压不到
/// 对方的拖拽条。
pub const MARGIN: f64 = 8.0;

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    /// 与本矩形「外扩 gap」后是否相交（边界接触不算相交）
    pub fn overlaps(&self, o: &Rect, gap: f64) -> bool {
        self.x < o.right() + gap
            && self.right() + gap > o.x
            && self.y < o.bottom() + gap
            && self.bottom() + gap > o.y
    }
    pub fn overlap_area(&self, o: &Rect) -> f64 {
        let w = (self.right().min(o.right()) - self.x.max(o.x)).max(0.0);
        let h = (self.bottom().min(o.bottom()) - self.y.max(o.y)).max(0.0);
        w * h
    }
}

/// 在 `wa` 里找一个与所有障碍都不相交的位置（右上角优先）。找不到返回 None。
pub fn place(w: f64, h: f64, wa: Rect, obstacles: &[Rect], margin: f64) -> Option<(f64, f64)> {
    // 候选坐标：工作区左/上缘 + 每个障碍的右缘/下缘（贴边滑动后的落点）
    let mut xs: Vec<f64> = vec![wa.x + margin];
    let mut ys: Vec<f64> = vec![wa.y + margin];
    for o in obstacles {
        xs.push(o.right() + margin);
        xs.push(o.x - w - margin); // 贴障碍左侧（候选冗余，但能多兜一点）
        ys.push(o.bottom() + margin);
        ys.push(o.y - h - margin);
    }
    // 右上角优先：x 从大到小，y 从小到大
    xs.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.5);

    let (lo_x, hi_x) = (wa.x + margin, wa.right() - margin);
    let (lo_y, hi_y) = (wa.y + margin, wa.bottom() - margin);
    for &y in &ys {
        if y < lo_y - 0.01 || y + h > hi_y + 0.01 {
            continue;
        }
        for &x in &xs {
            if x < lo_x - 0.01 || x + w > hi_x + 0.01 {
                continue;
            }
            let cand = Rect { x, y, w, h };
            if obstacles.iter().all(|o| !cand.overlaps(o, margin)) {
                return Some((x, y));
            }
        }
    }
    None
}

/// 找不到空位时的兜底：在右上角按 28px 级联排开，取「与已有窗口重叠面积最小」的那个。
/// 连续新增会阶梯排开，而不是完全重合到拖不到。
pub fn place_or_cascade(w: f64, h: f64, wa: Rect, obstacles: &[Rect]) -> (f64, f64) {
    if let Some(p) = place(w, h, wa, obstacles, MARGIN) {
        return p;
    }
    let mut best = (wa.right() - MARGIN - w, wa.y + MARGIN);
    let mut best_area = f64::MAX;
    for i in 0..14 {
        let off = i as f64 * 28.0;
        let x = (wa.right() - MARGIN - w - off).max(wa.x + MARGIN);
        let y = (wa.y + MARGIN + off)
            .min(wa.bottom() - MARGIN - h)
            .max(wa.y + MARGIN);
        let cand = Rect { x, y, w, h };
        let area: f64 = obstacles.iter().map(|o| cand.overlap_area(o)).sum();
        if area < best_area {
            best_area = area;
            best = (x, y);
        }
        if area <= 0.0 {
            break;
        }
    }
    eprintln!("[place] 桌面没有空位，{w:.0}×{h:.0} 已级联放到 {best:?}（可能与其他组件重叠）");
    best
}
