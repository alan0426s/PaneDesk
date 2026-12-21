#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod diagnostic;
mod tidy;
mod alarm;
mod converter;
mod disk_clean;
mod account;
mod todo_card;
mod config;
mod clock;
mod weather;
mod album;
mod cells;
mod place;
mod place_window;
mod backdrop;
mod docktip;
mod dockmenu;
mod dock_popup;
mod dock_game;
mod cursor;
mod dockpreview;
mod imgcomp;
mod videodl;
mod memo;
mod sys;
mod sysmon;
mod trashcan;
mod island;
mod island_avoid;
mod search;
mod search_window;
mod clipboard;
mod media;
mod lyrics;
mod image_viewer;
mod ink;
mod messenger;
mod notify_apps;
mod taskbar;
mod toolbox;
mod snap;
mod snap_guides;
mod running;
mod cc;
mod ccx;
mod translate;
mod ccwindow;
mod workbench;
mod focus_water;
mod quota;
// 音频频谱（音浪）：WASAPI 环回 + cava FFT，照 Lumedesktop spectrum 模块
mod spectrum;
// Atrium 式开始栏：Windows 开始菜单固定项 + 全应用搜索 + 独立玻璃面板
mod start_menu;
// Atrium 式右侧面板：托盘图标枚举 + 托盘/日历/通知三窗 + 状态圆环电量
mod tray_ui;
mod atrium_panels;
// 蓝牙外设电量：Windows PnP 设备属性，覆盖鼠标/键盘/耳机
mod bt_battery;
// 异地组网隧道：iroh（QUIC）应用层 TCP 转发，纯用户态、不需要管理员
mod tunnel;
// 桌面收入组件：常驻桌面层的小玻璃卡，显示今日已挣（开关在工作台设置里）
mod pay_widget;
// 工作激励：今日小目标 / 跨天大件心愿单 + 金额打码（incentive.json）
mod incentive;
// 文件中转站：拖进灵动岛的文件移动到 <盘符>:\PaneDesk-Transfer
mod transfer;
mod file_home;
// 液态玻璃为纯 CSS 样式，不做折射/扭曲；wgc.rs 与 glass_layer.rs 不参与编译。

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
/// 最近一次摆位结果：(面板宽, 面板高, 显示器序号)。多屏时换了屏必须重摆。
pub struct LauncherPlacement(pub std::sync::Mutex<(f64, f64, usize)>);

impl Default for LauncherPlacement {
    fn default() -> Self {
        Self(std::sync::Mutex::new((0.0, 0.0, 0)))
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
                        Some(commands::HotkeyAction::TaskManager) => {
                            // 没装 Argus 时会自己把用户带到下载中心
                            if let Err(e) = start_menu::launch_task_manager(app) {
                                eprintln!("[shortcut] {e}");
                            }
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
                        Some(commands::HotkeyAction::Taskbar) => {
                            // 开关系统任务栏：切完发事件，设置页的开关跟着变
                            let hidden = crate::taskbar::is_hidden();
                            if let Err(e) = taskbar::set_hide_taskbar(app.clone(), !hidden) {
                                eprintln!("[shortcut] toggle taskbar failed: {e}");
                            }
                        }
                        Some(commands::HotkeyAction::Search) => {
                            let h = app.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = search_window::search_toggle(h).await;
                            });
                        }
                        Some(commands::HotkeyAction::Ink) => {
                            let h = app.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = ink::ink_open(h).await;
                            });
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
        // 文件中转站：从灵动岛原生拖出文件到资源管理器
        .plugin(tauri_plugin_drag::init())
        // 原生菜单事件：时钟右键「关闭格子」/ 回收站右键（打开、清空）
        .on_menu_event(|app, event| {
            match event.id().as_ref() {
                "clock-close" => clock::set_clock_enabled(app.clone(), false),
                "trash-open" => {
                    let _ = trashcan::trash_open_bin();
                }
                // 清空回收站会弹系统确认框并自跑消息循环，必须离开主线程
                "trash-empty" => {
                    std::thread::spawn(trashcan::empty_bin_blocking);
                }
                _ => {}
            }
        })
        .setup(|app| {
            // 托盘菜单：打开设置 + 游戏防遮挡开关 + 退出；左键单击不弹菜单，双击也是打开设置
            let open_settings_item =
                MenuItem::with_id(app, "settings-open", "打开设置", true, None::<&str>)?;
            let game_on = dock_game::dock_game_enabled(app.handle().clone());
            let game_avoid_item = MenuItem::with_id(
                app,
                "game-avoid",
                game_avoid_label(game_on),
                true,
                None::<&str>,
            )?;
            // 点击后要就地改文案，下一次右键才是反向操作；MenuItem 是 Clone。
            let game_avoid_for_event = game_avoid_item.clone();
            let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_settings_item, &game_avoid_item, &quit])?;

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
                .tooltip("PaneDesk · 双击打开设置 · 右键菜单")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| {
                    match event.id().as_ref() {
                        "quit" => app.exit(0),
                        "settings-open" => open_settings(app),
                        "game-avoid" => {
                            let on = dock_game::toggle_enabled(app);
                            let _ = game_avoid_for_event.set_text(game_avoid_label(on));
                        }
                        _ => {}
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
            // 每条 Dock（主屏 + 副屏）都要挂，写死 "dock" 会让副屏菜单关不掉。
            register_dock_channel(app.handle(), "dock");
            app.manage(LauncherPlacement::default());
            // 必须早于快捷键注册：handler 会读这个状态
            app.manage(HotkeySuspended(AtomicBool::new(false)));
            setup_launcher(app.handle());
            hide_main_instead_of_close(app.handle());
            // 旧版「隐藏桌面图标」会把 SHELLDLL_DefView 藏起来导致整屏变黑，
            // 启动时先无条件把它恢复可见（显示是安全操作），再建各个挂件窗口
            sys::ensure_desktop_icon_view_visible();
            // 诊断日志必须早于任务栏 / Dock 初始化，否则启动阶段的事件会漏掉
            diagnostic::init(app.handle());
            alarm::init(app.handle());
            focus_water::init(app.handle());
            quota::init(app.handle());
            taskbar::init(app.handle());
            // Dock 名称提示窗：启动即建好（隐藏），悬停时只做移动+show
            docktip::init(app.handle());
            // Dock 悬停窗口预览窗：同上，显示在面板上方
            dockpreview::init(app.handle());
            // 控制中心（音量 + Wi-Fi）：启动即建好隐藏窗口
            ccwindow::init(app.handle());
            // Atrium 式开始栏：启动即建好隐藏窗口
            start_menu::init(app.handle());
            // Atrium 式右侧三块面板：启动即建好隐藏窗口
            atrium_panels::init(app.handle());
            // Atrium 式托盘 UIA 工作线程（STA）：读取/真点击都由它独占 COM
            tray_ui::init();
            // Dock 右键菜单窗：同上，浮在 Dock 上方
            dockmenu::init(app.handle());
            // 多屏：按「副屏也显示 Dock」开关对齐 dock/dock1… 的窗口数量，
            // 然后每条 Dock 各起一个守护线程（触底判定按各自屏幕隔离）
            sync_docks(app.handle());
            spawn_dock_keeper(app.handle(), "dock".to_string(), 0);
                        // 随记：按 memos.json 恢复单窗口面板（常驻/隐藏两种状态）
            memo::init(app.handle());
            todo_card::init(app.handle());
            // 桌面时钟挂件：按 clock.json 决定是否创建
            clock::init(app.handle());
            // 桌面格子：按 cells.json 恢复所有可见格子（每格一个窗口）
            cells::init(app.handle());
            snap_guides::init(app.handle());
            // 全局搜索：自建本地索引（后台扫描，不依赖 Everything）
            search::init(app.handle());
            // 系统监控采样（灵动岛折叠条 / 工作台 / 监控格子共用）
            sysmon::init(app.handle());
            // 音频频谱（音浪）：常驻 WASAPI 环回分析线程，前端 audio_spectrum 轮询
            spectrum::init();
            // 桌面回收站（默认关闭；设置里打开后建窗）
            trashcan::init(app.handle());
            // 顶部灵动岛（含剪贴板监听）；默认开启
            island::init(app.handle());
            island_avoid::init(app.handle());
            // QQ / 微信消息提醒（系统通知 + 任务栏提醒）
            messenger::init(app.handle());
            // 窗口销毁/显示事件 → 立刻通知 Dock 重拉运行区（否则退出的图标要多留一会儿）
            running::init(app.handle());
    dock_game::init(app.handle());
            // 工作台已停用：预热的空调用做占位（内部 WINDOW_ENABLED=false 直接 return），
            // 启动阶段不会再多出一份隐藏窗口 + WebView2 渲染进程的内存
            workbench::prewarm(app.handle());
            workbench::start_todo_reminder(app.handle().clone());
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
            account::account_profile,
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
            trashcan::trash_context_menu,
            trashcan::trash_delete,
            island::load_island_settings,
            island::island_hidden,
            island::island_set_enabled,
            island::island_save_appearance,
            island::island_set_sysmon,
            island::island_set_mode,
            island::island_save_position,
            island::island_open_settings,
            island::island_open_water_settings,
            island::island_translate,
            // 文件中转站
            transfer::transfer_drives,
            transfer::transfer_config_get,
            transfer::transfer_config_set,
            transfer::transfer_path,
            transfer::transfer_list,
            transfer::transfer_add,
            transfer::transfer_open_folder,
            transfer::transfer_take_back,
            transfer::transfer_delete,
            file_home::file_home_get,
            file_home::file_home_set,
            file_home::file_home_reset,
            file_home::file_home_open,
            file_home::file_home_organize,
            file_home::file_home_is_managed,
            file_home::file_home_move_out,
            file_home::file_home_remove_group,
            file_home::file_home_sync_groups,
            file_home::file_home_refresh_desktop,
            file_home::file_home_refresh_dock,
            file_home::file_home_group_dir,
            clipboard::clipboard_snapshot,
            clipboard::clipboard_copy,
            clipboard::clipboard_delete,
            clipboard::clipboard_toggle_favorite,
            clipboard::clipboard_clear,
            clipboard::clipboard_save_settings,
            media::media_snapshot,
            media::media_action,
            spectrum::audio_spectrum,
            lyrics::lyric_fetch,
            image_viewer::image_viewer_open,
            image_viewer::image_viewer_state,
            image_viewer::image_viewer_close,
            messenger::messenger_state,
            messenger::set_notifications_enabled,
            messenger::set_wechat_enabled,
            messenger::set_wechat_show,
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
            alarm::alarm_list,
            alarm::alarm_add,
            alarm::alarm_remove,
            alarm::alarm_set_enabled,
            alarm::alarm_snooze,
            alarm::alarm_dismiss,
            alarm::alarm_test,
            alarm::alarm_notify_mode,
            alarm::alarm_set_notify_mode,
            alarm::alarm_current,
            alarm::alarm_snooze_minutes,
            alarm::alarm_set_snooze_minutes,
            alarm::alarm_theme,
            alarm::alarm_set_theme,
            tidy::desktop_tiles,
            tidy::tidy_add_tiles,
            tidy::tidy_replace_dock,
            tidy::tidy_assign_group,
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
            dock_game::dock_game_settings,
            dock_game::dock_set_game_settings,
            dock_game::dock_game_enabled,
            dock_game::dock_game_toggle,
            dock_game::dock_game_test_window,
            commands::open_url,
            commands::open_qq_group,
            commands::list_browsers,
            commands::toggle_desktop_icons,
            commands::show_desktop,
            commands::prune_missing_tiles,
            commands::launcher_left_button_down,
            commands::dock_edge_hide_done,
            commands::dock_drag_begin,
            commands::dock_drag_end,
            commands::open_notification_source,
            commands::set_desktop_icons,
            commands::desktop_icons_visible,
            commands::autostart_enabled,
            commands::set_autostart,
            commands::show_main_window,
            commands::open_launcher_settings,
            commands::open_dock_settings,
            commands::toggle_dock_settings,
            commands::quit_app,
            commands::probe_path,
            commands::dock_add_paths,
            commands::launcher_add_items,
            commands::file_icon,
            commands::rename_target,
            island_avoid::island_avoid_settings,
            island_avoid::island_set_avoid_settings,
            cursor::cursor_pick_folder,
            cursor::cursor_settings,
            cursor::cursor_get_size,
            cursor::cursor_set_size,
            cursor::cursor_presets,
            cursor::cursor_apply,
            cursor::cursor_custom_list,
            cursor::cursor_import,
            cursor::cursor_delete_custom,
            search::search_settings,
            search::search_set_settings,
            search::search_files,
            search::search_open,
            search::list_dir,
            search::search_rebuild_index,
            search::search_index_status,
            search::search_drives,
            search::search_deep,
            search_window::search_toggle,
            search_window::search_hide,
            commands::onboarding_done,
            commands::onboarding_finish,
            commands::reset_all_configs,
            commands::export_configs,
            commands::export_configs_dialog,
            commands::export_legacy_configs_dialog,
            diagnostic::export_diagnostic_log,
            diagnostic::log_event,
            commands::import_configs,
            commands::load_app_settings,
            commands::set_theme,
            taskbar::set_hide_taskbar,
            taskbar::taskbar_hidden_state,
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
            weather::weather_search,
            weather::weather_provinces,
            weather::weather_cities,
            weather::weather_forecast,
            weather::weather_bump_seq,
            weather::weather_regions,
            weather::weather_add_region,
            weather::weather_remove_region,
            weather::weather_set_active,
            clock::set_clock_city,
            cells::load_cells,
            cells::add_cell,
            cells::remove_cell,
            cells::cell_save_bounds,
            cells::cell_drag_move,
            cells::cell_begin_resize,
            cells::cell_apply_size,
            cells::cell_add_items,
            cells::cell_remove_item,
            cells::cell_prune_missing,
            cells::cell_from_group,
            cells::copy_files_for_paste,
            cells::cell_copy_item,
            cells::cell_clear_items,
            cells::cell_set_layout,
            cells::set_cell_look,
            cells::cell_rename,
            cells::cell_set_data,
            cells::widget_open_settings,
            cells::widget_take_pending,
            cells::widget_clear_pending,
            snap::snap_hide_guides,
            album::album_images,
            album::album_folder_info,
            album::file_thumb,
            cells::cell_set_visible,
            cells::cell_set_expanded,
            sysmon::sysmon_snapshot,
            sysmon::process_ranking,
            toolbox::toolbox_resolve_page,
            toolbox::toolbox_resolve_github,
            toolbox::toolbox_download,
            toolbox::toolbox_cancel,
            toolbox::toolbox_download_dir,
            toolbox::toolbox_open_dir,
            toolbox::toolbox_apps_dir,
            toolbox::toolbox_open_apps_dir,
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
            workbench::todo_add,
            workbench::todo_toggle,
            workbench::todo_remove,
            workbench::todo_update,
            workbench::todo_set_reminder,
            ink::ink_settings,
            ink::ink_set_settings,
            ink::ink_open,
            ink::ink_close,
            ink::ink_is_open,
            ink::ink_set_passthrough,
            converter::ffmpeg_status,
            converter::ffmpeg_pick_install_dir,
            converter::ffmpeg_pick_exe,
            converter::ffmpeg_install,
            converter::convert_pick_files,
            converter::convert_pick_dir,
            converter::convert_images,
            converter::frame_pick_video,
            converter::frame_probe,
            converter::frame_extract,
            converter::converter_open_dir,
            disk_clean::clean_scan,
            disk_clean::clean_run,
            disk_clean::clean_disable_hibernation,
            disk_clean::clean_empty_recycle_bin,
            focus_water::focus_water_state,
            focus_water::focus_start,
            focus_water::focus_pause,
            focus_water::focus_reset,
            focus_water::focus_set_phase,
            focus_water::drink_water,
            focus_water::undo_drink,
            focus_water::focus_water_settings,
            quota::quota_state,
            quota::quota_connect_deepseek,
            quota::quota_connect_workbuddy,
            quota::quota_remove,
            quota::quota_refresh,
            todo_card::todo_card_state,
            todo_card::todo_card_set_visible,
            todo_card::todo_card_move,
            todo_card::todo_card_move_end,
            todo_card::todo_card_close,
            todo_card::todo_card_open_settings,
            todo_card::todo_card_drag_start,
            todo_card::todo_card_drag_move,
            todo_card::todo_card_drag_end,
            running::running_snapshot,
            running::running_toggle,
            running::running_activate,
            running::running_close,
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
            commands::all_shortcuts,
            commands::set_shortcut_slot,
            commands::load_translate_shortcut,
            commands::translate_shortcut_active,
            commands::set_workbench_shortcut,
            commands::load_workbench_shortcut,
            commands::workbench_shortcut_active,
            commands::set_task_manager_shortcut,
            commands::task_manager_shortcut_active,
            commands::set_taskbar_shortcut,
            commands::taskbar_shortcut_active,
            commands::set_calculator_shortcut,
            commands::load_calculator_shortcut,
            commands::calculator_shortcut_active,
            commands::open_calculator,
            commands::open_this_pc,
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
            pay_widget::pay_widget_save_size,
            start_menu::start_apps,
            start_menu::start_pins,
            start_menu::start_launch,
            start_menu::start_goto_download,
            start_menu::open_task_manager,
            start_menu::start_power,
            start_menu::start_toggle,
            start_menu::start_hide,
            tray_ui::tray_icons,
            tray_ui::tray_click,
            tray_ui::tray_open_system,
            tray_ui::tray_uia_probe,
            atrium_panels::panel_toggle,
            atrium_panels::panel_hide,
            atrium_panels::tray_toggle,
            atrium_panels::atrium_battery,
            atrium_panels::battery_snapshot,
            bt_battery::peripheral_batteries,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                videodl::stop_server();
                // 任务栏是我们藏起来的，退出必须还原，否则用户没有任何入口救回来
                taskbar::restore();
            }
        });
}

/// 是否由开机自启拉起（Run 键里写的是 `"...\PaneDesk.exe" --autostart`）。
#[allow(dead_code)]
fn launched_by_autostart() -> bool {
    std::env::args().skip(1).any(|a| a == sys::AUTOSTART_ARG)
}

/// 启动后主窗默认不打开（最小化）：只挂托盘 + 桌面挂件。
/// 用户从托盘 / Dock / 单实例回调点进来时才由 focus_main_window 显示。
fn show_main_unless_autostart(app: &tauri::AppHandle) {
    // 保留这个函数名，语义改为「确保主窗不露脸」；调用点不用改。
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.minimize();
        let _ = w.hide();
    }
}

/// 托盘里这枚开关的文案随当前状态翻转：开了就显示「关闭…」，没开就显示「开启…」。
fn game_avoid_label(on: bool) -> &'static str {
    if on { "关闭游戏防遮挡" } else { "开启游戏防遮挡" }
}

fn open_settings(app: &tauri::AppHandle) {
    // 托盘菜单点进来时前台是 explorer，直接 set_focus 会被前台锁吃掉；
    // focus_main_window 里做的是「收覆盖层 + 还原最小化 + 强抢前台」。
    commands::focus_main_window(app);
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
    let Some(area) = commands::work_area_at(app, 0) else {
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

/* ---------------- 多显示器 Dock ---------------- */

/// 建一条副屏 Dock（`dock1`…）。**必须在线程里调用**：
/// Windows 上同步建 WebView 窗口会死锁（同 clock / cells 的建窗约束）。
fn build_dock_window(app: &tauri::AppHandle, idx: usize) -> Result<(), String> {
    let label = commands::dock_label_of(idx);
    if app.get_webview_window(&label).is_some() {
        return Ok(());
    }
    let win = tauri::WebviewWindowBuilder::new(
        app,
        &label,
        tauri::WebviewUrl::App("dock.html".into()),
    )
    .title(&label)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .skip_taskbar(true)
    .resizable(false)
    .focused(false)
    // 与 tauri.conf.json 里那条 dock 完全一致：常驻桌面层 + 不进任务栏
    .always_on_bottom(true)
    .visible(false)
    .inner_size(800.0, 144.0)
    .build()
    .map_err(|e| format!("{label} build failed: {e}"))?;

    if let Ok(hwnd) = win.hwnd() {
        sys::make_tool_window(hwnd.0 as isize);
    }
    let _ = win.set_ignore_cursor_events(false);
    register_dock_channel(app, &label);
    // 先摆一次（此时前端还没上报尺寸，apply 会跳过；等 dock_resize 再来一次）
    commands::apply_dock_window(app, &label);
    spawn_dock_keeper(app, label.clone(), idx);
    eprintln!(
        "[dock] 已创建副屏 Dock {label} → 显示器 #{idx} {:?}",
        commands::monitor_bounds_at(app, idx)
    );
    Ok(())
}

/// 每条 Dock 都要挂「失焦 → 收起右键菜单」的通道（写死主屏那条会让副屏菜单关不掉）。
fn register_dock_channel(app: &tauri::AppHandle, label: &str) {
    let Some(dock) = app.get_webview_window(label) else {
        return;
    };
    let dock_app = app.clone();
    let own = label.to_string();
    dock.on_window_event(move |event| {
        if let tauri::WindowEvent::Focused(false) = event {
            let _ = dock_app.emit_to(&own, "dock-blur", ());
        }
    });
}

/// 按设置里的「副屏也显示 Dock」对齐实际窗口数量：
/// 开 → 每块屏一条；关 → 只留主屏那条，多余的关掉。
pub fn sync_docks(app: &tauri::AppHandle) {
    let want = match config::load(app) {
        Ok(cfg) if cfg.settings.dock_multi_screen => commands::monitor_count(app),
        _ => 1,
    };
    for idx in 1..want {
        let label = commands::dock_label_of(idx);
        if app.get_webview_window(&label).is_some() {
            continue;
        }
        let handle = app.clone();
        // 建窗必须在独立线程（同步命令 / 主线程里建窗会死锁）
        std::thread::spawn(move || {
            if let Err(e) = build_dock_window(&handle, idx) {
                eprintln!("[dock] {e}");
            }
        });
    }
    // 关掉多余的（用户关掉开关 / 拔掉显示器）
    for idx in want..8 {
        let label = commands::dock_label_of(idx);
        if let Some(w) = app.get_webview_window(&label) {
            let _ = w.close();
            eprintln!("[dock] 已移除多余 Dock {label}");
        }
    }
    commands::apply_all_docks(app);
}

/// 桌面整理面板尺寸：工作区的 86% × 74%（设计稿的「超大玻璃卡」）。
const LAUNCHER_W_RATIO: f64 = 0.86;
const LAUNCHER_H_RATIO: f64 = 0.74;

/// 按屏幕比例摆放启动台窗口：面板 86% × 74%，四周再加一圈阴影留白。
///
/// `force = false` 且尺寸与上次相同时直接跳过 —— 用户把面板拖到别处后，
/// 改透明度等保存动作不会再把它拽回屏幕中央。
pub fn place_launcher_window(app: &tauri::AppHandle, force: bool) {
    // 托盘 / 全局快捷键：按光标所在那块屏摆
    let idx = commands::dock_monitor_index(&commands::dock_label_at_cursor(app)).unwrap_or(0);
    place_launcher_window_on(app, idx, force);
}

/// 按指定显示器摆启动台（多屏时「点哪条 Dock 的整理图标，就在那块屏中间弹出」）
pub fn place_launcher_window_on(app: &tauri::AppHandle, monitor: usize, force: bool) {
    let Some(launcher) = app.get_webview_window("launcher") else {
        return;
    };
    let Some(area) = commands::work_area_at(app, monitor) else {
        return;
    };
    // 整张面板的大小档位：4 = 100%（工作区 86%×74%），2 = 50%，1 = 25%。
    // 只改 Rust 算出的窗口尺寸即可 —— CSS 的 .launcher-panel 是
    // `calc(100vw - 240px)` / `calc(100vh - 240px)`，会自动填满新窗口。
    // 下限保证 x1 在小屏上仍能放得下分类胶囊和几行磁贴。
    let size_factor = crate::config::load_launcher(app)
        .map(|c| (c.panel.panel_scale.clamp(1, 4) as f64) / 4.0)
        .unwrap_or(1.0);
    let panel_width = (area.width as f64 / area.scale * LAUNCHER_W_RATIO * size_factor).max(420.0);
    let panel_height =
        (area.height as f64 / area.scale * LAUNCHER_H_RATIO * size_factor).max(300.0);
    if !force {
        if let Some(state) = app.try_state::<LauncherPlacement>() {
            let last = state.0.lock().map(|v| *v).unwrap_or((0.0, 0.0, 0));
            if last == (panel_width, panel_height, monitor) {
                return;
            }
        }
    }
    if let Some(state) = app.try_state::<LauncherPlacement>() {
        if let Ok(mut last) = state.0.lock() {
            *last = (panel_width, panel_height, monitor);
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

/// 「触底滑出」的触发阈值：光标离屏幕物理底边不超过这么多像素才算触底。
///
/// 只留 2px —— 用户要的是「顶到屏幕最下面那条边才弹」，给 10px 会在离底还有
/// 一小段距离时就滑出来，手感是「还没到底就冒出来」。
const EDGE_TRIGGER_PX: i32 = 2;

/// Dock 常驻桌面层的守护线程（照 DeskBox 的 DesktopPinned 方案）。
///
/// 核心是**把 Explorer 桌面图标宿主 SHELLDLL_DefView 设为窗口 owner**：
/// - owner 关系只给出「永远在桌面之上」这一个最低约束，普通应用窗口照样盖得住它；
/// - 它让窗口能扛过 Windows「显示桌面」（Win+D）—— 这是 DeskBox 源码里写明采用该方案的动机。
/// 附带的保活（都幂等、只在需要时动作，避免重发 HWND_BOTTOM 造成闪烁）：
/// 1. `WS_EX_TOOLWINDOW` —— tao 会整体重写 ex-style 把它抹掉；
/// 2. 被最小化 / 被隐藏则无激活拉回；
/// 3. Explorer 重启后重新寻找桌面图标宿主并重新附加。
fn spawn_dock_keeper(app: &tauri::AppHandle, label: String, monitor_idx: usize) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut def_view: isize = 0;
        let mut placed = false;
        let mut last_log = Instant::now() - Duration::from_secs(5);
        // 上一次生效的层级组合 (edge, topmost)。只在组合变化时改层级，
        // 避免每 80ms 重发 SetWindowPos 闪烁。
        // 之所以不是只记 edge：拖拽模式新增了「Dock 置顶」开关，开/关也要换一套层级。
        let mut last_layer: Option<(bool, bool)> = None;
        // 游戏防遮挡状态翻转：只在变化时记日志，避免 80ms 刷屏
        let mut last_game_active = false;
        // 触底滑出的上一次「该显示」状态，避免每 80ms 反复发事件
        let mut last_should: Option<bool> = None;
        // 触底滑出：鼠标离开 Dock 范围的起始时刻（收起延迟计时，见 edge 分支）
        let mut left_since: Option<Instant> = None;
        // Dock 总开关的上一轮状态：重新打开时要强制复位层级/动画状态并 show
        let mut last_enabled: Option<bool> = None;

        loop {
            std::thread::sleep(Duration::from_millis(80));
            // 窗口被关掉（用户关「副屏也显示 Dock」/ 拔显示器）→ 看守线程自行退出
            let Some(dock) = app.get_webview_window(&label) else {
                eprintln!("[dock:{label}] 窗口已销毁，守护线程退出");
                return;
            };

            let cfg = crate::config::load(&app).unwrap_or_default();
            let enabled = cfg.settings.dock_enabled;
            if last_enabled != Some(enabled) {
                if !enabled {
                    let _ = dock.hide();
                } else {
                    // 重新打开：让下面的层级分支和显隐分支都重新跑一遍
                    last_layer = None;
                    last_should = None;
                    left_since = None;
                    let _ = dock.show();
                }
                last_enabled = Some(enabled);
            }
            if !enabled {
                if dock.is_visible().unwrap_or(false) {
                    let _ = dock.hide();
                }
                last_should = Some(false);
                continue;
            }
            let edge = cfg.settings.mode == "edge";
            // edge 模式天生置顶；拖拽模式只有在「Dock 置顶」开关打开时才置顶。
            // 置顶的窗口**不能挂桌面 owner**，否则 SetWindowPos(HWND_TOPMOST) 会被系统忽略。
            let want_top = edge || (!edge && cfg.settings.dock_always_on_top);
            // 游戏防遮挡：前台是全屏无边框游戏时，临时降层（让游戏盖住 Dock）。
            // 用 effective_top 参与层级切换与保活，但**不改 want_top**——edge 模式
            // 的触底滑出判定还要用它，游戏退出后 layer 变化会自动触发恢复置顶。
            let game_active = crate::dock_game::GAME_ACTIVE.load(Ordering::Relaxed);
            if game_active != last_game_active {
                last_game_active = game_active;
                crate::diagnostic::log(
                    "dock",
                    format!("game avoid active={game_active} label={label}"),
                );
            }
            let game_hide = game_active && crate::dock_game::action() == "hide";
            let effective_top = want_top && !game_active;
            let layer = (edge, effective_top);
            let hwnd = dock.hwnd().map(|h| h.0 as isize).ok();

            // 行为=隐藏：游戏期间 Dock 完全收起（edge 模式也不触底滑出）
            if game_hide {
                if dock.is_visible().unwrap_or(false) { let _ = dock.hide(); }
                commands::set_edge_wanted(&label, false);
                last_should = Some(false);
                continue;
            }

            // ---------- 模式 / 置顶开关切换：调整层级 ----------
            if last_layer != Some(layer) {
                // 两套模式的状态互相污染是「切换后 Dock 消失」的根源：
                // - last_should 停在 Some(false) / edge_wanted 还是 false，切回来时不发 enter 事件；
                // - 前端面板上残留的 .edge-leave（opacity:0 + translateY(120%)），
                //   窗口明明 show 了，画面却是空的。
                // 所以切换时一律复位，并让前端把动画类摘掉。
                last_should = None;
                left_since = None;
                commands::set_edge_wanted(&label, false);
                commands::set_edge_drag(&label, false);
                let _ = app.emit_to(&label, "dock-edge-reset", ());
                if let Some(raw) = hwnd {
                    if effective_top {
                        // 有桌面 owner 的窗口无法置顶，必须先脱离桌面层
                        sys::detach_from_desktop_layer(raw);
                        // ★ 必须先清掉 tao 的 ALWAYS_ON_BOTTOM flag（tauri.conf 里
                        //   dock 是 alwaysOnBottom: true）：tao 的 WM_WINDOWPOSCHANGING
                        //   处理里写着 `if flags.contains(ALWAYS_ON_BOTTOM) {
                        //   hwndInsertAfter = HWND_BOTTOM }`，会把我们每一次
                        //   SetWindowPos(HWND_TOPMOST) 的 z 序参数强行改成 HWND_BOTTOM。
                        let _ = dock.set_always_on_bottom(false);
                        let _ = dock.set_always_on_top(true);
                        // tao 的 set_always_on_top 走异步队列，这里同步兜底；
                        // 守护线程每轮还会再核对一次。
                        sys::ensure_topmost(raw);
                        if edge {
                            let _ = dock.hide(); // 初始收起，等鼠标触底
                        } else {
                            // 拖拽 + 置顶：窗口要一直显示，只是不再挂桌面层
                            let _ = dock.show();
                            sys::show_no_activate(raw);
                        }
                    } else {
                        let _ = dock.set_always_on_top(false);
                        // 回到桌面层：tao 的 flag 要装回去，否则 attach 压到底部后
                        // 任意一次 SetWindowPos 都会把它掀到 z 序顶层
                        let _ = dock.set_always_on_bottom(true);
                        // 触底滑出模式里窗口可能正处在 hide 状态，这里必须显式 show
                        let _ = dock.show();
                        sys::show_no_activate(raw);
                        placed = false; // 下一轮重新 attach 桌面层
                    }
                    // 只有真的改过层级才算切换完成：hwnd 还没就绪时不记，
                    // 否则会永远停在「以为切过了」，桌面层 owner 和置顶都补不上。
                    last_layer = Some(layer);
                }
            }

            if let Some(raw) = hwnd {
                // tao 会绝对赋值重写 GWL_EXSTYLE，tool-window 位要周期保活
                sys::ensure_tool_window(raw);
                // 置顶同样要保活：掉出置顶带时 Dock 会被别的窗口整个盖住，
                // 表现就是「桌面上触底能滑出来，开着别的窗口就滑不出来」。
                // 幂等，只有真掉了才发一次 SetWindowPos，不会闪。
                // 游戏期间 effective_top=false：跳过保活，否则刚降层又被拉回置顶。
                if effective_top {
                    sys::ensure_topmost(raw);
                }
            }

            // ---------- 触底滑出模式：置顶 + 鼠标碰屏幕底部才出现 ----------
            if edge {
                let (cx, cy) = sys::cursor_pos();
                // 触发点是**这条 Dock 所在屏幕**的物理最底边（任务栏底边），
                // 不是工作区底（那是任务栏上沿），也不是「光标所在那块屏」——
                // 多屏时常驻两条 Dock，用光标那块屏判断会让两条一起弹。
                let bounds = commands::monitor_bounds_at(&app, monitor_idx);
                // 停靠边决定「碰哪条边才滑出」：底部认物理底边，左侧认左边，右侧认右边。
                let side = cfg.settings.dock_side.clone();
                let (edge_pos, on_screen) = match bounds {
                    Some((l, t, r, b)) => (
                        match side.as_str() {
                            "left" => l,
                            "right" => r,
                            _ => b,
                        },
                        cx >= l && cx < r && cy >= t && cy < b,
                    ),
                    // 取不到（远程桌面 / 显示器热插拔瞬间）就退回主屏：宁可
                    // 边界算得糙一点，也不能让整个「滑出」直接失效。
                    None => (
                        match side.as_str() {
                            "left" => app.primary_monitor().ok().flatten().map(|m| m.position().x).unwrap_or(0),
                            "right" => app
                                .primary_monitor()
                                .ok()
                                .flatten()
                                .map(|m| m.position().x + m.size().width as i32)
                                .unwrap_or(i32::MAX),
                            _ => app
                                .primary_monitor()
                                .ok()
                                .flatten()
                                .map(|m| m.position().y + m.size().height as i32)
                                .unwrap_or(i32::MAX),
                        },
                        true,
                    ),
                };
                let near_edge = on_screen
                    && match side.as_str() {
                        "left" => cx <= edge_pos + EDGE_TRIGGER_PX,
                        "right" => cx >= edge_pos.saturating_sub(EDGE_TRIGGER_PX),
                        _ => cy >= edge_pos.saturating_sub(EDGE_TRIGGER_PX),
                    };
                // 只有 Dock 已经显示时才认「鼠标在 Dock 上」。
                // 隐藏状态下窗口还停在原位，不判可见性就等于「手一进到 Dock 本该
                // 出现的那片区域就弹出来」，同样不够触底。
                let in_dock = dock.is_visible().unwrap_or(false)
                    && match (dock.outer_position(), dock.outer_size()) {
                    (Ok(p), Ok(sz)) => {
                        cx >= p.x - 8
                            && cx <= p.x + sz.width as i32 + 8
                            && cy >= p.y - 8
                            && cy <= p.y + sz.height as i32 + 8
                    }
                    _ => false,
                };
                // 拖动中不能收起：原生拖动循环里鼠标会短暂离开窗口矩形，
                // 一旦按 in_dock 判定就会「拖到一半面板消失」。
                // pointerup 会被拖动循环吞掉，所以用真实按键状态兜底解除。
                if commands::edge_drag(&label) && !sys::left_button_down() {
                    commands::set_edge_drag(&label, false);
                }
                let dragging = commands::edge_drag(&label);
                // 弹窗（控制中心 / 多窗口预览）自己管显隐，Dock 不再为它们的
                // 矩形开特例 —— 互相知道对方矩形就是「打补丁」，改一边必然牵动另一边。
                let should_show = near_edge || in_dock || dragging;
                commands::set_edge_wanted(&label, should_show);

                // ---- 收起延迟 ------------------------------------------------
                // 常驻应用有多个窗口时，鼠标要从 Dock 移到它弹出的窗口预览/菜单上去点，
                // 只要一离开 Dock 矩形就立刻发 leave，面板会在半路沉下去，根本点不到。
                // 这里要求「持续离开超过 delay_ms」才允许收起；中途回来就取消计时。
                // 0 = 保持原来的立刻收起（老配置没这个字段时默认 500ms）。
                let delay_ms = cfg.settings.edge_hide_delay_ms.clamp(0.0, 5000.0) as u64;
                let hide_ready = if should_show {
                    left_since = None;
                    false
                } else {
                    match left_since {
                        None => {
                            left_since = Some(Instant::now());
                            delay_ms == 0
                        }
                        Some(t) => t.elapsed() >= Duration::from_millis(delay_ms),
                    }
                };
                let target_show = should_show || !hide_ready;

                // 显隐一律走 tao（绕过它裸 ShowWindow 会让后续 hide() 被跳过）
                if last_should != Some(target_show) {
                    if target_show {
                        // 先发事件让前端把面板摆到窗口下方，再 show，
                        // 这样第一帧就是从底部往上弹，不会先闪一下完整 Dock
                        let _ = app.emit_to(&label, "dock-edge-enter", ());
                        let _ = dock.show();
                        // tao 的 show 会重放窗口 flag（dock 在 tauri.conf 里是
                        // alwaysOnBottom），显示完立刻把置顶补回来，否则会被
                        // 前面那个窗口盖住，表现就是「滑出来了但看不见」。
                        if let Some(raw) = hwnd {
                            if effective_top { sys::ensure_topmost(raw); }
                        }
                    } else {
                        // 收起动画播完，前端调 dock_edge_hide_done 才真正 hide
                        let _ = app.emit_to(&label, "dock-edge-leave", ());
                    }
                    last_should = Some(target_show);
                    // 打印的是动作之后的状态，方便现场核对「到底弹没弹、是不是置顶」
                    eprintln!(
                        "[dock:{label}] edge side={side} show={target_show} cursor=({cx},{cy}) edge={edge_pos} trigger<= {} topmost={} visible={} in_dock={in_dock} delay_ms={delay_ms}",
                        edge_pos.saturating_sub(EDGE_TRIGGER_PX),
                        hwnd.map(sys::is_topmost).unwrap_or(false),
                        dock.is_visible().unwrap_or(false),
                    );
                }
                continue;
            }

            // ---------- 拖拽模式 ----------
            let visible = dock.is_visible().unwrap_or(false);
            let minimized = hwnd.map(sys::is_minimized).unwrap_or(false);
            let mut owner_ok = false;

            if let Some(raw) = hwnd {
                if want_top {
                    // 「Dock 置顶」开着：**不能挂桌面 owner**（有 owner 的窗口
                    // SetWindowPos(HWND_TOPMOST) 会被系统忽略）。层级已经在上面的
                    // 切换块里设好、每轮 ensure_topmost 保活，这里只负责显隐。
                    // 代价是 Win+D 时不再靠桌面层扛，但置顶窗本来就在所有窗口之上。
                    if minimized {
                        sys::restore_if_minimized(raw);
                    }
                    if !visible {
                        sys::show_no_activate(raw);
                    }
                } else {
                    // 默认：常驻桌面层（SHELLDLL_DefView 作 owner + HWND_BOTTOM）
                    if def_view == 0 || !sys::is_window(def_view) {
                        def_view = sys::find_desktop_icon_view();
                        placed = false;
                    }
                    if def_view != 0 && (!placed || sys::owner_of(raw) != def_view) {
                        placed = sys::attach_to_desktop_layer(raw, def_view);
                    }
                    owner_ok = def_view != 0 && sys::owner_of(raw) == def_view;

                    if minimized {
                        sys::restore_if_minimized(raw);
                    }
                    if !visible {
                        sys::show_no_activate(raw);
                    }
                }
            }

            if last_log.elapsed() >= Duration::from_secs(2) {
                last_log = Instant::now();
                let (fg_class, fg_rect) = sys::foreground_info();
                eprintln!(
                    "[dock:{label}] mode=drag top={want_top} visible={visible} minimized={minimized} owner_ok={owner_ok} def_view=0x{def_view:X} fg={fg_class} fg_rect=({},{},{},{})",
                    fg_rect.left, fg_rect.top, fg_rect.right, fg_rect.bottom
                );
            }
        }
    });
}
