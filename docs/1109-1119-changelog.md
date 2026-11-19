# PaneDesk 更新明细 · 11.09 — 11.19

> 由 git 提交扫描生成。范围：`1b41fa8`(11-09) → `6370933`(11-19)，共 6 次提交。
> 说明：`58f1049` / `6370933` 两次提交里含 `.tmp-build/` 构建产物（非源码），下表已剔除，只统计源码改动。

## 提交概览

| 提交 | 日期 | 主题 | 源码规模 |
|---|---|---|---|
| `1b41fa8` | 11-09 17:38 | 原生托盘操作 | 16 文件 +909 −11 |
| `1de9ac2` | 11-13 15:54 | 灵动岛更新 / Dock 优化 / 一批新面板 | 73 文件 +9295 −1607 |
| `7a79575` | 11-13 17:37 | 托盘图标改用应用初始图标 | 1 文件 +301 −11 |
| `5dedbaf` | 11-16 09:51 | 未读小红点 | 11 文件 +765 −94 |
| `58f1049` | 11-18 15:05 | bug 修复 / 桌面小组件 / 快捷键管理 | 164 文件 +9309 −968 |
| `6370933` | 11-19 12:02 | 闹钟 / 一键整理 / 部分设置 | 94 文件 +2567 −518 |

---

## 一、新增功能

### 11.09 · 原生托盘操作
- **原生托盘挂件**：新增 `src-tauri/src/native_tray.rs`、`src/tray/TrayWidget.vue`、`src/tray/tray.css`，系统托盘可直接交互，`tray-widget.html` 入口 + `vite.config.ts` multi-entry。
- **Dock 右键菜单增强**：`src-tauri/src/dockmenu.rs` +82 行，`src/dockmenu/menu.css` 新增。

### 11.13 · 一批新面板 + 灵动岛 / Dock 大改
- **开始菜单**：`src-tauri/src/start_menu.rs` + `src/start/StartApp.vue` / `start.css`；固定项由 `PIN_SPECS` 决定（`start_menu.rs:279,375`），**不再读 Windows 自带 pins**；7×3 分页网格、真 `<input>` 打字即搜（IME 组字期间回车不当确认）。
- **通知中心**：`src/notice/NoticeApp.vue` + `notice.css`，全部已读 / 清空 / 按应用开关横幅。
- **日历格子**：`src/calendar/CalendarApp.vue`（由 `tray-widget.html` 改名而来）。
- **待办格子**：`src-tauri/src/todo_card.rs` + `src/todocard/TodoCardApp.vue`，按天新增、双击删除。
- **托盘面板**：`src/traypanel/TrayPanelApp.vue` + `traypanel.css`。
- **账户模块**：`src-tauri/src/account.rs`（头像 data URL ≤6MB 兜底首字母圆片）。
- **中庭面板**：`src-tauri/src/atrium_panels.rs`，面板互斥打开避免叠层抢 z 序。
- **共享动效系统**：`src/shared/atrium-motion.css` / `.ts`。
- **灵动岛大改**：`IslandApp.vue` +407 / `island.css` +443；系统监控可排进折叠条、自动隐藏、深浅玻璃主题、通知横幅按应用开关。
- **Dock 深度优化**：`DockApp.vue` +428 / `dock.css` +162。

### 11.13 · 托盘图标
- `src-tauri/src/tray_ui.rs` +301 行，托盘图标改用应用初始图标（不再用旧占位图）。

### 11.16 · 未读小红点
- **红点数据源重写**：`messenger.rs` +273 行。红点数字 = 通知列表里「该应用未读」条数（`messenger.rs:439`），**不用累加计数器**（累加会跟列表实际条数漂移）；已读水位按 exe 记录打开时间（`:156`），早于水位的通知不计入；AUMID → exe 负缓存避免每秒重读注册表。
- **Dock 磁贴红点**：`DockApp.vue` +46、`dock.css`、`dock-magnification.ts`；设置项「显示消息红点」默认关。
- **开始菜单**：`start_menu.rs` +167 行，启动阶段不再建窗 / 不起渲染进程（预热占位）。
- **桌面整理外观**：`LauncherApp.vue` +97、`launcher.css` +148。

### 11.18 · 桌面小组件 + 快捷键管理
- **天气小组件**：`src-tauri/src/weather.rs` +532、`src/cells/widgets/WeatherWidget.vue` +1041。数据源中国气象局 `www.nmc.cn`（免 key），实况 + 7 天预报；最多 5 个地区（`weather.rs:25,465`），与灵动岛共用地区配置；网络请求全在 `spawn_blocking`，不堵主线程。
- **相册小组件**：`src-tauri/src/album.rs` + `AlbumWidget.vue`。单目录不递归，单图 ≤12MB、最多 200 张（`album.rs:17,18`），按修改时间倒序 + 前端轮播。
- **倒计时小组件**：`src/cells/widgets/CountdownWidget.vue`，起始日期可不填（默认今天往前 30 天算进度）。
- **快捷键管理页**：`src/views/ShortcutSettings.vue`；7 个全局槽位，`commands.rs::apply_all`（`:948`）一次变更全量重注册，避免 `unregister_all` 把其它键静默注销。
- **对齐辅助线**：`src-tauri/src/snap_guides.rs` + `src/snapguides/guides-main.ts` + `snap-guides.html`。
- **搜索格子移除**：配置里历史 search 格子一并清掉（`commands.rs`），避免桌面留空壳窗口。

### 11.19 · 闹钟 + 一键整理
- **桌面闹钟**：`src-tauri/src/alarm.rs` +328、`src/alarm/AlarmApp.vue` + `alarm.css` + `AlarmSettings.vue`。按「周几 + 时间」定时弹独立窗口（动画 + 标题 + 再等一会儿 / 关闭）；配置存 `alarms.json`；深浅两套新拟态（`alarm.rs:14,40`）；贪睡 1–30 分钟、默认 5（`:33,57`）；守护线程按 id+日期去重（同一天不重复响）。
- **一键整理**：`src-tauri/src/tidy.rs` +255、`src/views/TidySettings.vue` +389。四个命令：`desktop_tiles`（`:58` 扫描桌面根目录，不递归）、`tidy_add_tiles`（`:95` 批量放进 Dock / 桌面整理）、`tidy_replace_dock`（`:166`）、`tidy_assign_group`（`:200` 归到某分类，可新建）。「未分类」为内置桶，不能改名 / 删除。
- **Dock 设置扩展**：`DockSettings.vue` +38；内置图标（开始 / 桌面整理 / 计算器）只能隐藏不能删，`FIXED_TILE_KINDS`（`dock-config.ts:20`）前后端同步。

---

## 二、Bug 修复（挑影响观感的）

| 现象 | 根因 | 修法 / 证据 |
|---|---|---|
| 两块面板叠一起抢 z 序，窗口显示了却是空的 | 打开前没让其它面板让位 | `atrium_panels.rs` 统一互斥前置；置顶窗口必须先脱离桌面 owner |
| 原生拖动松手后 Dock 弹回原位，像「拖不动」 | 拖动循环吞掉 WebView 的 pointerup | 拖动中不 hide，避免闪一下（`1de9ac2` 注释） |
| 全量扫描把用户好好的磁贴误删 | 前后端各按索引删一遍、抢同一个下标 | 前端不再按索引删，父目录还在就不算失效 |
| 隐藏 Dock 时悬在离屏幕底四五十px 半空 | UI 还没重算就按旧工作区定位 | 隐藏时直接按屏幕算（`1de9ac2` 注释） |
| 通知红点数字越滚越大 | 混入了没有条数信息的闪烁事件 / 用累加计数器 | 直接数未读列表，闪烁事件不计（`messenger.rs:440`） |
| 企业微信只报「提醒几次」，常驻角标误导 | 没有真实未读数仍显示角标 | 默认关「显示消息红点」（`6370933` 注释） |
| 改一个快捷键把其它键静默注销 | `unregister_all` 后没全量重注册 | `apply_all` 全槽位 + 失败回滚旧键不落盘（`commands.rs:945`） |
| 副屏面板被拉回主屏 | 钳制写死主屏工作区 | 一律按注入的 `window` label 取该屏工作区 |
| Dock 缓慢朝一个方向漂 | 整数除法 `wpx/2` 奇数时向下取整，误差累积 | 改浮点居中（`58f1049` 注释） |
| 三个内置 Dock 图标被删掉 | 老配置 / 手改写入非法种类 | `ensure_fixed_tiles` 幂等补齐，隐藏列表只认三种（`dock-config.ts:20`） |
| 闹钟守护线程随窗口 build 失败一起没了 | 线程在窗口创建之后才起 | 守护线程必须先起来；建窗必须在 setup 线程里（`alarm.rs`） |
| 闹钟同一分钟内重复响 | 清了 FIRED 记录，下一轮 tick 按正常匹配重响 | 不清 FIRED，按 id + 日期去重 |
| 设置页草稿写回时冲掉面板大小开关 | 草稿带着旧 `panelScale` | 该行立即落盘，不随草稿写回（`6370933` 注释） |
| 格子固定浅色主题却吃了深色弹窗变量 | 误用 `--dlg-menu-bg` / `--dlg-fg-2` | 格子显式用浅色（`6370933` 注释） |
| 倒计时卡片标题被 `nowrap + ellipsis` 截半截 | 标题不能折行 | 允许折行（`6370933` 注释） |
| 搜索框组件删除后桌面留空壳窗口 | 配置里历史 search 格子没清 | 挂载时清掉历史 search 格子 |

---

*生成时间：2026-11-19 · 数据源：本地 git 仓库*
