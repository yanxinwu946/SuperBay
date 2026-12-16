use gpui::{ClipboardItem, Modifiers, Role, div, prelude::*, px};
use gpui_component::{ActiveTheme as _, button::ButtonVariants, h_flex, v_flex};

use super::*;

impl Workspace {
    pub(super) fn select_row(
        &mut self,
        id: usize,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.selected;
        if modifiers.shift {
            let anchor = self.selection_anchor.or(previous).unwrap_or(id);
            let start = self.results.iter().position(|&item| item == anchor);
            let end = self.results.iter().position(|&item| item == id);
            if let (Some(start), Some(end)) = (start, end) {
                if !modifiers.control {
                    self.group_selection.clear();
                }
                self.group_selection.extend(
                    self.results[start.min(end)..=start.max(end)]
                        .iter()
                        .copied(),
                );
            }
        } else if modifiers.control {
            if self.group_selection.is_empty() {
                self.group_selection.extend(previous);
            }
            if !self.group_selection.remove(&id) {
                self.group_selection.insert(id);
            }
            self.selection_anchor = Some(id);
        } else {
            self.group_selection.clear();
            self.selection_anchor = Some(id);
        }
        self.selected = if self.group_selection.len() == 1 {
            self.group_selection.drain().next()
        } else if modifiers.control && !self.group_selection.contains(&id) {
            self.results
                .iter()
                .copied()
                .find(|item| self.group_selection.contains(item))
        } else {
            Some(id)
        };
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn select_all(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.list_focus.is_focused(window) && self.results.len() > 1 {
            self.group_selection = self.results.iter().copied().collect();
            self.selected = self.results.first().copied();
            self.selection_anchor = self.selected;
            cx.notify();
        }
    }

    pub(super) fn selected_ids(&self) -> Vec<usize> {
        if self.group_selection.is_empty() {
            return self.selected.into_iter().collect();
        }
        self.results
            .iter()
            .copied()
            .filter(|id| self.group_selection.contains(id))
            .collect()
    }

    pub(super) fn copy_paths(&self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let paths: Vec<_> = ids
            .iter()
            .map(|&id| self.catalog.entries[id].path.to_string_lossy())
            .collect();
        cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\r\n")));
        window.push_notification(format!("已复制 {} 项路径", ids.len()), cx);
    }

    pub(super) fn pin_selection(
        &mut self,
        pinned: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.selected_ids();
        let Some(settings) = &self.settings else {
            return;
        };
        if ids.is_empty() {
            return;
        }
        let pinned = pinned.unwrap_or_else(|| {
            ids.iter()
                .any(|&id| !self.catalog.entries[id].metadata.pinned)
        });
        let paths: Vec<_> = ids
            .iter()
            .map(|&id| self.catalog.entries[id].data_path().to_path_buf())
            .collect();
        match Store::shared(&settings.database()).and_then(|store| store.pin_many(&paths, pinned)) {
            Ok(()) => {
                for id in &ids {
                    self.catalog.entries[*id].metadata.pinned = pinned;
                }
                window.push_notification(
                    format!(
                        "{} {} 项",
                        if pinned {
                            "已固定"
                        } else {
                            "已取消固定"
                        },
                        ids.len()
                    ),
                    cx,
                );
                self.rebuild(false, cx);
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    pub(super) fn result_layout(
        &mut self,
        sort: ResultSort,
        dense: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        if let Err(error) = settings.set_result_layout(sort.key(), dense) {
            Self::notify_error(error, window, cx);
        } else {
            self.sort = sort;
            self.dense = dense;
            self.rebuild(false, cx);
        }
    }

    pub(super) fn terminal_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &self.settings else {
            return;
        };
        let terminal = settings.terminal();
        let default_shell =
            launch::TerminalShell::parse(settings.terminal_shell()).unwrap_or_default();
        // 选中条目时以它为单位开终端：目录、绑定的 Scoop 运行时、条目自己的 Shell
        // 偏好都取自这一条，和直接启动它是同一套环境。
        let result = match self.selected_entry() {
            Some(entry) => {
                let shell = launch::TerminalShell::parse(&entry.metadata.terminal_shell)
                    .unwrap_or(default_shell);
                launch::terminal_for(entry, terminal, shell)
            }
            None => match self.root.clone() {
                Some(root) => launch::terminal_here(&root, terminal, default_shell),
                None => return,
            },
        };
        if let Err(error) = result {
            Self::notify_error(error, window, cx);
        }
    }

    /// 只读元数据信息卡。SuperBay 是启动器，这里不读取文件内容。
    pub(super) fn preview_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.group_selection.is_empty() || window.has_active_dialog(cx) {
            return;
        }
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let name = entry.name.clone();
        let rows = info_rows(entry, &self.catalog);
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let view = view.clone();
            let dialog = super::dialogs::dialog_frame(dialog, window)
                .title(format!("{name} · 信息"))
                .w(px(680.))
                .child(
                    div()
                        .id("entry-info-card")
                        .role(Role::Dialog)
                        .aria_label(format!("{name} 信息卡"))
                        .max_h(px(440.))
                        .overflow_y_scroll()
                        .child(v_flex().gap_2().w_full().children(rows.iter().map(
                            |(label, value)| {
                                h_flex()
                                    .gap_3()
                                    .items_start()
                                    .child(
                                        div()
                                            .w(px(64.))
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(*label),
                                    )
                                    .child(div().flex_1().min_w_0().text_sm().child(value.clone()))
                            },
                        ))),
                );
            let run = view.clone();
            let location = view.clone();
            let copy = view.clone();
            let pin = view.clone();
            let note = view.clone();
            let metadata = view.clone();
            dialog.footer(h_flex().gap_2().justify_end().children(vec![
                    super::dialogs::footer_button("info-note", "备注")
                        .outline()
                        .on_click(move |_, window, cx| {
                            let _ = note.update(cx, |this, cx| {
                                window.close_dialog(cx);
                                this.edit_note(window, cx);
                            });
                        }),
                    super::dialogs::footer_button("info-metadata", "标签")
                        .outline()
                        .on_click(move |_, window, cx| {
                            let _ = metadata.update(cx, |this, cx| {
                                window.close_dialog(cx);
                                this.metadata_dialog(window, cx);
                            });
                        }),
                    super::dialogs::footer_button("info-pin", "固定")
                        .outline()
                        .on_click(move |_, window, cx| {
                            let _ = pin.update(cx, |this, cx| {
                                window.close_dialog(cx);
                                this.toggle_pin(window, cx);
                            });
                        }),
                    super::dialogs::footer_button("info-copy", "复制路径")
                        .outline()
                        .on_click(move |_, window, cx| {
                            let _ = copy.update(cx, |this, cx| {
                                this.copy_paths(window, cx);
                            });
                        }),
                    super::dialogs::footer_button("info-location", "打开位置")
                        .outline()
                        .on_click(move |_, window, cx| {
                            let _ = location.update(cx, |this, cx| {
                                window.close_dialog(cx);
                                this.location(window, cx);
                            });
                        }),
                    super::dialogs::footer_button("info-run", "启动")
                        .primary()
                        .on_click(move |_, window, cx| {
                            let _ = run.update(cx, |this, cx| {
                                window.close_dialog(cx);
                                this.run_selected(window, cx);
                            });
                        }),
                ]))
        });
    }
}

fn entry_type_label(entry: &catalog::Entry) -> &'static str {
    match entry.entry_type() {
        "tool" => "工具",
        "dir" => "目录",
        _ => "文件",
    }
}

/// 信息卡字段。只使用 `catalog::Entry` 已有元数据，不触碰文件系统。
fn info_rows(entry: &catalog::Entry, catalog: &catalog::Catalog) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        ("路径", entry.path.to_string_lossy().into_owned()),
        (
            "工作区",
            if entry.workspace.is_empty() {
                "未命名".into()
            } else {
                entry.workspace.clone()
            },
        ),
        (
            "分类",
            catalog
                .categories
                .get(entry.category)
                .map(|category| category.name.clone())
                .unwrap_or_else(|| "未分类".into()),
        ),
        (
            "类型",
            format!(
                "{} · {}",
                entry_type_label(entry),
                if entry.kinds.is_empty() {
                    "文件".into()
                } else {
                    entry
                        .kinds
                        .iter()
                        .map(|kind| kind.label())
                        .collect::<Vec<_>>()
                        .join(" / ")
                }
            ),
        ),
    ];
    if let Some(extension) = entry.path.extension().and_then(|value| value.to_str()) {
        rows.push(("扩展名", extension.to_ascii_lowercase()));
    }
    if let Some(size) = entry.file_size {
        rows.push(("大小", crate::resources::size_label(size)));
    }
    if let Some(modified) = entry.modified {
        rows.push((
            "修改时间",
            crate::clock::LocalTime::from_system(modified)
                .map(|time| time.minute())
                .unwrap_or_else(|| "未知".into()),
        ));
    }
    if !entry.metadata.tags.trim().is_empty() {
        rows.push((
            "标签",
            entry.metadata.tags.replace(',', " · ").trim().to_owned(),
        ));
    }
    if !entry.metadata.aliases.is_empty() {
        rows.push(("别名", entry.metadata.aliases.join(" · ")));
    }
    if !entry
        .metadata
        .command
        .as_deref()
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        rows.push((
            "启动方式",
            entry.metadata.command.clone().unwrap_or_default(),
        ));
    }
    if entry.metadata.runs > 0 {
        rows.push((
            "最近启动",
            format!("{} 次 · {}", entry.metadata.runs, entry.metadata.last_run),
        ));
    }
    rows.push((
        "固定",
        if entry.metadata.pinned {
            "已固定".into()
        } else {
            "未固定".into()
        },
    ));
    if !entry.excerpt.trim().is_empty() {
        rows.push(("备注", note_excerpt(&entry.excerpt, 160)));
    }
    rows
}

fn note_excerpt(text: &str, limit: usize) -> String {
    let mut excerpt: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if excerpt.chars().count() > limit {
        excerpt = excerpt.chars().take(limit).collect::<String>() + "…";
    }
    excerpt
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Kind;
    use std::path::PathBuf;

    fn entry(name: &str) -> catalog::Entry {
        catalog::Entry::restore(
            PathBuf::from(format!("D:/tools/{name}.exe")),
            name.to_string(),
            0,
            "Test".to_string(),
            false,
            Some(1024),
            None,
            vec![Kind::Exe],
            None,
            String::new(),
            String::new(),
            "tool",
        )
    }

    #[test]
    fn info_rows_show_path_and_size_without_reading_files() {
        let rows = info_rows(&entry("alpha"), &catalog::Catalog::default());
        assert!(
            rows.iter()
                .any(|(label, value)| *label == "路径" && value.ends_with("alpha.exe"))
        );
        assert!(
            rows.iter()
                .any(|(label, value)| *label == "大小" && !value.is_empty())
        );
    }

    #[test]
    fn info_rows_omit_empty_tags_and_aliases() {
        let rows = info_rows(&entry("alpha"), &catalog::Catalog::default());
        assert!(!rows.iter().any(|(label, _)| *label == "标签"));
        assert!(!rows.iter().any(|(label, _)| *label == "别名"));
    }

    #[test]
    fn info_rows_show_pin_state() {
        let mut entry = entry("alpha");
        entry.metadata.pinned = true;
        let rows = info_rows(&entry, &catalog::Catalog::default());
        assert!(
            rows.iter()
                .any(|(label, value)| *label == "固定" && value == "已固定")
        );
    }

    #[test]
    fn note_excerpt_collapses_whitespace_and_truncates() {
        assert_eq!(note_excerpt("a  b\nc", 160), "a b c");
        assert_eq!(note_excerpt("abcdef", 3), "abc…");
    }
}
