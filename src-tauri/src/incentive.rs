//! 工作激励：今日小目标 / 跨天大件心愿单 + 全局金额打码。
//!
//! 单独一份 `incentive.json`（不并进 workbench.json）：班表薪资是「口径」，
//! 目标清单是「内容」，两者更新频率和备份粒度都不同，混在一起任何一边写盘
//! 都要小心别冲掉另一边。
//!
//! 金额全在本机，不上传；打码只是显示层的事，不影响计算。

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

const MAX_GOALS: usize = 30;
/// 目标名最长 20 个字符（按字符算，中文不会被截坏）
const MAX_LABEL_CHARS: usize = 20;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IncentiveGoal {
    #[serde(default)]
    pub id: String,
    /// 目标前的小图标（一个字符）
    #[serde(default)]
    pub emoji: String,
    pub label: String,
    /// 金额（元）
    pub amount: f64,
    /// 量词：一顿 / 一副 / 一台
    #[serde(default)]
    pub unit: String,
    /// 置顶：卡片里优先展示
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IncentiveStore {
    /// 金额打码（工位隐私模式）：工作台与桌面收入组件同步生效
    #[serde(default)]
    pub masked: bool,
    #[serde(default = "default_rewards")]
    pub rewards: Vec<IncentiveGoal>,
    #[serde(default = "default_big_goals")]
    pub big_goals: Vec<IncentiveGoal>,
}

fn goal(id: &str, emoji: &str, label: &str, amount: f64, unit: &str) -> IncentiveGoal {
    IncentiveGoal {
        id: id.into(),
        emoji: emoji.into(),
        label: label.into(),
        amount,
        unit: unit.into(),
        pinned: false,
    }
}

fn default_rewards() -> Vec<IncentiveGoal> {
    vec![
        goal("r-work-lunch", "🍱", "工作日午餐", 20.0, "一顿"),
        goal("r-milktea", "🧋", "一杯奶茶", 18.0, "一杯"),
        goal("r-fried-chicken", "🍗", "一份炸鸡", 32.0, "一份"),
        goal("r-taxi", "🚕", "打车回家", 28.0, "一趟"),
        goal("r-earphone", "🎧", "一副耳机", 199.0, "一副"),
        goal("r-mouse", "🖱️", "无线鼠标", 99.0, "一个"),
        goal("r-bbq", "🍖", "一顿烤肉自助", 88.0, "一位"),
        goal("r-game", "🎮", "一个 3A 游戏", 268.0, "一份"),
        goal("r-watch", "⌚", "智能手环", 249.0, "一个"),
        goal("r-powerbank", "🔋", "磁吸充电宝", 199.0, "一个"),
    ]
}

fn default_big_goals() -> Vec<IncentiveGoal> {
    vec![
        goal("b-phone", "📱", "新手机", 5999.0, "一台"),
        goal("b-laptop", "💻", "轻薄本", 7999.0, "一台"),
        goal("b-camera", "📷", "微单相机", 6500.0, "一台"),
        goal("b-bike", "🚲", "公路车", 4200.0, "一辆"),
    ]
}

impl Default for IncentiveStore {
    fn default() -> Self {
        Self {
            masked: false,
            rewards: default_rewards(),
            big_goals: default_big_goals(),
        }
    }
}

fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("incentive.json"))
}

fn load(app: &AppHandle) -> IncentiveStore {
    let Ok(p) = path(app) else {
        return IncentiveStore::default();
    };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &IncentiveStore) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(())
}

/// 规整一条目标：去空白、限长、金额夹紧、id 兜底。
fn normalize_goal(g: IncentiveGoal, seq: usize) -> IncentiveGoal {
    let label: String = g.label.trim().chars().take(MAX_LABEL_CHARS).collect();
    let emoji: String = g
        .emoji
        .trim()
        .chars()
        .next()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "🎯".into());
    let id = if g.id.trim().is_empty() {
        format!("g-{}-{}", now_ms(), seq)
    } else {
        g.id.trim().to_string()
    };
    IncentiveGoal {
        id,
        emoji,
        label: if label.is_empty() { "未命名".into() } else { label },
        amount: if g.amount.is_finite() {
            g.amount.clamp(0.01, 100_000_000.0)
        } else {
            0.01
        },
        unit: g.unit.trim().chars().take(6).collect(),
        pinned: g.pinned,
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[tauri::command]
pub fn load_incentive(app: AppHandle) -> IncentiveStore {
    load(&app)
}

/// 保存目标清单（设置页调用）。落盘后广播 `incentive-changed`。
#[tauri::command]
pub fn save_incentive(app: AppHandle, store: IncentiveStore) -> Result<IncentiveStore, String> {
    let mut next = IncentiveStore {
        masked: store.masked,
        rewards: store
            .rewards
            .into_iter()
            .take(MAX_GOALS)
            .enumerate()
            .map(|(i, g)| normalize_goal(g, i))
            .collect(),
        big_goals: store
            .big_goals
            .into_iter()
            .take(MAX_GOALS)
            .enumerate()
            .map(|(i, g)| normalize_goal(g, i))
            .collect(),
    };
    if next.rewards.is_empty() {
        next.rewards = default_rewards();
    }
    if next.big_goals.is_empty() {
        next.big_goals = default_big_goals();
    }
    save(&app, &next)?;
    let _ = app.emit("incentive-changed", &next);
    Ok(next)
}

/// 金额打码开关（工作台小眼睛 / 设置页共用）。只要这一个字段，别整体覆盖清单。
#[tauri::command]
pub fn set_incentive_masked(app: AppHandle, masked: bool) -> Result<bool, String> {
    let mut store = load(&app);
    if store.masked == masked {
        return Ok(masked);
    }
    store.masked = masked;
    save(&app, &store)?;
    let _ = app.emit("incentive-changed", &store);
    Ok(masked)
}

/// 恢复默认清单（打码状态保留）。
#[tauri::command]
pub fn reset_incentive(app: AppHandle) -> Result<IncentiveStore, String> {
    let masked = load(&app).masked;
    let next = IncentiveStore {
        masked,
        ..IncentiveStore::default()
    };
    save(&app, &next)?;
    let _ = app.emit("incentive-changed", &next);
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_trims_and_clamps() {
        let g = normalize_goal(
            IncentiveGoal {
                id: String::new(),
                emoji: "  🍜 ".into(),
                label: "  这是一条特别特别特别特别特别长的目标名称需要被截断  ".into(),
                amount: f64::NAN,
                unit: " 一顿 ".into(),
                pinned: false,
            },
            3,
        );
        assert_eq!(g.emoji, "🍜");
        assert_eq!(g.label.chars().count(), MAX_LABEL_CHARS);
        assert!(g.amount > 0.0 && g.amount <= 100_000_000.0);
        assert_eq!(g.unit, "一顿");
        assert!(g.id.starts_with("g-"));
    }

    #[test]
    fn defaults_have_goals() {
        let s = IncentiveStore::default();
        assert!(!s.rewards.is_empty());
        assert!(!s.big_goals.is_empty());
        assert!(s.big_goals.iter().all(|g| g.amount > 1000.0), "大件应该在千元以上");
    }
}
