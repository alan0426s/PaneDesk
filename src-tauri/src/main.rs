#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod config;
mod clock;
mod cells;
mod backdrop;
mod docktip;
mod dockmenu;
mod dockpreview;
mod imgcomp;
mod videodl;
mod memo;
mod sys;
mod sysmon;
mod trashcan;
mod island;
mod clipboard;
mod media;
mod messenger;
mod notify_apps;
mod taskbar;
// AirDeck 式原生托盘：系统通知区剪裁搬运（独立模块，可一键还原）
mod native_tray;
mod toolbox;
mod snap;
mod running;
mod cc;
mod ccx;
mod translate;
mod ccwindow;
mod workbench;
// 异地组网隧道：iroh（QUIC）应用层 TCP 转发，纯用户态、不需要管理员
mod tunnel;
// 桌面收入组件：常驻桌面层的小玻璃卡，显示今日已挣（开关在工作台设置里）
mod pay_widget;
// 工作激励：今日小目标 / 跨天大件心愿单 + 金额打码（incentive.json）
mod incentive;
// 玻璃一律走前端 CSS 毛玻璃（backdrop-filter）。
// 截屏/折射相关源文件（wgc.rs、glass_layer.rs、glass_optics.rs）保留在磁盘上但不参与编译。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};


/// 录制快捷键期间临时停用已注册的全局快捷键 ——
/// 否则录制时按到旧键会把面板弹出来抢焦点，录制直接断掉。
pub struct HotkeySuspended(pub AtomicBool);

/// 启动台面板最近一次应用的尺寸（CSS px）。尺寸没变时不再重新居中，
/// 以免把用户手动拖动过的位置拽回屏幕中央。
pub struct LauncherPlacement(pub std::sync::Mutex<(f64, f64)>);

impl Default for LauncherPlacement {
    fn default() -> Self {
        Self(std::sync::Mutex::new((0.0, 0.0)))
    }
}

fn main() {
    let builder = tauri::Builder::default();

    // 单实例：**必须第一个注册**。第二个进程在这里被拦下（把 argv 转给第一个
    // 进程后自己退出），回调跑在**第一个**进程里 —— 于是「再双击一次」等价于
    // 「把设置窗叫到前台」，不会再多一份 dock / 挂件 / 托盘。
    //
    // 只在 release 启用：dev 与打包版共用 identifier `com.desk.app`，若 dev 也
    // 走单实例，`pnpm tauri dev` 会被开机自启的正式版直接顶掉（起了就退）。
    #[cfg(not(debug_assertions))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        open_settings(app);
    }));

    builder
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    // 只在按下时触发，否则松开还会再来一次
                    if event.state != tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        return;
                    }
                    let suspended = app
                        .try_state::<HotkeySuspended>()
                        .map(|s| s.0.load(Ordering::Relaxed))
                        .unwrap_or(false);
                    if suspended {
                        return;
                    }
                    match commands::hotkey_action(shortcut) {
                        Some(commands::HotkeyAction::Launcher) => {
                            commands::toggle_launcher_window(app);
                        }
                        Some(commands::HotkeyAction::Translate) => {
                            translate::toggle(app);
                        }
                        Some(commands::HotkeyAction::Workbench) => {
                            workbench::toggle(app);
                        }
                        Some(commands::HotkeyAction::DesktopIcons) => {
                            match sys::toggle_desktop_icons() {
                                Ok(visible) => {
                                    // 设置页的开关要跟着快捷键的状态走
                                    let _ = app.emit("desktop-icons-changed", visible);
                                }
                                Err(e) => eprintln!("[shortcut] toggle desktop icons failed: {e}"),
                            }
                        }
                        Some(commands::HotkeyAction::Calculator) => {
                            // 计算器是外部程序，每次按都新开（已开着时系统会聚焦原窗口）
                            if let Err(e) = commands::open_calculator() {
                                eprintln!("[shortcut] open calculator failed: {e}");
                            }
                        }
                        None => {}
                    }
                })
                .build(),
        )
        // 原生对话框：导出配置时弹「另存为」让用户选保存位置
        .plugin(tauri_plugin_dialog::init())
        // 时钟右键菜单只有一项：关闭格子（关掉时钟挂件）
        .on_menu_event(|app, event| {
            if event.id().as_ref() == "clock-close" {
                clock::set_clock_enabled(app.clone(), false);
            } else if event.id().as_ref() == "workbench-open" {
                workbench::open(app);
            }
        })
        .setup(|app| {
            // 必须最早：上次进程若被强杀，任务栏会一直停在 Dock 坐标上。
            // 先无条件还原，再按配置决定是否重新接管。
            native_tray::init(app.handle());

            // 托盘菜单：打开工作台 + 退出；左键单击不弹菜单，设置走双击
            let open_workbench_item =
                MenuItem::with_id(app, "workbench-open", "打开工作台", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_workbench_item, &quit])?;

            // 托盘用独立图标：默认窗口图标是「浅底 app 图标」，压深色任务栏会看不见。
            // tray-32.rgba 是 primary 变体（暖白 D + 金胶囊）裁到标体的裸 RGBA，
            // 由 logo/build-icons.py 生成；用 Image::new 避免开 tauri 的 image-png feature。
            let tray_icon = tauri::image::Image::new(
                include_bytes!("../icons/tray-32.rgba"),
                32,
                32,
            );
            TrayIconBuilder::new()
                .icon(tray_icon)
                .tooltip("PaneDesk · 双击打开设置 · 右键退出")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    if event.id().as_ref() == "quit" {
                        app.exit(0);
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    // 双击托盘图标 → 打开设置（Windows 专属事件）
                    if let TrayIconEvent::DoubleClick { button, .. } = event {
                        if button == MouseButton::Left {
                            open_settings(tray.app_handle());
                        }
                    }
                })
                .build(app)?;

            position_dock(app.handle());
            // dock 右键菜单兜底关闭：dock 是常驻桌面层窗口，**窗口之外的点击
            // 进不了页面**（window pointerdown 收不到），只能靠窗口失焦事件。
            // 用户点了别处 → dock 失焦 → 通知前端收起菜单/重命名态。
            if let Some(dock) = app.get_webview_window("dock") {
                let dock_app = app.handle().clone();
                dock.on_window_event(move |event| {
                    if let tauri::WindowEvent::Focused(false) = event {
                        let _ = dock_app.emit_to("dock", "dock-blur", ());
                    }
                });
            }
            app.manage(LauncherPlacement::default());
            // 必须早于快捷键注册：handler 会读这个状态
            app.manage(HotkeySuspended(AtomicBool::new(false)));
            setup_launcher(app.handle());
            hide_main_instead_of_close(app.handle());
            // 旧版「隐藏桌面图标」会把 SHELLDLL_DefView 藏起来导致整屏变黑，
            // 启动时先无条件把它恢复可见（显示是安全操作），再建各个挂件窗口
            sys::ensure_desktop_icon_view_visible();
            taskbar::init(app.handle());
            // Dock 名称提示窗：启动即建好（隐藏），悬停时只做移动+show
            docktip::init(app.handle());
            // Dock 悬停窗口预览窗：同上，显示在面板上方
            dockpreview::init(app.handle());
            // 控制中心（音量 + Wi-Fi）：启动即建好隐藏窗口
            ccwindow::init(app.handle());
            // Dock 右键菜单窗：同上，浮在 Dock 上方
            dockmenu::init(app.handle());
            spawn_dock_keeper(app.handle());
                        // 随记：按 memos.json 恢复单窗口面板（常驻/隐藏两种状态）
            memo::init(app.handle());
            // 桌面时钟挂件：按 clock.json 决定是否创建
            clock::init(app.handle());
            // 桌面格子：按 cells.json 恢复所有可见格子（每格一个窗口）
            cells::init(app.handle());
            // 系统监控采样（灵动岛折叠条 / 工作台 / 监控格子共用）
            sysmon::init(app.handle());
            // 桌面回收站（默认关闭；设置里打开后建窗）
            trashcan::init(app.handle());
            // 顶部灵动岛（含剪贴板监听）；默认开启
            island::init(app.handle());
            // QQ / 微信消息提醒（系统通知 + 任务栏提醒）
            messenger::init(app.handle());
            // 工作台：启动 2.5s 后在后台把窗口建好（隐藏），首次点击才不用现建
            workbench::prewarm(app.handle());
            // 桌面收入组件（默认关；工作台设置里打开）
            pay_widget::init(app.handle());

            // 全局快捷键：桌面整理 + 桌面图标（注册失败只记日志，不让应用起不来）
            let launcher_shortcut = match config::load_launcher(app.handle()) {
                Ok(cfg) => cfg.shortcut,
                Err(e) => {
                    // 桌面整理配置坏了也要把桌面图标快捷键注册上，两个槽位互不牵连
                    eprintln!("[shortcut] load launcher config failed: {e}");
                    String::new()
                }
            };
            if let Err(e) = commands::apply_launcher_shortcut(app.handle(), &launcher_shortcut) {
                eprintln!("[shortcut] {e}");
            }

            // 主窗口自绘标题栏（decorations: false），补上 Win11 系统圆角
            if let Some(w) = app.get_webview_window("main") {
                if let Ok(hwnd) = w.hwnd() {
                    sys::round_corners(hwnd.0 as isize);
                }
            }

            // 旧版自启项是裸 exe 路径（没带 --autostart），那种进程仍会弹设置窗；
            // 启动时顺手改写，用户不用手动去关一次再打开。
            sys::migrate_autostart();

            // 主窗在 tauri.conf 里是 visible:false，由这里决定要不要露脸：
            // 开机自启（Run 键带 --autostart）只挂托盘 + 桌面挂件，不弹设置窗；
            // 用户双击图标 / 托盘双击 / 单实例回调再打开时才显示。
            // 放在 setup 末尾是为了等 Rust 侧初始化（圆角、挂件）都就绪再显示，
            // 避免先看到一帧未圆角的白框。
            show_main_unless_autostart(app.handle());

            #[cfg(debug_assertions)]
            if let Some(w) = app.get_webview_window("main") {
                w.open_devtools();
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::load_dock_config,
            commands::save_dock_config,
            commands::dock_resize,
            commands::dock_save_position,
            trashcan::load_trash_settings,
            trashcan::trash_revealed,
            trashcan::trash_set_enabled,
            trashcan::trash_save_position,
            trashcan::trash_reset_position,
            trashcan::trash_preview,
            trashcan::trash_set_size,
            trashcan::trash_open_bin,
            trashcan::trash_delete,
            island::load_island_settings,
            island::island_hidden,
            island::island_set_enabled,
            island::island_save_appearance,
            island::island_set_sysmon,
            island::island_set_mode,
            island::island_save_position,
            island::island_open_settings,
            island::island_translate,
            clipboard::clipboard_snapshot,
            clipboard::clipboard_copy,
            clipboard::clipboard_delete,
            clipboard::clipboard_toggle_favorite,
            clipboard::clipboard_clear,
            clipboard::clipboard_save_settings,
            media::media_snapshot,
            media::media_action,
            messenger::messenger_state,
            messenger::set_notifications_enabled,
            messenger::set_wechat_enabled,
            messenger::clear_notifications,
            messenger::request_notification_access,
            messenger::open_notification_settings,
            messenger::open_notification,
            messenger::open_qq,
            messenger::open_wechat,
            notify_apps::scan_notification_apps,
            notify_apps::set_notification_app_banner,
            translate::translate_take_pending,
            commands::open_target,
            commands::reveal_path,
            commands::desktop_dir,
            commands::pick_directory,
            commands::create_folder,
            docktip::dock_tip_show,
            docktip::dock_tip_hide,
            docktip::dock_tip_text,
            dockmenu::dock_menu_show,
            dockmenu::dock_menu_hide,
            dockmenu::dock_menu_data,
            dockmenu::dock_menu_action,
            commands::open_url,
            commands::list_browsers,
            commands::toggle_desktop_icons,
            commands::set_desktop_icons,
            commands::desktop_icons_visible,
            commands::autostart_enabled,
            commands::set_autostart,
            commands::show_main_window,
            commands::open_dock_settings,
            commands::toggle_dock_settings,
            commands::quit_app,
            commands::probe_path,
            commands::file_icon,
            commands::rename_target,
            commands::export_configs,
            commands::export_configs_dialog,
            commands::import_configs,
            commands::load_app_settings,
            commands::set_theme,
            taskbar::set_taskbar_transparency,
            taskbar::set_taskbar_opacity,
            taskbar::taskbar_state,
            native_tray::native_tray_status,
            native_tray::set_native_tray,
            native_tray::native_tray_full_taskbar,
            native_tray::native_tray_app_icons_only,
            native_tray::tray_widget_move,
            native_tray::tray_widget_save_pos,
            native_tray::tray_widget_set_glass,
            dockmenu::tray_menu_show,
            commands::load_launcher_config,
            commands::save_launcher_config,
            commands::toggle_launcher,
            commands::hide_launcher,
            commands::suspend_launcher_shortcut,
            commands::launcher_shortcut_active,
            backdrop::launcher_backdrop,
            commands::set_desktop_icons_shortcut,
            commands::desktop_icons_shortcut_active,
            memo::load_memo_store,
            memo::memo_set_enabled,
            memo::list_notes,
            memo::create_note,
            memo::save_note_content,
            memo::delete_note,
            memo::restore_note,
            memo::pin_note,
            memo::copy_text,
            memo::save_memo_panel,
            memo::show_memo_panel,
            memo::slide_memo,
            memo::memo_begin_resize,
            memo::load_memo_settings,
            memo::save_memo_settings,
            memo::memo_set_edge_x,
            memo::memo_commit_edge_x,
            memo::memo_watch_pause,
            memo::memo_drag_move,
            memo::memo_drag_end,
            clock::load_clock_settings,
            clock::save_clock_settings,
            clock::set_clock_enabled,
            clock::clock_resize,
            clock::clock_save_pos,
            clock::clock_drag_move,
            clock::clock_context_menu,
            clock::clock_weather,
            clock::weather_search,
            clock::set_clock_city,
            cells::load_cells,
            cells::add_cell,
            cells::remove_cell,
            cells::cell_save_bounds,
            cells::cell_drag_move,
            cells::cell_begin_resize,
            cells::cell_add_items,
            cells::cell_remove_item,
            cells::cell_clear_items,
            cells::cell_set_layout,
            cells::set_cell_look,
            cells::cell_rename,
            cells::cell_set_visible,
            cells::cell_set_expanded,
            sysmon::sysmon_snapshot,
            toolbox::toolbox_resolve_page,
            toolbox::toolbox_resolve_github,
            toolbox::toolbox_download,
            toolbox::toolbox_cancel,
            toolbox::toolbox_download_dir,
            toolbox::toolbox_open_dir,
            toolbox::toolbox_save_file,
            toolbox::toolbox_read_image,
            imgcomp::pick_images,
            imgcomp::compress_images,
            videodl::open_video_downloader,
            videodl::video_downloader_status,
            videodl::stop_video_downloader,
            workbench::open_workbench,
            workbench::workbench_ready,
            workbench::close_workbench,
            workbench::load_workbench_settings,
            workbench::save_workbench_settings,
            workbench::save_workbench_todos,
            running::running_snapshot,
            running::running_toggle,
            running::running_activate,
            running::running_thumb,
            running::resolve_shortcuts,
            dockpreview::dock_preview_show,
            dockpreview::dock_preview_hide,
            dockpreview::dock_preview_data,
            cc::cc_state,
            cc::cc_set_volume,
            cc::cc_set_mute,
            cc::cc_wifi_connect,
            cc::cc_wifi_disconnect,
            cc::cc_wifi_scan,
            ccwindow::cc_show,
            ccwindow::cc_toggle,
            ccwindow::cc_hide,
            ccx::cc_extra,
            ccx::cc_set_radio,
            ccx::cc_bt_devices,
            ccx::cc_bt_unpair,
            translate::translate_text,
            translate::translate_open,
            translate::translate_hide,
            translate::translate_toggle,
            commands::set_translate_shortcut,
            commands::load_translate_shortcut,
            commands::translate_shortcut_active,
            commands::set_workbench_shortcut,
            commands::load_workbench_shortcut,
            commands::workbench_shortcut_active,
            commands::set_calculator_shortcut,
            commands::load_calculator_shortcut,
            commands::calculator_shortcut_active,
            commands::open_calculator,
            tunnel::tunnel_share_start,
            tunnel::tunnel_share_stop,
            tunnel::tunnel_allow_port,
            tunnel::tunnel_join,
            tunnel::tunnel_join_stop,
            tunnel::tunnel_members,
            tunnel::tunnel_status,
            incentive::load_incentive,
            incentive::save_incentive,
            incentive::set_incentive_masked,
            incentive::reset_incentive,
            pay_widget::set_pay_widget_enabled,
            pay_widget::pay_widget_open_settings,
            pay_widget::pay_widget_drag,
            pay_widget::pay_widget_save_pos,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                videodl::stop_server();
                // 系统任务栏属于全局状态：退出前必须还原，配置保持用户原样
                native_tray::shutdown(app);
            }
        });
}

/// 是否由开机自启拉起（Run 键里写的是 `"...\PaneDesk.exe" --autostart`）。
fn launched_by_autostart() -> bool {
    std::env::args().skip(1).any(|a| a == sys::AUTOSTART_ARG)
}

/// 启动时按「是不是开机自启」决定主窗露不露脸：
/// 开机自启只挂托盘 + 桌面挂件；手动启动（双击图标）才把设置窗亮出来。
fn show_main_unless_autostart(app: &tauri::AppHandle) {
    if launched_by_autostart() {
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn open_settings(app: &tauri::AppHandle) {
    // 工作台是置顶覆盖层：不收起的话设置窗会被它整个盖住
    if let Some(wb) = app.get_webview_window(workbench::LABEL) {
        let _ = wb.hide();
    }
    if let Some(w) = app.get_webview_window("main") {
        if let Ok(hwnd) = w.hwnd() {
            sys::restore_if_minimized(hwnd.0 as isize);
        }
        let _ = w.show();
        let _ = w.set_focus();
    }
    if let Err(e) = app.emit("app-open-settings", "dock") {
        eprintln!("[tray] emit app-open-settings failed: {e}");
    }
}

fn position_dock(app: &tauri::AppHandle) {
    let Some(dock) = app.get_webview_window("dock") else {
        return;
    };
    // 工具窗口样式：躲开 Windows「显示桌面」的全量最小化
    if let Ok(hwnd) = dock.hwnd() {
        sys::make_tool_window(hwnd.0 as isize);
    }
    // 常驻模式：确保窗口可交互（不穿透）
    let _ = dock.set_ignore_cursor_events(false);
    let Some(area) = commands::primary_work_area(app) else {
        return;
    };
    let w = 800.0 * area.scale;
    let h = 144.0 * area.scale;
    // 用户拖动过就回到他放的位置（水平中心 + 顶边）；没拖过则底部居中
    let (x, y) = if let Ok(cfg) = config::load(app) {
        match (cfg.settings.anchor_x, cfg.settings.anchor_y) {
            (Some(cx), Some(ty)) => (cx * area.scale - w / 2.0, ty * area.scale),
            _ => (
                area.x as f64 + (area.width as f64 - w) / 2.0,
                area.y as f64 + area.height as f64 - h,
            ),
        }
    } else {
        (
            area.x as f64 + (area.width as f64 - w) / 2.0,
            area.y as f64 + area.height as f64 - h,
        )
    };
    let _ = dock.set_position(tauri::PhysicalPosition {
        x: x.round() as i32,
        y: y.round() as i32,
    });
}

/// 桌面整理面板尺寸：工作区的 86% × 74%（设计稿的「超大玻璃卡」）。
const LAUNCHER_W_RATIO: f64 = 0.86;
const LAUNCHER_H_RATIO: f64 = 0.74;

/// 按屏幕比例摆放启动台窗口：面板 86% × 74%，四周再加一圈阴影留白。
///
/// `force = false` 且尺寸与上次相同时直接跳过 —— 用户把面板拖到别处后，
/// 改透明度等保存动作不会再把它拽回屏幕中央。
pub fn place_launcher_window(app: &tauri::AppHandle, force: bool) {
    let Some(launcher) = app.get_webview_window("launcher") else {
        return;
    };
    let Some(area) = commands::primary_work_area(app) else {
        return;
    };
    let panel_width = area.width as f64 / area.scale * LAUNCHER_W_RATIO;
    let panel_height = area.height as f64 / area.scale * LAUNCHER_H_RATIO;
    if !force {
        if let Some(state) = app.try_state::<LauncherPlacement>() {
            let last = state.0.lock().map(|v| *v).unwrap_or((0.0, 0.0));
            if last == (panel_width, panel_height) {
                return;
            }
        }
    }
    if let Some(state) = app.try_state::<LauncherPlacement>() {
        if let Ok(mut last) = state.0.lock() {
            *last = (panel_width, panel_height);
        }
    }
    // 窗口比面板大一圈：四周留白给软阴影和入场位移，数值与 backdrop.rs 同步
    let padding = backdrop::LAUNCHER_PADDING;
    let w = ((panel_width + padding * 2.0) * area.scale).min(area.width as f64);
    let h = ((panel_height + padding * 2.0) * area.scale).min(area.height as f64);
    let x = area.x as f64 + (area.width as f64 - w) / 2.0;
    let y = area.y as f64 + (area.height as f64 - h) / 2.0;
    let _ = launcher.set_size(tauri::PhysicalSize {
        width: w as u32,
        height: h as u32,
    });
    let _ = launcher.set_position(tauri::PhysicalPosition {
        x: x as i32,
        y: y as i32,
    });
}

/// 启动台窗口：按屏幕比例摆到桌面中央，关闭改为隐藏。
fn setup_launcher(app: &tauri::AppHandle) {
    let Some(launcher) = app.get_webview_window("launcher") else {
        return;
    };
    place_launcher_window(app, true);
    let launcher_to_hide = launcher.clone();
    launcher.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = launcher_to_hide.hide();
        }
    });
}

fn hide_main_instead_of_close(app: &tauri::AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let main_to_hide = main.clone();
        main.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = main_to_hide.hide();
            }
        });
    }
}

/// Dock 常驻桌面层的守护线程（照 DeskBox 的 DesktopPinned 方案）。
///
/// 核心是**把 Explorer 桌面图标宿主 SHELLDLL_DefView 设为窗口 owner**：
/// - owner 关系只给出「永远在桌面之上」这一个最低约束，普通应用窗口照样盖得住它；
/// - 它让窗口能扛过 Windows「显示桌面」（Win+D）—— 这是 DeskBox 源码里写明采用该方案的动机。
/// 附带的保活（都幂等、只在需要时动作，避免重发 HWND_BOTTOM 造成闪烁）：
/// 1. `WS_EX_TOOLWINDOW` —— tao 会整体重写 ex-style 把它抹掉；
/// 2. 被最小化 / 被隐藏则无激活拉回；
/// 3. Explorer 重启后重新寻找桌面图标宿主并重新附加。
fn spawn_dock_keeper(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut def_view: isize = 0;
        let mut placed = false;
        let mut last_log = Instant::now() - Duration::from_secs(5);

        loop {
            std::thread::sleep(Duration::from_millis(80));
            let Some(dock) = app.get_webview_window("dock") else {
                return;
            };

            let visible = dock.is_visible().unwrap_or(false);
            let hwnd = dock.hwnd().map(|h| h.0 as isize).ok();
            let minimized = hwnd.map(sys::is_minimized).unwrap_or(false);
            let mut owner_ok = false;

            if let Some(raw) = hwnd {
                // Explorer 重启后旧的桌面图标宿主会失效，重新寻找
                if def_view == 0 || !sys::is_window(def_view) {
                    def_view = sys::find_desktop_icon_view();
                    placed = false;
                }
                // 桌面层 owner 附加（只给最低位置约束 + 扛过「显示桌面」）
                if def_view != 0 && (!placed || sys::owner_of(raw) != def_view) {
                    placed = sys::attach_to_desktop_layer(raw, def_view);
                }
                owner_ok = def_view != 0 && sys::owner_of(raw) == def_view;

                sys::ensure_tool_window(raw);
                if minimized {
                    sys::restore_if_minimized(raw);
                }
                if !visible {
                    sys::show_no_activate(raw);
                }
            }

            if last_log.elapsed() >= Duration::from_secs(2) {
                last_log = Instant::now();
                let (fg_class, fg_rect) = sys::foreground_info();
                eprintln!(
                    "[dock] visible={visible} minimized={minimized} owner_ok={owner_ok} def_view=0x{def_view:X} fg={fg_class} fg_rect=({},{},{},{})",
                    fg_rect.left, fg_rect.top, fg_rect.right, fg_rect.bottom
                );
            }
        }
    });
}
