#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod autostart;
mod catalog;
mod clock;
mod diagnostics;
mod hotkey;
mod launch;
mod notify;
mod resources;
mod scoop;
mod single_instance;
mod storage;
mod tray;
mod view;

use gpui::{
    App, AppContext, Bounds, Image, ImageFormat, WindowBounds, WindowOptions, point, px, size,
};
use gpui_component::{Root, WindowExt};
use std::sync::{Arc, LazyLock};

fn restored_bounds(placement: storage::WindowPlacement, cx: &App) -> Option<WindowBounds> {
    let bounds = Bounds::new(
        point(px(placement.x), px(placement.y)),
        size(px(placement.width), px(placement.height)),
    );
    if !cx
        .displays()
        .iter()
        .any(|display| display.bounds().intersects(&bounds))
    {
        // The monitor this window lived on is gone; use the centered default.
        return None;
    }
    Some(if placement.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    })
}

pub(crate) static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../assets/superbay-app.png").to_vec(),
    ))
});

fn main() {
    if !single_instance::acquire() {
        return;
    }
    diagnostics::init();
    diagnostics::info(concat!("SuperBay ", env!("CARGO_PKG_VERSION"), " 启动"));
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);
            // Windows 通知中心按 AppUserModelID 归档通知，缺了这个身份，
            // 长任务完成后的系统通知会显示成裸进程名甚至被丢弃。
            cx.set_app_identity("com.superbay.launcher", "SuperBay");
            view::bind_keys(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let preferences = match storage::Settings::load() {
                Ok(settings) => Some(settings),
                Err(error) => {
                    diagnostics::warn(format!("读取设置失败 · {error:#}"));
                    None
                }
            };
            let start_minimized = std::env::args_os().any(|argument| argument == "--minimized")
                || preferences
                    .as_ref()
                    .is_some_and(storage::Settings::start_minimized);
            let hotkey_setting = preferences
                .as_ref()
                .map(|settings| settings.hotkey().to_owned())
                .unwrap_or_else(|| hotkey::DEFAULT.to_owned());
            let (hotkey, hotkey_setting_error) = match hotkey::from_setting(&hotkey_setting) {
                Ok(hotkey) => (hotkey, None),
                Err(error) => (
                    hotkey::from_setting(hotkey::DEFAULT).unwrap_or(None),
                    Some(error),
                ),
            };
            let window_bounds = preferences
                .as_ref()
                .and_then(storage::Settings::window_placement)
                .and_then(|placement| restored_bounds(placement, cx))
                .unwrap_or_else(|| {
                    WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(760.)), cx))
                });
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(window_bounds),
                    window_min_size: Some(size(px(820.), px(530.))),
                    focus: !start_minimized,
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("SuperBay".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    if start_minimized {
                        tray::hide(window);
                    }
                    let view = cx.new(|cx| view::Workspace::new(window, cx));
                    let workspace = view.downgrade();
                    let root = cx.new(|cx| Root::new(view, window, cx));
                    let (send, receive) = async_channel::unbounded();
                    let tray = tray::install(
                        window,
                        send,
                        &tray::Preferences {
                            hotkey: hotkey.clone(),
                        },
                    );
                    let tray_ready = match tray {
                        Ok((handle, hotkey_error)) => {
                            if let Some(error) = hotkey_error {
                                window.push_notification(format!("{error:#}"), cx);
                            }
                            let _ =
                                workspace.update(cx, |workspace, _| workspace.attach_tray(handle));
                            true
                        }
                        Err(error) => {
                            diagnostics::warn(format!("托盘初始化失败 · {error:#}"));
                            window.push_notification(format!("托盘初始化失败 · {error:#}"), cx);
                            false
                        }
                    };
                    if let Some(error) = hotkey_setting_error {
                        diagnostics::warn(format!("唤起快捷键不可用 · {error:#}"));
                        window.push_notification(
                            format!("{error:#}，已使用 {}", hotkey::DEFAULT_LABEL),
                            cx,
                        );
                    }
                    if start_minimized && !tray_ready {
                        // Do not strand the user without a window when the tray failed.
                        tray::reveal(window);
                    }
                    let notice_workspace = workspace.clone();
                    let notice_window = window.window_handle();
                    cx.on_system_notification_response(move |response, cx| {
                        // 只认自己投递的通知（tag 以 superbay 开头），点击即召回窗口。
                        if !response.tag.starts_with("superbay") {
                            return;
                        }
                        // 动作按钮「打开环境管理」直接落到面板，点通知本体只召回窗口。
                        let hub = response.action_id.as_deref() == Some(notify::OPEN_HUB);
                        let _ = notice_window.update(cx, |_, window, cx| {
                            tray::reveal(window);
                            window.activate_window();
                            let _ = notice_workspace.update(cx, |workspace, cx| {
                                workspace.summon(window, cx);
                                if hub {
                                    workspace.open_tray_hub(window, cx);
                                }
                            });
                        });
                    });
                    let tray_workspace = workspace.clone();
                    window
                        .spawn(cx, async move |cx| {
                            while let Ok(event) = receive.recv().await {
                                let result = cx.update(|window, cx| match event {
                                    tray::Event::Show => {
                                        let _ = tray_workspace.update(cx, |workspace, cx| {
                                            workspace.summon(window, cx)
                                        });
                                    }
                                    tray::Event::Hub => {
                                        let _ = tray_workspace.update(cx, |workspace, cx| {
                                            workspace.summon(window, cx);
                                            workspace.open_tray_hub(window, cx);
                                        });
                                    }
                                    tray::Event::Settings => {
                                        let _ = tray_workspace.update(cx, |workspace, cx| {
                                            workspace.summon(window, cx);
                                            workspace.open_tray_settings(window, cx);
                                        });
                                    }
                                    tray::Event::Quit => {
                                        let _ = tray_workspace.update(cx, |workspace, cx| {
                                            workspace.persist_window(window, cx);
                                        });
                                        if tray_workspace
                                            .update(cx, |workspace, cx| {
                                                workspace.flush_notes(window, cx)
                                            })
                                            .unwrap_or(true)
                                        {
                                            diagnostics::info("通过托盘退出");
                                            cx.quit();
                                        } else {
                                            tray::reveal(window);
                                        }
                                    }
                                });
                                if result.is_err() {
                                    break;
                                }
                            }
                        })
                        .detach();
                    window.on_window_should_close(cx, move |window, cx| {
                        let _ = workspace
                            .update(cx, |workspace, cx| workspace.persist_window(window, cx));
                        let saved = workspace
                            .update(cx, |workspace, cx| workspace.flush_notes(window, cx))
                            .unwrap_or(true);
                        if !saved {
                            return false;
                        }
                        if !tray_ready {
                            let _ = workspace.update(cx, |workspace, cx| workspace.quit_app(cx));
                            return true;
                        }
                        match workspace
                            .update(cx, |workspace, _| workspace.close_action())
                            .unwrap_or(view::CloseAction::Ask)
                        {
                            view::CloseAction::Ask => {
                                if !window.has_active_dialog(cx) {
                                    let _ = workspace.update(cx, |workspace, cx| {
                                        workspace.confirm_close(window, cx)
                                    });
                                }
                                false
                            }
                            view::CloseAction::Tray => {
                                let _ = workspace
                                    .update(cx, |workspace, cx| workspace.hide_to_tray(window, cx));
                                false
                            }
                            view::CloseAction::Quit => {
                                let _ =
                                    workspace.update(cx, |workspace, cx| workspace.quit_app(cx));
                                true
                            }
                        }
                    });
                    root
                },
            );
            cx.spawn(async move |cx| {
                if let Err(error) = result.await {
                    diagnostics::error(format!("无法创建主窗口 · {error:#}"));
                    let message = format!("{error:#}");
                    cx.update(|cx| {
                        view::report_startup_error(&message);
                        cx.quit();
                    });
                }
            })
            .detach();
        });
}
