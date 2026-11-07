//! 异地联机隧道（Windows / 纯用户态）。
//!
//! 两种能力，都基于同一条 iroh（QUIC）连接：
//!
//! 1. **端口无关的 TCP 转发**：朋友连本机任意（白名单内的）端口，就转给房主同端口。
//!    房主开房间时**不需要先知道游戏端口、也不需要先开游戏**。
//! 2. **MC 局域网公告中继**：Minecraft Java「对局域网开放」会往组播
//!    `224.0.2.60:4445` 发 UDP 公告（`MOTD\0[port u16 BE]\0`）；房主这边收下来
//!    转给朋友，朋友再往本机同一组播地址发一次 —— 他的「局域网世界」列表里就会
//!    出现房主的存档，点一下正好走进隧道。
//!    组播在用户态就能 join，**不需要 WinDivert / TUN / 管理员权限**。
//!
//! 数据流：
//! ```text
//! 朋友的 MC →(列表点击)→ <本机IP>:<端口> →(本地 TCP)→ 本进程 →(QUIC 流)→ 房主
//!           →(本地 TCP)→ 127.0.0.1:<同一端口> → 房主的 MC 存档
//! ```
//!
//! 票据 = `pnd2:` + base64url(JSON{ v, addr })，`addr` 是 iroh 的 `EndpointAddr`
//! （EndpointId + relay + 直连地址），自带寻址信息，不依赖 DNS 发现服务。

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, EndpointAddr};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::broadcast;

/// ALPN：固定标识本应用的隧道协议，连错端会直接握手失败
const ALPN: &[u8] = b"panedesk/tunnel/1";
/// 票据版本变了就换前缀，旧票据直接报错而不是"看起来能用但连不上"
const TICKET_PREFIX: &str = "pnd2:";

/// 流类型：每开一条 QUIC 双向流，第一个字节说明这条流要干什么
const STREAM_TCP: u8 = 0x01;
const STREAM_ANNOUNCE: u8 = 0x02;
/// 加入者自报昵称（房主的成员列表靠它显示人名）
const STREAM_IDENT: u8 = 0x03;
const HELLO: u8 = b'P';
/// 昵称长度上限（字节）。够放「用户名@机器名」，也防止被人塞大包
const NAME_MAX: usize = 64;

/// Minecraft Java 的局域网发现组播地址与端口
const MC_MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 2, 60);
const MC_LAN_PORT: u16 = 4445;

/// 房主允许被转发的端口。默认只放行常见游戏端口 + 组播公告里学到的端口，
/// 避免进了房间的人顺手把 3389 / 445 这类系统服务也转走。
const GAME_PORTS: &[u16] = &[25565, 25566, 7777, 7778, 8211, 27015];

/// 等 relay / 打洞就绪的最长时间。超时也继续（局域网内照样能连）
const ONLINE_TIMEOUT: Duration = Duration::from_secs(5);

struct ShareState {
    endpoint: Endpoint,
    ticket: String,
    /// 组播公告广播通道（房主收到 MC 公告 → 转发给所有订阅者）
    announce: broadcast::Sender<Vec<u8>>,
}

struct JoinState {
    endpoint: Endpoint,
    /// 当前已经从公告里学到的端口
    ports: HashSet<u16>,
}

static SHARE: LazyLock<Mutex<Option<ShareState>>> = LazyLock::new(|| Mutex::new(None));
static JOIN: LazyLock<Mutex<Option<JoinState>>> = LazyLock::new(|| Mutex::new(None));
/// 房主放行的端口
static ALLOWED: LazyLock<Mutex<HashSet<u16>>> =
    LazyLock::new(|| Mutex::new(GAME_PORTS.iter().copied().collect()));
/// 朋友侧已经起过 listener 的端口（避免重复 bind）
static LISTENING: LazyLock<Mutex<HashSet<u16>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// 复用同一条 QUIC 连接（多条 TCP 映射成多条流），断了自动重建
static CONN: LazyLock<tokio::sync::Mutex<Option<Connection>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));
/// 房主视角的房间成员（key = 对方的 EndpointId）
static MEMBERS: LazyLock<Mutex<HashMap<String, Member>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct Member {
    name: String,
    /// 连进来的时间（unix ms），界面算「已连多久」
    since: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 默认昵称：Windows 用户名 @ 机器名。**是自报的，不具备认证意义**。
fn default_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    match (user.trim().is_empty(), host.trim().is_empty()) {
        (false, false) => format!("{user}@{host}"),
        (false, true) => user,
        (true, false) => host,
        _ => "PaneDesk".into(),
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MemberInfo {
    /// 对方的 EndpointId（真实身份，改昵称也变不了）
    pub id: String,
    pub name: String,
    /// 连进来的时间（unix ms）
    pub since: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfo {
    pub ticket: String,
    pub endpoint_id: String,
    /// 票据里是否带上了直连地址（false 说明只能靠 relay）
    pub has_direct_addr: bool,
    /// 已经放行的端口（界面上展示"能连哪些"）
    pub allowed_ports: Vec<u16>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct JoinInfo {
    /// 已经在本机开好入口的端口（游戏里连 127.0.0.1:<这些端口>）
    pub ports: Vec<u16>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatus {
    pub sharing: Option<ShareInfo>,
    pub joining: Option<JoinInfo>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct TicketPayload {
    v: u8,
    addr: EndpointAddr,
}

fn encode_ticket(addr: &EndpointAddr) -> Result<String, String> {
    let payload = TicketPayload {
        v: 2,
        addr: addr.clone(),
    };
    let json = serde_json::to_vec(&payload).map_err(|e| format!("票据序列化失败：{e}"))?;
    Ok(format!(
        "{TICKET_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json)
    ))
}

fn decode_ticket(text: &str) -> Result<EndpointAddr, String> {
    let raw = text.trim();
    let body = raw
        .strip_prefix(TICKET_PREFIX)
        .ok_or("票据格式不对（应当以 pnd2: 开头，旧版票据请让对方重开房间）")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(body.trim())
        .map_err(|_| "票据内容损坏，请让对方重新复制一次")?;
    let payload: TicketPayload =
        serde_json::from_slice(&bytes).map_err(|_| "票据内容损坏，请让对方重新复制一次")?;
    if payload.v != 2 {
        return Err(format!("票据版本不支持（v{}），双方 PaneDesk 版本可能不一致", payload.v));
    }
    Ok(payload.addr)
}

fn allowed_ports() -> Vec<u16> {
    let mut v: Vec<u16> = ALLOWED
        .lock()
        .map(|s| s.iter().copied().collect())
        .unwrap_or_default();
    v.sort_unstable();
    v
}

fn allow_port(port: u16) {
    if let Ok(mut set) = ALLOWED.lock() {
        set.insert(port);
    }
}

async fn bind_endpoint() -> Result<Endpoint, String> {
    // ALPN 必须在这里登记：对端握手时会带上它，本端没注册就会直接
    // "peer doesn't support any known protocol" 握手失败。
    let ep = Endpoint::builder(presets::N0)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .map_err(|e| format!("启动隧道失败：{e}"))?;
    let _ = tokio::time::timeout(ONLINE_TIMEOUT, ep.online()).await;
    Ok(ep)
}

// ---------------------------------------------------------------------------
// 组播：MC 局域网公告
// ---------------------------------------------------------------------------

/// 绑 4445 并加入 MC 的组播组。
///
/// 必须 `SO_REUSEADDR`：Minecraft 客户端自己也绑着 4445 收公告，不设重用会
/// bind 冲突。Windows 上多个 socket 绑同一 UDP 端口时，**组播包会发给所有
/// 加入该组的 socket**，所以两边互不影响。
fn bind_multicast_socket() -> std::io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    let addr: SocketAddr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, MC_LAN_PORT));
    sock.bind(&addr.into())?;
    sock.join_multicast_v4(&MC_MULTICAST, &Ipv4Addr::UNSPECIFIED)?;
    sock.set_nonblocking(true)?;
    Ok(sock.into())
}

/// 从公告包里抠出端口：`MOTD\0[port_hi][port_lo]\0`。
///
/// MOTD 是 UTF-8 文本，里面不会有 0x00，所以第一个 0x00 就是分隔符。
fn parse_lan_port(payload: &[u8]) -> Option<u16> {
    let sep = payload.iter().position(|&b| b == 0)?;
    if payload.len() < sep + 3 {
        return None;
    }
    let port = u16::from_be_bytes([payload[sep + 1], payload[sep + 2]]);
    if port == 0 {
        None
    } else {
        Some(port)
    }
}

/// 房主侧：收 MC 公告 → 学走端口 → 广播给所有订阅者。
fn spawn_announce_watcher(tx: broadcast::Sender<Vec<u8>>) {
    tauri::async_runtime::spawn(async move {
        let std_sock = match bind_multicast_socket() {
            Ok(s) => s,
            Err(e) => {
                // 4445 被独占也算正常（有些安全软件会抢），报一句就不再重试
                eprintln!("[tunnel] 组播 4445 绑定失败，局域网公告不会转发：{e}");
                return;
            }
        };
        let sock = match UdpSocket::from_std(std_sock) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[tunnel] 组播 socket 初始化失败：{e}");
                return;
            }
        };
        let mut buf = vec![0u8; 1500];
        loop {
            let Ok((n, _from)) = sock.recv_from(&mut buf).await else {
                return;
            };
            let payload = &buf[..n];
            if let Some(port) = parse_lan_port(payload) {
                // 公告里出现过的端口自动放行（MC「对局域网开放」的端口是随机的）
                allow_port(port);
            }
            let _ = tx.send(payload.to_vec());
        }
    });
}

/// 朋友侧：订阅房主的公告，收到就往本机组播地址再发一次。
async fn run_announce_subscriber(ep: Endpoint, addr: EndpointAddr) {
    let sock = {
        let std_sock = match bind_multicast_socket() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[tunnel] 本机组播 4445 不可用，游戏里不会自动出现：{e}");
                return;
            }
        };
        match UdpSocket::from_std(std_sock) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[tunnel] 组播 socket 初始化失败：{e}");
                return;
            }
        }
    };
    let dest = SocketAddr::from((MC_MULTICAST, MC_LAN_PORT));

    loop {
        // 房间已经退了 → 直接收工，别无限重连（否则 stderr 会被刷屏、还占着 endpoint）
        if ep.is_closed() {
            return;
        }
        let conn = match shared_conn(&ep, &addr).await {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[tunnel] 公告订阅连不上房主：{e}");
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        let Ok((mut send, mut recv)) = conn.open_bi().await else {
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };
        // 订阅请求：类型 + HELLO（QUIC 流懒创建，必须先发数据）
        if send.write_all(&[STREAM_ANNOUNCE, HELLO]).await.is_err() {
            continue;
        }

        // 帧格式：u16 长度（BE）+ 原始公告包
        loop {
            let mut len_buf = [0u8; 2];
            if recv.read_exact(&mut len_buf).await.is_err() {
                break; // 断开 → 外层重连
            }
            let len = u16::from_be_bytes(len_buf) as usize;
            if len == 0 || len > 1400 {
                break;
            }
            let mut payload = vec![0u8; len];
            if recv.read_exact(&mut payload).await.is_err() {
                break;
            }
            if let Some(port) = parse_lan_port(&payload) {
                ensure_listener(ep.clone(), addr.clone(), port);
            }
            let _ = sock.send_to(&payload, dest).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

// ---------------------------------------------------------------------------
// TCP 转发
// ---------------------------------------------------------------------------

/// 一条 TCP ↔ 一条 QUIC 双向流的对接（`send` 负责上行，`recv` 负责下行）。
async fn bridge_tcp_stream(
    tcp: TcpStream,
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
) {
    let _ = tcp.set_nodelay(true);
    let (mut tcp_r, mut tcp_w) = tcp.into_split();

    let up = tauri::async_runtime::spawn(async move {
        let _ = tokio::io::copy(&mut tcp_r, &mut send).await;
        let _ = send.finish();
    });
    let down = tauri::async_runtime::spawn(async move {
        let _ = tokio::io::copy(&mut recv, &mut tcp_w).await;
    });
    let _ = up.await;
    let _ = down.await;
}

/// 房主侧：每条入站流按第一个字节分流（TCP 转发 / 公告订阅 / 自报昵称）。
async fn serve_connection(conn: Connection, announce: broadcast::Sender<Vec<u8>>) {
    let peer = conn.remote_id().to_string();
    loop {
        let Ok((mut send, mut recv)) = conn.accept_bi().await else {
            break;
        };
        let mut kind = [0u8; 1];
        if recv.read_exact(&mut kind).await.is_err() {
            continue;
        }
        match kind[0] {
            STREAM_IDENT => {
                // 昵称帧：u16 长度 + UTF-8。读坏了就当没报过，不影响其它流
                let mut len_buf = [0u8; 2];
                if recv.read_exact(&mut len_buf).await.is_ok() {
                    let len = u16::from_be_bytes(len_buf) as usize;
                    if len > 0 && len <= NAME_MAX {
                        let mut buf = vec![0u8; len];
                        if recv.read_exact(&mut buf).await.is_ok() {
                            let name = String::from_utf8_lossy(&buf).trim().to_string();
                            if let Ok(mut m) = MEMBERS.lock() {
                                m.insert(
                                    peer.clone(),
                                    Member {
                                        name: if name.is_empty() {
                                            "未命名".into()
                                        } else {
                                            name
                                        },
                                        since: now_ms(),
                                    },
                                );
                            }
                        }
                    }
                }
                let _ = send.finish();
            }
            STREAM_TCP => {
                let mut port_buf = [0u8; 2];
                if recv.read_exact(&mut port_buf).await.is_err() {
                    continue;
                }
                let port = u16::from_be_bytes(port_buf);
                let allowed = ALLOWED
                    .lock()
                    .map(|s| s.contains(&port))
                    .unwrap_or(false);
                if !allowed {
                    eprintln!("[tunnel] 拒绝转发未放行的端口 {port}");
                    let _ = send.finish();
                    continue;
                }
                let Ok(tcp) = TcpStream::connect(("127.0.0.1", port)).await else {
                    eprintln!("[tunnel] 本机 {port} 连不上（服务还没开？）");
                    let _ = send.finish();
                    continue;
                };
                tauri::async_runtime::spawn(async move {
                    bridge_tcp_stream(tcp, send, recv).await;
                });
            }
            STREAM_ANNOUNCE => {
                // 订阅 MC 局域网公告：把广播通道里的包逐帧写给对方
                let mut rx = announce.subscribe();
                tauri::async_runtime::spawn(async move {
                    loop {
                        match rx.recv().await {
                            Ok(payload) => {
                                let len = payload.len() as u16;
                                if send.write_all(&len.to_be_bytes()).await.is_err() {
                                    return;
                                }
                                if send.write_all(&payload).await.is_err() {
                                    return;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(_) => return,
                        }
                    }
                });
            }
            _ => {
                let _ = send.finish();
            }
        }
    }
    // 连接断开 → 从成员列表移除（房主看到的就是「谁还在」）
    if let Ok(mut m) = MEMBERS.lock() {
        m.remove(&peer);
    }
}

/// 拿一条可用的 QUIC 连接（旧的已关闭就重连）。
async fn shared_conn(ep: &Endpoint, addr: &EndpointAddr) -> Result<Connection, String> {
    let mut guard = CONN.lock().await;
    if let Some(conn) = guard.as_ref() {
        if conn.close_reason().is_none() {
            return Ok(conn.clone());
        }
    }
    let conn = ep
        .connect(addr.clone(), ALPN)
        .await
        .map_err(|e| format!("连不上对方（打洞和 relay 都失败了）：{e}"))?;
    *guard = Some(conn.clone());
    Ok(conn)
}

/// 朋友侧：给某个端口起一个本地入口（幂等）。
///
/// 绑 `0.0.0.0` 而不是 `127.0.0.1`：MC 从组播公告里拿到的服务器地址是**本机
/// 网卡 IP**（公告包的源地址），只绑回环会连不上。
fn ensure_listener(ep: Endpoint, addr: EndpointAddr, port: u16) {
    {
        let Ok(mut set) = LISTENING.lock() else { return };
        if !set.insert(port) {
            return;
        }
    }
    tauri::async_runtime::spawn(async move {
        let listener = match TcpListener::bind(("0.0.0.0", port)).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[tunnel] 本地 {port} 端口开不了入口：{e}");
                if let Ok(mut set) = LISTENING.lock() {
                    set.remove(&port);
                }
                return;
            }
        };
        if let Ok(mut st) = JOIN.lock() {
            if let Some(j) = st.as_mut() {
                j.ports.insert(port);
            }
        }
        loop {
            // 每秒醒一次：房间退了就退出，把端口让出来
            match tokio::time::timeout(Duration::from_secs(1), listener.accept()).await {
                Ok(Ok((tcp, _peer))) => {
                    let ep = ep.clone();
                    let addr = addr.clone();
                    tauri::async_runtime::spawn(async move {
                        let conn = match shared_conn(&ep, &addr).await {
                            Ok(c) => c,
                            Err(e) => {
                                eprintln!("[tunnel] connect failed: {e}");
                                return;
                            }
                        };
                        let Ok((mut send, recv)) = conn.open_bi().await else {
                            return;
                        };
                        if send.write_all(&[STREAM_TCP]).await.is_err() {
                            return;
                        }
                        if send.write_all(&port.to_be_bytes()).await.is_err() {
                            return;
                        }
                        bridge_tcp_stream(tcp, send, recv).await;
                    });
                }
                Ok(Err(_)) => return,
                Err(_) => {
                    let alive = JOIN.lock().map(|j| j.is_some()).unwrap_or(false);
                    if !alive {
                        if let Ok(mut set) = LISTENING.lock() {
                            set.remove(&port);
                        }
                        return;
                    }
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

fn share_info(ep: &Endpoint, ticket: String) -> ShareInfo {
    let addr = ep.addr();
    // 先落到局部变量：`addr` 在函数末尾析构，直接写在结构体里会被借用检查拦住
    let has_direct = addr.ip_addrs().next().is_some();
    ShareInfo {
        ticket,
        endpoint_id: ep.id().to_string(),
        has_direct_addr: has_direct,
        allowed_ports: allowed_ports(),
    }
}

/// 开房间：建 endpoint、生成票据、开始转发 MC 局域网公告。
///
/// **不需要本机已开游戏**：房间可以先建好，等你进游戏点「对局域网开放」，
/// 公告一出现就会被转发过去。
#[tauri::command]
pub async fn tunnel_share_start() -> Result<ShareInfo, String> {
    if SHARE.lock().map(|s| s.is_some()).unwrap_or(false) {
        return Err("房间已经开着了".into());
    }
    let ep = bind_endpoint().await?;
    let addr = ep.addr();
    eprintln!("[tunnel] share addr = {addr:?}");
    let ticket = encode_ticket(&addr)?;

    let (tx, _rx) = broadcast::channel::<Vec<u8>>(64);
    spawn_announce_watcher(tx.clone());

    let accept_ep = ep.clone();
    let accept_tx = tx.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let Some(accepting) = accept_ep.accept().await else {
                return;
            };
            let Ok(conn) = accepting.await else {
                continue;
            };
            let tx = accept_tx.clone();
            tauri::async_runtime::spawn(async move {
                serve_connection(conn, tx).await;
            });
        }
    });

    let info = share_info(&ep, ticket.clone());
    if let Ok(mut guard) = SHARE.lock() {
        *guard = Some(ShareState {
            endpoint: ep,
            ticket,
            announce: tx,
        });
    }
    Ok(info)
}

/// 手动放行一个端口（独立服务端 25565 之类不走组播公告，需要用户点一下）。
#[tauri::command]
pub fn tunnel_allow_port(port: u16) -> Vec<u16> {
    allow_port(port);
    allowed_ports()
}

#[tauri::command]
pub async fn tunnel_share_stop() -> Result<(), String> {
    let state = SHARE.lock().ok().and_then(|mut s| s.take());
    if let Some(state) = state {
        drop(state.announce);
        state.endpoint.close().await;
    }
    if let Ok(mut m) = MEMBERS.lock() {
        m.clear();
    }
    Ok(())
}

/// 房主的成员列表：谁还在房间里、什么时候进来的。
///
/// 昵称是**对方自报**的，仅供辨认；真正区分身份看 `id`（对方的 EndpointId）。
#[tauri::command]
pub fn tunnel_members() -> Vec<MemberInfo> {
    let mut list: Vec<MemberInfo> = MEMBERS
        .lock()
        .map(|m| {
            m.iter()
                .map(|(id, mem)| MemberInfo {
                    id: id.clone(),
                    name: mem.name.clone(),
                    since: mem.since,
                })
                .collect()
        })
        .unwrap_or_default();
    list.sort_by_key(|m| m.since);
    list
}

/// 进房间：连上房主、报上昵称、订阅公告，并预开常见游戏端口的本地入口。
#[tauri::command]
pub async fn tunnel_join(ticket: String, name: Option<String>) -> Result<JoinInfo, String> {
    if JOIN.lock().map(|s| s.is_some()).unwrap_or(false) {
        return Err("已经在房间里了".into());
    }
    let addr = decode_ticket(&ticket)?;

    let ep = bind_endpoint().await?;
    if let Ok(mut guard) = CONN.try_lock() {
        *guard = None;
    }

    // 主动连一次：既确认房间还在（房主关了就立刻报错，而不是等用户点游戏才发现），
    // 也把昵称报给房主 —— 房主的成员列表靠这条 IDENT 流。
    let conn = tokio::time::timeout(Duration::from_secs(20), shared_conn(&ep, &addr))
        .await
        .map_err(|_| "连接房间超时：房主可能已经关了房间".to_string())??;

    let mut me = name.unwrap_or_default().trim().to_string();
    if me.is_empty() {
        me = default_name();
    }
    // 按字符裁到 64 字节以内（UTF-8 中文一个字 3 字节，不能直接按字节切）
    while me.len() > NAME_MAX {
        me.pop();
    }
    if let Ok((mut send, _recv)) = conn.open_bi().await {
        let bytes = me.as_bytes();
        let _ = send.write_all(&[STREAM_IDENT]).await;
        let _ = send.write_all(&(bytes.len() as u16).to_be_bytes()).await;
        let _ = send.write_all(bytes).await;
        let _ = send.finish();
    }

    if let Ok(mut set) = LISTENING.lock() {
        set.clear();
    }
    if let Ok(mut guard) = JOIN.lock() {
        *guard = Some(JoinState {
            endpoint: ep.clone(),
            ports: HashSet::new(),
        });
    }

    // 独立服务端不会发公告，先把常见游戏端口准备好
    for port in GAME_PORTS {
        ensure_listener(ep.clone(), addr.clone(), *port);
    }
    // 公告订阅（MC「对局域网开放」的随机端口靠它自动补）
    {
        let ep = ep.clone();
        let addr = addr.clone();
        tauri::async_runtime::spawn(async move {
            run_announce_subscriber(ep, addr).await;
        });
    }

    // 给 listener 一点时间 bind 完，再把当前端口列表回给界面
    tokio::time::sleep(Duration::from_millis(250)).await;
    let ports = JOIN
        .lock()
        .ok()
        .and_then(|j| j.as_ref().map(|s| {
            let mut v: Vec<u16> = s.ports.iter().copied().collect();
            v.sort_unstable();
            v
        }))
        .unwrap_or_default();
    Ok(JoinInfo { ports })
}

#[tauri::command]
pub async fn tunnel_join_stop() -> Result<(), String> {
    let state = JOIN.lock().ok().and_then(|mut s| s.take());
    if let Some(state) = state {
        if let Ok(mut conn) = CONN.try_lock() {
            *conn = None;
        }
        state.endpoint.close().await;
    }
    if let Ok(mut set) = LISTENING.lock() {
        set.clear();
    }
    Ok(())
}

#[tauri::command]
pub fn tunnel_status() -> TunnelStatus {
    let sharing = SHARE.lock().ok().and_then(|s| {
        s.as_ref().map(|st| share_info(&st.endpoint, st.ticket.clone()))
    });
    let joining = JOIN.lock().ok().and_then(|s| {
        s.as_ref().map(|j| {
            let mut ports: Vec<u16> = j.ports.iter().copied().collect();
            ports.sort_unstable();
            JoinInfo { ports }
        })
    });
    TunnelStatus {
        sharing,
        joining,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// SHARE / JOIN / MEMBERS 都是全局状态，测试必须串行跑
    static TEST_GUARD: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 本机起一个 echo 服务，模拟"房主那边开着的游戏服务"
    fn spawn_echo_server() -> u16 {
        let (tx, rx) = std::sync::mpsc::channel::<u16>();
        tauri::async_runtime::spawn(async move {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind echo");
            let port = listener.local_addr().expect("echo addr").port();
            let _ = tx.send(port);
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                tauri::async_runtime::spawn(async move {
                    let mut buf = [0u8; 256];
                    loop {
                        match sock.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                if sock.write_all(&buf[..n]).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                });
            }
        });
        rx.recv_timeout(Duration::from_secs(5)).expect("echo 没起来")
    }

    #[test]
    fn parses_mc_lan_announcement() {
        // MOTD\0 + port(53219) + \0
        let mut pkt = b"[MOTD]Steve's world[/MOTD][AD]25565[/AD]".to_vec();
        pkt.push(0);
        pkt.extend_from_slice(&53219u16.to_be_bytes());
        pkt.push(0);
        assert_eq!(parse_lan_port(&pkt), Some(53219));
        assert_eq!(parse_lan_port(b"garbage"), None);
    }

    /// 端到端：开房间 → 拿票据 → 朋友侧起入口 → 数据能往返。
    ///
    /// 两个 endpoint 都在本进程里，走真实 QUIC 握手（优先直连）。验证票据编解码、
    /// 端口协商、房主侧转发、双向流对接。
    ///
    /// 注意：**不能在两端用同一个端口** —— 同机测试时朋友侧如果也绑 echo 的端口
    /// 会 bind 冲突（真实跨机场景两端各占各的），所以这里朋友侧手工绑一个随机端口。
    #[test]
    fn tunnel_roundtrip_over_loopback() {
        let _g = serial();
        tauri::async_runtime::block_on(async {
            let echo_port = spawn_echo_server();
            allow_port(echo_port);

            let share = tunnel_share_start().await.expect("开房间失败");
            let host_addr = decode_ticket(&share.ticket).expect("解票据");

            let ep = bind_endpoint().await.expect("朋友侧 endpoint");
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("朋友侧入口");
            let entry = listener.local_addr().expect("入口地址").port();

            let ep2 = ep.clone();
            let addr2 = host_addr.clone();
            tauri::async_runtime::spawn(async move {
                while let Ok((tcp, _)) = listener.accept().await {
                    let ep3 = ep2.clone();
                    let addr3 = addr2.clone();
                    tauri::async_runtime::spawn(async move {
                        let Ok(conn) = shared_conn(&ep3, &addr3).await else {
                            return;
                        };
                        let Ok((mut send, recv)) = conn.open_bi().await else {
                            return;
                        };
                        if send.write_all(&[STREAM_TCP]).await.is_err() {
                            return;
                        }
                        if send.write_all(&echo_port.to_be_bytes()).await.is_err() {
                            return;
                        }
                        bridge_tcp_stream(tcp, send, recv).await;
                    });
                }
            });

            let mut sock = TcpStream::connect(("127.0.0.1", entry))
                .await
                .expect("连朋友侧入口");
            sock.write_all(b"ping-tunnel").await.expect("写");
            let mut buf = [0u8; 11];
            tokio::time::timeout(Duration::from_secs(15), sock.read_exact(&mut buf))
                .await
                .expect("等回包超时（隧道没通）")
                .expect("读回包");
            assert_eq!(&buf, b"ping-tunnel", "回包内容和发出去的不一致");

            ep.close().await;
            tunnel_share_stop().await.expect("share stop");
        });
    }

    /// 房主的成员列表：加入者出现 → 退出后消失。
    #[test]
    fn members_track_join_and_leave() {
        let _g = serial();
        tauri::async_runtime::block_on(async {
            let share = tunnel_share_start().await.expect("开房间");
            let _join = tunnel_join(share.ticket.clone(), Some("测试机".into()))
                .await
                .expect("进房间");

            let mut seen = false;
            for _ in 0..60 {
                if tunnel_members().iter().any(|m| m.name == "测试机") {
                    seen = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(seen, "房主应该能看到加入者");

            tunnel_join_stop().await.expect("退房间");
            let mut gone = false;
            for _ in 0..40 {
                if tunnel_members().is_empty() {
                    gone = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(gone, "退房间后成员应该从列表里消失");

            tunnel_share_stop().await.expect("关房间");
        });
    }
}
