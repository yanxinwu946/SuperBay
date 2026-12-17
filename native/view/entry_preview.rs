//! The launch section of the detail panel.
//!
//! Every way a tool can start lives in this one card: the entry SuperBay picks
//! by itself, the saved launch methods, and a single place for the advanced
//! options that used to be six separate buttons.

use std::path::{Path, PathBuf};

use gpui::{ClipboardItem, SharedString, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, IconName, Sizable, StyledExt, button::ButtonVariants, h_flex, popover::Popover,
    tooltip::Tooltip, v_flex,
};

use super::*;
use crate::view::icons::{Glyph, glyph};

#[derive(Default)]
pub(super) struct LaunchPreview {
    path: Option<PathBuf>,
    info: Option<launch::EntryPreview>,
    _task: Option<Task<()>>,
}

impl LaunchPreview {
    pub fn needs_refresh(&self, path: Option<&Path>) -> bool {
        path.is_some() && self.path.as_deref() != path
    }

    /// The entry SuperBay would pick for this path, when it has been inspected.
    pub(super) fn automatic(&self, path: &Path) -> Option<&PathBuf> {
        if self.path.as_deref() != Some(path) {
            return None;
        }
        self.info.as_ref()?.automatic.as_ref()
    }
}

impl Workspace {
    pub(super) fn update_launch_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .selected_entry()
            .filter(|_| self.details && self.group_selection.is_empty())
        else {
            return;
        };
        if self.launch_preview.path.as_ref() == Some(&entry.path) {
            return;
        }
        let path = entry.path.clone();
        let directory = entry.directory;
        let target = path.clone();
        let read = cx
            .background_executor()
            .spawn(async move { launch::inspect_entry(&target, directory) });
        let check = path.clone();
        let worker = cx.spawn_in(window, async move |view, cx| {
            let result = read.await;
            let _ = cx.update(|_, cx| {
                view.update(cx, |this, cx| {
                    if this.launch_preview.path.as_ref() == Some(&check) {
                        this.launch_preview.info = Some(result);
                        cx.notify();
                    }
                })
            });
        });
        self.launch_preview = LaunchPreview {
            path: Some(path),
            _task: Some(worker),
            ..Default::default()
        };
    }

    pub(super) fn launch_panel(
        &self,
        entry: &catalog::Entry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tone = design::Tone::from_theme(cx.theme());
        let mono = cx.theme().mono_font_family.clone();
        let muted = tone.muted;
        let view = cx.weak_entity();
        let path = entry.path.clone();
        let base = if entry.directory {
            entry.path.as_path()
        } else {
            entry.path.parent().unwrap_or(&entry.path)
        };
        let info = self
            .launch_preview
            .info
            .as_ref()
            .filter(|_| self.launch_preview.path.as_ref() == Some(&entry.path));
        let choices = info.map(|info| info.choices.clone()).unwrap_or_default();
        let chosen = entry.metadata.chosen_entry.clone();
        let automatic = info.and_then(|info| info.automatic.clone());
        let plans = entry.metadata.plans.clone();
        let custom = entry
            .metadata
            .command
            .clone()
            .filter(|command| !command.trim().is_empty());
        let default_plan = plans.first().filter(|plan| {
            plan["command"]
                .as_str()
                .is_some_and(|value| !value.trim().is_empty())
        });
        let default_plan_active = custom.is_none() && chosen.is_none() && default_plan.is_some();

        let (source, shown, full, mode) = if let Some(target) = &chosen {
            (
                "已选入口",
                display_target(base, target).to_string_lossy().into_owned(),
                target.to_string_lossy().into_owned(),
                launch::entry_mode(target),
            )
        } else if let Some(command) = &custom {
            let mode = if entry.metadata.shell == "powershell" {
                "PowerShell"
            } else {
                "命令提示符"
            };
            ("固定命令", command.clone(), command.clone(), mode)
        } else if let Some(plan) = default_plan {
            let name = plan["name"].as_str().unwrap_or("启动方式").to_owned();
            let command = plan["command"].as_str().unwrap_or_default().to_owned();
            let mode = if plan["shell_type"].as_str() == Some("powershell") {
                "PowerShell"
            } else {
                "命令提示符"
            };
            ("首选启动方式", name, command, mode)
        } else if let Some(target) = &automatic {
            (
                "自动识别",
                display_target(base, target).to_string_lossy().into_owned(),
                target.to_string_lossy().into_owned(),
                launch::entry_mode(target),
            )
        } else {
            (
                "自动识别",
                "打开文件夹".to_owned(),
                entry.path.to_string_lossy().into_owned(),
                "",
            )
        };

        let can_switch = choices.len() > 1 && custom.is_none();
        let backend = entry.kinds.contains(&Kind::Python) || entry.metadata.command.is_some();
        let preview = !entry.directory
            && entry.resource.is_none()
            && crate::resources::plain_text(&entry.path);
        let choices_base = base.to_owned();
        let switch_view = view.clone();
        let switch_path = path.clone();

        v_flex()
            .gap_2()
            .p_3()
            .rounded(px(design::RADIUS_LG))
            .border_1()
            .border_color(tone.line)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .child(div().text_sm().font_semibold().child("启动方式"))
                    .child(div().text_xs().text_color(muted).child(mode.to_owned())),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .p_2()
                    .rounded(px(10.))
                    .bg(tone.inset)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child(source.to_owned()))
                            .when(can_switch, |row| {
                                let choices = choices.clone();
                                let base = choices_base.clone();
                                let view = switch_view.clone();
                                let path = switch_path.clone();
                                row.child(
                                    Popover::new("entry-picker")
                                        .trigger(
                                            button("entry-choice")
                                                .ghost()
                                                .small()
                                                .icon(IconName::ChevronsUpDown)
                                                .label("切换"),
                                        )
                                        .content(move |_, _, cx| {
                                            let popover = cx.entity().downgrade();
                                            let view = view.clone();
                                            let path = path.clone();
                                            let base = base.clone();
                                            let popover_click = popover.clone();
                                            v_flex()
                                                .id("entry-choices")
                                                .w(px(260.))
                                                .max_h(px(300.))
                                                .overflow_y_scroll()
                                                .gap_1()
                                                .children(
                                                    std::iter::once(None)
                                                        .chain(choices.iter().cloned().map(Some))
                                                        .enumerate()
                                                        .map(|(index, target)| {
                                                            let label = target
                                                                .as_deref()
                                                                .map(|target| {
                                                                    display_target(&base, target)
                                                                        .to_string_lossy()
                                                                        .into_owned()
                                                                })
                                                                .unwrap_or_else(|| {
                                                                    "使用默认入口".into()
                                                                });
                                                            let view = view.clone();
                                                            let source = path.clone();
                                                            let popover = popover_click.clone();
                                                            button(("candidate-preview", index))
                                                                .ghost()
                                                                .small()
                                                                .justify_start()
                                                                .label(shorten(&label, 28))
                                                                .tooltip(label)
                                                                .on_click(move |_, window, cx| {
                                                                    let _ = popover.update(
                                                                        cx,
                                                                        |popover, cx| {
                                                                            popover
                                                                                .dismiss(window, cx)
                                                                        },
                                                                    );
                                                                    let _ = view.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.choose_entry(
                                                                                &source,
                                                                                target.clone(),
                                                                                window,
                                                                                cx,
                                                                            )
                                                                        },
                                                                    );
                                                                })
                                                        }),
                                                )
                                        }),
                                )
                            }),
                    )
                    .child(copyable_text("preview-target", &shown, &full, cx)),
            )
            .children(plans.iter().enumerate().map(|(index, plan)| {
                let name = plan["name"].as_str().unwrap_or("启动方式").to_owned();
                let command = plan["command"].as_str().unwrap_or_default().to_owned();
                let admin = plan["admin"].as_bool().unwrap_or(false);
                let mono = mono.clone();
                let (edit_view, edit_path) = (view.clone(), path.clone());
                let (run_view, run_path) = (view.clone(), path.clone());
                v_flex()
                    .id(("plan-row", index))
                    .gap_0p5()
                    .p_2()
                    .rounded(px(10.))
                    .hover(move |row| row.bg(tone.inset))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id(("plan-open", index))
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .hover(move |name| name.text_color(tone.accent))
                                    .tooltip(|window, cx| {
                                        Tooltip::new("编辑这个启动方式").build(window, cx)
                                    })
                                    .child(div().truncate().text_sm().child(name))
                                    .on_click(move |_, window, cx| {
                                        let _ = edit_view.update(cx, |this, cx| {
                                            this.edit_plan(
                                                edit_path.clone(),
                                                Some(index),
                                                window,
                                                cx,
                                            )
                                        });
                                    }),
                            )
                            .when(index == 0 && default_plan_active, |line| {
                                line.child(tag("默认", tone))
                            })
                            .when(admin, |line| line.child(tag("管理员", tone)))
                            .child(
                                button(("plan-run", index))
                                    .ghost()
                                    .small()
                                    .w(px(28.))
                                    .icon(IconName::ChevronRight)
                                    .tooltip("运行")
                                    .on_click(move |_, window, cx| {
                                        let _ = run_view.update(cx, |this, cx| {
                                            this.run_plan(run_path.clone(), index, window, cx)
                                        });
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .font_family(mono)
                            .child(shorten(&command, 38)),
                    )
            }))
            .when(plans.is_empty(), |card| {
                card.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("把常用参数存成启动方式，下次一点就跑。"),
                )
            })
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        button("plan-new")
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .label("新建")
                            .tooltip("把常用参数存成一个启动方式")
                            .on_click({
                                let (view, path) = (view.clone(), path.clone());
                                move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.edit_plan(path.clone(), None, window, cx)
                                    });
                                }
                            }),
                    )
                    .child(
                        button("launch-args")
                            .ghost()
                            .small()
                            .label("临时参数")
                            .tooltip("只这一次，带参数启动")
                            .on_click({
                                let view = view.clone();
                                move |_, window, cx| {
                                    let _ =
                                        view.update(cx, |this, cx| this.args_dialog(window, cx));
                                }
                            }),
                    )
                    .child(advanced_menu(view, backend, preview)),
            )
    }

    fn choose_entry(
        &mut self,
        path: &Path,
        target: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index_for_path(path) else {
            return;
        };
        let entry = &mut self.catalog.entries[index];
        entry.metadata.chosen_entry = target.clone();
        let tool = entry.data_path().to_path_buf();
        if let Some(settings) = &self.settings {
            let database = settings.database();
            if let Err(error) = crate::storage::Store::shared(&database)
                .and_then(|db| db.set_chosen_entry(&tool, target.as_deref()))
            {
                Self::notify_error(error, window, cx);
            }
        }
        cx.notify();
    }
}

fn advanced_menu(
    view: gpui::WeakEntity<Workspace>,
    backend: bool,
    preview: bool,
) -> impl IntoElement {
    Popover::new("launch-advanced")
        .trigger(
            button("launch-more")
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .label("高级"),
        )
        .content(move |_, _, cx| {
            let popover = cx.entity().downgrade();
            let mut items = v_flex().id("advanced-items").w(px(200.)).gap_1();

            let (p, v) = (popover.clone(), view.clone());
            items = items.child(menu_item(
                "more-runtime",
                glyph(Glyph::Terminal),
                "运行环境与版本",
                move |window, cx| {
                    let _ = p.update(cx, |popover, cx| popover.dismiss(window, cx));
                    let _ = v.update(cx, |this, cx| this.runtime_dialog(window, cx));
                },
            ));

            let (p, v) = (popover.clone(), view.clone());
            items = items.child(menu_item(
                "more-command",
                IconName::Settings2,
                "命令与标签",
                move |window, cx| {
                    let _ = p.update(cx, |popover, cx| popover.dismiss(window, cx));
                    let _ = v.update(cx, |this, cx| this.metadata_dialog(window, cx));
                },
            ));

            if backend {
                let (p, v) = (popover.clone(), view.clone());
                items = items.child(menu_item(
                    "more-backend",
                    IconName::SquareTerminal,
                    "后台运行",
                    move |window, cx| {
                        let _ = p.update(cx, |popover, cx| popover.dismiss(window, cx));
                        let _ = v.update(cx, |this, cx| this.backend_dialog(window, cx));
                    },
                ));
            }

            if preview {
                let (p, v) = (popover.clone(), view.clone());
                items = items.child(menu_item(
                    "more-preview",
                    IconName::Eye,
                    "文本预览",
                    move |window, cx| {
                        let _ = p.update(cx, |popover, cx| popover.dismiss(window, cx));
                        let _ = v.update(cx, |this, cx| this.preview_selection(window, cx));
                    },
                ));
            }

            items
        })
}

fn menu_item(
    id: &'static str,
    icon: impl Into<gpui_component::Icon>,
    label: &'static str,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    button(id)
        .ghost()
        .small()
        .justify_start()
        .icon(icon)
        .label(label)
        .on_click(move |_, window, cx| action(window, cx))
}

fn display_target<'a>(base: &Path, target: &'a Path) -> &'a Path {
    target
        .strip_prefix(base)
        .ok()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(target)
}

fn tag(label: &'static str, tone: design::Tone) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .rounded_full()
        .px_1p5()
        .py_0p5()
        .text_size(px(10.))
        .bg(tone.selection)
        .text_color(tone.accent)
        .child(label)
}

fn copyable_text(id: &'static str, label: &str, full: &str, cx: &App) -> impl IntoElement {
    let short = shorten(label, 29);
    let text = SharedString::from(full.to_owned());
    let theme = cx.theme();
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .child(short),
                )
                .tooltip({
                    let text = text.clone();
                    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
                })
                .on_click({
                    let text = text.clone();
                    move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                        window.push_notification("已复制", cx);
                    }
                }),
        )
        .child(
            button(gpui::SharedString::from(format!("{id}-copy")))
                .ghost()
                .w(px(BUTTON_HEIGHT))
                .flex_shrink_0()
                .icon(IconName::Copy)
                .tooltip("复制完整内容")
                .on_click(move |_, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    window.push_notification("已复制", cx);
                }),
        )
}

pub(super) fn shorten(text: &str, budget: usize) -> String {
    let chars: Vec<_> = text.chars().collect();
    if chars.len() <= budget {
        return text.to_owned();
    }
    let leading = (if text.starts_with(r"\\") { 8 } else { 5 }).min(budget.saturating_sub(1));
    if budget == 0 {
        return String::new();
    }
    chars[..leading]
        .iter()
        .chain(std::iter::once(&'…'))
        .chain(&chars[chars.len() - (budget - leading - 1)..])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Path, display_target, shorten};

    #[test]
    fn entry_paths_are_relative_only_inside_the_launch_directory() {
        let base = Path::new(r"D:\Tools\ARTEX");
        assert_eq!(
            display_target(base, Path::new(r"D:\Tools\ARTEX\bin\start.bat")),
            Path::new(r"bin\start.bat")
        );
        let external = Path::new(r"D:\Tools\ARTEX-other\start.bat");
        assert_eq!(display_target(base, external), external);
    }

    #[test]
    fn shortened_paths_keep_the_drive_and_filename() {
        let path = r"D:\工作\很长的目录名称\更深层的目录\launch.py";
        let short = shorten(path, 19);
        assert!(short.starts_with(r"D:\"));
        assert!(short.ends_with("launch.py"));
        assert_eq!(short.chars().count(), 19);
        assert_eq!(shorten("short", 19), "short");
    }
}
