//! 环境管理面板：在 Scoop 之上做一层按运行时/服务类型分组的视图。
//!
//! 这里不重新实现包管理：版本读取、安装、更新、冻结、切换与清理全部复用
//! [`super::perform`] 与 [`super::Manager`]，本模块只负责分组、统计与呈现。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Root, Sizable, StyledExt, WindowExt,
    button::ButtonVariants,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::Scrollbar,
    spinner::Spinner,
    tag::Tag,
    v_flex,
};

use super::ui::{
    self, ROW_HEIGHT, action_button, copy_log, env_icon, standard_button, stat_card, status_tag,
};
use super::{Manager, TaskState, batch_targets, cell, columns, input_root, perform, version_key};
use crate::scoop::{self, Env, Operation, Version};
use crate::view::Workspace;
use crate::view::button;
use crate::view::dialogs::{ConfirmDialog, dialog_frame};
use crate::view::icons::{Glyph, glyph};

#[derive(Clone, Copy, Eq, PartialEq, Default)]
enum Nav {
    #[default]
    Home,
    Category(Env),
    All,
}

/// 列表范围筛选：与侧栏分组正交，切换即时重渲染，不重新拉取软件源。
#[derive(Clone, Copy, Eq, PartialEq, Default)]
enum Scope {
    #[default]
    All,
    Current,
    Favorite,
    Outdated,
}

impl Scope {
    const ALL: [(Self, &'static str); 4] = [
        (Self::All, "全部"),
        (Self::Current, "当前版本"),
        (Self::Favorite, "收藏"),
        (Self::Outdated, "可更新"),
    ];
}

pub(super) struct HubView {
    pub(super) workspace: gpui::WeakEntity<Workspace>,
    pub(super) root: Entity<InputState>,
    pub(super) state: Entity<Manager>,
    /// 已绑定运行时数量：在打开窗口前由 Workspace 直接算好传入，
    /// 渲染期不再读取 Workspace 实体，避免在其父更新租约内重复借用。
    bound: usize,
    nav: Nav,
    query: Entity<InputState>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    scope: Scope,
    activity_open: bool,
    /// 是否处于远程软件源搜索结果视图（Enter 提交后进入）。
    search_active: bool,
}

impl HubView {
    pub(super) fn new(
        workspace: gpui::WeakEntity<Workspace>,
        root: Option<PathBuf>,
        bound: usize,
        favorites: HashSet<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.bind_keys([
            gpui::KeyBinding::new("escape", super::CloseManager, Some("Hub")),
            gpui::KeyBinding::new("ctrl-k", super::FindPackage, Some("Hub")),
            gpui::KeyBinding::new("f5", super::RefreshPackages, Some("Hub")),
        ]);
        let root_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(
                    root.as_ref()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                )
                .placeholder("Scoop 安装目录")
        });
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("筛选名称、版本或来源"));
        let state = cx.new(|_| Manager {
            favorites,
            ..Default::default()
        });
        let focus = cx.focus_handle();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&query, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let q = this.query.read(cx).value().trim().to_owned();
                if q.is_empty() {
                    this.search_active = false;
                }
                this.scroll
                    .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        // 手输根目录后按 Enter 提交：校验、持久化并重扫库存。
        cx.subscribe_in(&root_input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.connect(window, cx);
            }
        })
        .detach();
        cx.on_next_frame(window, move |this, window, cx| {
            this.query.update(cx, |input, cx| input.focus(window, cx));
            if let Some(root) = root {
                perform(this.state.clone(), root, None, window, cx);
            }
        });
        Self {
            workspace,
            root: root_input,
            state,
            bound,
            nav: Nav::Home,
            query,
            scroll: UniformListScrollHandle::new(),
            focus,
            scope: Scope::All,
            activity_open: true,
            search_active: false,
        }
    }

    fn connected(&self, cx: &App) -> bool {
        scoop::script(&input_root(&self.root, cx)).is_file()
    }

    /// 校验所选根目录，持久化到设置后拉取库存。
    ///
    /// 由 Enter 提交、目录浏览回调与安装面板复用，不再对应独立按钮。
    pub(super) fn connect(&self, window: &mut Window, cx: &mut Context<Self>) {
        let root = input_root(&self.root, cx);
        if !scoop::script(&root).is_file() {
            Workspace::notify_error(anyhow::anyhow!("此目录没有可用的 Scoop 安装"), window, cx);
            return;
        }
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, _| {
                if let Some(settings) = workspace.settings.as_mut() {
                    let _ = settings.set_scoop_root(&root);
                }
            });
        }
        perform(self.state.clone(), root, None, window, cx);
    }

    /// 打开目录选择器，选定后自动提交并连接根目录。
    fn pick_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        let options = gpui::PathPromptOptions {
            directories: true,
            files: false,
            multiple: false,
            prompt: None,
        };
        let paths = cx.prompt_for_paths(options);
        let root = self.root.clone();
        let this = cx.entity().clone();
        window
            .spawn(cx, async move |cx| {
                let picked = match paths.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                };
                if let Some(path) = picked {
                    let _ = cx.update(|window, cx| {
                        root.update(cx, |input, cx| {
                            input.set_value(path.to_string_lossy().into_owned(), window, cx);
                        });
                        this.update(cx, |this, cx| this.connect(window, cx));
                    });
                }
            })
            .detach();
    }

    /// 总览顶部的根目录栏：浏览（选目录后自动连接）。
    fn root_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (line, muted) = (theme.border, theme.muted_foreground);
        let busy = self.state.read(cx).busy;
        let root_path = input_root(&self.root, cx);
        let connected = scoop::script(&root_path).is_file();
        h_flex()
            .px_5()
            .py_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(line)
            .child(div().text_sm().font_semibold().child("Scoop 安装位置"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.root).disabled(busy)),
            )
            .child(
                standard_button(button("hub-root-browse"))
                    .outline()
                    .icon(IconName::FolderOpen)
                    .label("浏览")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_root(window, cx))),
            )
            .child(
                standard_button(button("hub-root-settings"))
                    .ghost()
                    .icon(IconName::Settings2)
                    .label("设置")
                    .disabled(busy || !connected)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_panel(window, cx);
                    })),
            )
            .child(
                standard_button(button("hub-root-buckets"))
                    .ghost()
                    .icon(IconName::GalleryVerticalEnd)
                    .label("软件源")
                    .disabled(busy || !connected)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.buckets_panel(window, cx);
                    })),
            )
            .when(!connected, |bar| {
                bar.child(
                    standard_button(button("hub-root-install"))
                        .outline()
                        .icon(glyph(Glyph::Install))
                        .label("安装 Scoop")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.install_panel(window, cx);
                        })),
                )
            })
            .when(connected, |bar| {
                bar.child(div().text_xs().text_color(muted).child("已连接"))
            })
            .into_any_element()
    }

    fn env_count(&self, env: Env, cx: &App) -> usize {
        self.state
            .read(cx)
            .versions
            .iter()
            .filter(|item| item.current && item.env == env)
            .count()
    }

    /// 由「检查更新」结果构建的 包名 → 最新版本 映射；无 Status 结果时为空。
    fn status_latest(manager: &Manager) -> HashMap<String, String> {
        match &manager.results {
            Some((Operation::Status, rows)) => rows
                .iter()
                .map(|row| (row.name.clone(), row.latest.clone()))
                .collect(),
            _ => HashMap::new(),
        }
    }

    /// 当前版本是否有更新：Status 给出了非空且不同的最新版本。
    fn is_outdated(item: &Version, latest: &HashMap<String, String>) -> Option<String> {
        latest
            .get(&item.package)
            .filter(|latest| !latest.is_empty() && latest.as_str() != item.version.as_str())
            .cloned()
    }

    fn visible(&self, cx: &App) -> Vec<usize> {
        let manager = self.state.read(cx);
        let query = self.query.read(cx).value().to_ascii_lowercase();
        let tokens: Vec<_> = query.split_whitespace().collect();
        let latest = Self::status_latest(manager);
        let mut ids: Vec<usize> = manager
            .versions
            .iter()
            .enumerate()
            .filter_map(|(id, item)| {
                let nav_match = match self.nav {
                    Nav::Category(env) => item.env == env,
                    _ => true,
                };
                let in_scope = match self.scope {
                    Scope::All => true,
                    Scope::Current => item.current,
                    Scope::Favorite => manager.favorites.contains(&item.package),
                    Scope::Outdated => item.current && Self::is_outdated(item, &latest).is_some(),
                };
                if !nav_match || !in_scope {
                    return None;
                }
                if tokens.is_empty() {
                    return Some(id);
                }
                let fields = [&item.package, &item.version, &item.bucket]
                    .map(|field| field.to_ascii_lowercase());
                tokens
                    .iter()
                    .all(|token| {
                        fields.iter().any(|field| field.contains(token))
                            || item
                                .families
                                .iter()
                                .any(|family| family.to_ascii_lowercase().contains(token))
                    })
                    .then_some(id)
            })
            .collect();
        // 收藏置顶，其次当前版本，最后历史版本；同组内按包名、版本稳定排序。
        ids.sort_by_key(|&id| {
            let item = &manager.versions[id];
            let rank = if manager.favorites.contains(&item.package) {
                0
            } else if item.current {
                1
            } else {
                2
            };
            (rank, item.package.clone(), item.version.clone())
        });
        ids
    }

    fn invoke(
        &mut self,
        operation: Operation,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = input_root(&self.root, cx);
        perform(
            self.state.clone(),
            root,
            Some((operation, vec![value])),
            window,
            cx,
        );
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let line = theme.border;
        let muted = theme.muted_foreground;

        /// 构造一条侧栏导航项：图标 + 标签 + 右侧计数。
        fn nav_item(
            key: impl Into<gpui::ElementId>,
            icon: Icon,
            label: String,
            count: Option<usize>,
            selected: bool,
            theme: &gpui_component::Theme,
            on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
        ) -> gpui::AnyElement {
            let muted = theme.muted_foreground;
            let hover_bg = theme.muted;
            let active_bg = theme.sidebar_accent;
            let active_fg = theme.sidebar_accent_foreground;
            h_flex()
                .id(key)
                .h(px(32.))
                .px_2p5()
                .gap_2()
                .items_center()
                .rounded(px(8.))
                .cursor_pointer()
                .when(selected, |row| row.bg(active_bg).text_color(active_fg))
                .when(!selected, |row| row.hover(|hover| hover.bg(hover_bg)))
                .child(
                    icon.small()
                        .text_color(if selected { active_fg } else { muted }),
                )
                .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
                .when_some(count, |row, count| {
                    row.child(div().text_xs().text_color(muted).child(count.to_string()))
                })
                .on_click(on_click)
                .into_any_element()
        }

        // 运行时 / 服务分组；空分组不占位，其他工具与全部软件始终保留。
        let mut runtime_items: Vec<(Env, usize)> = Vec::new();
        let mut service_items: Vec<(Env, usize)> = Vec::new();
        let mut other_count = 0;
        for env in Env::ALL {
            let count = self.env_count(env, cx);
            match env {
                Env::Python | Env::Node | Env::Java | Env::Go | Env::Php => {
                    if count > 0 {
                        runtime_items.push((env, count));
                    }
                }
                Env::Other => other_count = count,
                _ => {
                    if count > 0 {
                        service_items.push((env, count));
                    }
                }
            }
        }

        v_flex()
            .w(px(220.))
            .min_h_0()
            .flex_shrink_0()
            .border_r_1()
            .border_color(line)
            .p_3()
            .gap_0p5()
            .child(
                v_flex()
                    .gap_0p5()
                    .px_1()
                    .pb_2()
                    .child(div().text_sm().font_semibold().child("环境管理")),
            )
            .child(nav_item(
                "hub-home",
                glyph(Glyph::Home),
                "首页".into(),
                None,
                self.nav == Nav::Home,
                theme,
                cx.listener(|this, _, _, cx| {
                    this.nav = Nav::Home;
                    cx.notify();
                }),
            ))
            .when(!runtime_items.is_empty(), |side| {
                side.child(ui::section_label(Glyph::Terminal, "运行时", muted))
                    .children(
                        runtime_items
                            .into_iter()
                            .enumerate()
                            .map(|(index, (env, count))| {
                                let selected = self.nav == Nav::Category(env);
                                nav_item(
                                    ("hub-runtime", index),
                                    glyph(env_icon(env)),
                                    env.label().into(),
                                    Some(count),
                                    selected,
                                    theme,
                                    cx.listener(move |this, _, _, cx| {
                                        this.nav = Nav::Category(env);
                                        cx.notify();
                                    }),
                                )
                            }),
                    )
            })
            .when(!service_items.is_empty(), |side| {
                side.child(ui::section_label(Glyph::Server, "服务", muted))
                    .children(
                        service_items
                            .into_iter()
                            .enumerate()
                            .map(|(index, (env, count))| {
                                let selected = self.nav == Nav::Category(env);
                                nav_item(
                                    ("hub-service", index),
                                    glyph(env_icon(env)),
                                    env.label().into(),
                                    Some(count),
                                    selected,
                                    theme,
                                    cx.listener(move |this, _, _, cx| {
                                        this.nav = Nav::Category(env);
                                        cx.notify();
                                    }),
                                )
                            }),
                    )
            })
            .child(ui::section_label(Glyph::Inbox, "其他", muted))
            .child(nav_item(
                "hub-other",
                glyph(env_icon(Env::Other)),
                Env::Other.label().into(),
                Some(other_count),
                self.nav == Nav::Category(Env::Other),
                theme,
                cx.listener(|this, _, _, cx| {
                    this.nav = Nav::Category(Env::Other);
                    cx.notify();
                }),
            ))
            .child(nav_item(
                "hub-all",
                glyph(Glyph::Package),
                "全部软件".into(),
                None,
                self.nav == Nav::All,
                theme,
                cx.listener(|this, _, _, cx| {
                    this.nav = Nav::All;
                    cx.notify();
                }),
            ))
    }

    fn content(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.search_active {
            return self.search_page(cx).into_any_element();
        }
        match self.nav {
            Nav::Home => self.home_page(cx).into_any_element(),
            Nav::Category(env) => self.category_page(Some(env), cx).into_any_element(),
            Nav::All => self.category_page(None, cx).into_any_element(),
        }
    }

    fn home_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let manager = self.state.read(cx);
        let packages = scoop::package_count(&manager.versions);
        let versions = manager.versions.len();
        let held = scoop::held_count(&manager.versions);
        let favorites = manager
            .versions
            .iter()
            .filter(|version| manager.favorites.contains(&version.package))
            .map(|version| &version.package)
            .collect::<HashSet<_>>()
            .len();
        let bound = self.bound;
        let connected = self.connected(cx);
        let busy = manager.busy;

        let cards = [
            (Glyph::Package, "已安装软件包", packages, "按包名去重"),
            (Glyph::Layers, "版本条目", versions, "含历史版本"),
            (Glyph::Freeze, "已冻结", held, "暂停更新"),
            (Glyph::Star, "收藏置顶", favorites, "跨会话保留"),
            (Glyph::Terminal, "已绑定运行时", bound, "工具启动环境"),
        ];

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_5()
            .p_5()
            .child(div().text_lg().font_semibold().child("总览"))
            .child(self.root_bar(cx))
            .child(h_flex().gap_3().flex_wrap().children(cards.into_iter().map(
                |(icon, title, value, hint)| {
                    stat_card(icon, title, value.to_string(), hint, cx.theme())
                },
            )))
            .child(
                h_flex().gap_2().children([
                    standard_button(button("hub-refresh"))
                        .primary()
                        .icon(glyph(Glyph::Update))
                        .label("检查更新")
                        .disabled(!connected || busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.invoke(Operation::Status, String::new(), window, cx);
                        })),
                    standard_button(button("hub-sync"))
                        .outline()
                        .icon(IconName::Redo)
                        .label("同步软件源")
                        .disabled(!connected || busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.invoke(Operation::Sync, String::new(), window, cx);
                        })),
                ]),
            )
    }

    fn category_page(&self, env: Option<Env>, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let line = theme.border;
        let muted = theme.muted_foreground;
        let inset = theme.muted;
        let manager = self.state.read(cx);
        let busy = manager.busy;
        let connected = self.connected(cx);
        let visible = self.visible(cx);
        let count = visible.len();
        let query_empty = self.query.read(cx).value().trim().is_empty();
        let title: String = env.map_or_else(|| "全部软件".into(), |env| env.label().into());
        let latest = Self::status_latest(manager);
        let selected_count = manager.multiple.len();
        let visible_keys: Vec<(String, String)> = visible
            .iter()
            .map(|&id| version_key(&manager.versions[id]))
            .collect();
        let all_checked =
            !visible_keys.is_empty() && visible_keys.iter().all(|k| manager.multiple.contains(k));
        let scanning = busy && manager.versions.is_empty();
        let siblings: Vec<Version> = manager
            .expanded
            .as_ref()
            .map(|pkg| {
                manager
                    .versions
                    .iter()
                    .filter(|version| version.package == *pkg)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        // 同一包名下存在多个已安装版本时，`scoop reset` 才有可切换的对象；
        // 单版本包不展示切换入口，避免出现点了无效的按钮。
        let mut version_counts: HashMap<&str, usize> = HashMap::new();
        for version in &manager.versions {
            *version_counts.entry(version.package.as_str()).or_default() += 1;
        }
        let multi: HashSet<String> = version_counts
            .into_iter()
            .filter(|(_, count)| *count >= 2)
            .map(|(package, _)| package.to_owned())
            .collect();

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                h_flex()
                    .px_5()
                    .py_3()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(line)
                    .child(div().text_sm().font_semibold().child(title))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{count} 项")),
                    )
                    // 右侧工具栏整体钉在右边缘：位置只取决于窗口右侧，
                    // 不随左侧标题宽度做相对排布。
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(self.scope_filter(cx))
                            .child(div().w(px(1.)).h(px(20.)).bg(line).mx_1())
                            .child(
                                div()
                                    .flex_initial()
                                    .w(px(260.))
                                    .max_w(px(260.))
                                    .min_w_0()
                                    .child(Input::new(&self.query).cleanable(true)),
                            )
                            .child(
                                action_button(button("hub-search-remote").primary())
                                    .icon(IconName::Search)
                                    .label("搜索")
                                    .disabled(busy || !connected || query_empty)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let q = this.query.read(cx).value().trim().to_owned();
                                        if !q.is_empty() {
                                            this.search_active = true;
                                            this.invoke(Operation::Search, q, window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                div().flex().flex_1().min_h_0().w_full().child(
                    v_flex()
                        .min_w_0()
                        .min_h_0()
                        .flex_1()
                        .relative()
                        .child(
                            columns()
                                .h(px(ROW_HEIGHT))
                                .flex_shrink_0()
                                .bg(inset)
                                .text_xs()
                                .text_color(muted)
                                .child(
                                    div()
                                        .w(px(28.))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .child(
                                            Checkbox::new(("hub-check-all", 0usize))
                                                .checked(all_checked)
                                                .disabled(busy || !connected || count == 0)
                                                .on_click({
                                                    let check_state = self.state.clone();
                                                    let check_keys = visible_keys.clone();
                                                    move |_, _, cx| {
                                                        check_state.update(cx, |manager, cx| {
                                                            if all_checked {
                                                                for key in &check_keys {
                                                                    manager.multiple.remove(key);
                                                                }
                                                            } else {
                                                                for key in
                                                                    check_keys.iter().cloned()
                                                                {
                                                                    manager.multiple.insert(key);
                                                                }
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                }),
                                        ),
                                )
                                .child(div().w(px(28.)).flex_shrink_0())
                                .child(div().flex_1().min_w_0().child("软件"))
                                .child(cell("版本", 120.))
                                .child(cell("来源", 82.))
                                .child(cell("状态", 88.))
                                .child(
                                    h_flex()
                                        .w(px(220.))
                                        .flex_shrink_0()
                                        .justify_end()
                                        .child("操作"),
                                ),
                        )
                        .when(scanning, |table| {
                            table.children((0..5).map(|_| Self::skeleton_row(line, muted)))
                        })
                        .when(!scanning && count == 0, |table| {
                            table.child(div().p_5().text_sm().text_color(muted).child(
                                if !connected {
                                    "未检测到可用的 Scoop 安装，请先在完整管理中连接。"
                                } else {
                                    "没有匹配的软件"
                                },
                            ))
                        })
                        .when(!scanning && count > 0, |table| {
                            let state = self.state.clone();
                            let workspace = self.workspace.clone();
                            let row_visible = visible.clone();
                            let row_keys = visible_keys.clone();
                            let list_focus = self.focus.clone();
                            let root = input_root(&self.root, cx);
                            let latest = latest.clone();
                            table
                                .child(
                                    gpui::uniform_list(
                                        "hub-inventory",
                                        count,
                                        move |range, _, cx| {
                                            let manager = state.read(cx);
                                            range
                                                .filter_map(|row| {
                                                    let item = manager
                                                        .versions
                                                        .get(*row_visible.get(row)?)?;
                                                    Some(HubView::row(
                                                        item,
                                                        row,
                                                        busy,
                                                        connected,
                                                        &state,
                                                        &workspace,
                                                        &list_focus,
                                                        &root,
                                                        &latest,
                                                        &multi,
                                                        &row_keys,
                                                        cx,
                                                    ))
                                                })
                                                .collect()
                                        },
                                    )
                                    .track_scroll(self.scroll.clone())
                                    .flex_1()
                                    .min_h_0()
                                    .w_full(),
                                )
                                .child(Scrollbar::vertical(&self.scroll))
                        }),
                ),
            )
            // 选中后动态浮现的批量操作栏：未选中时不占位，参照现代卸载工具的 contextual action bar。
            .when(selected_count > 0, |root| {
                root.child(
                    h_flex()
                        .h(px(36.))
                        .px_5()
                        .gap_2()
                        .items_center()
                        .bg(inset)
                        .border_t_1()
                        .border_color(line)
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .child(format!("已选 {selected_count} 项")),
                        )
                        .child(div().text_xs().text_color(muted).child("可批量执行"))
                        .child(div().flex_1())
                        .child(self.batch_button(Operation::Update, "更新", cx))
                        .child(self.batch_button(Operation::Hold, "冻结", cx))
                        .child(self.batch_button(Operation::Unhold, "解冻", cx))
                        .child(self.batch_button(Operation::Reset, "切换版本", cx))
                        .child(self.batch_button(Operation::Cleanup, "清理历史", cx))
                        .child(self.batch_button(Operation::Uninstall, "卸载", cx))
                        .child(
                            standard_button(button("hub-batch-clear").ghost())
                                .label("取消全选")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |manager, cx| {
                                        manager.multiple.clear();
                                        manager.anchor = None;
                                        cx.notify();
                                    });
                                })),
                        ),
                )
            })
            .when(siblings.len() >= 2, |root| {
                root.child(self.detail_panel(
                    siblings.clone(),
                    &latest,
                    busy,
                    connected,
                    theme.clone(),
                    cx,
                ))
            })
    }

    /// 远程软件源搜索结果：列出清单命中的软件，可直接安装；已安装的标记为不可重复安装。
    fn search_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let line = theme.border;
        let muted = theme.muted_foreground;
        let inset = theme.muted;
        let manager = self.state.read(cx);
        let rows: Vec<scoop::ObjectRow> = manager
            .results
            .as_ref()
            .filter(|(op, _)| *op == Operation::Search)
            .map(|(_, rows)| rows.iter().cloned().collect())
            .unwrap_or_default();
        let busy = manager.busy;
        let connected = self.connected(cx);
        let query = self.query.read(cx).value().clone();
        let count = rows.len();

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                h_flex()
                    .px_5()
                    .py_3()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(line)
                    .child(div().text_sm().font_semibold().child("软件源搜索"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("“{query}” · {count} 项")),
                    )
                    .child(div().flex_1())
                    .child(
                        action_button(button("hub-search-back").ghost())
                            .label("返回本地列表")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_active = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().flex().flex_1().min_h_0().w_full().child(
                    v_flex()
                        .min_w_0()
                        .min_h_0()
                        .flex_1()
                        .relative()
                        .child(
                            columns()
                                .h(px(ROW_HEIGHT))
                                .flex_shrink_0()
                                .bg(inset)
                                .text_xs()
                                .text_color(muted)
                                .child(div().flex_1().min_w_0().child("软件包"))
                                .child(cell("可用版本", 120.))
                                .child(cell("备注", 220.))
                                .child(cell("操作", 120.)),
                        )
                        .when(count == 0, |table| {
                            table.child(div().p_5().text_sm().text_color(muted).child(if busy {
                                "正在搜索软件源…"
                            } else {
                                "没有找到匹配的软件"
                            }))
                        })
                        .when(count > 0, |table| {
                            let state = self.state.clone();
                            let list_focus = self.focus.clone();
                            let root = input_root(&self.root, cx);
                            let rows = rows.clone();
                            table
                                .child(uniform_list(
                                    "hub-search-results",
                                    count,
                                    move |range, _, cx| {
                                        let manager = state.read(cx);
                                        let installed: HashSet<&str> = manager
                                            .versions
                                            .iter()
                                            .map(|version| version.package.as_str())
                                            .collect();
                                        let busy = manager.busy;
                                        range
                                            .filter_map(|row| {
                                                let item = rows.get(row)?;
                                                Some(Self::search_row(
                                                    item,
                                                    row,
                                                    busy,
                                                    connected,
                                                    &installed,
                                                    &state,
                                                    &list_focus,
                                                    &root,
                                                    cx,
                                                ))
                                            })
                                            .collect()
                                    },
                                ))
                                .child(Scrollbar::vertical(&self.scroll))
                        }),
                ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn search_row(
        item: &scoop::ObjectRow,
        row: usize,
        busy: bool,
        connected: bool,
        installed: &HashSet<&str>,
        state: &Entity<Manager>,
        focus: &FocusHandle,
        root: &Path,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let line = theme.border;
        let muted = theme.muted_foreground;
        let eligible = scoop::is_bucket_name(&item.source);
        let already = installed.contains(item.name.as_str());
        let target = format!("{}/{}", item.source, item.name);

        let action = if eligible && !already {
            let state = state.clone();
            let root = root.to_path_buf();
            let focus = focus.clone();
            action_button(button(("hub-install", row)).ghost())
                .label("安装")
                .disabled(busy || !connected)
                .on_click(move |_, window, cx| {
                    focus.focus(window);
                    perform(
                        state.clone(),
                        root.clone(),
                        Some((Operation::Install, vec![target.clone()])),
                        window,
                        cx,
                    );
                })
        } else {
            action_button(button(("hub-installed", row)).ghost())
                .label(if already { "已安装" } else { "不可用" })
                .disabled(true)
        };

        let note = [item.source.clone(), item.note.clone()]
            .into_iter()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");

        columns()
            .id(("hub-search-row", row))
            .h(px(ROW_HEIGHT))
            .border_b_1()
            .border_color(line)
            .cursor_pointer()
            .hover(|row| row.bg(theme.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_semibold()
                    .child(item.name.clone()),
            )
            .child(cell(item.latest.clone(), 120.).text_sm())
            .child(
                div()
                    .w(px(220.))
                    .flex_shrink_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(note),
            )
            .child(div().w(px(120.)).flex_shrink_0().child(action))
            .into_any_element()
    }

    /// 范围分段筛选：全部 / 当前版本 / 收藏 / 可更新，切换即时重渲染。
    fn scope_filter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let inset = cx.theme().muted;
        h_flex()
            .gap_0p5()
            .rounded(px(8.))
            .bg(inset)
            .p_0p5()
            .children(
                Scope::ALL
                    .iter()
                    .enumerate()
                    .map(|(index, (scope, label))| {
                        let active = *scope == self.scope;
                        button(("hub-scope", index))
                            .xsmall()
                            .justify_start()
                            .label(*label)
                            .when(active, |b| b.bg(cx.theme().background).font_medium())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.scope = *scope;
                                cx.notify();
                            }))
                    }),
            )
    }

    /// 批量操作按钮：按当前勾选解析目标，空目标禁用；卸载/清理历史二次确认。
    fn batch_button(&self, op: Operation, label: &str, cx: &mut Context<Self>) -> AnyElement {
        let label = label.to_owned();
        let state = self.state.clone();
        let root = input_root(&self.root, cx);
        let targets = batch_targets(state.read(cx), op);
        let disabled = targets.is_empty();
        let confirm = matches!(op, Operation::Uninstall | Operation::Cleanup);
        let description = match op {
            Operation::Uninstall => {
                "将卸载所选软件（当前版本与历史版本一并移除），并保留持久化数据。"
            }
            Operation::Cleanup => "将删除所选软件的历史版本，仅保留当前版本。",
            _ => "",
        };
        standard_button(button(("hub-batch", op as usize)).ghost())
            .label(label.clone())
            .disabled(disabled)
            .on_click(move |_, window, cx| {
                let state2 = state.clone();
                let root2 = root.clone();
                let targets2 = targets.clone();
                let label2 = label.clone();
                if confirm {
                    window.open_dialog(cx, move |dialog, window, _| {
                        let (state3, root3, targets3) =
                            (state2.clone(), root2.clone(), targets2.clone());
                        dialog_frame(dialog, window)
                            .title(format!("{} · {} 个软件", label2, targets3.len()))
                            .child(
                                v_flex().gap_2().child(description).children(
                                    targets3
                                        .iter()
                                        .map(|name| div().text_sm().child(name.clone())),
                                ),
                            )
                            .confirm_with(op.label(), move |_, window, cx| {
                                perform(
                                    state3.clone(),
                                    root3.clone(),
                                    Some((op, targets3.clone())),
                                    window,
                                    cx,
                                );
                                true
                            })
                    });
                } else {
                    perform(state2, root2, Some((op, targets2)), window, cx);
                }
            })
            .into_any_element()
    }

    /// 扫描期间的骨架占位行：灰条模拟真实栅格，避免整片空白。
    fn skeleton_row(line: gpui::Hsla, muted: gpui::Hsla) -> AnyElement {
        let bar = |width: f32| {
            div()
                .w(px(width))
                .h(px(12.))
                .rounded(px(4.))
                .bg(muted.opacity(0.25))
        };
        columns()
            .h(px(ROW_HEIGHT))
            .items_center()
            .border_b_1()
            .border_color(line)
            .child(div().w(px(28.)).child(bar(12.)))
            .child(div().w(px(28.)).child(bar(12.)))
            .child(div().flex_1().child(bar(120.)))
            .child(cell("", 120.).child(bar(72.)))
            .child(cell("", 82.).child(bar(56.)))
            .child(div().w(px(88.)).child(bar(56.)))
            .child(div().w(px(220.)).child(bar(120.)))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        item: &Version,
        row: usize,
        busy: bool,
        connected: bool,
        state: &Entity<Manager>,
        workspace: &gpui::WeakEntity<Workspace>,
        focus: &FocusHandle,
        root: &Path,
        latest: &HashMap<String, String>,
        multi: &HashSet<String>,
        visible_keys: &[(String, String)],
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let line = theme.border;
        let muted = theme.muted_foreground;
        let selected = state.read(cx).selected.as_ref() == Some(&version_key(item));
        let favorited = state.read(cx).favorites.contains(&item.package);
        let checked = state.read(cx).multiple.contains(&version_key(item));
        let outdated = Self::is_outdated(item, latest);
        let package_held = item.held;
        let switchable = multi.contains(&item.package);
        let target = item.package.clone();
        let reset_value = format!("{}@{}", item.package, item.version);
        let row_focus = focus.clone();
        let state_clone = state.clone();
        let root_clone = root.to_path_buf();
        let item_clone = item.clone();
        let item_clone_outer = item_clone.clone();
        let workspace_clone = workspace.clone();
        let visible_keys = visible_keys.to_vec();

        // 按上下文只呈现相关操作：冻结/解冻互斥，历史版本才给切换入口。
        let hold_op = if package_held {
            (Operation::Unhold, "解冻")
        } else {
            (Operation::Hold, "冻结")
        };
        let update_disabled =
            busy || !connected || package_held || !item.current || outdated.is_none();

        let actions = h_flex()
            .w_full()
            .justify_end()
            .gap_1()
            .items_center()
            .child({
                let target = target.clone();
                let state = state_clone.clone();
                let root = root_clone.clone();
                let focus = row_focus.clone();
                action_button(button(("hub-update", row)).ghost())
                    .label("更新")
                    .disabled(update_disabled)
                    .on_click(move |_, window, cx| {
                        focus.focus(window);
                        perform(
                            state.clone(),
                            root.clone(),
                            Some((Operation::Update, vec![target.clone()])),
                            window,
                            cx,
                        );
                    })
            })
            .child({
                let target = target.clone();
                let state = state_clone.clone();
                let root = root_clone.clone();
                let focus = row_focus.clone();
                let (op, label) = hold_op;
                action_button(button(("hub-hold", row)).ghost())
                    .label(label)
                    .disabled(busy || !connected)
                    .on_click(move |_, window, cx| {
                        focus.focus(window);
                        perform(
                            state.clone(),
                            root.clone(),
                            Some((op, vec![target.clone()])),
                            window,
                            cx,
                        );
                    })
            })
            .when(switchable, |el| {
                let state = state_clone.clone();
                let root = root_clone.clone();
                let focus = row_focus.clone();
                el.child(
                    action_button(button(("hub-reset", row)).ghost())
                        .label("切换")
                        .disabled(busy || !connected || item.current)
                        .on_click(move |_, window, cx| {
                            focus.focus(window);
                            perform(
                                state.clone(),
                                root.clone(),
                                Some((Operation::Reset, vec![reset_value.clone()])),
                                window,
                                cx,
                            );
                        }),
                )
            })
            .child({
                let root = root_clone.clone();
                let item = item_clone.clone();
                action_button(button(("hub-folder", row)).ghost())
                    .label("目录")
                    .disabled(!connected)
                    .on_click(move |_, window, cx| {
                        let folder = root.join("apps").join(&item.package).join(&item.version);
                        if let Err(error) = crate::launch::open_path(&folder) {
                            Workspace::notify_error(error, window, cx);
                        }
                    })
            })
            .when(item.current, |el| {
                let state = state_clone.clone();
                let root = root_clone.clone();
                let item = item_clone.clone();
                el.child(
                    action_button(button(("hub-uninstall", row)).danger().ghost())
                        .label("卸载")
                        .disabled(busy || !connected)
                        .on_click(move |_, window, cx| {
                            let (state, root, item) = (state.clone(), root.clone(), item.clone());
                            window.open_dialog(cx, move |dialog, window, _| {
                                let (state, root, item) = (state.clone(), root.clone(), item.clone());
                                dialog_frame(dialog, window)
                                    .title(format!("卸载 {}", item.package))
                                    .child(
                                        v_flex()
                                            .gap_2()
                                            .child(
                                                "将卸载整个软件（当前版本与历史版本一并移除），并保留持久化数据。",
                                            )
                                            .child(
                                                div().text_sm().child(format!(
                                                    "{} · {}",
                                                    item.package, item.version
                                                )),
                                            ),
                                    )
                                    .confirm_with("卸载", move |_, window, cx| {
                                        perform(
                                            state.clone(),
                                            root.clone(),
                                            Some((
                                                Operation::Uninstall,
                                                vec![item.package.clone()],
                                            )),
                                            window,
                                            cx,
                                        );
                                        true
                                    })
                            });
                        }),
                )
            })
            .when(!item.current, |el| {
                let state = state_clone.clone();
                let root = root_clone.clone();
                let item = item_clone.clone();
                el.child(
                    action_button(button(("hub-cleanup", row)).ghost())
                        .label("清理历史")
                        .disabled(busy || !connected)
                        .on_click(move |_, window, cx| {
                            let (state, root, item) = (state.clone(), root.clone(), item.clone());
                            window.open_dialog(cx, move |dialog, window, _| {
                                let (state, root, item) = (state.clone(), root.clone(), item.clone());
                                dialog_frame(dialog, window)
                                    .title(format!("清理 {}", item.package))
                                    .child(
                                        v_flex()
                                            .gap_2()
                                            .child(
                                                "将移除该软件的历史版本，仅保留当前版本。",
                                            )
                                            .child(
                                                div().text_sm().child(format!(
                                                    "{} · {}",
                                                    item.package, item.version
                                                )),
                                            ),
                                    )
                                    .confirm_with("清理", move |_, window, cx| {
                                        perform(
                                            state.clone(),
                                            root.clone(),
                                            Some((
                                                Operation::Cleanup,
                                                vec![item.package.clone()],
                                            )),
                                            window,
                                            cx,
                                        );
                                        true
                                    })
                            });
                        }),
                )
            });

        let select_state = state_clone.clone();
        let select_item = item_clone.clone();
        let checkbox =
            Checkbox::new(("hub-check", row))
                .checked(checked)
                .on_click(move |checked, _, cx| {
                    select_state.update(cx, |manager, cx| {
                        let key = version_key(&select_item);
                        if *checked {
                            manager.multiple.insert(key.clone());
                        } else {
                            manager.multiple.remove(&key);
                        }
                        // 勾选框是独立逐项切换：只更新激活项，不挪动范围选择的锚点。
                        manager.selected = Some(key);
                        cx.notify();
                    });
                    cx.stop_propagation();
                });

        let star_state = state_clone.clone();
        let star_workspace = workspace_clone.clone();
        let star_target = target.clone();
        let star = button(("hub-star", row))
            .ghost()
            .xsmall()
            .w(px(24.))
            .h(px(24.))
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .icon(Icon::new(if favorited {
                IconName::Star
            } else {
                IconName::StarOff
            }))
            .on_click(move |_, _, cx| {
                star_state.update(cx, |manager, _| {
                    if manager.favorites.remove(&star_target) {
                        false
                    } else {
                        manager.favorites.insert(star_target.clone());
                        true
                    }
                });
                if let Some(workspace) = star_workspace.upgrade() {
                    workspace.update(cx, |manager, cx| {
                        let favorites: Vec<String> =
                            star_state.read(cx).favorites.iter().cloned().collect();
                        manager.set_favorites(&favorites);
                        cx.notify();
                    });
                }
                star_state.update(cx, |_, cx| cx.notify());
            });

        let version_cell = div()
            .w(px(120.))
            .flex_shrink_0()
            .v_flex()
            .gap_0p5()
            .child(div().text_sm().truncate().child(item.version.clone()))
            .when_some(outdated.clone(), |cell, latest| {
                cell.child(
                    div()
                        .text_xs()
                        .text_color(theme.success)
                        .truncate()
                        .child(format!("→ {latest}")),
                )
            });

        let main = columns()
            .id(("hub-row", row))
            .h(px(ROW_HEIGHT))
            .border_b_1()
            .border_color(line)
            .cursor_pointer()
            .hover(|row| row.bg(theme.muted))
            .when(selected, |row| row.bg(theme.accent))
            .child(
                div()
                    .w(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(checkbox),
            )
            .child(
                div()
                    .w(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(star),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(muted)
                            .child(glyph(env_icon(item.env))),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .cursor_pointer()
                            .child(item.package.clone()),
                    ),
            )
            .child(version_cell)
            .child(
                cell(
                    if item.bucket.is_empty() {
                        "—".into()
                    } else {
                        item.bucket.clone()
                    },
                    82.,
                )
                .text_sm()
                .text_color(muted),
            )
            .child(div().w(px(88.)).flex_shrink_0().child(status_tag(item)))
            .child(div().w(px(220.)).flex_shrink_0().child(actions))
            .on_click(move |event, window, cx| {
                if busy {
                    return;
                }
                row_focus.focus(window);
                let modifiers = event.modifiers();
                state_clone.update(cx, |manager, cx| {
                    let key = version_key(&item_clone_outer);
                    let previous = manager.selected.clone();

                    if modifiers.shift {
                        // 范围选择：与主工作区同一套模型——锚点优先取选择锚点，回退到激活项；
                        // 区间按索引 min..=max 闭合，向上、向下都成立；叠加 Ctrl/Cmd 时并入现有选择。
                        let anchor = manager
                            .anchor
                            .clone()
                            .or(previous.clone())
                            .unwrap_or(key.clone());
                        let start = visible_keys.iter().position(|k| k == &anchor);
                        let end = visible_keys.iter().position(|k| k == &key);
                        if let (Some(start), Some(end)) = (start, end) {
                            if !modifiers.control && !modifiers.platform {
                                manager.multiple.clear();
                            }
                            for k in &visible_keys[start.min(end)..=start.max(end)] {
                                manager.multiple.insert(k.clone());
                            }
                        }
                    } else if modifiers.control || modifiers.platform {
                        // Ctrl/Cmd 单击：在现有选择上逐项勾选 / 取消；选择为空时先保留原激活项。
                        if manager.multiple.is_empty() {
                            if let Some(prev) = previous.clone() {
                                manager.multiple.insert(prev);
                            }
                        }
                        if !manager.multiple.remove(&key) {
                            manager.multiple.insert(key.clone());
                        }
                        manager.anchor = Some(key.clone());
                    } else {
                        // 普通单击：清空为单选，刷新锚点，并切换内联详情。
                        manager.multiple.clear();
                        manager.multiple.insert(key.clone());
                        manager.anchor = Some(key.clone());
                        manager.expanded = if manager.expanded.as_deref()
                            == Some(item_clone_outer.package.as_str())
                        {
                            None
                        } else {
                            Some(item_clone_outer.package.clone())
                        };
                    }

                    manager.selected = Some(key);
                    cx.notify();
                });
            });

        main.into_any_element()
    }

    /// 展开包的版本共存面板：作为列表的兄弟元素渲染，避免 `uniform_list` 统一行高导致的重叠。
    ///
    /// 面板聚合同一包名下并存的全部版本，标注当前激活项，提供切换（`scoop reset`）与
    /// 打开安装目录；版本隔离、共存与切换都落在 Scoop 既有模型内，不另造包管理轮子。
    fn detail_panel(
        &self,
        siblings: Vec<Version>,
        latest: &HashMap<String, String>,
        busy: bool,
        connected: bool,
        theme: gpui_component::Theme,
        cx: &App,
    ) -> AnyElement {
        let muted = theme.muted_foreground;
        let line = theme.border;
        let Some(anchor) = siblings.first() else {
            return v_flex().into_any_element();
        };
        let outdated = Self::is_outdated(anchor, latest);
        let families: Vec<AnyElement> = anchor
            .families
            .iter()
            .map(|family| Tag::secondary().small().child(*family).into_any_element())
            .collect();
        let version_count = siblings.len();

        let state = self.state.clone();
        let root = input_root(&self.root, cx);
        let focus = self.focus.clone();

        let multiple = siblings.len() >= 2;
        let version_rows: Vec<AnyElement> = siblings
            .iter()
            .enumerate()
            .map(|(index, version)| {
                let row_state = state.clone();
                let row_root = root.clone();
                let row_focus = focus.clone();
                let row_item = version.clone();
                let reset_value = format!("{}@{}", row_item.package, row_item.version);
                let is_current = row_item.current;

                h_flex()
                    .gap_2()
                    .items_center()
                    .px_4()
                    .py_1p5()
                    .border_b_1()
                    .border_color(line)
                    .when(is_current, |row| row.bg(theme.background))
                    .child(status_tag(&row_item))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .child(row_item.version.clone()),
                    )
                    .when(!row_item.bucket.is_empty(), |row| {
                        row.child(
                            div()
                                .w(px(82.))
                                .flex_shrink_0()
                                .truncate()
                                .text_sm()
                                .text_color(muted)
                                .child(row_item.bucket.clone()),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_1()
                            .justify_end()
                            .items_center()
                            .when(multiple, |el| {
                                let reset_value = reset_value.clone();
                                let row_state = row_state.clone();
                                let row_root = row_root.clone();
                                let row_focus = row_focus.clone();
                                el.child(
                                    action_button(button(("hub-panel-reset", index)).ghost())
                                        .label("切换")
                                        .disabled(busy || !connected || is_current)
                                        .on_click(move |_, window, cx| {
                                            row_focus.focus(window);
                                            perform(
                                                row_state.clone(),
                                                row_root.clone(),
                                                Some((Operation::Reset, vec![reset_value.clone()])),
                                                window,
                                                cx,
                                            );
                                        }),
                                )
                            })
                            .child({
                                let row_root = row_root.clone();
                                let row_item = row_item.clone();
                                action_button(button(("hub-panel-folder", index)).ghost())
                                    .label("目录")
                                    .disabled(!connected)
                                    .on_click(move |_, window, cx| {
                                        let folder = row_root
                                            .join("apps")
                                            .join(&row_item.package)
                                            .join(&row_item.version);
                                        if let Err(error) = crate::launch::open_path(&folder) {
                                            Workspace::notify_error(error, window, cx);
                                        }
                                    })
                            }),
                    )
                    .into_any_element()
            })
            .collect();

        v_flex()
            .flex_shrink_0()
            .gap_0p5()
            .mx_5()
            .my_2()
            .rounded(px(10.))
            .border_1()
            .border_color(line)
            .bg(theme.muted)
            .overflow_hidden()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_4()
                    .py_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(anchor.package.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("已安装 {version_count} 个版本")),
                    )
                    .children(if families.is_empty() {
                        vec![
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("未归类")
                                .into_any_element(),
                        ]
                    } else {
                        families
                    })
                    .when_some(outdated, |row, latest| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(theme.success)
                                .child(format!("可更新至 {latest}")),
                        )
                    }),
            )
            .children(version_rows)
            .into_any_element()
    }

    fn activity_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let line = theme.border;
        let muted = theme.muted_foreground;
        let inset = theme.muted;
        let accent = theme.accent_foreground;
        let danger = theme.danger;
        let manager = self.state.read(cx);
        let running = manager
            .activities
            .iter()
            .filter(|activity| activity.state == TaskState::Running)
            .count();
        let failed = manager
            .activities
            .iter()
            .filter(|activity| activity.state == TaskState::Failed)
            .count();
        let empty = manager.activities.is_empty();
        let open = self.activity_open;

        let header = h_flex()
            .h(px(ROW_HEIGHT))
            .px_4()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(line)
            .bg(inset)
            .child(div().text_sm().font_semibold().child("操作记录"))
            .when(running > 0, |row| {
                row.child(Spinner::new().xsmall()).child(
                    div()
                        .text_xs()
                        .text_color(accent)
                        .child(format!("{running} 项进行中")),
                )
            })
            .when(failed > 0, |row| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(format!("{failed} 项失败")),
                )
            })
            .child(div().flex_1())
            .when(!empty, |row| {
                row.child(
                    action_button(button("hub-clear-activities").ghost())
                        .label("清空")
                        .disabled(manager.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.update(cx, |manager, cx| {
                                manager.activities.clear();
                                cx.notify();
                            });
                        })),
                )
            })
            .child(
                action_button(button("hub-activity-toggle").ghost())
                    .label(if open { "收起" } else { "展开" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.activity_open = !this.activity_open;
                        cx.notify();
                    })),
            );

        let body = v_flex()
            .id("hub-activity-body")
            .max_h(px(168.))
            .overflow_y_scroll()
            .children(manager.activities.iter().rev().take(8).map(|activity| {
                let status = match activity.state {
                    TaskState::Running => h_flex()
                        .gap_1()
                        .items_center()
                        .child(Spinner::new().xsmall())
                        .child(div().text_xs().text_color(accent).child("进行中"))
                        .into_any_element(),
                    TaskState::Done => Tag::success().small().child("完成").into_any_element(),
                    TaskState::Failed => Tag::danger().small().child("失败").into_any_element(),
                };
                let time = activity.started.format("%H:%M:%S").to_string();
                let expanded = activity.expanded;
                let log = activity.log.clone();
                let id = activity.id;
                v_flex()
                    .border_t_1()
                    .border_color(line)
                    .px_4()
                    .py_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(status)
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(activity.title.clone()),
                            )
                            .child(div().text_xs().text_color(muted).child(time))
                            .child(div().flex_1())
                            .when(!log.is_empty(), |row| {
                                row.child(
                                    action_button(button(("hub-log", id)).ghost())
                                        .label(if expanded {
                                            "收起日志"
                                        } else {
                                            "查看日志"
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.update(cx, |manager, cx| {
                                                if let Some(activity) = manager.activity_mut(id) {
                                                    activity.expanded = !activity.expanded;
                                                }
                                                cx.notify();
                                            });
                                        })),
                                )
                                .child({
                                    let log = log.clone();
                                    action_button(button(("hub-copy-log", id)).ghost())
                                        .label("复制")
                                        .on_click(move |_, window, cx| {
                                            copy_log(&log, window, cx);
                                        })
                                })
                            }),
                    )
                    .when(expanded && !log.is_empty(), |card| {
                        card.child(
                            div()
                                .id("hub-log")
                                .max_h(px(120.))
                                .overflow_y_scroll()
                                .rounded_md()
                                .border_1()
                                .border_color(line)
                                .p_2()
                                .text_xs()
                                .text_color(muted)
                                .child(log),
                        )
                    })
            }));

        v_flex()
            .flex_shrink_0()
            .w_full()
            .child(header)
            .when(open, |dock| dock.child(body))
            .into_any_element()
    }
}

impl Render for HubView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialogs = Root::render_dialog_layer(_window, cx);
        let notifications = Root::render_notification_layer(_window, cx);
        v_flex()
            .id("hub-window")
            .key_context("Hub")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .size_full()
                    .min_w_0()
                    .child(self.sidebar(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .w_full()
                            .h_full()
                            .relative()
                            .overflow_hidden()
                            .child(self.content(cx))
                            .child(self.activity_strip(cx)),
                    ),
            )
            .children(dialogs)
            .children(notifications)
    }
}
