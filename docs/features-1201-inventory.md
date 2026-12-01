# PaneDesk 功能清单 · 2026-12-01

> 本次「完整功能介绍」的核对依据。扫描范围：git 提交 `23dda6f`(11-24 C盘清理) → `2396952`(11-27) + 工作区状态。
> 数据源：页面入口（26 个 html）、设置导航（22 项）、源码。**本期宣传刻意排除音乐 / 音浪**（最后一次实质更新 `0c083ff` 标注「音浪现在有bug」，`dock-music.html` 有源码但未进 dist，未正式启用）。

## 规模
- **26 个独立窗口**（根目录 html 入口）、**22 项设置分类**（`src/App.vue` navItems）。
- 最新构建 `dist/`（12-01 14:55）。

## 22 项设置分类（App.vue navItems）
新手引导 / 工作台 / 桌面小组件 / 灵动岛 / Dock 设置 / 桌面整理 / 鼠标指针 / 一键整理 / 闹钟 / 提醒 / C 盘清理 / 屏幕画笔 / 全局搜索 / 桌面格子 / 随记 / 下载中心 / 异地联机 / 工具箱 / 快捷键管理 / 待办 / 快速捕获 / 设置。

## 本期重点功能（11.24 — 12.01）

### 11.24 · C 盘清理（已提交 `23dda6f`）
`src-tauri/src/disk_clean.rs` + `src/views/DiskCleanSettings.vue`。13 类规则只读扫描、两档（安全/由你决定）、勾选确认、全部进回收站、顶层保护目录 + 不穿软链接 + 占用跳过 4 道护栏。详见 `docs/1120-1124-changelog.md`。

### 11.25 · 多主题 + 图片格式转换 / 视频抽帧
- **5+ 套界面主题**：`src/views/GeneralSettings.vue:62` THEME_OPTIONS = Apple / Linear / Superhuman / Mastercard / 经典暗色（另可能更多）；`src/shared/theme.ts` 管理。主题只管设置窗与主界面，桌面挂件各用固定样式。磁贴主题 `ICON_THEME_OPTIONS`、界面字体 `FONT_OPTIONS` 独立可换。
- **图片格式转换 / 视频抽帧**：`src-tauri/src/converter.rs`（`convert_images` :401、抽帧 :472），工具箱 `ToolboxSettings.vue:79,87` 对应入口。

### 11.26 · 屏幕画笔
`src/ink/InkApp.vue` + `src/views/InkSettings.vue`。屏幕上直接标注，工具：荧光笔 / 直线 / 矩形 / 圆 / 箭头 + 多颜色；贝塞尔平滑、撤销步数可配、笔预设（颜色/粗细/荧光）；Ctrl+Z 撤销、Ctrl+Shift+Z 重做、Esc 退出。

### 11.27 · 新手指引 + 全局搜索 + 灵动岛避让
- **新手指引**：`src/views/Onboarding.vue`，首次启动引导。
- **全局搜索**：`src/search/SearchApp.vue` + `src/views/SearchSettings.vue`。一个框搜应用 / 设置 / 文件；**快速搜索**走本地索引（索引目录、重建索引、最多结果数 5–500），**深度搜索**实时遍历该盘不受索引限制；↑↓ 选择、Enter 打开、Esc 关闭。
- **灵动岛自动避让**：`03ebb25` 灵动岛检测前台窗口自动让位；桌面整理 UI 调整。

### 工作区未提交（11.24 之后，只读未改）
- **鼠标指针美化**：`src-tauri/src/cursor.rs` + `src/views/CursorSettings.vue` + `src-tauri/resources/cursors/`。内置 Win11 概念光标（4 套 / 17 光标含动态），支持导入本地 .cur/.ani、切换前备份、一键恢复系统默认（写 HKCU\Control Panel\Cursors + SPI_SETCURSORS，不碰 C:\Windows\Cursors）。
- **Dock 游戏防遮挡**：`src-tauri/src/dock_game.rs`。检测前台全屏无边框窗口 / 用户名单 exe，命中让 Dock 临时降层或隐藏，不写回用户设置。

## 完整功能板块（宣传用 8 大块）
1. **桌面整理 + Dock**：分类胶囊拖放归档、Dock 三边停靠、图标放大预览、运行中程序排队、此电脑/固定图标、图标主题
2. **全局搜索**：索引快搜 + 实时深度遍历
3. **屏幕画笔**：屏幕标注、几何图形、荧光笔
4. **C 盘清理**：13 类只读扫描、回收站可还原
5. **灵动岛**：通知/待办/剪贴板/随记/系统监控 + 专注/喝水/AI额度 + 自动避让
6. **桌面时钟 + 小组件**：五套皮肤、农历节气天气、天气/相册/倒计时格子、窗口避让不重叠
7. **主题 + 鼠标指针**：5 套界面主题、磁贴主题、字体、指针方案导入
8. **工具箱 + 其它**：翻译/压缩/格式转换/视频抽帧/二维码/异地联机/闹钟提醒/一键整理/快捷键管理

## 本期不收录（有瑕疵，待打磨）
- 音乐播放面板、音浪小组件（`media.rs` / `lyrics.rs` / `WaveWidget.vue` / `public/wave.html` / `audio_capture.rs`）
- `dock-music.html` 有源码未进 dist，未正式启用
- 所有宣传图与文案均未出现上述内容。
