//! 软件搜索页：把本地软件源清单变成「输入即结果」的检索面板。
//!
//! 索引由 [`crate::scoop::index`] 在后台构建，匹配与排序都在内存里完成，
//! 因此每次按键都是即时刷新：不启子进程、不受网络影响；安装仍交给
//! [`super::perform`]，本模块只负责筛选呈现、勾选与键盘光标。

use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, Window, div, prelude::*, px,
    uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt, button::ButtonVariants,
    checkbox::Checkbox, h_flex, input::Input, scroll::Scrollbar, spinner::Spinner, tag::Tag,
    v_flex,
};

use super::hub::HubView;
use super::ui::{ROW_HEIGHT, action_button, standard_button};
use super::{Manager, cell, columns, input_root, perform};
use crate::scoop::{self, Operation};
use crate::view::button;
use crate::view::icons::{Glyph, glyph};

impl HubView {
    /// 打开搜索页：首次进入时在后台建立索引，之后所有输入都在内存里完成。
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_active = true;
        self.ensure_index(false, window, cx);
        let input = self.search_query.clone();
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// 退出搜索页，回到进入前的分类列表；搜索词保留，再进来不用重打。
    pub(super) fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search_active = false;
        self.state.update(cx, |manager, cx| {
            manager.cursor = None;
            cx.notify();
        });
        cx.notify();
    }

    /// 建立（或重建）本地清单索引；同一根目录下已有索引时直接复用。
    pub(super) fn ensure_index(&self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let root = input_root(&self.root, cx);
        if !scoop::script(&root).is_file() {
            return;
        }
        let state = self.state.clone();
        {
            let manager = state.read(cx);
            if manager.index_busy {
                return;
            }
            if !force && manager.index.is_some() && manager.index_root.as_ref() == Some(&root) {
                return;
            }
        }
        state.update(cx, |manager, cx| {
            manager.index_busy = true;
            cx.notify();
        });
        let job_root = root.clone();
        let task = cx
            .background_executor()
            .spawn(async move { super::cache::index(&job_root, force) });
        window
            .spawn(cx, async move |cx| {
                let index = task.await;
                let _ = cx.update(|_, cx| {
                    state.update(cx, |manager, cx| {
                        manager.index_busy = false;
                        manager.index = Some(Rc::new(index));
                        manager.index_root = Some(root);
                        manager.cursor = None;
                        manager.install_queue.clear();
                        cx.notify();
                    });
                });
            })
            .detach();
    }

    /// 当前搜索词命中的软件包：排序与截断都在索引里完成。
    fn results(&self, cx: &App) -> Vec<scoop::index::Package> {
        let manager = self.state.read(cx);
        let query = self.search_query.read(cx).value().to_owned();
        manager
            .index
            .as_ref()
            .map_or_else(Vec::new, |index| index.search(&query))
    }

    /// 回车安装：优先光标项；搜索词带 `@版本` 时按指定版本提交，否则取第一条未安装命中。
    pub(super) fn install_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let manager = self.state.read(cx);
        let raw = self.search_query.read(cx).value().trim().to_owned();
        if raw.contains('@') {
            self.install(vec![raw], window, cx);
            return;
        }
        let installed: HashSet<String> = manager
            .versions
            .iter()
            .map(|version| version.package.clone())
            .collect();
        let cursor = manager.cursor.clone();
        let hits: Vec<scoop::index::Package> = self
            .results(cx)
            .into_iter()
            .filter(|hit| !installed.contains(&hit.name))
            .collect();
        let target = cursor
            .filter(|cursor| hits.iter().any(|hit| &hit.target() == cursor))
            .or_else(|| hits.first().map(|hit| hit.target()));
        if let Some(target) = target {
            self.install(vec![target], window, cx);
        }
    }

    /// 提交安装：目标形如 `bucket/name`，提交前把对应勾选从队列里摘掉。
    fn install(&self, targets: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if targets.is_empty() || !self.connected(cx) || self.state.read(cx).busy {
            return;
        }
        let mut targets = targets;
        targets.sort_unstable();
        targets.dedup();
        self.state.update(cx, |manager, cx| {
            for target in &targets {
                manager.install_queue.remove(target);
            }
            manager.cursor = targets.first().cloned();
            cx.notify();
        });
        perform(
            self.state.clone(),
            input_root(&self.root, cx),
            Some((Operation::Install, targets)),
            window,
            cx,
        );
    }

    /// 键盘导航：↑↓ 移动光标、Enter 安装、Esc 退出搜索页。
    fn navigate(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_active {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "up" | "down" => {
                let hits = self.results(cx);
                if hits.is_empty() {
                    return;
                }
                let current = self.state.read(cx).cursor.clone();
                let position =
                    current.and_then(|cursor| hits.iter().position(|hit| hit.target() == cursor));
                let step = if key == "down" { 1 } else { -1 };
                let next = match position {
                    Some(position) => {
                        (position as isize + step).clamp(0, hits.len() as isize - 1) as usize
                    }
                    None => 0,
                };
                let target = hits[next].target();
                self.state.update(cx, |manager, cx| {
                    manager.cursor = Some(target);
                    cx.notify();
                });
                self.search_scroll
                    .scroll_to_item_strict(next, gpui::ScrollStrategy::Center);
            }
            "enter" => self.install_cursor(window, cx),
            "escape" => self.close_search(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn search_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (line, muted, inset) = (theme.border, theme.muted_foreground, theme.muted);
        let hits = self.results(cx);
        let count = hits.len();
        let manager = self.state.read(cx);
        let busy = manager.busy;
        let building = manager.index_busy;
        let connected = self.connected(cx);
        let query = self.search_query.read(cx).value().trim().to_owned();
        let index_total = manager.index.as_ref().map_or(0, |index| index.len());
        let bucket_total = manager.index.as_ref().map_or(0, |index| index.buckets());
        let installed: Rc<HashSet<String>> = Rc::new(
            manager
                .versions
                .iter()
                .map(|version| version.package.clone())
                .collect(),
        );
        let queued = manager.install_queue.clone();
        let queued_count = queued.len();
        let root = input_root(&self.root, cx);

        let hint = if building {
            "正在读取软件源清单…".to_owned()
        } else if index_total == 0 {
            "索引为空".to_owned()
        } else if count >= scoop::index::LIMIT {
            format!(
                "{count} 个匹配 · 最多显示 {} 条，可输入更具体的关键词",
                scoop::index::LIMIT
            )
        } else {
            format!("{count} 个匹配 · 索引 {index_total} 个软件包 · {bucket_total} 个源")
        };

        let empty = if !connected {
            "未检测到可用的 Scoop 安装，请先在总览里连接。".to_owned()
        } else if building {
            "正在读取软件源清单…".to_owned()
        } else if index_total == 0 {
            "没有可搜索的软件源清单，请先同步软件源。".to_owned()
        } else if query.is_empty() {
            "输入关键词开始搜索：名称、说明或软件源都可以命中。".to_owned()
        } else {
            "没有找到匹配的软件。".to_owned()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            // 捕获阶段拦截方向键与回车：搜索框保持焦点时也能上下选择、直接安装。
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.navigate(event, window, cx)
            }))
            .child(
                h_flex()
                    .px_5()
                    .py_3()
                    .gap_3()
                    .items_center()
                    .border_b_1()
                    .border_color(line)
                    .child(
                        // 搜索框吃掉这个条带上的剩余宽度，长占位文案才不用截断。
                        div().flex_1().min_w_0().child(
                            Input::new(&self.search_query)
                                .w_full()
                                .cleanable(true)
                                .prefix(
                                    Icon::new(IconName::Search).xsmall().text_color(muted),
                                ),
                        ),
                    )
                    .child(
                        div()
                            .max_w(px(260.))
                            .min_w_0()
                            .flex_shrink(1.)
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(hint),
                    )
                    .when(building, |row| row.child(Spinner::new().xsmall()))
                    .child(
                        standard_button(button("hub-search-reindex").ghost())
                            .icon(IconName::Redo)
                            .label("重建索引")
                            .disabled(building)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.ensure_index(true, window, cx);
                            })),
                    )
                    .child(
                        standard_button(button("hub-search-back").ghost())
                            .label("返回")
                            .on_click(cx.listener(|this, _, _, cx| this.close_search(cx))),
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
                                .child(div().w(px(28.)).flex_shrink_0())
                                .child(div().flex_1().min_w_0().child("软件包"))
                                .child(cell("可用版本", 96.))
                                .child(cell("来源", 72.))
                                .child(div().w(px(260.)).flex_shrink_0().child("说明"))
                                .child(
                                    h_flex()
                                        .w(px(88.))
                                        .flex_shrink_0()
                                        .justify_end()
                                        .child("操作"),
                                ),
                        )
                        .when(count == 0, |table| {
                            table.child(
                                v_flex()
                                    .p_5()
                                    .gap_3()
                                    .items_start()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(empty)
                                    .when(connected && index_total == 0 && !building, |block| {
                                        block.child(
                                            standard_button(button("hub-search-sync").outline())
                                                .icon(IconName::Redo)
                                                .label("同步软件源")
                                                .disabled(busy)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.invoke(
                                                        Operation::Sync,
                                                        String::new(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            )
                        })
                        .when(count > 0, |table| {
                            let state = self.state.clone();
                            let focus = self.focus.clone();
                            let rows = hits.clone();
                            let installed = installed.clone();
                            let queued = queued.clone();
                            table
                                .child(
                                    uniform_list(
                                        "hub-search-results",
                                        count,
                                        move |range, _, cx| {
                                            let cursor = state.read(cx).cursor.clone();
                                            range
                                                .filter_map(|row| {
                                                    let item = rows.get(row)?;
                                                    Some(HubView::search_row(
                                                        item,
                                                        row,
                                                        busy,
                                                        connected,
                                                        &installed,
                                                        &queued,
                                                        cursor.as_deref(),
                                                        &state,
                                                        &focus,
                                                        &root,
                                                        cx,
                                                    ))
                                                })
                                                .collect()
                                        },
                                    )
                                    .track_scroll(&self.search_scroll)
                                    .flex_1()
                                    .min_h_0()
                                    .w_full(),
                                )
                                .child(Scrollbar::vertical(&self.search_scroll))
                        }),
                ),
            )
            // 选中后浮现的批量操作栏：与库存列表同一套 contextual action bar 语言。
            .when(queued_count > 0, |page| {
                page.child(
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
                                .child(format!("已选 {queued_count} 项")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("安装后自动刷新库存"),
                        )
                        .child(div().flex_1())
                        .child(
                            standard_button(button("hub-search-install-selected").primary())
                                .icon(glyph(Glyph::Install))
                                .label("安装所选")
                                .disabled(busy || !connected)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let targets: Vec<String> =
                                        this.state.read(cx).install_queue.iter().cloned().collect();
                                    this.install(targets, window, cx);
                                })),
                        )
                        .child(
                            standard_button(button("hub-search-clear").ghost())
                                .label("清除选择")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |manager, cx| {
                                        manager.install_queue.clear();
                                        cx.notify();
                                    });
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn search_row(
        item: &scoop::index::Package,
        row: usize,
        busy: bool,
        connected: bool,
        installed: &HashSet<String>,
        queued: &HashSet<String>,
        cursor: Option<&str>,
        state: &Entity<Manager>,
        focus: &FocusHandle,
        root: &Path,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let (line, muted) = (theme.border, theme.muted_foreground);
        let target = item.target();
        let already = installed.contains(&item.name);
        let checked = queued.contains(&target);
        let active = cursor == Some(target.as_str());

        let checkbox = {
            let state = state.clone();
            let target = target.clone();
            Checkbox::new(("hub-search-check", row))
                .checked(checked)
                .disabled(already || busy)
                .on_click(move |checked, _, cx| {
                    state.update(cx, |manager, cx| {
                        if *checked {
                            manager.install_queue.insert(target.clone());
                        } else {
                            manager.install_queue.remove(&target);
                        }
                        manager.cursor = Some(target.clone());
                        cx.notify();
                    });
                    cx.stop_propagation();
                })
        };

        let action = if already {
            action_button(button(("hub-search-installed", row)).ghost())
                .label("已安装")
                .disabled(true)
        } else {
            let state = state.clone();
            let focus = focus.clone();
            let root = root.to_path_buf();
            let target = target.clone();
            action_button(button(("hub-search-install", row)).ghost())
                .label("安装")
                .disabled(busy || !connected)
                .on_click(move |_, window, cx| {
                    focus.focus(window, cx);
                    state.update(cx, |manager, cx| {
                        manager.install_queue.remove(&target);
                        manager.cursor = Some(target.clone());
                        cx.notify();
                    });
                    perform(
                        state.clone(),
                        root.clone(),
                        Some((Operation::Install, vec![target.clone()])),
                        window,
                        cx,
                    );
                })
        };

        let version = if item.version.is_empty() {
            "—".to_owned()
        } else {
            item.version.clone()
        };
        let summary = if item.summary.is_empty() {
            "—".to_owned()
        } else {
            item.summary.clone()
        };

        let row_state = state.clone();
        let row_focus = focus.clone();
        let row_target = target.clone();

        columns()
            .id(("hub-search-row", row))
            .h(px(ROW_HEIGHT))
            .border_b_1()
            .border_color(line)
            .cursor_pointer()
            .hover(|row| row.bg(theme.muted))
            .when(active, |row| row.bg(theme.accent))
            .child(
                div()
                    .w(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(checkbox),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .child(item.name.clone()),
                    )
                    .when(already, |name| {
                        name.child(Tag::secondary().small().child("已安装"))
                    }),
            )
            .child(cell(version, 96.).text_sm())
            .child(
                div()
                    .w(px(72.))
                    .flex_shrink_0()
                    .truncate()
                    .text_sm()
                    .text_color(muted)
                    .child(item.bucket.clone()),
            )
            .child(
                div()
                    .w(px(260.))
                    .flex_shrink_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(summary),
            )
            .child(div().w(px(88.)).flex_shrink_0().child(action))
            .on_click(move |_, window, cx| {
                row_focus.focus(window, cx);
                row_state.update(cx, |manager, cx| {
                    manager.cursor = Some(row_target.clone());
                    cx.notify();
                });
            })
            .into_any_element()
    }
}
