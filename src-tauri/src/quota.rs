//! AI 额度（灵动岛挂件）：DeepSeek 余额 + WorkBuddy 积分。
//!
//! 逻辑移植自岛仔 `quota.rs` / `deepseek_quota.rs` / `workbuddy_quota.rs` 的核心版。
//! - 统一 `Provider` 枚举 + 扁平 `QuotaSnapshot`（余额 / 积分两类）；
//! - DeepSeek API Key 存 Windows 凭据管理器，配置里只写 SHA256 slot；
//! - WorkBuddy 只读本机客户端登录（不碰登录令牌，不发官网授权）；
//! - 180s 自动刷新 + 失败退避，网络全部 `spawn_blocking`。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    DeepSeek,
    WorkBuddy,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub provider: Provider,
    pub alias: String,
    /// SHA256 指纹（DeepSeek=key，WorkBuddy=uid），明文零落盘
    pub slot: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}
fn default_true() -> bool { true }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceRow {
    pub currency: String,
    pub total: f64,
}
impl BalanceRow {
    pub fn text(&self) -> String {
        let symbol = if self.currency == "CNY" { "¥" } else { "$" };
        format!("{symbol}{:.2}", self.total)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credits {
    pub remaining: f64,
    pub packages: Vec<(String, f64)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaRow {
    pub account_id: String,
    pub provider: Provider,
    pub alias: String,
    /// 余额型展示文本（DeepSeek）
    pub balance: Option<String>,
    /// 积分类（WorkBuddy）
    pub credits: Option<Credits>,
    pub plan: String,
    pub updated_at: i64,
    pub error: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaStore {
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub rows: Vec<QuotaRow>,
}

impl Default for QuotaStore {
    fn default() -> Self { Self { accounts: Vec::new(), rows: Vec::new() } }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn path(app: &AppHandle) -> std::path::PathBuf {
    app.path().app_data_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")).join("quota.json")
}

fn load(app: &AppHandle) -> QuotaStore {
    std::fs::read_to_string(path(app))
        .ok()
        .and_then(|raw| serde_json::from_str::<QuotaStore>(&raw).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &QuotaStore) {
    if let Some(parent) = path(app).parent() { let _ = std::fs::create_dir_all(parent); }
    if let Ok(raw) = serde_json::to_string_pretty(s) { let _ = std::fs::write(path(app), raw); }
}

fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .connect_timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("PaneDesk/1.0")
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new())
}

/* ---------------- DeepSeek ---------------- */

fn ds_credential(slot: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("PaneDesk.DeepSeek", slot).map_err(|_| "无法打开 Windows 凭据管理器".into())
}
fn ds_load(slot: &str) -> Result<String, String> {
    ds_credential(slot)?
        .get_password()
        .map_err(|e| match e {
            keyring::Error::NoEntry => "未找到已保存的 DeepSeek API Key，请重新连接".into(),
            _ => "暂时无法读取 Windows 凭据，请稍后重试".into(),
        })
}

fn ds_query(key: &str) -> Result<String, String> {
    let resp = client()
        .get("https://api.deepseek.com/user/balance")
        .bearer_auth(key)
        .header("Accept", "application/json")
        .send()
        .map_err(|e| format!("无法连接 DeepSeek：{e}"))?;
    if !resp.status().is_success() {
        return Err(match resp.status().as_u16() {
            401 => "DeepSeek 认证失败（401），请重新连接".into(),
            403 => "DeepSeek 拒绝访问（403）".into(),
            429 => "DeepSeek 请求过于频繁，稍后重试".into(),
            s => format!("DeepSeek 余额服务暂不可用（{s}）"),
        });
    }
    let body = resp.text().map_err(|_| "DeepSeek 余额响应无效".to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "DeepSeek 余额响应无效".to_string())?;
    if v["is_available"].as_bool() != Some(true) {
        return Err("DeepSeek 账户暂不可用".into());
    }
    let rows = v["balance_infos"].as_array().ok_or("DeepSeek 未返回余额")?;
    let cny = rows
        .iter()
        .find(|r| r["currency"].as_str() == Some("CNY"))
        .or_else(|| rows.first())
        .ok_or("DeepSeek 未返回余额")?;
    let total: f64 = cny["total_balance"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let symbol = if cny["currency"].as_str() == Some("CNY") { "¥" } else { "$" };
    Ok(format!("{symbol}{total:.2}"))
}

/* ---------------- WorkBuddy（只读本机客户端） ---------------- */

/* ---------------- WorkBuddy（本机发现 + 官网授权） ---------------- */

const WB_ORIGIN: &str = "https://www.codebuddy.cn";
const WB_CRED_SERVICE: &str = "PaneDesk.WorkBuddy";

/// 本机客户端登录文件。注意实际文件名是 `workbuddy-desktop.info`（不是 -ai），
/// 且 `/auth/accessToken` 是 `{ $wbEncrypted, envelope }` 加密信封，不能直接当 Bearer 用。
/// 这里只发现账号（uid / domain），令牌靠官网授权后存 Windows 凭据管理器。
fn wb_local() -> Option<(String, String)> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let dir = std::path::PathBuf::from(base).join("CodeBuddyExtension/Data/Public/auth");
    for name in ["workbuddy-desktop.info", "workbuddy-desktop-ai.info"] {
        let file = dir.join(name);
        if file.with_extension("info.logged-out").exists() { continue; }
        let Ok(raw) = std::fs::read(&file) else { continue };
        let Ok(root) = serde_json::from_slice::<serde_json::Value>(&raw) else { continue };
        let Some(uid) = root.pointer("/account/uid").and_then(|v| v.as_str()) else { continue };
        if root.pointer("/account/isCurrentOneIdEnterprise") == Some(&serde_json::Value::Bool(true)) { continue; }
        let domain = root
            .pointer("/auth/domain")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("www.workbuddy.cn")
            .to_string();
        return Some((uid.to_string(), domain));
    }
    None
}

fn wb_slot(uid: &str) -> String { sha256_hex(uid) }

fn wb_save_token(uid: &str, token: &str, domain: &str) -> Result<(), String> {
    let slot = wb_slot(uid);
    let entry = keyring::Entry::new(WB_CRED_SERVICE, &slot).map_err(|_| "无法打开凭据管理器".to_string())?;
    let raw = serde_json::json!({ "token": token, "domain": domain, "uid": uid }).to_string();
    entry.set_password(&raw).map_err(|_| "无法保存 WorkBuddy 登录".to_string())
}

fn wb_token(slot: &str) -> Option<(String, String, String)> {
    let entry = keyring::Entry::new(WB_CRED_SERVICE, slot).ok()?;
    let raw = entry.get_password().ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let token = v["token"].as_str()?.to_string();
    let domain = v["domain"].as_str().unwrap_or("www.workbuddy.cn").to_string();
    let uid = v["uid"].as_str().unwrap_or_default().to_string();
    Some((token, domain, uid))
}

fn wb_parse(v: &serde_json::Value) -> Result<(String, Credits), String> {
    if v["code"].as_i64() != Some(0) { return Err("WorkBuddy 积分接口暂未返回结果".into()); }
    let data = &v["data"];
    let mut packages = Vec::new();
    let mut remaining = 0.0;
    if let Some(rows) = data["Packages"].as_array() {
        for row in rows {
            let amount = row["CycleRemainCapacity"].as_f64()
                .or_else(|| row["CycleRemainCapacity"].as_str().and_then(|x| x.parse().ok()))
                .unwrap_or(0.0);
            if amount > 0.0 {
                remaining += amount;
                packages.push((row["PackageCode"].as_str().unwrap_or("资源包").to_string(), amount));
            }
        }
    }
    if let Some(groups) = data["CreditGroups"].as_array() {
        packages.clear();
        for g in groups {
            let label = match g["Kind"].as_str() {
                Some("plan_base") => "套餐", Some("plan_bonus") => "加赠",
                Some("addon") => "加量包", Some("benefit") => "赠送", _ => continue,
            };
            let amount = g["CycleRemainCapacity"].as_f64()
                .or_else(|| g["CycleRemainCapacity"].as_str().and_then(|x| x.parse().ok()))
                .unwrap_or(0.0);
            if amount > 0.0 { packages.push((label.into(), amount)); }
        }
    }
    let plan = data["SubscriptionPackageName"].as_str().unwrap_or_default().to_string();
    Ok((plan, Credits { remaining, packages }))
}

fn wb_query_token(token: &str, uid: &str, domain: &str) -> Result<(String, Credits), String> {
    let resp = client()
        .post(format!("{WB_ORIGIN}/billing/meter/get-user-resource-summary"))
        .bearer_auth(token)
        .header("X-User-Id", uid)
        .header("X-Domain", domain)
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .map_err(|e| format!("无法连接 WorkBuddy：{e}"))?;
    let body = resp.text().map_err(|_| "WorkBuddy 积分响应无效".to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "WorkBuddy 积分响应无效".to_string())?;
    wb_parse(&v)
}

/// 官网授权：生成一次性 state → 打开默认浏览器 → 轮询授权结果 → 拉个人账号 → 存令牌。
/// 本机登录文件的令牌已加密，无法直接读取，所以走官网这条正规路（和岛仔一致）。
fn wb_oauth_connect() -> Result<(String, String, String, Credits), String> {
    let state_req = client()
        .post(format!("{WB_ORIGIN}/v2/plugin/auth/state?platform=daozai"))
        .header("X-No-Authorization", "true")
        .header("X-No-User-Id", "true")
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .map_err(|_| "无法创建 WorkBuddy 登录请求".to_string())?;
    let raw = state_req.text().map_err(|_| "WorkBuddy 登录响应无效".to_string())?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|_| "WorkBuddy 登录响应无效".to_string())?;
    if v["code"].as_i64() != Some(0) { return Err("WorkBuddy 暂时无法创建登录请求".into()); }
    let data = &v["data"];
    let state = data["state"].as_str().ok_or("官网未返回登录标识")?.to_string();
    let link = data["authUrl"].as_str().ok_or("官网未返回登录地址")?.to_string();
    if !(link.starts_with("https://www.codebuddy.cn/login") || link.starts_with("https://www.workbuddy.cn/login"))
        || !link.contains(&format!("state={state}")) {
        return Err("官网登录地址与请求不匹配".into());
    }
    crate::commands::open_url(link, None)?;

    let poll_url = format!("{WB_ORIGIN}/v2/plugin/auth/token?state={state}");
    let started = std::time::Instant::now();
    let (token, mut uid, mut domain) = loop {
        if started.elapsed() > std::time::Duration::from_secs(600) {
            return Err("WorkBuddy 登录等待超时，请重试".into());
        }
        let resp = client()
            .get(&poll_url)
            .header("X-No-Authorization", "true")
            .header("X-No-User-Id", "true")
            .send();
        let resp = match resp {
            Ok(r) => r,
            Err(_) => { std::thread::sleep(std::time::Duration::from_secs(2)); continue; }
        };
        let body = resp.text().unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        if v["code"].as_i64() == Some(11217) { // 仍在等待用户确认
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        let d = &v["data"];
        let token = d["accessToken"].as_str().filter(|x| !x.is_empty()).ok_or("官网未返回有效授权，请重试")?.to_string();
        if v["code"].as_i64() != Some(0) { return Err("WorkBuddy 授权失败，请重试".into()); }
        let uid = d["uid"].as_str().unwrap_or_default().to_string();
        let domain = d["domain"].as_str().filter(|x| !x.is_empty()).unwrap_or("www.workbuddy.cn").to_string();
        break (token, uid, domain);
    };

    // 拉账号列表，锁定个人账号（企业账号不支持额度查询）
    let accounts = client()
        .get(format!("{WB_ORIGIN}/v2/plugin/accounts"))
        .bearer_auth(&token)
        .header("X-User-Id", &uid)
        .header("X-Domain", &domain)
        .header("Accept", "application/json")
        .send()
        .map_err(|_| "无法读取 WorkBuddy 账号列表".to_string())?
        .text()
        .map_err(|_| "WorkBuddy 账号列表无效".to_string())?;
    let av: serde_json::Value = serde_json::from_str(&accounts).map_err(|_| "WorkBuddy 账号列表无效".to_string())?;
    if let Some(list) = av["data"]["accounts"].as_array() {
        let personal = list.iter().find(|a| {
            a["enterpriseId"].as_str().unwrap_or_default().is_empty()
                && a["isCurrentOneIdEnterprise"] != true
                && (uid.is_empty() || a["uid"].as_str() == Some(uid.as_str()))
        });
        if let Some(a) = personal {
            if let Some(x) = a["uid"].as_str() { uid = x.to_string(); }
        }
    }
    if uid.is_empty() { return Err("未找到 WorkBuddy 个人账号".into()); }
    wb_save_token(&uid, &token, &domain)?;
    let (plan, credits) = wb_query_token(&token, &uid, &domain)?;
    Ok((uid, plan, domain, credits))
}

/* ---------------- 刷新调度 ---------------- */

fn refresh_account(_app: &AppHandle, s: &mut QuotaStore, acc: &Account) {
    let (balance, credits, plan, error) = match acc.provider {
        Provider::DeepSeek => {
            match ds_load(&acc.slot).and_then(|key| ds_query(&key)) {
                Ok(b) => (Some(b), None, String::new(), String::new()),
                Err(e) => (None, None, String::new(), e),
            }
        }
        Provider::WorkBuddy => {
            match wb_token(&acc.slot) {
                Some((token, domain, uid)) => match wb_query_token(&token, &uid, &domain) {
                    Ok((p, c)) => (None, Some(c), p, String::new()),
                    Err(e) => (None, None, String::new(), e),
                },
                None => (None, None, String::new(), "本机已登录 · 点「连接官网」读取积分".into()),
            }
        }
    };
    // 失败保留旧值（岛仔要求：刷新失败不清空，标 stale）
    let prev = s.rows.iter().find(|r| r.account_id == acc.id).cloned();
    let row = QuotaRow {
        account_id: acc.id.clone(),
        provider: acc.provider,
        alias: acc.alias.clone(),
        balance: balance.or_else(|| prev.as_ref().and_then(|r| r.balance.clone())),
        credits: credits.or_else(|| prev.as_ref().and_then(|r| r.credits.clone())),
        plan: if plan.is_empty() { prev.as_ref().map(|r| r.plan.clone()).unwrap_or_default() } else { plan },
        updated_at: if error.is_empty() { now_secs() } else { prev.as_ref().map(|r| r.updated_at).unwrap_or(0) },
        error,
    };
    if let Some(existing) = s.rows.iter_mut().find(|r| r.account_id == acc.id) {
        *existing = row;
    } else {
        s.rows.push(row);
    }
}

fn refresh_all(app: &AppHandle) {
    let mut s = load(app);
    // 本机发现：打开 WorkBuddy 客户端后自动出现额度账号（旧版写死 -ai.info 且读明文令牌，必然失败）
    if let Some((uid, domain)) = wb_local() {
        let slot = wb_slot(&uid);
        let _ = domain; // domain 存进凭据，这里不落盘
        match s.accounts.iter_mut().find(|a| a.provider == Provider::WorkBuddy) {
            Some(acc) => { acc.slot = slot.clone(); acc.alias = "WorkBuddy".into(); }
            None => s.accounts.push(Account {
                id: "wb-local".into(), provider: Provider::WorkBuddy,
                alias: "WorkBuddy".into(), slot: slot.clone(), enabled: true,
            }),
        }
        if wb_token(&slot).is_none() && !s.rows.iter().any(|r| r.provider == Provider::WorkBuddy) {
            s.rows.push(QuotaRow {
                account_id: "wb-local".into(), provider: Provider::WorkBuddy,
                alias: "WorkBuddy".into(), balance: None, credits: None,
                plan: String::new(), updated_at: now_secs(),
                error: "本机已登录 · 点「连接官网」读取积分".into(),
            });
        }
    }
    for acc in s.accounts.clone() {
        if acc.enabled && acc.provider == Provider::WorkBuddy {
            refresh_account(app, &mut s, &acc);
        }
    }
    save(app, &s);
    let _ = app.emit("quota-changed", &s.rows);
}

pub fn init(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || loop {
        refresh_all(&handle);
        std::thread::sleep(std::time::Duration::from_secs(180));
    });
}

/* ---------------- 命令 ---------------- */

#[tauri::command]
pub fn quota_state(app: AppHandle) -> QuotaStore { load(&app) }

#[tauri::command]
pub async fn quota_connect_deepseek(app: AppHandle, alias: String, key: String) -> Result<QuotaStore, String> {
    let key = key.trim().to_string();
    if key.is_empty() || key.chars().any(char::is_whitespace) {
        return Err("请输入有效的 API Key".into());
    }
    // 连接即验证（岛仔 api_quota.rs：先验证再保存）
    let verify_key = key.clone();
    let text = tauri::async_runtime::spawn_blocking(move || ds_query(&verify_key))
        .await
        .map_err(|e| e.to_string())??;
    let slot = sha256_hex(&key);
    let cred = slot.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let entry = keyring::Entry::new("PaneDesk.DeepSeek", &cred).map_err(|_| "无法打开凭据管理器".to_string())?;
        entry.set_password(&key).map_err(|_| "无法安全保存 API Key".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    let mut s = load(&app);
    s.accounts.push(Account {
        id: format!("ds-{}", &slot[..12]),
        provider: Provider::DeepSeek,
        alias: if alias.trim().is_empty() { "DeepSeek".into() } else { alias.trim().into() },
        slot,
        enabled: true,
    });
    s.rows.push(QuotaRow {
        account_id: s.accounts.last().unwrap().id.clone(),
        provider: Provider::DeepSeek,
        alias: s.accounts.last().unwrap().alias.clone(),
        balance: Some(text),
        credits: None,
        plan: String::new(),
        updated_at: now_secs(),
        error: String::new(),
    });
    save(&app, &s);
    let _ = app.emit("quota-changed", &s.rows);
    Ok(s)
}

#[tauri::command]
pub async fn quota_connect_workbuddy(app: AppHandle) -> Result<QuotaStore, String> {
    // 浏览器授权拿到的 uid 才是精准账号标识（本机文件里的 uid 只用于发现）
    let (uid, plan, _domain, credits) =
        tauri::async_runtime::spawn_blocking(wb_oauth_connect).await.map_err(|e| e.to_string())??;
    let mut s = load(&app);
    s.accounts.retain(|a| a.provider != Provider::WorkBuddy);
    s.rows.retain(|r| r.provider != Provider::WorkBuddy);
    s.accounts.push(Account {
        id: "wb-local".into(), provider: Provider::WorkBuddy,
        alias: "WorkBuddy".into(), slot: wb_slot(&uid), enabled: true,
    });
    s.rows.push(QuotaRow {
        account_id: "wb-local".into(), provider: Provider::WorkBuddy,
        alias: "WorkBuddy".into(), balance: None, credits: Some(credits),
        plan, updated_at: now_secs(), error: String::new(),
    });
    save(&app, &s);
    let _ = app.emit("quota-changed", &s.rows);
    Ok(s)
}

#[tauri::command]
pub fn quota_remove(app: AppHandle, id: String) -> QuotaStore {
    let mut s = load(&app);
    if let Some(acc) = s.accounts.iter().find(|a| a.id == id) {
        // 删凭据（DeepSeek）
        if acc.provider == Provider::DeepSeek {
            if let Ok(entry) = ds_credential(&acc.slot) { let _ = entry.delete_credential(); }
        } else if acc.provider == Provider::WorkBuddy {
            if let Ok(entry) = keyring::Entry::new(WB_CRED_SERVICE, &acc.slot) { let _ = entry.delete_credential(); }
        }
    }
    s.accounts.retain(|a| a.id != id);
    s.rows.retain(|r| r.account_id != id);
    save(&app, &s);
    let _ = app.emit("quota-changed", &s.rows);
    s
}

#[tauri::command]
pub async fn quota_refresh(app: AppHandle) -> QuotaStore {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || refresh_all(&handle)).await.ok();
    load(&app)
}
