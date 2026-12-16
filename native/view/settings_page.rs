use anyhow::{Context as _, Result, bail};
use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, FocusHandle, Keystroke, OperatingSystem,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use gpui_component::{
    ActiveTheme, Disableable, IconName, StyledExt, WindowExt, button::ButtonVariants, h_flex,
    input::Input, kbd::Kbd, v_flex,
};

use super::{launch_settings::pick_path, *};
use crate::view::design::{card, notice, row, rows, segments, switch_row};
use crate::view::icons::{Glyph, glyph};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tab {
    Appearance,
    Tray,
    Terminal,
    Workspaces,
    Scoop,
    About,
}

/// 「关于」页更新卡片的状态。只在设置窗口里存活，关掉重开就重新检查。
#[derive(Clone)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(crate::updater::Release),
    Downloading,
    Ready,
    Failed(String),
}

impl Tab {
    /// 导航按使用频率分组：每天会改的在前，看完就走的在最后。
    const GROUPS: [(&'static str, &'static [Self]); 3] = [
        ("通用", &[Self::Appearance, Self::Tray, Self::Terminal]),
        ("环境", &[Self::Workspaces, Self::Scoop]),
        ("其他", &[Self::About]),
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => "外观",
            Self::Tray => "托盘",
            Self::Terminal => "外部终端",
            Self::Workspaces => "工作区",
            Self::Scoop => "Scoop",
            Self::About => "关于",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Appearance => "主题与默认视图，改动即时生效。",
            Self::Tray => "关闭行为、唤起快捷键与开机启动。",
            Self::Terminal => "命令行工具在哪个终端里运行，以及「在此打开终端」使用的 Shell。",
            Self::Workspaces => "扫描哪些目录、如何过滤，以及失效记录。",
            Self::Scoop => "Scoop 安装位置与软件包管理入口。",
            Self::About => "版本、作者与本地数据位置。",
        }
    }

    fn icon(self) -> Glyph {
        match self {
            Self::Appearance => Glyph::Palette,
            Self::Tray => Glyph::Tray,
            Self::Terminal => Glyph::Terminal,
            Self::Workspaces => Glyph::FolderOpen,
            Self::Scoop => Glyph::Package,
            Self::About => Glyph::Info,
        }
    }
}

pub(super) struct SettingsPage {
    workspace: Entity<Workspace>,
    tab: Tab,
    terminal: Entity<InputState>,
    arguments: Entity<InputState>,
    scoop: Entity<InputState>,
    hotkey_recording: Option<gpui::Subscription>,
    pub(super) hotkey_error: Option<gpui::SharedString>,
    update: UpdateState,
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
                    .placeholder("留空自动适配")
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
            update: UpdateState::Idle,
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
        focus.focus(window, cx);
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = div()
            .id("settings-window")
            .size_full()
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &EscapeWorkspace, window, cx| this.close(window, cx)))
            .child(self.page.clone());
        crate::view::motion::enter("settings-enter", shell)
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
            .unwrap_or(size(px(1100.), px(800.)));
        let preferred = size(
            px(1100.).min(area.width - px(48.)),
            px(800.).min(area.height - px(84.)),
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
                px(900.).min(preferred.width),
                px(640.).min(preferred.height),
            )),
            is_resizable: true,
            ..Default::default()
        };
        // Opening synchronously from a Workspace update would re-enter its
        // listeners while the window is being created. Defer until it unwinds.
        cx.defer(move |cx| {
            let close_workspace = workspace.clone();
            let opened = cx.open_window(options, move |window, cx| {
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
            cx.spawn(async move |cx| match opened.await {
                Ok(handle) => {
                    cx.update(|cx| {
                        let _ = workspace.update(cx, |this, _| {
                            this.settings_window = Some(handle);
                        });
                    });
                }
                Err(error) => {
                    crate::diagnostics::warn(format!("无法打开设置窗口 · {error:#}"));
                    cx.update(|cx| {
                        let _ = cx.update_window(main_window, |_, window, cx| {
                            window.push_notification(format!("无法打开设置窗口 · {error:#}"), cx);
                        });
                    });
                }
            })
            .detach();
        });
    }

    pub(crate) fn open_tray_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_window_at(Some(Tab::Tray), window, cx);
        cx.notify();
    }

    pub(crate) fn open_update_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_window_at(Some(Tab::About), window, cx);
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

impl Workspace {
    fn set_auto_update(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        match settings.set_auto_update(enabled) {
            Ok(()) => cx.notify(),
            Err(error) => Self::notify_error(error, window, cx),
        }
    }
}

struct Ui {
    theme: String,
    terminal_shell: String,
    hotkey: String,
    start_minimized: bool,
    auto_update: bool,
    named_only: bool,
    hide_empty: bool,
    presets: Vec<(String, std::path::PathBuf)>,
    root: Option<std::path::PathBuf>,
    config_dir: Option<std::path::PathBuf>,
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

    fn check_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.update,
            UpdateState::Checking | UpdateState::Downloading
        ) {
            return;
        }
        self.update = UpdateState::Checking;
        cx.notify();
        let task = cx.background_spawn(async { crate::updater::check(env!("CARGO_PKG_VERSION")) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(Some(release)) => UpdateState::Available(release),
                    Ok(None) => UpdateState::UpToDate,
                    Err(error) => UpdateState::Failed(format!("{error:#}")),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let UpdateState::Available(release) = self.update.clone() else {
            return;
        };
        self.update = UpdateState::Downloading;
        cx.notify();
        let task = cx.background_spawn(async move {
            let dir = crate::updater::update_dir()?;
            let archive = crate::updater::download(&release, &dir)?;
            crate::updater::verify(&archive, &release.sha256)?;
            let exe = std::env::current_exe().context("找不到当前程序路径")?;
            crate::updater::stage_replace(&exe, &archive)?;
            Ok::<(), anyhow::Error>(())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(()) => UpdateState::Ready,
                    Err(error) => UpdateState::Failed(format!("{error:#}")),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn page(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme();
        let tone = design::Tone::from_theme(theme);
        let muted = tone.muted;
        let selected = self.tab;
        let ui = {
            let workspace = self.workspace.read(cx);
            let settings = workspace.settings.as_ref();
            Ui {
                theme: settings
                    .map(|settings| settings.theme().to_owned())
                    .unwrap_or_default(),
                terminal_shell: settings
                    .map(|settings| settings.terminal_shell().to_owned())
                    .unwrap_or_else(|| "cmd".to_owned()),
                hotkey: settings
                    .map(|settings| settings.hotkey().to_owned())
                    .unwrap_or_default(),
                start_minimized: settings.is_some_and(|settings| settings.start_minimized()),
                auto_update: settings.is_none_or(|settings| settings.auto_update()),
                named_only: settings.is_some_and(|settings| settings.named_only()),
                hide_empty: settings.is_some_and(|settings| settings.hide_empty_categories()),
                presets: settings
                    .map(|settings| settings.presets())
                    .unwrap_or_default(),
                root: workspace.root.clone(),
                config_dir: settings.and_then(|settings| {
                    settings.database().parent().map(|path| path.to_path_buf())
                }),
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

        let content = match selected {
            Tab::Appearance => {
                let theme_segments: Vec<AnyElement> = [
                    ("system", "跟随系统", Glyph::Monitor),
                    ("light", "浅色", Glyph::Light),
                    ("dark", "深色", Glyph::Dark),
                ]
                .into_iter()
                .map(|(key, title, icon)| {
                    let button = button(key).label(title).icon(glyph(icon));
                    (if ui.theme == key {
                        button.primary()
                    } else {
                        button.ghost()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.commit(window, cx, |workspace, cx, window| {
                            workspace.set_theme(key, window, cx)
                        })
                    }))
                    .into_any_element()
                })
                .collect();
                let view_segments: Vec<AnyElement> =
                    [(false, "列表", Glyph::List), (true, "网格", Glyph::Grid)]
                        .into_iter()
                        .map(|(grid, label, icon)| {
                            let button = button(("settings-view", grid as usize))
                                .label(label)
                                .icon(glyph(icon));
                            (if ui.grid == grid {
                                button.primary()
                            } else {
                                button.ghost()
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.commit(window, cx, |workspace, cx, window| {
                                    workspace.set_grid(grid, window, cx)
                                })
                            }))
                            .into_any_element()
                        })
                        .collect();
                v_flex()
                    .gap_5()
                    .child(card(
                        tone,
                        Glyph::Palette,
                        "主题",
                        Some("跟随系统时会随 Windows 深浅色自动切换。"),
                        rows(
                            tone,
                            vec![row("界面主题", None, tone, segments(tone, theme_segments))],
                        ),
                    ))
                    .child(card(
                        tone,
                        Glyph::Grid,
                        "默认视图",
                        Some("打开工作区时使用的排布方式，主界面随时可以切换。"),
                        rows(
                            tone,
                            vec![row("视图模式", None, tone, segments(tone, view_segments))],
                        ),
                    ))
            }
            Tab::Tray => {
                let available = ui.tray_available;
                let stored_hotkey = ui.hotkey.trim();
                let configured =
                    Keystroke::parse_with_os(stored_hotkey, OperatingSystem::Windows).ok();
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
                let close_segments: Vec<AnyElement> =
                    [CloseAction::Ask, CloseAction::Tray, CloseAction::Quit]
                        .into_iter()
                        .enumerate()
                        .map(|(index, action)| {
                            let button = button(("close-action", index)).label(action.label());
                            (if close_action == action {
                                button.primary()
                            } else {
                                button.ghost()
                            })
                            .disabled(!available)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.commit(window, cx, |workspace, cx, window| {
                                    workspace.set_close_action(action, window, cx)
                                })
                            }))
                            .into_any_element()
                        })
                        .collect();
                let mut hotkey_actions: Vec<AnyElement> = vec![
                    button("settings-hotkey-record")
                        .outline()
                        .disabled(!available)
                        .label(if recording {
                            "请按下新的快捷键…".to_owned()
                        } else {
                            hotkey_label
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_hotkey_recording(cx)))
                        .into_any_element(),
                    button("settings-hotkey-default")
                        .ghost()
                        .disabled(!available)
                        .label("恢复默认")
                        .on_click(cx.listener(|this, _, window, cx| this.reset_hotkey(window, cx)))
                        .into_any_element(),
                ];
                if configured.is_some() {
                    hotkey_actions.push(
                        button("settings-hotkey-disable")
                            .ghost()
                            .disabled(!available)
                            .label("停用")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.disable_hotkey(window, cx)),
                            )
                            .into_any_element(),
                    );
                }
                let hotkey_body = v_flex()
                    .gap_3()
                    .child(rows(
                        tone,
                        vec![row(
                            "唤起快捷键",
                            Some("在任何窗口中按下这个组合键，召回 SuperBay。"),
                            tone,
                            h_flex().gap_2().children(hotkey_actions),
                        )],
                    ))
                    .when(recording, |this| {
                        this.child(
                            div()
                                .pt_1()
                                .text_xs()
                                .text_color(muted)
                                .child("按下包含 Ctrl、Alt 或 Win 的组合键，按 Esc 取消。"),
                        )
                    })
                    .when_some(self.hotkey_error.clone(), |this, error| {
                        this.child(div().pt_1().text_xs().text_color(theme.danger).child(error))
                    })
                    .when(invalid, |this| {
                        this.child(
                            div()
                                .pt_1()
                                .text_xs()
                                .text_color(theme.danger)
                                .child("当前快捷键配置无法识别，请重新设置。"),
                        )
                    })
                    .when(failed, |this| {
                        this.child(
                            div()
                                .pt_1()
                                .text_xs()
                                .text_color(theme.danger)
                                .child("当前快捷键未能生效，可能已被其他程序占用。"),
                        )
                    });
                let mut content = v_flex().gap_5();
                if !available {
                    content = content.child(notice(
                        tone,
                        theme.warning,
                        "当前系统未能创建托盘图标，托盘相关选项暂不可用。",
                    ));
                }
                content
                    .child(card(
                        tone,
                        Glyph::Tray,
                        "关闭与退出",
                        Some("决定点击窗口关闭按钮之后的去向。"),
                        rows(
                            tone,
                            vec![row(
                                "关闭主窗口时",
                                Some(close_hint),
                                tone,
                                segments(tone, close_segments),
                            )],
                        ),
                    ))
                    .child(card(tone, Glyph::Shortcut, "唤起快捷键", None, hotkey_body))
                    .child(card(
                        tone,
                        Glyph::Power,
                        "启动",
                        None,
                        rows(
                            tone,
                            vec![
                                switch_row(
                                    "settings-start-minimized",
                                    "启动时隐藏到托盘",
                                    "启动后直接留在托盘，不占用桌面。",
                                    ui.start_minimized,
                                    !available,
                                    tone,
                                    cx.listener(|this, enabled, window, cx| {
                                        let enabled = *enabled;
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.set_start_minimized(enabled, window, cx)
                                        })
                                    }),
                                ),
                                switch_row(
                                    "settings-autostart",
                                    "开机自动启动",
                                    "登录 Windows 后自动在托盘中启动。",
                                    ui.autostart,
                                    !available,
                                    tone,
                                    cx.listener(|this, enabled, window, cx| {
                                        let enabled = *enabled;
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.set_autostart(enabled, window, cx)
                                        })
                                    }),
                                ),
                            ],
                        ),
                    ))
            }
            Tab::Terminal => {
                let browse = self.terminal.clone();
                let terminal = self.terminal.clone();
                let arguments = self.arguments.clone();
                let shell_segments: Vec<AnyElement> = [
                    ("cmd", "命令提示符", Glyph::Terminal),
                    ("powershell", "PowerShell", Glyph::Terminal),
                ]
                .into_iter()
                .map(|(key, label, icon)| {
                    let button = button(key).label(label).icon(glyph(icon));
                    (if ui.terminal_shell == key {
                        button.primary()
                    } else {
                        button.ghost()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.commit(window, cx, |workspace, cx, window| {
                            workspace.set_terminal_shell(key, window, cx)
                        })
                    }))
                    .into_any_element()
                })
                .collect();
                v_flex()
                    .gap_5()
                    .child(card(
                        tone,
                        Glyph::Terminal,
                        "打开终端",
                        Some("「在此打开终端」在条目未单独指定时使用这个 Shell。"),
                        rows(
                            tone,
                            vec![row("Shell", None, tone, segments(tone, shell_segments))],
                        ),
                    ))
                    .child(card(
                        tone,
                        Glyph::Terminal,
                        "终端程序",
                        Some("留空会自动适配 WezTerm、Windows Terminal 和 Alacritty。"),
                        v_flex()
                            .child(rows(
                                tone,
                                vec![
                                    row(
                                        "终端程序",
                                        None,
                                        tone,
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(Input::new(&terminal)),
                                            )
                                            .child(
                                                button("pick-terminal")
                                                    .outline()
                                                    .label("浏览")
                                                    .on_click(move |_, window, cx| {
                                                        pick_path(&browse, false, window, cx)
                                                    }),
                                            ),
                                    ),
                                    row(
                                        "自定义参数",
                                        Some("支持 {cwd} 和 {command}。"),
                                        tone,
                                        Input::new(&arguments),
                                    ),
                                ],
                            ))
                            .child(
                                h_flex()
                                    .pt_4()
                                    .gap_2()
                                    .child(
                                        button("test-terminal")
                                            .outline()
                                            .label("试开终端")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.apply_terminal(false, window, cx)
                                            })),
                                    )
                                    .child(
                                        button("save-terminal").primary().label("保存").on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.apply_terminal(true, window, cx)
                                            }),
                                        ),
                                    ),
                            ),
                    ))
            }
            Tab::Workspaces => {
                let current_control = match ui.root.clone() {
                    Some(path) => h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(muted)
                                .child(path.display().to_string()),
                        )
                        .child(
                            button("settings-change-workspace")
                                .outline()
                                .label("更换")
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
                        )
                        .into_any_element(),
                    None => button("settings-pick-workspace")
                        .primary()
                        .label("选择目录")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.commit(window, cx, |workspace, cx, window| {
                                workspace.pick_workspace(window, cx)
                            })
                        }))
                        .into_any_element(),
                };
                let mut preset_items: Vec<AnyElement> = ui
                    .presets
                    .clone()
                    .into_iter()
                    .enumerate()
                    .map(|(index, (name, path))| {
                        let active = ui.root.as_ref() == Some(&path);
                        let action = if active {
                            button(("settings-preset", index))
                                .ghost()
                                .icon(IconName::Check)
                                .label("使用中")
                                .into_any_element()
                        } else {
                            button(("settings-preset", index))
                                .outline()
                                .label("切换")
                                .on_click(cx.listener({
                                    let path = path.clone();
                                    move |this, _, window, cx| {
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.switch_workspace(path.clone(), window, cx)
                                        })
                                    }
                                }))
                                .into_any_element()
                        };
                        h_flex()
                            .w_full()
                            .gap_3()
                            .items_center()
                            .py_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(div().text_sm().text_color(tone.ink).child(name))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(path.display().to_string()),
                                    ),
                            )
                            .child(action)
                            .into_any_element()
                    })
                    .collect();
                if preset_items.is_empty() {
                    preset_items.push(
                        div()
                            .py_3()
                            .text_xs()
                            .text_color(muted)
                            .child("还没有保存过工作区。")
                            .into_any_element(),
                    );
                }
                v_flex()
                    .gap_5()
                    .child(card(
                        tone,
                        Glyph::FolderOpen,
                        "当前工作区",
                        Some("所有扫描、启动与笔记都限定在这个目录内。"),
                        rows(tone, vec![row("目录", None, tone, current_control)]),
                    ))
                    .child(card(
                        tone,
                        Glyph::Folder,
                        "扫描规则",
                        Some("决定哪些目录会出现在工具列表里。"),
                        rows(
                            tone,
                            vec![
                                switch_row(
                                    "settings-named-only",
                                    "仅扫描规范命名目录",
                                    "第一层采用 A-01 或 A-01-名称 格式。",
                                    ui.named_only,
                                    false,
                                    tone,
                                    cx.listener(|this, _, window, cx| {
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.toggle_named_only(window, cx)
                                        })
                                    }),
                                ),
                                switch_row(
                                    "settings-hide-empty-categories",
                                    "隐藏无启动项的目录",
                                    "只隐藏扫描结果里没有可启动工具的目录。",
                                    ui.hide_empty,
                                    false,
                                    tone,
                                    cx.listener(|this, _, window, cx| {
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.toggle_empty_categories(window, cx)
                                        })
                                    }),
                                ),
                            ],
                        ),
                    ))
                    .child(card(
                        tone,
                        Glyph::FolderOpen,
                        "已保存工作区",
                        Some("切换时会重新扫描，元数据按路径保留。"),
                        v_flex().child(rows(tone, preset_items)).child(
                            h_flex().pt_4().child(
                                button("settings-add-workspace")
                                    .outline()
                                    .icon(IconName::Plus)
                                    .label("添加工作区")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.pick_workspace(window, cx)
                                        })
                                    })),
                            ),
                        ),
                    ))
                    .child(card(
                        tone,
                        Glyph::Remove,
                        "维护",
                        Some("只清理数据库记录，不会删除工具文件和笔记。"),
                        rows(
                            tone,
                            vec![row(
                                "失效记录",
                                Some("目录改名或移动后会留下扫不到的记录。"),
                                tone,
                                button("settings-prune-orphans")
                                    .outline()
                                    .icon(glyph(Glyph::Remove))
                                    .label("清理失效记录")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.commit(window, cx, |workspace, cx, window| {
                                            workspace.prune_orphans_dialog(window, cx)
                                        })
                                    })),
                            )],
                        ),
                    ))
            }
            Tab::Scoop => {
                let browse = self.scoop.clone();
                let scoop = self.scoop.clone();
                v_flex().gap_5().child(card(
                    tone,
                    Glyph::Package,
                    "安装与软件源",
                    Some("用于给工具绑定具体版本的 Python、Node.js 或 Java。"),
                    v_flex()
                        .child(rows(
                            tone,
                            vec![row(
                                "安装目录",
                                Some("留空自动检测，也可以在环境管理里安装 Scoop。"),
                                tone,
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().child(Input::new(&scoop)))
                                    .child(
                                        button("settings-scoop-browse")
                                            .outline()
                                            .label("浏览")
                                            .on_click(move |_, window, cx| {
                                                pick_path(&browse, true, window, cx)
                                            }),
                                    ),
                            )],
                        ))
                        .child(
                            h_flex()
                                .pt_4()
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
                                        .label("打开环境管理")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit(window, cx, |workspace, cx, window| {
                                                workspace.runtime_hub(window, cx)
                                            })
                                        })),
                                ),
                        ),
                ))
            }
            Tab::About => {
                let update = self.update.clone();
                let status = match &update {
                    UpdateState::Idle => "尚未检查".to_owned(),
                    UpdateState::Checking => "正在检查…".to_owned(),
                    UpdateState::UpToDate => "已是最新版本".to_owned(),
                    UpdateState::Available(release) => format!("发现新版本 v{}", release.version),
                    UpdateState::Downloading => "正在下载并校验…".to_owned(),
                    UpdateState::Ready => "更新已就绪，退出后自动替换".to_owned(),
                    UpdateState::Failed(error) => format!("更新失败 · {error}"),
                };
                let notes = match &update {
                    UpdateState::Available(release) if !release.notes.trim().is_empty() => {
                        Some(format!(
                            "v{} · {}\n{}",
                            release.version, release.published_at, release.notes
                        ))
                    }
                    _ => None,
                };
                let action: AnyElement = match &update {
                    UpdateState::Checking | UpdateState::Downloading => {
                        button("settings-update-busy")
                            .outline()
                            .label("处理中…")
                            .disabled(true)
                            .into_any_element()
                    }
                    UpdateState::Available(_) => button("settings-update-install")
                        .primary()
                        .label("下载并安装")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.install_update(window, cx)),
                        )
                        .into_any_element(),
                    UpdateState::Ready => button("settings-update-restart")
                        .primary()
                        .label("退出并更新")
                        .on_click(|_, _, cx| cx.quit())
                        .into_any_element(),
                    _ => button("settings-update-check")
                        .outline()
                        .label("检查更新")
                        .on_click(cx.listener(|this, _, window, cx| this.check_update(window, cx)))
                        .into_any_element(),
                };
                let update_body: AnyElement = rows(
                    tone,
                    vec![
                        row(
                            "当前版本",
                            Some("只替换程序本体，配置、数据与笔记都留在原处。"),
                            tone,
                            h_flex()
                                .gap_3()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                                )
                                .child(div().text_xs().text_color(tone.ink).child(status)),
                        ),
                        switch_row(
                            "settings-auto-update",
                            "自动检查更新",
                            "启动十分钟后静默查一次，有新版本时只发一条通知。",
                            ui.auto_update,
                            false,
                            tone,
                            cx.listener(|this, enabled, window, cx| {
                                let enabled = *enabled;
                                this.commit(window, cx, |workspace, cx, window| {
                                    workspace.set_auto_update(enabled, window, cx)
                                })
                            }),
                        ),
                        row(
                            "更新通道",
                            Some("GitHub Releases · 下载后先校验 SHA-256，再替换并重启。"),
                            tone,
                            action,
                        ),
                    ],
                )
                .into_any_element();
                let data_body: AnyElement = match ui.config_dir.clone() {
                    Some(path) => {
                        let display = path.display().to_string();
                        let open_target = display.clone();
                        let copy_target = display.clone();
                        rows(
                            tone,
                            vec![row(
                                "配置目录",
                                Some("config.yaml 与 data.db 都在这里。"),
                                tone,
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .max_w(px(360.))
                                            .text_xs()
                                            .text_color(muted)
                                            .child(display.clone()),
                                    )
                                    .child(
                                        button("settings-open-config")
                                            .outline()
                                            .icon(IconName::Folder)
                                            .label("打开")
                                            .on_click(move |_, window, cx| {
                                                if let Err(error) = launch::open_folder(
                                                    std::path::Path::new(&open_target),
                                                ) {
                                                    window.push_notification(
                                                        format!("{error:#}"),
                                                        cx,
                                                    );
                                                }
                                            }),
                                    )
                                    .child(
                                        button("settings-copy-config")
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .label("复制")
                                            .on_click(move |_, window, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_target.clone(),
                                                ));
                                                window.push_notification("已复制配置路径", cx);
                                            }),
                                    ),
                            )],
                        )
                        .into_any_element()
                    }
                    None => rows(
                        tone,
                        vec![row(
                            "配置目录",
                            Some("尚未创建配置，启动一次后会自动生成。"),
                            tone,
                            div().text_xs().text_color(muted).child("—"),
                        )],
                    )
                    .into_any_element(),
                };
                v_flex()
                    .gap_5()
                    .child(
                        h_flex()
                            .gap_4()
                            .items_center()
                            .child(gpui::img(crate::LOGO.clone()).size(px(56.)).flex_shrink_0())
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div().text_size(px(22.)).font_semibold().child("SuperBay"),
                                    )
                                    .child(div().text_sm().text_color(muted).child(concat!(
                                        "版本 ",
                                        env!("CARGO_PKG_VERSION"),
                                        " · Yanxinwu946"
                                    ))),
                            ),
                    )
                    .child(card(
                        tone,
                        Glyph::Info,
                        "版本更新",
                        Some("更新来自 GitHub Releases，可用通道与当前系统架构一致。"),
                        update_body,
                    ))
                    .children(notes.map(|notes| {
                        v_flex().px_1().gap_1().children(
                            notes.lines().take(8).map(|line| {
                                div().text_xs().text_color(muted).child(line.to_owned())
                            }),
                        )
                    }))
                    .child(card(
                        tone,
                        Glyph::Info,
                        "本地数据",
                        Some("全部数据只保存在本机，不上传任何位置。"),
                        data_body,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("扫描目录、启动方式与笔记都是文件，删除配置不会影响工作区。"),
                    )
            }
        };

        let mut nav_items: Vec<AnyElement> = Vec::new();
        let mut index = 0usize;
        for (group, tabs) in Tab::GROUPS {
            nav_items.push(
                div()
                    .px_2()
                    .pt_4()
                    .pb_1()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child(group)
                    .into_any_element(),
            );
            for tab in tabs {
                let tab = *tab;
                let active = tab == selected;
                let item_id = ("settings-tab", index);
                index += 1;
                nav_items.push(
                    h_flex()
                        .id(item_id)
                        .h(px(34.))
                        .px_2()
                        .gap_2p5()
                        .rounded(px(8.))
                        .cursor_pointer()
                        .text_sm()
                        .text_color(if active { tone.ink } else { tone.muted })
                        .when(active, |this| this.bg(tone.selection).font_semibold())
                        .hover(move |this| this.bg(tone.inset))
                        .child(glyph(tab.icon()).text_color(if active {
                            tone.accent
                        } else {
                            tone.muted
                        }))
                        .child(tab.title())
                        .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                        .into_any_element(),
                );
            }
        }
        let nav = v_flex()
            .w(px(216.))
            .h_full()
            .flex_shrink_0()
            .px_3()
            .py_4()
            .border_r_1()
            .border_color(tone.line)
            .bg(tone.sidebar)
            .child(
                h_flex()
                    .px_2()
                    .pb_2()
                    .gap_2()
                    .items_center()
                    .child(gpui::img(crate::LOGO.clone()).size(px(18.)).flex_shrink_0())
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_semibold().child("SuperBay"))
                            .child(div().text_xs().text_color(muted).child("设置")),
                    ),
            )
            .children(nav_items)
            .child(div().flex_1())
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .text_xs()
                    .text_color(muted)
                    .child(concat!("v", env!("CARGO_PKG_VERSION"))),
            );
        let pane = v_flex()
            .id(selected.title())
            .size_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(40.))
            .py(px(34.))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(780.))
                    .gap_6()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(21.))
                                    .font_semibold()
                                    .child(selected.title()),
                            )
                            .child(div().text_sm().text_color(muted).child(selected.subtitle())),
                    )
                    .child(content),
            );
        v_flex()
            .size_full()
            .min_h_0()
            .bg(tone.inset)
            .child(h_flex().flex_1().min_h_0().child(nav).child(pane))
            .into_any_element()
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
            let workspace = self.workspace.read(cx);
            let folder = workspace
                .root
                .clone()
                .map_or_else(std::env::current_dir, Ok)?;
            let shell = workspace
                .settings
                .as_ref()
                .and_then(|settings| launch::TerminalShell::parse(settings.terminal_shell()))
                .unwrap_or_default();
            launch::terminal_here(&folder, (&path, &arguments), shell)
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
