//! Launch methods: one card in the detail panel, one dialog to edit them.
//!
//! A method is a name plus a command. The command is prefilled from the entry,
//! variables are inserted with buttons instead of typed by hand, and the name
//! is generated when left empty, so creating one takes a few keystrokes.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Context as _, Result, bail};
use gpui::{PathPromptOptions, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, IconName, Sizable, button::ButtonVariants, checkbox::Checkbox, h_flex, v_flex,
};
use serde_json::{Value, json};

use super::{
    dialogs::{ConfirmDialog, dialog_frame, field},
    *,
};
use crate::storage::LaunchField;

type SaveFn = Rc<dyn Fn(&mut Window, &mut App) -> bool>;
type ActionFn = Rc<dyn Fn(&mut Window, &mut App)>;

impl Workspace {
    pub(super) fn runtime_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let path = entry.path.clone();
        let runtime = &entry.metadata.runtime;
        let configured_root = self.settings.as_ref().and_then(Settings::scoop_root);
        let root = runtime["root"]
            .as_str()
            .or(configured_root)
            .map(str::to_owned)
            .or_else(|| std::env::var("SCOOP").ok())
            .unwrap_or_default();
        let root = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(root)
                .placeholder(r#"D:\Scoop"#)
        });
        let fields: Vec<_> = launch::FAMILIES
            .into_iter()
            .map(|family| {
                let current = &runtime["versions"][family];
                let value = match (current["package"].as_str(), current["version"].as_str()) {
                    (Some(package), Some(version)) => format!("{package}/{version}"),
                    _ => String::new(),
                };
                (
                    family,
                    cx.new(|cx| {
                        InputState::new(window, cx)
                            .default_value(value)
                            .placeholder("包名/版本，留空使用系统环境")
                    }),
                )
            })
            .collect();
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, _| {
            let (root, fields, path, view) =
                (root.clone(), fields.clone(), path.clone(), view.clone());
            dialog_frame(dialog, window)
                .title("绑定 Scoop 运行环境")
                .child(
                    v_flex()
                        .gap_3()
                        .child(field("Scoop 根目录", &root))
                        .children(fields.iter().map(|(family, input)| field(*family, input))),
                )
                .confirm_with("保存", move |_, window, cx| {
                    let result = (|| {
                        let mut versions = serde_json::Map::new();
                        for (family, field) in &fields {
                            let value = field.read(cx).value();
                            if value.trim().is_empty() {
                                continue;
                            }
                            let (package, version) = value
                                .trim()
                                .split_once('/')
                                .with_context(|| format!("{family} 使用 包名/版本 格式"))?;
                            versions.insert(
                                (*family).into(),
                                json!({"package": package.trim(), "version": version.trim()}),
                            );
                        }
                        let profile = if versions.is_empty() {
                            json!({})
                        } else {
                            json!({"root": root.read(cx).value().trim(), "versions": versions})
                        };
                        launch::validate_runtime(&profile)?;
                        view.update(cx, |this, cx| {
                            this.save_launch_field(&path, LaunchField::Runtime, profile, cx)
                        })?
                    })();
                    dialog_result(result, window, cx)
                })
        });
    }

    fn save_launch_field(
        &mut self,
        path: &Path,
        field: LaunchField,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let index = self
            .index_for_path(path)
            .context("当前工作区已没有这个条目")?;
        let settings = self.settings.as_ref().context("无法读取应用设置")?;
        let entry = &mut self.catalog.entries[index];
        Store::shared(&settings.database())?.save_launch_field(
            entry.data_path(),
            field,
            serde_json::to_string(&value)?,
        )?;
        match field {
            LaunchField::Plans => entry.metadata.plans = serde_json::from_value(value)?,
            LaunchField::Runtime => entry.metadata.runtime = value,
        }
        entry
            .metadata
            .stored_path
            .get_or_insert_with(|| entry.path.clone());
        if matches!(field, LaunchField::Plans) {
            self.catalog.index_launchable_categories();
            self.rebuild(false, cx);
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn edit_plan(
        &mut self,
        path: PathBuf,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.index_for_path(&path) else {
            return;
        };
        let entry = &self.catalog.entries[id];
        let plan = index
            .and_then(|index| entry.metadata.plans.get(index))
            .cloned()
            .unwrap_or_default();
        let prefill = plan["command"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.launch_preview
                    .automatic(&path)
                    .map(|target| format!("\"{}\"", target.display()))
                    .unwrap_or_else(|| default_command(entry))
            });
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(format!("留空自动命名：{}", auto_name(&prefill)))
                .default_value(plan["name"].as_str().unwrap_or_default().to_owned())
        });
        let command = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(prefill)
                .placeholder(r#"命令或参数，例如 "D:\Tools\x.exe" --profile {参数}"#)
        });
        let flags = cx.new(|_| {
            (
                plan["shell_type"]
                    .as_str()
                    .unwrap_or(entry.metadata.shell.as_str())
                    == "powershell",
                plan["admin"].as_bool().unwrap_or(entry.metadata.admin),
            )
        });
        // Repaint the dialog while the command changes so the input cards stay live.
        let watch = cx.subscribe_in(&command, window, |_, _, event, window, _| {
            if matches!(event, gpui_component::input::InputEvent::Change) {
                window.refresh();
            }
        });
        self.plan_input_watch = Some(watch);
        let view = cx.weak_entity();
        let snapshot = plan.clone();
        let title = if index.is_some() {
            "编辑启动方式"
        } else {
            "新建启动方式"
        };
        window.open_dialog(cx, move |dialog, window, cx| {
            let (power, admin) = *flags.read(cx);
            let (power_switch, admin_switch) = (flags.clone(), flags.clone());
            let (view, path, name, command, plan) = (
                view.clone(),
                path.clone(),
                name.clone(),
                command.clone(),
                snapshot.clone(),
            );
            let save: SaveFn = {
                let (view, path, name, command, plan) = (
                    view.clone(),
                    path.clone(),
                    name.clone(),
                    command.clone(),
                    plan.clone(),
                );
                let flags = flags.clone();
                Rc::new(move |window, cx| {
                    let name_value = name.read(cx).value().trim().to_owned();
                    let command_value = command.read(cx).value().trim().to_owned();
                    let (power, admin) = *flags.read(cx);
                    let result = (|| -> Result<()> {
                        if command_value.is_empty() {
                            bail!("请填写要执行的命令");
                        }
                        view.update(cx, |this, cx| {
                            let id = this.index_for_path(&path).context("当前条目已离开工作区")?;
                            let mut plans = this.catalog.entries[id].metadata.plans.clone();
                            let stored_name = if name_value.is_empty() {
                                match plan["name"].as_str().filter(|name| !name.trim().is_empty()) {
                                    Some(existing) => existing.to_owned(),
                                    None => unique_name(&plans, auto_name(&command_value), index),
                                }
                            } else {
                                name_value.clone()
                            };
                            if plans.iter().enumerate().any(|(position, plan)| {
                                Some(position) != index
                                    && plan["name"].as_str() == Some(stored_name.as_str())
                            }) {
                                bail!("已有同名启动方式");
                            }
                            let mut next = plan.as_object().cloned().unwrap_or_default();
                            next.insert("name".into(), json!(stored_name));
                            next.insert("command".into(), json!(command_value));
                            next.insert("admin".into(), json!(admin));
                            next.insert(
                                "shell_type".into(),
                                json!(if power { "powershell" } else { "cmd" }),
                            );
                            let next = Value::Object(next);
                            if let Some(index) = index {
                                let current = plans
                                    .get_mut(index)
                                    .filter(|current| **current == plan)
                                    .context("这个启动方式刚刚被改动过，请重新打开")?;
                                *current = next;
                            } else {
                                plans.push(next);
                            }
                            this.save_launch_field(&path, LaunchField::Plans, json!(plans), cx)
                        })
                        .context("当前条目已离开工作区")??;
                        Ok(())
                    })();
                    dialog_result(result, window, cx)
                })
            };
            let remove: Option<ActionFn> = index.map(|index| {
                let (view, path, plan) = (view.clone(), path.clone(), plan.clone());
                Rc::new(move |window: &mut Window, cx: &mut App| {
                    window.close_dialog(cx);
                    let name = plan["name"].as_str().unwrap_or("启动方式").to_owned();
                    let _ = view.update(cx, |this, cx| {
                        this.delete_plan(path.clone(), index, name, window, cx)
                    });
                }) as ActionFn
            });

            dialog_frame(dialog, window)
                .title(title)
                .w(px(540.))
                .child(
                    v_flex()
                        .gap_3()
                        .child(field("名称", &name))
                        .child(field("命令", &command))
                        .child(plan_inputs(&command, cx))
                        .child(
                            h_flex()
                                .gap_4()
                                .child(
                                    Checkbox::new("plan-powershell")
                                        .label("在 PowerShell 中执行")
                                        .checked(power)
                                        .on_click(move |checked, window, cx| {
                                            power_switch.update(cx, |flags, _| flags.0 = *checked);
                                            window.refresh();
                                        }),
                                )
                                .child(
                                    Checkbox::new("plan-admin")
                                        .label("以管理员身份运行")
                                        .checked(admin)
                                        .on_click(move |checked, window, cx| {
                                            admin_switch.update(cx, |flags, _| flags.1 = *checked);
                                            window.refresh();
                                        }),
                                ),
                        ),
                )
                .on_ok({
                    let save = save.clone();
                    move |_, window, cx| save(window, cx)
                })
                .footer(h_flex().gap_2p5().justify_end().children({
                    let mut buttons = Vec::new();
                    if let Some(remove) = remove.clone() {
                        buttons.push(
                            button("plan-delete")
                                .outline()
                                .w(px(96.))
                                .icon(IconName::Delete)
                                .label("删除")
                                .on_click(move |_, window, cx| remove(window, cx)),
                        );
                    }
                    buttons.push(
                        button("plan-cancel")
                            .outline()
                            .w(px(96.))
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    );
                    let save = save.clone();
                    buttons.push(
                        button("plan-save")
                            .primary()
                            .w(px(96.))
                            .label("保存")
                            .on_click(move |_, window, cx| {
                                if save(window, cx) {
                                    window.close_dialog(cx);
                                }
                            }),
                    );
                    buttons
                }))
        });
    }

    fn delete_plan(
        &mut self,
        path: PathBuf,
        index: usize,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, _| {
            let (view, path, name) = (view.clone(), path.clone(), name.clone());
            dialog_frame(dialog, window)
                .title("删除启动方式")
                .w(px(430.))
                .child(div().text_sm().child(format!(
                    "删除「{name}」？工具文件、笔记和其他启动方式都不会受影响。"
                )))
                .confirm_with("删除", move |_, window, cx| {
                    let result = view
                        .update(cx, |this, cx| {
                            let id = this.index_for_path(&path).context("当前条目已离开工作区")?;
                            let mut plans = this.catalog.entries[id].metadata.plans.clone();
                            if index >= plans.len() {
                                bail!("这个启动方式已经不存在");
                            }
                            plans.remove(index);
                            this.save_launch_field(&path, LaunchField::Plans, json!(plans), cx)
                        })
                        .context("当前条目已离开工作区")
                        .and_then(|result| result);
                    dialog_result(result, window, cx)
                })
        });
    }

    pub(super) fn run_plan(
        &mut self,
        path: PathBuf,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.index_for_path(&path) else {
            return;
        };
        let Some(plan) = self.catalog.entries[entry]
            .metadata
            .plans
            .get(index)
            .cloned()
        else {
            return;
        };
        let Some(command) = plan["command"].as_str() else {
            return;
        };
        let mut names = HashSet::new();
        let inputs: Vec<_> = template_fields(command)
            .filter(|(name, _, _)| names.insert(*name))
            .map(|(name, kind, _)| PlanField {
                name: name.to_owned(),
                kind,
                input: cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(plan["values"][name].as_str().unwrap_or_default().to_owned())
                }),
            })
            .collect();
        if inputs.is_empty() {
            self.dispatch(entry, plan_request(command, &plan), None, window, cx);
            return;
        }
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, _| {
            let (view, path, plan, inputs) =
                (view.clone(), path.clone(), plan.clone(), inputs.clone());
            dialog_frame(dialog, window)
                .title(plan["name"].as_str().unwrap_or("启动参数").to_owned())
                .child(
                    v_flex().gap_3().children(
                        inputs
                            .iter()
                            .enumerate()
                            .map(|(index, input)| input.render(index)),
                    ),
                )
                .confirm_with("启动", move |_, window, cx| {
                    let result = (|| {
                        let values = inputs
                            .iter()
                            .map(|input| input.value(cx))
                            .collect::<Result<HashMap<_, _>>>()?;
                        let template = plan["command"].as_str().unwrap_or_default();
                        let command = render_template(template, &values);
                        view.update(cx, |this, cx| {
                            let id = this.index_for_path(&path).context("条目已离开工作区")?;
                            let mut plans = this.catalog.entries[id].metadata.plans.clone();
                            let stored = plans
                                .get_mut(index)
                                .filter(|stored| **stored == plan)
                                .context("启动方式已变更，请重新打开")?;
                            stored["values"] = serde_json::to_value(values)?;
                            this.save_launch_field(&path, LaunchField::Plans, json!(plans), cx)?;
                            this.dispatch(id, plan_request(&command, &plan), None, window, cx);
                            Ok(())
                        })?
                    })();
                    dialog_result(result, window, cx)
                })
        });
    }
}

/// The visual editor for runtime inputs: one card per `{name}` in the command.
///
/// Cards are rebuilt every time the dialog renders, so adding, retyping or
/// deleting one keeps the command text and the cards in step.
fn plan_inputs(command: &Entity<InputState>, cx: &App) -> impl IntoElement {
    let value = command.read(cx).value().to_string();
    let mut seen = HashSet::new();
    let rows: Vec<(String, &'static str)> = template_fields(&value)
        .filter(|(name, _, _)| seen.insert(*name))
        .map(|(name, kind, _)| (name.to_owned(), kind))
        .collect();
    let empty = rows.is_empty();

    v_flex()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("运行时会问"),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(add_input_button("文本", "参数", "text", command))
                        .child(add_input_button("文件", "文件", "file", command))
                        .child(add_input_button("目录", "目录", "dir", command)),
                ),
        )
        .children(
            rows.iter()
                .map(|(name, kind)| input_row(name.clone(), kind, command, cx).into_any_element()),
        )
        .when(empty, |section| {
            section.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("没有要填的东西，双击启动方式就直接运行。"),
            )
        })
}

fn add_input_button(
    label: &'static str,
    base: &'static str,
    kind: &'static str,
    command: &Entity<InputState>,
) -> impl IntoElement {
    let command = command.clone();
    button(gpui::SharedString::from(format!("add-input-{kind}")))
        .ghost()
        .small()
        .label(format!("+ {label}"))
        .on_click(move |_, window, cx| {
            command.update(cx, |state, cx| {
                let value = state.value().to_string();
                let taken: Vec<String> = template_fields(&value)
                    .map(|(name, _, _)| name.to_owned())
                    .collect();
                let name = next_field_name(&taken, base);
                let mut next = value;
                if next.chars().last().is_some_and(|ch| !ch.is_whitespace()) {
                    next.push(' ');
                }
                next.push_str(&token_for(&name, kind));
                state.set_value(next, window, cx);
            });
            window.refresh();
        })
}

fn input_row(
    name: String,
    kind: &'static str,
    command: &Entity<InputState>,
    cx: &App,
) -> impl IntoElement {
    let chip = |label: &'static str, target: &'static str| {
        let command = command.clone();
        let field = name.clone();
        let active = kind == target;
        button(gpui::SharedString::from(format!("kind-{field}-{target}")))
            .ghost()
            .small()
            .label(label)
            .when(active, |chip| {
                chip.bg(cx.theme().primary)
                    .text_color(cx.theme().primary_foreground)
            })
            .when(!active, |chip| chip.text_color(cx.theme().muted_foreground))
            .on_click(move |_, window, cx| {
                let token = token_for(&field, target);
                command.update(cx, |state, cx| {
                    let next = edit_tokens(state.value().as_ref(), &field, Some(&token));
                    state.set_value(next, window, cx);
                });
                window.refresh();
            })
    };
    let remove = {
        let command = command.clone();
        let field = name.clone();
        button(gpui::SharedString::from(format!("remove-{field}")))
            .ghost()
            .small()
            .icon(IconName::Close)
            .on_click(move |_, window, cx| {
                command.update(cx, |state, cx| {
                    let next = edit_tokens(state.value().as_ref(), &field, None);
                    state.set_value(collapse_spaces(&next), window, cx);
                });
                window.refresh();
            })
    };

    h_flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .child(
            gpui_component::Icon::new(icon_for(kind))
                .size(px(14.))
                .text_color(cx.theme().muted_foreground),
        )
        .child(div().text_sm().child(name.clone()))
        .child(div().flex_1())
        .child(
            h_flex()
                .gap_0p5()
                .child(chip("文本", "text"))
                .child(chip("文件", "file"))
                .child(chip("目录", "dir")),
        )
        .child(remove)
}

fn icon_for(kind: &str) -> IconName {
    match kind {
        "file" => IconName::File,
        "dir" => IconName::Folder,
        _ => IconName::CaseSensitive,
    }
}

fn token_for(name: &str, kind: &str) -> String {
    match kind {
        "file" => format!("{{{name}:file}}"),
        "dir" => format!("{{{name}:dir}}"),
        _ => format!("{{{name}}}"),
    }
}

/// Rewrite every `{name}` in the command, or drop them when `replacement` is None.
fn edit_tokens(command: &str, name: &str, replacement: Option<&str>) -> String {
    let mut out = String::new();
    let mut end = 0;
    for (field, _, range) in template_fields(command) {
        if field != name {
            continue;
        }
        out.push_str(&command[end..range.start]);
        if let Some(text) = replacement {
            out.push_str(text);
        }
        end = range.end;
    }
    out.push_str(&command[end..]);
    out
}

fn collapse_spaces(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut space = false;
    for ch in command.chars() {
        if ch == ' ' {
            if space {
                continue;
            }
            space = true;
        } else {
            space = false;
        }
        out.push(ch);
    }
    out
}

fn next_field_name(taken: &[String], base: &str) -> String {
    if !taken.iter().any(|name| name == base) {
        return base.to_owned();
    }
    for number in 2.. {
        let candidate = format!("{base}{number}");
        if !taken.iter().any(|name| name == &candidate) {
            return candidate;
        }
    }
    base.to_owned()
}

fn default_command(entry: &catalog::Entry) -> String {
    if let Some(chosen) = &entry.metadata.chosen_entry {
        return format!("\"{}\"", chosen.display());
    }
    if entry.directory {
        String::new()
    } else {
        format!("\"{}\"", entry.path.display())
    }
}

fn auto_name(command: &str) -> String {
    let command = command.trim();
    let first = if let Some(rest) = command.strip_prefix('"') {
        rest.split('"').next().unwrap_or_default()
    } else {
        command.split_whitespace().next().unwrap_or_default()
    };
    let stem = Path::new(first)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .trim();
    if stem.is_empty() {
        "启动方式".to_owned()
    } else {
        stem.to_owned()
    }
}

fn unique_name(plans: &[Value], base: String, skip: Option<usize>) -> String {
    let taken = |candidate: &str| {
        plans.iter().enumerate().any(|(position, plan)| {
            Some(position) != skip && plan["name"].as_str() == Some(candidate)
        })
    };
    if !taken(&base) {
        return base;
    }
    for number in 2.. {
        let candidate = format!("{base} {number}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    base
}

fn dialog_result(result: Result<()>, window: &mut Window, cx: &mut App) -> bool {
    if let Err(error) = result {
        Workspace::notify_error(error, window, cx);
        return false;
    }
    true
}

fn plan_request<'a>(command: &'a str, plan: &'a Value) -> launch::Request<'a> {
    launch::Request {
        args: "",
        chosen: None,
        elevate: false,
        plan: Some((
            command,
            plan["shell_type"].as_str().unwrap_or("cmd"),
            plan["admin"].as_bool().unwrap_or_default(),
        )),
    }
}

#[derive(Clone)]
struct PlanField {
    name: String,
    kind: &'static str,
    input: Entity<InputState>,
}

impl PlanField {
    fn render(&self, index: usize) -> impl IntoElement {
        let input = self.input.clone();
        let directories = self.kind == "dir";
        h_flex()
            .gap_2()
            .items_end()
            .child(
                v_flex()
                    .flex_1()
                    .child(field(self.name.clone(), &self.input)),
            )
            .when(self.kind != "text", |row| {
                row.child(
                    button(("plan-file-picker", index))
                        .outline()
                        .label("浏览")
                        .on_click(move |_, window, cx| pick_path(&input, directories, window, cx)),
                )
            })
    }

    fn value(&self, cx: &App) -> Result<(String, String)> {
        let value = self.input.read(cx).value().trim().to_owned();
        if value.is_empty() {
            bail!("请填写 {}", self.name);
        }
        let path = Path::new(value.trim_matches('"'));
        if self.kind == "dir" && !path.is_dir() {
            bail!("{} 不是可用目录", self.name);
        }
        if self.kind == "file" && !path.is_file() {
            bail!("{} 不是可用文件", self.name);
        }
        Ok((self.name.clone(), value))
    }
}

pub(super) fn pick_path(
    input: &Entity<InputState>,
    directories: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        directories,
        files: !directories,
        multiple: false,
        prompt: None,
    });
    let input = input.clone();
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = cx.update(|window, cx| {
                    input.update(cx, |input, cx| {
                        input.set_value(path.to_string_lossy().into_owned(), window, cx);
                    })
                });
            }
        })
        .detach();
}

fn template_fields<'a>(
    command: &'a str,
) -> impl Iterator<Item = (&'a str, &'static str, Range<usize>)> + 'a {
    let mut fields = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = command[cursor..].find('{') {
        let start = cursor + offset;
        let body_start = start + 1;
        let Some(close) = command[body_start..].find('}') else {
            break;
        };
        let end = body_start + close + 1;
        cursor = end;
        // `{{` / `}}` 是转义写法，原样留给命令行。
        if command[..start].ends_with('{') || command[end..].starts_with('}') {
            continue;
        }
        if let Some((name, kind)) = template_field(&command[body_start..end - 1]) {
            fields.push((name, kind, start..end));
        }
    }
    fields.into_iter()
}

/// `{名称}`、`{名称:file}`、`{名称:dir}`、`{名称:text}`；其余写法照旧当普通文本。
fn template_field(body: &str) -> Option<(&str, &'static str)> {
    let (name, kind) = match body.split_once(':') {
        Some((name, "file")) => (name, "file"),
        Some((name, "dir")) => (name, "dir"),
        Some((name, "text")) => (name, "text"),
        Some(_) => return None,
        None => (body, "text"),
    };
    let mut chars = name.chars();
    let first = chars.next()?;
    let word = |character: char| character.is_alphanumeric() || character == '_';
    let cjk = |character: char| ('\u{3400}'..='\u{9fff}').contains(&character);
    if !(first.is_alphabetic() || first == '_' || cjk(first)) {
        return None;
    }
    chars
        .all(|character| word(character) || character == '-' || cjk(character))
        .then_some((name, kind))
}

fn render_template(command: &str, values: &HashMap<String, String>) -> String {
    let mut end = 0;
    let mut result = String::new();
    for (name, kind, range) in template_fields(command) {
        result.push_str(&command[end..range.start]);
        let value = &values[name];
        let needs_quotes = kind != "text"
            && value.chars().any(char::is_whitespace)
            && !already_quoted(command, &range);
        if needs_quotes {
            result.push('"');
            result.push_str(value);
            result.push('"');
        } else {
            result.push_str(value);
        }
        end = range.end;
    }
    result.push_str(&command[end..]);
    result
}

/// Whether the template already wraps this token in quotes.
fn already_quoted(command: &str, range: &Range<usize>) -> bool {
    command[..range.start].trim_end().ends_with('"')
        && command[range.end..].trim_start().starts_with('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_accept_cjk_latin_digits_and_hyphens() {
        let fields: Vec<_> = template_fields("run {源文件:file} {arg_1} {my-flag:text}")
            .map(|(name, kind, _)| (name, kind))
            .collect();
        assert_eq!(
            fields,
            [("源文件", "file"), ("arg_1", "text"), ("my-flag", "text")]
        );
    }

    #[test]
    fn escaped_braces_and_unknown_kinds_stay_literal() {
        let command = "cmd {{literal}} {1bad} {ok:weird} {名称:dir} {a}}";
        let fields: Vec<_> = template_fields(command)
            .map(|(name, kind, _)| (name, kind))
            .collect();
        assert_eq!(fields, [("名称", "dir")]);
    }

    #[test]
    fn unterminated_placeholder_is_ignored() {
        assert_eq!(template_fields("tool {missing").count(), 0);
    }

    #[test]
    fn file_paths_with_spaces_are_quoted_once() {
        let values = HashMap::from([("源文件".to_owned(), r"D:\my tools\a b.txt".to_owned())]);
        assert_eq!(
            render_template(r#"tool {源文件:file}"#, &values),
            r#"tool "D:\my tools\a b.txt""#
        );
        assert_eq!(
            render_template(r#"tool "{源文件:file}""#, &values),
            r#"tool "D:\my tools\a b.txt""#
        );
    }

    #[test]
    fn plain_parameters_and_simple_paths_are_left_alone() {
        let values = HashMap::from([
            ("参数".to_owned(), "a b".to_owned()),
            ("目录".to_owned(), r"D:\tools".to_owned()),
        ]);
        assert_eq!(render_template("tool {参数}", &values), "tool a b");
        assert_eq!(
            render_template("tool {目录:dir}", &values),
            "tool D:\\tools"
        );
    }

    #[test]
    fn names_are_cleaned_for_the_editor() {
        assert_eq!(auto_name(r#""D:\Tools\ffmpeg.exe" -i input.mp4"#), "ffmpeg");
        assert_eq!(auto_name(""), "启动方式");
    }
}
