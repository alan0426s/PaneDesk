# PaneDesk 更新明细 · 11.20 — 11.24

> 数据源：本地 git 提交 `da6eaef` → `b255a8b`（7 次提交）+ 工作区未提交文件。
> **本期宣传刻意排除音乐 / 音浪相关功能**（另有小瑕疵，待打磨后再单独发）。

## 提交概览

| 提交 | 日期 | 主题 |
|---|---|---|
| `da6eaef` | 11-20 16:29 | 时钟五套皮肤 + 音浪小组件（音浪部分本期不宣传） |
| `d958771` | 11-21 10:16 | 小组件拖拽放大 + 音浪优化（音浪部分不宣传） |
| `a3d65c0` | 11-21 10:42 | 修组件重叠：窗口级避让算法 |
| `bde00eb` | 11-21 11:36 | Dock 三边停靠位置 |
| `b77a853` | 11-21 15:25 | 灵动岛天气 bug、此电脑磁贴、Dock 图标主题、回收站右键清空 |
| `0c083ff` | 11-23 16:29 | 灵动岛大更新（含音乐/音浪，本期只提专注/喝水/额度） |
| `b255a8b` | 11-24 10:40 | 专注喝水、剪贴板预览、图片查看窗、闹钟灵动提示 |
| （未提交） | 11-24 | **C 盘清理**：`disk_clean.rs` + `DiskCleanSettings.vue` |

---

## 一、新增功能（本期收录）

### C 盘清理（工作区未提交，11.24）
- **13 类规则**：`disk_clean.rs::clean_scan`（`:704`）汇总回收站 / 临时文件 / 浏览器缓存 / 应用缓存 / 着色器缓存 / 崩溃报告 / Windows 更新残留 / 旧安装包 / 大体积旧下载 / 久未游玩的游戏 / 旧版 Windows / 休眠文件 / 卸载残留，大项按体积降序。
- **只读扫描**：`measure()`（`:126`）只累加普通文件大小，跳过 symlink / junction；扫描不改任何文件。两档合计 `total_safe` / `total_review`（`:724`）。
- **四道护栏**：顶层保护目录黑名单 `is_protected()`（`:736`，系统根 / Windows / Program Files / 用户目录 / Downloads 本身，逐级检查符号链接）；占用文件跳过不强删；黑名单 + 已安装软件名比对避免误判卸载残留（`:617`）；删除一律 `SHFileOperationW + FOF_ALLOWUNDO` 进回收站（`:791`），`clean_run` 服务端二次校验（`:821`）。
- **动作类单列**：清空回收站 `clean_empty_recycle_bin`（`:887`，系统弹确认）、关休眠 `clean_disable_hibernation`（`:874`，`powercfg /hibernate off`）、Windows.old 只提示不删。
- **前端**：`DiskCleanSettings.vue`，三个 tab（全部 / 可安全清理 / 由你决定）、分类勾选 + 半选、勾选后显示已选体积、底部「清理到回收站」开关。已接入设置导航（`App.vue:47,123`，key `diskclean`）。

### 11.20 · 时钟五套皮肤
- `public/clock-styles/{minimal,paper,glass,neumorph,neon}.html` 五套独立样式页，`ClockApp.vue` 改成**原生组件渲染**（`skinClass` / `frameSrc`，`:111,118`），不再用固定 16:10 iframe 空白；皮肤从配置 `s.style` 读取，亮暗主题可切。
- 农历 / 节气 / 天气 / 秒可选显示；窗口尺寸跟随内容实测精调（`reportSize`），卡片连同拖拽条钳制在工作区内（否则拖出桌面拿不回来）。
- 天气编码统一：设置页城市列表走 nmc.cn 站号，旧 weather.com.cn 9 位数字码不再兼容（`clock.rs` / `weather.rs`）。

### 11.21 · 小组件拖拽放大 + 窗口避让
- `CellApp.vue` 支持拖动等比缩放（`拖动等比缩放` / `reportSize`），卡片变大变小时后重新钳制工作区。
- **窗口级避让算法**：新增 `src-tauri/src/place.rs`（纯算法）+ `place_window.rs`（Tauri 胶水），替代旧的 `cells::find_free_spot`。真碰撞搜索：候选点取「工作区左缘 / 障碍右缘」，任意无重叠位置都能贴边滑到候选点；GUTTER 透明留白也算占用（卡片间距 = MARGIN + 2×GUTTER = 36px）；找不到空位时按 28px 级联取重叠最小者。自检 `place_selftest.rs`（171 行）。
- 参与避让的组件：格子 / 时钟 / 工作激励 / 回收站 / 待办卡 / Dock。

### 11.21 · Dock 三边停靠
- `dockSide`（bottom / left / right）：`DockApp.vue` +147、`dock.css` +83、`DockSettings.vue` +139；竖向时长宽口径互换，新增 `verticalPad` / `verticalGlass` / `verticalRadius`。
- 新增「此电脑」内置磁贴（`DockGlyph kind="thispc"`）；图标主题 `dock-icon-theme.ts`（`iconThemeVars`，`DockApp.vue:1548`）。
- 副屏弹窗钳制按锚点 Dock 那条屏的工作区；整数除法 `wpx / 2` 奇数时误差累积导致 Dock 慢慢漂移，改浮点居中。
- `atrium_panels.rs` / `ccwindow.rs`：竖向 Dock 时按可见卡片边算位置，朝 Dock 那侧的透明留白收窄到 32px，避免弹窗「看着离得很远」。

### 11.21 · 回收站右键清空
- `trashcan.rs` +35：`SHEmptyRecycleBinW(flags=0)` 会弹系统确认框并自跑消息循环，**必须在后台线程调用**，占主线程会卡死整个 UI；S_OK=已清空 / S_FALSE=用户点否 / 负数=出错。

### 11.23–11.24 · 专注 / 喝水 / 剪贴板预览 / 图片查看
- `focus_water.rs`（+379）：番茄钟专注 25 / 休息 5 分钟可配（旧 json 缺字段按 25/5 兜底）；喝水提醒间隔 1–240 分钟、上下班时段、每日目标 / 每次量；不再允许超过每日目标，`last_drink` 记实际加了多少以便精确撤销。
- `ReminderSettings.vue`（+206）：专注时长 / 休息时长 / 喝水开关 / 提醒间隔 / 上下班时间 / 每日目标 / 当前进度。
- **剪贴板预览**（`IslandApp.vue:537`）：点条目只展开不复制（`clipPreview` / `toggleClipPreview`），图片再点一下弹独立查看窗放大（`:1660`）。
- **图片查看窗**：`image_viewer.rs` + `src/image-viewer/*` + `image-viewer.html`；建窗必须在线程里，同步命令建窗会死锁。
- 闹钟新增「灵动提示」到点方式（`AlarmSettings.vue`）；`CURRENT_TITLE` 进程内保存，窗口挂载后主动拉，避免 emit 早于前端 listen 丢失。
- 灵动岛大更新（`IslandApp.vue` +618 / `island.css` +556）：系统监控、未读消息、待办、剪贴板、随记、消息、天气、更多（专注 / 喝水 / 闹钟 / AI 额度）等 tab。

---

## 二、Bug 修复（本期收录）

| 现象 | 根因 | 修法 / 证据 |
|---|---|---|
| 新卡片打开就压在已有组件上 | `cells::find_free_spot` 只在按新尺寸切出的网格上试，有缝也漏，最后直接压上去 | `place.rs` 真碰撞搜索，窗口级避让含 GUTTER |
| 卡片拖出桌面再也拿不回来 | 落盘前没钳制可见卡片矩形 | 顶层和自由位置都钳到工作区（`da6eaef` 注释） |
| 天气换城市后设置页对不上 | nmc.cn 站号 vs weather.com.cn 数字码两套编码不兼容 | 统一走 nmc.cn，`fresh=true` 强制取，取不到回退缓存 |
| 回收站清空时整个 UI 卡死 | `SHEmptyRecycleBinW` 弹确认框 + 自跑消息循环，占着主线程 | 丢后台线程（`b77a853` 注释） |
| Dock 用久了慢慢往一边漂 | `wpx / 2` 整数除法奇数时向下取整，误差累积 | 改浮点居中（`bde00eb` 注释） |
| 竖向 Dock 时弹窗离 Dock 很远 | 按窗口边算而窗口有大片透明留白 | 按可见卡片边算 + 朝 Dock 侧留白收窄到 32 |
| 闹钟测试能弹、定时永远不响 | 窗口 build 失败就 return，把守护线程一起跳过 | 守护线程先 spawn，建窗失败只打日志 |
| 闹钟同一分钟重复响 | 贪睡时清了 FIRED，下一轮 tick 按正常匹配重响 | 不清 FIRED，延时只靠 SNOOZE |
| 灵动岛通知 emit 早于 WebView listen 丢失 | 事件发出时前端还没挂载 | 存进程内 `CURRENT`，挂载后主动拉取 |

---

## 三、本期明确不收录（有瑕疵，待打磨）

- 音乐播放面板（`media.rs` +457、`lyrics.rs` +367 三源歌词）
- 音浪小组件（`WaveWidget.vue`、`public/wave.html`、`audio_capture.rs` +520）
- 相关提交：`da6eaef` / `d958771` / `0c083ff` 中的音乐与音浪部分

> 宣传文案、主图、效果图均未出现上述内容，等修好再单独发一期。

---

*生成时间：2026-11-24 · 数据源：本地 git 仓库 + 工作区源码*
