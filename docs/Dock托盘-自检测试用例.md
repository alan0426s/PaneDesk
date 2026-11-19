# Dock 托盘「部分电脑不生效」自检测试用例

> 给对方智能体用：按顺序跑，记录每条结果，最后按「决策树」定位是哪一层断了。
> 这个项目 Windows 11 25H2 下 **BitDock 的 `ToolbarWindow32 + ReadProcessMemory` 已经失效**，
> 托盘数据只走 UIA（`src-tauri/src/tray_ui.rs`）＋注册表 `NotifyIconSettings`。
> 不要再自己碰 `Shell_TrayWnd`，也不要研究「实时托盘图标」（已实测封死）。

---

## 0. 什么算「生效」

Dock 右侧系统区 `[tray][status][clock][bell]` 里的 **tray** 是入口，点它弹的是独立托盘面板：

- 面板能弹出，且里面列出当前系统托盘里的应用图标（`src/traypanel/TrayPanelApp.vue` 调 `tray_icons`）；
- 左键点击图标能唤起对应应用，右键能弹原生菜单；
- 数量与 Windows 自己的托盘溢出面板一致（允许 ±1 的容差，见 TC-05）。

只出现「入口按钮能点」但面板空白 / 报「监听失败」/ 图标数明显少，都算**不生效**。

---

## 1. 环境采集（必做，先跑这一步）

| 编号 | 采集项 | 命令 / 位置 | 记录 |
| --- | --- | --- | --- |
| ENV-1 | Windows 版本 | `winver` | 例：Windows 11 25H2 (build 26100.xxxx) |
| ENV-2 | 是否多屏 | 设置 → 系统 → 屏幕 | 屏数、每屏分辨率 / 缩放 |
| ENV-3 | 语言 / 区域 | `Get-Culture` | zh-CN / en-US 等 |
| ENV-4 | 第三方任务栏软件 | 任务管理器启动项 | 是否装了 BitDock / ExplorerPatcher / StartAllBack / 360 / 火绒 |
| ENV-5 | Explorer 是否重启过 | 重启资源管理器后再测一次 | 前后是否变化 |
| ENV-6 | 应用版本与启动方式 | 设置 → 关于；是否管理员运行 | dev / 安装包、_elevated |
| ENV-7 | 是否开启接管任务栏 | 设置里 `taskbarTakeover` | 开 / 关 |

> ENV-4 很关键：**火绒 / 360 会拦 UIA 跨进程访问**，表现就是面板空白但不报错。

---

## 2. 测试用例

### TC-01 探针：UIA 能不能看到托盘按钮

```bash
cargo test --bin desk dump_tray_items -- --nocapture
```

- **预期**：输出以 `items=` 开头，后面每行是一个托盘项，带 `AutomationId=NotifyItemIcon`、名称、矩形。
- **失败分支**：
  - 输出 `items=0` → 跳 TC-02（宿主结构变了）与 TC-04（权限）。
  - panic / COM 初始化失败 → 跳 TC-04。
  - 有条目但名字全是空 → 跳 TC-03（注册表）。

### TC-02 宿主结构核对

```bash
cargo test --bin desk dump_tray_uia -- --nocapture
```

- **预期**：能看到 `Shell_TrayWnd`（或 `TopLevelWindowForOverflowXamlIsland`）下的 `Composition.DesktopWindowContentBridge`，其子元素带 `AutomationId="NotifyItemIcon"`。
- **注意**：判据是 **`NotifyItemIcon`**，不是 `SystemTray.NormalButton`。
- **失败**：说明这个系统的托盘宿主树结构不同，需要把探针完整输出贴回，按实际树补一层宿主查找。

### TC-03 注册表身份记录

```bash
reg query "HKCU\Control Panel\NotifyIconSettings" /s
```

- **预期**：每个常驻托盘应用有子键，含 `ExecutablePath` / `IsPromoted` / `UID` / `IconGuid` / `IconSnapshot`。
- **失败分支**：
  - 键存在但 `ExecutablePath` 大小写与 Dock 磁贴路径不一致 → 这是已知坑：去重必须按 `(exe, uid, guid, 实时矩形)`，不能只按 exe 路径。
  - `IconSnapshot` 对应的 PNG 是黑白的（如 QQ 未登录）→ 代码里 `is_monochrome_png` 会改走 `exe_icon_data_url` 品牌图，属预期。
  - 键完全不存在 → 这个应用没注册系统托盘，不是我们的 bug。

### TC-04 UIA 权限 /  STA 线程

- 前提：`tray_ui.rs` 的 UIA worker 必须是 **STA**；MTA 必死锁。
- 步骤：
  1. 管理员身份再跑一次 TC-01；
  2. 退出火绒 / 360 的实时防护后再跑一次；
  3. 在设置里关掉「接管系统任务栏」再跑一次。
- **预期**：至少一种情况下 `items=` 数量正常。
- **判定**：如果只有关掉安全软件才正常，结论是**第三方拦 UIA**，不是代码问题；不要试图换实现。

### TC-05 数量与系统托盘对齐（溢出窗）

```bash
cargo test --bin desk dump_tray_overflow -- --nocapture       # 短暂展开，读完自动收起
cargo test --bin desk hold_tray_overflow -- --nocapture       # 保持展开 15 秒，供截图
```

- **步骤**：跑 `hold_tray_overflow`，立刻截图 Windows 右下角溢出面板。
- **预期**：`opened=` 开头的探针输出，列出的名字与截图一一对应。
- **已知坑**：溢出窗里按钮的 `CurrentBoundingRectangle` 可能是 `(0,0,0,0)`，这种情况仍能点（走 Invoke）；显式动作前先 Invoke chevron 让 Explorer 懒建 UI。
- **失败**：一条 notify 记录 ≠ 一个图标；按 `(exe,uid,guid,rect)` 去重后再数。

### TC-06 面板能弹出但不显示图标

- 步骤：点 Dock 的 tray 入口 → 看 `src/traypanel/TrayPanelApp.vue` 是否成功 `invoke('tray_icons')`。
- **预期**：1.5s 内返回；超时代码会留空图标（见 `tray_ui.rs` 的「最多等 1.5s」注释）。
- **失败**：说明 UIA worker 卡住 → 回 TC-04；或面板窗口被关掉 → 检查 `tray-panel` 窗口是否注册在 capabilities。

### TC-07 左键 / 右键动作

- 步骤：面板内分别左键、右键一个图标。
- **预期**：左键走 `Invoke()`；右键走 `IUIAutomationElement3::ShowContextMenu()`。点完鼠标位置要回到原位。
- **失败**：右键没菜单但左键正常 → 该系统右键需要 shell 回调消息（`uCallbackMessage`，tray-icon=6002 / OpenVPN=0x8001）路径，走 `Shell_NotifyIconGetRect` + `WindowFromPoint` 校验 `TrayNotify` 的兜底，不要强改 UIA。

### TC-08 多屏

- 步骤：每块屏各有 Dock（需开「副屏也显示 Dock」），分别点各自 tray 入口。
- **预期**：弹出来的面板属于被点的那条 Dock，图标列表一致。
- **失败**：若副屏面板跑到主屏，是 `*_show` 类命令没注入 window 取 label（项目铁律）：检查命令是否用 `window.label()` 定位并按该屏工作区钳制。

### TC-09 原生托盘接管（仅 `taskbarTakeover` 开启时）

- 组件进程：`%LOCALAPPDATA%\Programs\AirDeck\AirDeck.NativeTrayLab.exe --desktop-widget --owner <pid> --glass 0 --options-icon 0 --merge-dock 0 --hide-taskbar 0 --app-icons-only 0`，cwd 必须是安装目录（`CREATE_NO_WINDOW` + stdin/stdout 管道）。
- **预期**：stdout 依次出现 `POSITION x y`、`READY <hwnd>`、`SIZE w h`；`tray-widget.json` 有锚点（相对组件窗固定 `(12,32)`）。
- **禁止**：不要 kill 组件进程判断状态（任务栏跑到负坐标是预期行为）；不要复制那个 289MB 二进制。

### TC-10 重启后复现

- 步骤：重启应用 → 重启 Explorer → 再重启应用，各跑一次 TC-01。
- **预期**：结果一致。
- **失败**：说明是 Explorer 启动顺序导致 UIA 树还没建好；`tray_ui.rs` 的 worker 启动有重试/延迟，把探针输出贴回即可。

---

## 3. 决策树

```
TC-01 items=0
├─ TC-02 宿主树里没有 NotifyItemIcon → 系统版本差异，需要补宿主查找（贴探针输出）
├─ TC-04 关安全软件后正常 → 第三方拦 UIA，非代码问题，保持现状
└─ TC-03 注册表也没记录 → 对方应用没注册系统托盘，非我方问题

TC-01 有 items，但面板空白
├─ TC-06 tray_icons 超时 → UIA worker 卡死 / 非 STA
└─ capabilities 没注册 tray-panel 窗口 → 补窗口 label

TC-01/05 数量对不上
└─ 按 (exe,uid,guid,实时矩形) 去重；一条 notify 记录不等于一个图标

右键不弹菜单
└─ 走 shell 回调消息兜底路径，不要硬改 UIA

原生托盘不显示
└─ 仅当 taskbarTakeover 开启才相关；核对 AirDeck 进程参数 / cwd / stdout
```

---

## 4. 已知死路（不要再调研）

1. **实时托盘图标取不到**：`Shell_NotifyIconGetRect` 只给矩形；UIA 只给名字 + 矩形；注册表 `IconSnapshot` 不刷新；`WM_GETICON` 全 0；抓屏没有 alpha，注入 explorer 会被杀软报。**用户 2026-11-13 已决定保持现状。**
2. **BitDock 的 `ToolbarWindow32 + ReadProcessMemory`** 在 25H2 已失效。
3. **不要自己接管 `Shell_TrayWnd`**：自研方案三轮都被否，原生托盘只托管 AirDeck 组件进程。
4. **不要只按 exe 路径去重**：大小写不同会命中同一个矩形。

---

## 5. 回报模板（贴给主开发者）

```text
Windows：__________（build __________）
多屏：___ 块，缩放 ___%
安全软件：__________
taskbarTakeover：开 / 关

TC-01 dump_tray_items 输出：
<整段贴出>
TC-02 dump_tray_uia 输出（若有）：
<整段贴出>
TC-03 注册表相关子键数：___，示例：
<贴 1~2 条 ExecutablePath / IsPromoted / UID>
TC-05 溢出截图 / 探针输出：
<贴出>
TC-06 面板是否空白：是 / 否；tray_icons 耗时：___ ms
TC-07 左键 ___ / 右键 ___

结论：卡在 ___ 层（UIA 可见性 / 身份匹配 / 面板渲染 / 动作 / 原生托盘）
```
