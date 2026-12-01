# PaneDesk

> 一个基于 Tauri 2 + Vue 3 的 Windows 桌面美化 / 效率工具集。Dock、灵动岛、桌面整理、全局搜索、鼠标指针美化……把常用的桌面能力收进一个程序里。

![功能预览](docs/cover-1201-features.png)

## ✨ 功能一览

- **Dock 栏**：底部 / 左侧 / 右侧停靠，拖拽模式与触底滑出模式，多屏各自一条，置顶与游戏防遮挡（全屏无边框游戏自动让位）。
- **灵动岛**：剪贴板、音乐（SMTC + 歌词）、待办、专注 / 喝水、AI 额度、消息提醒；副屏小岛、自动避让浏览器。
- **桌面整理**：格子挂件（时钟、监控、工作激励、回收站等）、随记、图标整理、一键整理。
- **全局搜索**：Alt+Space 呼出，应用 / 设置项 / 本地文件统一搜索；快速模式查自建索引，深度模式实时遍历指定磁盘。
- **鼠标指针**：内置 Win11 概念光标 2.4（jepriCreations 授权作品，4 套），支持导入本地 `.cur` / `.ani`、调整指针大小、恢复系统默认。
- **控制中心**：Wi-Fi、蓝牙、专注、系统快捷开关。
- **实用工具**：闹钟、提醒、待办、屏幕画笔、图片格式转换 / 视频抽帧、C 盘清理、下载中心、异地联机、快速捕获、快捷键管理、多主题。

![主题](docs/cover-1201-themes.png)

## 🚀 安装

前往 [Releases](https://github.com/alan0426s/PaneDesk/releases) 下载安装包（Windows 10/11，x64）。

源码构建需要：

- Node.js 20+ 与 pnpm
- Rust 1.80+（`rustup` 安装，含 MSVC 构建工具）
- Windows WebView2 Runtime（Win11 自带）

```bash
pnpm install
pnpm tauri dev       # 开发
pnpm tauri build     # 打包
```

## 🛠️ 技术栈

| 层 | 技术 |
|---|---|
| 前端 | Vue 3 + TypeScript + Ant Design Vue + Vite |
| 后端 | Rust + Tauri 2（`windows` crate 调 Win32 API） |
| 窗口 | tao / wry，玻璃效果用 CSS `backdrop-filter` |
| 平台 | Windows 10 / 11 |

## 📁 目录结构

```
src/                 前端（设置页、Dock、岛、搜索等 Vue 组件）
src-tauri/src/       Rust 命令与各模块（dock / island / search / cursor …）
src-tauri/resources/ 内置资源（光标方案等）
scripts/             开发脚本（光标预览图生成等）
docs/                截图与文档
```

## 🙏 致谢

- 项目思路参考 DeskBox（GPL 开源项目），仅借鉴设计思路，未复制其代码。
- 内置光标 **Win11 Concept Cursors 2.4** 作者 [jepriCreations](https://www.deviantart.com/jepricreations)，[原作页面](https://www.deviantart.com/jepricreations/art/Windows-11-Cursors-Concept-886489356) / [免费版官网](https://jepricreations.com/products/w11-cursor-concept-free)。依据其许可免费分发并署名；禁止商用。

## 📄 许可

本项目使用 [MIT License](LICENSE)。内置第三方光标素材遵循各自作者的许可（见上）。
