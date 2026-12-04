use anyhow::{Context as _, Result, bail};
use gpui::{
    Bounds, Context, FocusHandle, Keystroke, TitlebarOptions, Window, WindowBounds, WindowOptions,
    div, prelude::*, px, size,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Root, Sizable, StyledExt, button::ButtonVariants,
    h_flex, kbd::Kbd, switch::Switch, v_flex,
};

use super::{dialogs::field, launch_settings::pick_path, *};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tab {
    Appearance,
    Tray,
    Terminal,
    Workspaces,
    Scoop,
    About,
}

impl Tab {
    const ALL: [(Self, &str, IconName); 6] = [
        (Self::Appearance, "外观", IconName::Palette),
        (Self::Tray, "托盘", IconName::Minimize),
        (Self::Terminal, "外部终端", IconName::SquareTerminal),
        (Self::Workspaces, "工作区", IconName::FolderOpen),
        (Self::Scoop, "Scoop", IconName::Frame),
        (Self::About, "关于", IconName::Info),
    ];
}

pub(super) struct SettingsPage {
    workspace: Entity<Workspace>,
    tab: Tab,
    terminal: Entity<InputState>,
    arguments: Entity<InputState>,
    scoop: Entity<InputState>,
    hotkey_recording: Option<gpui::Subscription>,
    pub(super) hotkey_error: Option<gpui::SharedString>,
}

impl SettingsPage {
    fn new(
        workspace: Entity<Workspace>,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (terminal, arguments, scoop) = {
            let state = workspace.read(cx);
            match state.settings.as_ref() {
                Some(settings) => {
                    let (terminal, arguments) = settings.terminal();
                    (
                        terminal.to_owned(),
                        arguments.to_owned(),
                        settings.scoop_root().unwrap_or_default().to_owned(),
                    )
                }
                None => (String::new(), String::new(), String::new()),
            }
        };
        // Settings live on Workspace; repaint this page only when that data
        // changes, never as a side effect of the main window's own redraws.
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self {
            workspace,
            tab,
            terminal: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(terminal)
                    .placeholder("使用 Windows 控制台")
            }),
            arguments: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(arguments)
                    .placeholder(r#"-d "{cwd}" {command}"#)
            }),
            scoop: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(scoop)
                    .placeholder("自动检测")
            }),
            hotkey_recording: None,
            hotkey_error: None,
        }
    }

    pub(super) fn stop_hotkey_recording(&mut self) {
        self.hotkey_recording = None;
    }

    fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.stop_hotkey_recording();
        self.hotkey_error = None;
        self.tab = tab;
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        self.workspace
            .update(cx, |workspace, cx| workspace.clear_settings_state(id, cx));
        window.remove_window();
    }
}

pub(super) struct SettingsView {
    workspace: Entity<Workspace>,
    page: Entity<SettingsPage>,
    focus: FocusHandle,
}

impl SettingsView {
    fn new(
        workspace: Entity<Workspace>,
        page: Entity<SettingsPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window);
        Self {
            workspace,
            page,
            focus,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        self.workspace
            .update(cx, |workspace, cx| workspace.clear_settings_state(id, cx));
        window.remove_window();
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page(cx)
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialogs = Root::render_dialog_layer(window, cx);
        let notifications = Root::render_notification_layer(window, cx);
        div()
            .id("settings-window")
            .size_full()
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &EscapeWorkspace, window, cx| this.close(window, cx)))
            .child(self.page.clone())
            .children(dialogs)
            .children(notifications)
    }
}

impl Workspace {
    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_settings_window(window) {
            // Closing from inside the settings window must not re-enter it
            // through its own handle; clear the shared state, then remove it
            // from this window's own update.
            let id = window.window_handle().window_id();
            self.clear_settings_state(id, cx);
            window.remove_window();
        } else {
            self.open_settings_window(window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_settings_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_window_at(None, window, cx);
    }

    fn open_settings_window_at(
        &mut self,
        tab: Option<Tab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.settings_window {
            if handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                if let (Some(tab), Some(page)) = (
                    tab,
                    self.settings_page.as_ref().and_then(|page| page.upgrade()),
                ) {
                    page.update(cx, |page, cx| page.set_tab(tab, cx));
                }
                return;
            }
            self.settings_window = None;
        }
        if self.settings.is_none() {
            return;
        }
        let workspace = cx.weak_entity();
        let workspace_entity = cx.entity();
        let main_window = window.window_handle();
        let display = window.display(cx);
        let display_id = display.as_ref().map(|display| display.id());
        let area = display
            .as_ref()
            .map(|display| display.bounds().size)
            .unwrap_or(size(px(1040.), px(760.)));
        let preferred = size(
            px(1040.).min(area.width - px(48.)),
            px(760.).min(area.height - px(84.)),
        );
        let bounds = Bounds::centered(display_id, preferred, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("设置 · SuperBay".into()),
                ..Default::default()
            }),
            display_id,
            window_min_size: Some(size(
                px(860.).min(preferred.width),
                px(620.).min(preferred.height),
            )),
            is_resizable: true,
            ..Default::default()
        };
        // Opening synchronously from a Workspace update would re-enter its
        // listeners while the window is being created. Defer until it unwinds.
        cx.defer(move |cx| {
            let close_workspace = workspace.clone();
            let result = cx.open_window(options, move |window, cx| {
                let page = cx.new(|cx| {
                    SettingsPage::new(
                        workspace_entity.clone(),
                        tab.unwrap_or(Tab::Appearance),
                        window,
                        cx,
                    )
                });
                let close_workspace = close_workspace.clone();
                let page_workspace = close_workspace.clone();
                window.on_window_should_close(cx, move |window, cx| {
                    let id = window.window_handle().window_id();
                    let _ = close_workspace.update(cx, |this, cx| {
                        if this
                            .settings_window
                            .is_none_or(|handle| handle.window_id() == id)
                        {
                            this.settings_window = None;
                            this.settings_page = None;
                            this.cancel_hotkey_recording(cx);
                        }
                    });
                    true
                });
                let _ = page_workspace.update(cx, |this, _| {
                    this.settings_page = Some(page.downgrade());
                });
                let settings =
                    cx.new(|cx| SettingsView::new(workspace_entity.clone(), page, window, cx));
                cx.new(|cx| gpui_component::Root::new(settings, window, cx))
            });
            match result {
                Ok(handle) => {
                    let _ = workspace.update(cx, |this, _| {
                        this.settings_window = Some(handle);
                    });
                }
                Err(error) => {
                    crate::diagnostics::warn(format!("无法打开设置窗口 · {error:#}"));
                    let _ = cx.update_window(main_window, |_, window, cx| {
                        window.push_notification(format!("无法打开设置窗口 · {error:#}"), cx);
                    });
                }
            }
        });
    }

    pub(crate) fn open_tray_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_window_at(Some(Tab::Tray), window, cx);
        cx.notify();
    }

    pub(super) fn cancel_hotkey_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.settings_page.as_ref().and_then(|page| page.upgrade()) {
            page.update(cx, |page, cx| {
                if page.hotkey_recording.is_some() {
                    page.stop_hotkey_recording();
                    page.hotkey_error = None;
                    cx.notify();
                }
            });
        }
    }
}

struct Ui {
    theme: String,
    hotkey: String,
    start_minimized: bool,
    named_only: bool,
    hide_empty: bool,
    presets: Vec<(String, std::path::PathBuf)>,
    root: Option<std::path::PathBuf>,
    grid: bool,
    autostart: bool,
    tray_available: bool,
    tray_hotkey: Option<Keystroke>,
    tray_registered: bool,
    close_action: CloseAction,
}

impl SettingsPage {
    /// Apply one committed change back to the shared settings on Workspace and
    /// repaint only this page. Scroll, typing and tab switches never take this
    /// path, so the main window stays quiet.
    fn commit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Workspace, &mut Context<Workspace>, &mut Window),
    ) {
        self.workspace
            .update(cx, |workspace, cx| apply(workspace, cx, window));
        cx.notify();
    }

    fn page(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme();
        let tone = design::Tone::from_theme(theme);
        let line = tone.line;
        let muted = tone.muted;
        let selected = self.tab;
        let ui = {
            let workspace = self.workspace.read(cx);
            let settings = workspace.settings.as_ref();
            Ui {
                theme: settings
                    .map(|settings| settings.theme().to_owned())
                    .unwrap_or_default(),
                hotkey: settings
                    .map(|settings| settings.hotkey().to_owned())
                    .unwrap_or_default(),
                start_minimized: settings.is_some_and(|settings| settings.start_minimized()),
                named_only: settings.is_some_and(|settings| settings.named_only()),
                hide_empty: settings.is_some_and(|settings| settings.hide_empty_categories()),
                presets: settings
                    .map(|settings| settings.presets())
                    .unwrap_or_default(),
                root: workspace.root.clone(),
                grid: workspace.grid,
                autostart: workspace.autostart,
                tray_available: workspace.tray.is_some(),
                tray_hotkey: workspace
                    .tray
                    .as_ref()
                    .and_then(crate::tray::Handle::hotkey),
                tray_registered: workspace
                    .tray
                    .as_ref()
                    .is_some_and(crate::tray::Handle::hotkey_registered),
                close_action: workspace.close_action(),
            }
        };
        let mut content = v_flex().gap_4().w_full().max_w(px(680.));
        match selected {
            Tab::Appearance => {
                content = content
                    .child(section(
                        "主题",
                        IconName::Palette,
                        tone,
                        v_flex().gap_2().child(
                            h_flex().gap_2().children(
                                [
                                    ("system", "跟随系统", IconName::Frame),
                                    ("light", "浅色", IconName::Sun),
                                    ("dark", "深色", IconName::Moon),
                                ]
                                .map(|(key, title, icon)| {
                                    let button = button(key).label(title).icon(icon).flex_1();
                                    (if ui.theme == key {
                                        button.primary()
                                    } else {
                                        button.outline()
                                    })
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.commit(window, cx, |workspace, cx, window| {
                                                workspace.set_theme(key, window, cx)
                                            })
                                        },
                                    ))
                                }),
                            ),
                        ),
                    ))
                    .child(section(
                        "工具视图",
                        IconName::LayoutDashboard,
                        tone,
                        h_flex().gap_2().children(
                            [
                                (false, "列表", IconName::Menu),
                                (true, "网格", IconName::LayoutDashboard),
                            ]
                            .map(|(grid, label, icon)| {
                                let button = button(label).label(label).icon(icon).flex_1();
                                (if ui.grid == grid {
                                    button.primary()
                                } else {
                                    button.outline()
                                })
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.set_grid(grid, window, cx)
                                        })
                                    },
                                ))
                            }),
                        ),
                    ));
            }
            Tab::Tray => {
                let available = ui.tray_available;
                let stored_hotkey = ui.hotkey.trim();
                let configured = Keystroke::parse(stored_hotkey).ok();
                let active = ui.tray_hotkey.clone();
                let registered = ui.tray_registered;
                let invalid = !stored_hotkey.is_empty() && configured.is_none();
                let failed = available
                    && configured.is_some()
                    && (!registered || active.as_ref() != configured.as_ref());
                let recording = self.hotkey_recording.is_some();
                let close_action = ui.close_action;
                let close_hint = match close_action {
                    CloseAction::Ask => "关闭主窗口时，询问是收起到托盘还是退出。",
                    CloseAction::Tray => "关闭主窗口后继续在托盘运行。",
                    CloseAction::Quit => "关闭主窗口时直接退出 SuperBay。",
                };
                let hotkey_label = match &configured {
                    Some(hotkey) => Kbd::format(hotkey),
                    None => "未设置".to_owned(),
                };
                content = content
                    .child(section(
                        "关闭与退出",
                        IconName::Minimize,
                        tone,
                        v_flex()
                            .gap_3()
                            .child(
                                h_flex().gap_2().children(
                                    [CloseAction::Ask, CloseAction::Tray, CloseAction::Quit]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(index, action)| {
                                            let button = button(("close-action", index))
                                                .label(action.label())
                                                .flex_1();
                                            (if close_action == action {
                                                button.primary()
                                            } else {
                                                button.outline()
                                            })
                                            .disabled(!available)
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    this.commit(
                                                        window,
                                                        cx,
                                                        |workspace, cx, window| {
                                                            workspace.set_close_action(
                                                                action, window, cx,
                                                            )
                                                        },
                                                    )
                                                }),
                                            )
                                        }),
                                ),
                            )
                            .child(div().text_xs().text_color(muted).child(close_hint)),
                    ))
                    .child(section(
                        "唤起快捷键",
                        IconName::Settings2,
                        tone,
                        v_flex()
                            .gap_3()
                            .child(
                                v_flex().gap_1().child("全局唤起快捷键").child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child("在任何窗口中按下这个组合键，召回 SuperBay。"),
                                ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        button("settings-hotkey-record")
                                            .outline()
                                            .disabled(!available)
                                            .label(if recording {
                                                "请按下新的快捷键…".to_owned()
                                            } else {
                                                hotkey_label.clone()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_hotkey_recording(cx)
                                            })),
                                    )
                                    .child(
                                        button("settings-hotkey-default")
                                            .ghost()
                                            .disabled(!available)
                                            .label("恢复默认")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reset_hotkey(window, cx)
                                            })),
                                    )
                                    .when(configured.is_some(), |this| {
                                        this.child(
                                            button("settings-hotkey-disable")
                                                .ghost()
                                                .disabled(!available)
                                                .label("停用")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.disable_hotkey(window, cx)
                                                })),
                                        )
                                    }),
                            )
                            .when(recording, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child("按下包含 Ctrl、Alt 或 Win 的组合键，按 Esc 取消。"),
                                )
                            })
                            .when_some(self.hotkey_error.clone(), |this, error| {
                                this.child(div().text_xs().text_color(theme.danger).child(error))
                            })
                            .when(invalid, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.danger)
                                        .child("当前快捷键配置无法识别，请重新设置。"),
                                )
                            })
                            .when(failed, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.danger)
                                        .child("当前快捷键未能生效，可能已被其他程序占用。"),
                                )
                            }),
                    ))
                    .child(section(
                        "启动",
                        IconName::Redo,
                        tone,
                        v_flex()
                            .gap_3()
                            .child(toggle_row(
                                "settings-start-minimized",
                                "启动时隐藏到托盘",
                                "启动后直接留在托盘，不占用桌面。",
                                ui.start_minimized,
                                !available,
                                muted,
                                cx.listener(|this, enabled, window, cx| {
                                    let enabled = *enabled;
                                    this.commit(window, cx, |workspace, cx, window| {
                                        workspace.set_start_minimized(enabled, window, cx)
                                    })
                                }),
                            ))
                            .child(toggle_row(
                                "settings-autostart",
                                "开机自动启动",
                                "登录 Windows 后自动在托盘中启动。",
                                ui.autostart,
                                !available,
                                muted,
                                cx.listener(|this, enabled, window, cx| {
                                    let enabled = *enabled;
                                    this.commit(window, cx, |workspace, cx, window| {
                                        workspace.set_autostart(enabled, window, cx)
                                    })
                                }),
                            )),
                    ));
                if !available {
                    content = content.child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("当前系统未能创建托盘图标，托盘相关选项暂不可用。"),
                    );
                }
            }
            Tab::Terminal => {
                let browse = self.terminal.clone();
                let terminal = self.terminal.clone();
                let arguments = self.arguments.clone();
                content = content.child(section("启动命令行工具", IconName::SquareTerminal, tone, v_flex().gap_3()
                    .child(h_flex().items_end().gap_2().child(div().flex_1().min_w_0().child(field("终端程序", &terminal)))
                        .child(button("pick-terminal").outline().label("浏览").on_click(move |_, window, cx| pick_path(&browse, false, window, cx))))
                    .child(field("自定义参数", &arguments))
                    .child(div().text_xs().text_color(muted).child("留空可自动适配 WezTerm、Windows Terminal 和 Alacritty。自定义参数可用 {cwd} 和 {command}。"))
                    .child(h_flex().gap_2()
                        .child(button("test-terminal").outline().label("试开终端").on_click(cx.listener(|this, _, window, cx| this.apply_terminal(false, window, cx))))
                        .child(button("save-terminal").primary().label("保存").on_click(cx.listener(|this, _, window, cx| this.apply_terminal(true, window, cx)))))));
            }
            Tab::Workspaces => {
                content = content
                    .child(section(
                        "目录筛选",
                        IconName::Folder,
                        tone,
                        v_flex()
                            .gap_3()
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1()
                                            .child("仅扫描规范命名目录")
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child("第一层采用 A-01 或 A-01-名称 格式。"),
                                            ),
                                    )
                                    .child(
                                        Switch::new("settings-named-only")
                                            .checked(ui.named_only)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.commit(window, cx, |workspace, cx, window| {
                                                    workspace.toggle_named_only(window, cx)
                                                })
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1()
                                            .child("隐藏无启动项的目录")
                                            .child(
                                                div().text_xs().text_color(muted).child(
                                                    "只隐藏扫描结果里没有可启动工具的目录。",
                                                ),
                                            ),
                                    )
                                    .child(
                                        Switch::new("settings-hide-empty-categories")
                                            .checked(ui.hide_empty)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.commit(window, cx, |workspace, cx, window| {
                                                    workspace.toggle_empty_categories(window, cx)
                                                })
                                            })),
                                    ),
                            ),
                    ))
                    .child(section(
                        "已保存工作区",
                        IconName::FolderOpen,
                        tone,
                        v_flex()
                            .gap_2()
                            .children(ui.presets.clone().into_iter().enumerate().map(
                                |(index, (name, path))| {
                                    let active = ui.root.as_ref() == Some(&path);
                                    button(("settings-preset", index))
                                        .ghost()
                                        .justify_start()
                                        .label(name)
                                        .icon(if active {
                                            IconName::Check
                                        } else {
                                            IconName::Folder
                                        })
                                        .tooltip(path.display().to_string())
                                        .on_click(cx.listener({
                                            let path = path.clone();
                                            move |this, _, window, cx| {
                                                this.commit(window, cx, |workspace, cx, window| {
                                                    workspace.switch_workspace(
                                                        path.clone(),
                                                        window,
                                                        cx,
                                                    )
                                                })
                                            }
                                        }))
                                },
                            ))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        button("settings-add-workspace")
                                            .outline()
                                            .icon(IconName::Plus)
                                            .label("添加工作区")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.commit(window, cx, |workspace, cx, window| {
                                                    workspace.pick_workspace(window, cx)
                                                })
                                            })),
                                    )
                                    .child(
                                        button("settings-open-guide")
                                            .ghost()
                                            .icon(IconName::BookOpen)
                                            .label("目录规范")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.commit(window, cx, |workspace, cx, window| {
                                                    workspace.open_guide(window, cx)
                                                })
                                            })),
                                    ),
                            ),
                    ))
                    .child(section(
                        "维护",
                        IconName::Delete,
                        tone,
                        v_flex()
                            .gap_3()
                            .child(div().text_xs().text_color(muted).child(
                                "清理目录改名或移动后留下的失效记录；不会删除工具文件和笔记。",
                            ))
                            .child(
                                h_flex().child(
                                    button("settings-prune-orphans")
                                        .outline()
                                        .icon(IconName::Delete)
                                        .label("清理失效记录")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit(window, cx, |workspace, cx, window| {
                                                workspace.prune_orphans_dialog(window, cx)
                                            })
                                        })),
                                ),
                            ),
                    ));
            }
            Tab::Scoop => {
                let browse = self.scoop.clone();
                let scoop = self.scoop.clone();
                content = content.child(section(
                    "安装与软件源",
                    IconName::Frame,
                    tone,
                    v_flex()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child("进入 Scoop 管理可安装 Scoop、查看更新、管理软件源和设置。"),
                        )
                        .child(
                            h_flex()
                                .items_end()
                                .gap_2()
                                .child(div().flex_1().min_w_0().child(field("安装目录", &scoop)))
                                .child(
                                    button("settings-scoop-browse")
                                        .outline()
                                        .label("浏览")
                                        .on_click(move |_, window, cx| {
                                            pick_path(&browse, true, window, cx)
                                        }),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    button("settings-scoop-save")
                                        .outline()
                                        .label("保存目录")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_scoop_location(window, cx)
                                        })),
                                )
                                .child(
                                    button("settings-scoop-open")
                                        .primary()
                                        .label("打开 Scoop 管理")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit(window, cx, |workspace, cx, window| {
                                                workspace.scoop_manager(window, cx)
                                            })
                                        })),
                                ),
                        ),
                ));
            }
            Tab::About => {
                content = content.child(
                    v_flex()
                        .gap_4()
                        .p_5()
                        .rounded_lg()
                        .border_1()
                        .border_color(line)
                        .child(
                            h_flex()
                                .gap_3()
                                .child(gpui::img(crate::LOGO.clone()).size(px(48.)).flex_shrink_0())
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(22.))
                                                .font_semibold()
                                                .child("SuperBay"),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(muted)
                                                .child(concat!("版本 ", env!("CARGO_PKG_VERSION"))),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .pt_3()
                                .border_t_1()
                                .border_color(line)
                                .child(div().text_sm().text_color(muted).child("作者"))
                                .child(div().text_sm().font_semibold().child("Yanxinwu946")),
                        ),
                );
            }
        }
        let current_title = Tab::ALL
            .into_iter()
            .find(|(tab, _, _)| *tab == selected)
            .map_or("设置", |(_, title, _)| title);
        let header = h_flex()
            .h(px(60.))
            .flex_shrink_0()
            .px_5()
            .gap_2()
            .border_b_1()
            .border_color(line)
            .child(
                button("back-settings")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .tooltip("关闭设置")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .font_semibold()
                    .child(current_title),
            )
            .child(div().flex_1());
        let sidebar = v_flex()
            .w(px(196.))
            .h_full()
            .flex_shrink_0()
            .px_3()
            .py_4()
            .gap_1()
            .border_r_1()
            .border_color(line)
            .bg(tone.sidebar)
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child("偏好"),
            )
            // Keep tab IDs distinct from the content pane ID, which uses the
            // active tab title.
            .children(
                Tab::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, (tab, title, icon))| {
                        let active = tab == selected;
                        h_flex()
                            .id(("settings-tab", index))
                            .h(px(34.))
                            .px_2()
                            .gap_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .text_sm()
                            .text_color(if active { tone.ink } else { tone.muted })
                            .when(active, |row| row.bg(tone.selection).font_semibold())
                            .hover(move |row| row.bg(tone.inset))
                            .child(Icon::new(icon).small().text_color(if active {
                                tone.accent
                            } else {
                                tone.muted
                            }))
                            .child(title)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                    }),
            );
        let pane = v_flex()
            .id(current_title)
            .size_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px_7()
            .py_7()
            .gap_5()
            .child(content);
        let page = v_flex()
            .size_full()
            .min_h_0()
            .bg(tone.surface)
            .child(header)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(sidebar)
                    .child(pane),
            );
        page.into_any_element()
    }

    fn apply_terminal(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.terminal.read(cx).value();
        let arguments = self.arguments.read(cx).value();
        let path = path.trim().to_owned();
        let arguments = arguments.trim().to_owned();
        let result = (|| -> Result<()> {
            if !arguments.is_empty() && !arguments.contains("{command}") {
                bail!("终端参数必须包含 {{command}}");
            }
            if !path.is_empty() {
                launch::terminal_path(&path)?;
            }
            if save {
                self.workspace.update(cx, |workspace, cx| {
                    workspace
                        .settings
                        .as_mut()
                        .context("无法读取应用设置")?
                        .set_terminal(&path, &arguments)?;
                    window.push_notification("终端设置已保存", cx);
                    cx.notify();
                    Ok::<_, anyhow::Error>(())
                })?;
                return Ok(());
            }
            let folder = self
                .workspace
                .read(cx)
                .root
                .clone()
                .map_or_else(std::env::current_dir, Ok)?;
            launch::terminal_here(&folder, (&path, &arguments))
        })();
        if let Err(error) = result {
            Self::notify_error(error, window, cx);
        }
    }

    fn save_scoop_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.scoop.read(cx).value();
        let path = std::path::Path::new(value.trim().trim_matches('"'));
        if !path.as_os_str().is_empty() && !crate::scoop::script(path).is_file() {
            Self::notify_error(anyhow::anyhow!("此目录没有可用的 Scoop 安装"), window, cx);
            return;
        }
        let result = self.workspace.update(cx, |workspace, cx| {
            let Some(settings) = workspace.settings.as_mut() else {
                return Ok(());
            };
            match settings.set_scoop_root(path) {
                Ok(()) => {
                    window.push_notification("Scoop 安装目录已保存", cx);
                    cx.notify();
                    Ok(())
                }
                Err(error) => Err(error),
            }
        });
        if let Err(error) = result {
            Self::notify_error(error, window, cx);
        }
    }

    fn notify_error(error: anyhow::Error, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(format!("{error:#}"), cx);
        cx.notify();
    }

    fn toggle_hotkey_recording(&mut self, cx: &mut Context<Self>) {
        if self.hotkey_recording.is_some() {
            self.stop_hotkey_recording();
            self.hotkey_error = None;
            cx.notify();
            return;
        }
        let page = cx.entity().downgrade();
        let subscription = cx.intercept_keystrokes(move |event, window, cx| {
            let _ = page.update(cx, |this, cx| {
                this.capture_hotkey(&event.keystroke, window, cx)
            });
            cx.stop_propagation();
            window.prevent_default();
        });
        self.hotkey_recording = Some(subscription);
        self.hotkey_error = None;
        cx.notify();
    }

    fn capture_hotkey(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hotkey_recording.is_none() {
            return;
        }
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.stop_hotkey_recording();
            self.hotkey_error = None;
            cx.notify();
            return;
        }
        if crate::hotkey::is_modifier(&keystroke.key) {
            return;
        }
        self.hotkey_error = None;
        let result = self.workspace.update(cx, |workspace, cx| {
            workspace.apply_hotkey(Some(keystroke.clone()), window, cx)
        });
        match result {
            Ok(()) => {
                self.stop_hotkey_recording();
                self.hotkey_error = None;
            }
            Err(error) => self.hotkey_error = Some(format!("{error:#}").into()),
        }
        cx.notify();
    }

    fn reset_hotkey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default = Keystroke::parse(crate::hotkey::DEFAULT).expect("默认唤起快捷键应当有效");
        let result = self.workspace.update(cx, |workspace, cx| {
            workspace.apply_hotkey(Some(default), window, cx)
        });
        if let Err(error) = result {
            Self::notify_error(error, window, cx);
        }
    }

    fn disable_hotkey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self
            .workspace
            .update(cx, |workspace, cx| workspace.apply_hotkey(None, window, cx));
        if let Err(error) = result {
            Self::notify_error(error, window, cx);
        }
    }
}

fn toggle_row(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    checked: bool,
    disabled: bool,
    muted: gpui::Hsla,
    on_toggle: impl Fn(&bool, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    h_flex()
        .gap_3()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .gap_1()
                .child(title)
                .child(div().text_xs().text_color(muted).child(description)),
        )
        .child(
            Switch::new(id)
                .checked(checked)
                .disabled(disabled)
                .on_click(on_toggle),
        )
}

fn section(
    title: &'static str,
    icon: IconName,
    tone: design::Tone,
    content: impl IntoElement,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap_3()
        .p_5()
        .rounded(px(design::RADIUS_LG))
        .border_1()
        .border_color(tone.line)
        .bg(tone.surface)
        .child(design::section_head(icon, title, tone))
        .child(content)
}
