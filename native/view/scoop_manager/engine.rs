//! 命令执行层：把 [`Operation`] 映射到 Scoop 子进程，回写状态并驱动后台任务。
//!
//! 这里不直接渲染界面；执行结果通过 [`Manager`] 状态回流，由视图层读取呈现。

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::anyhow;
use gpui::{App, Entity, Window};
use gpui_component::{WindowExt, input::InputState};

use super::state::{Manager, Mark, Pane, TaskState, trim_log};
use crate::scoop::{self, Operation, Version};
use crate::view::Workspace;

/// 取包名：去掉 `@版本` 与可选的 `bucket/` 前缀。
pub(crate) fn package_name(value: &str) -> String {
    let value = value.split('@').next().unwrap_or(value);
    value.rsplit('/').next().unwrap_or(value).to_owned()
}

/// 版本在库存中的稳定键：`(包名, 版本)`。
pub(crate) fn version_key(item: &Version) -> (String, String) {
    (item.package.clone(), item.version.clone())
}

/// 批量操作的目标清单：按当前勾选、当前版本与操作类型过滤。
pub(crate) fn batch_targets(manager: &Manager, operation: Operation) -> Vec<String> {
    if operation == Operation::Reset {
        let mut choices = std::collections::BTreeMap::new();
        for item in &manager.versions {
            if manager.multiple.contains(&version_key(item)) {
                let selection = choices.entry(&item.package).or_insert((0, item));
                selection.0 += 1;
            }
        }
        return choices
            .into_values()
            .filter(|(count, item)| *count == 1 && !item.current)
            .map(|(_, item)| format!("{}@{}", item.package, item.version))
            .collect();
    }
    let picked: HashSet<_> = manager
        .multiple
        .iter()
        .map(|(package, _)| package.as_str())
        .collect();
    let history: HashSet<_> = if operation == Operation::Cleanup {
        manager
            .versions
            .iter()
            .filter(|item| !item.current)
            .map(|item| item.package.as_str())
            .collect()
    } else {
        HashSet::new()
    };
    manager
        .versions
        .iter()
        .filter(|item| item.current && picked.contains(item.package.as_str()))
        .filter(|item| match operation {
            Operation::Update | Operation::Hold => !item.held,
            Operation::Unhold => item.held,
            Operation::Cleanup => history.contains(item.package.as_str()),
            _ => true,
        })
        .map(|item| item.package.clone())
        .collect()
}

/// 由目录输入框解析出当前 Scoop 根路径。
pub(crate) fn input_root(input: &Entity<InputState>, cx: &App) -> PathBuf {
    PathBuf::from(input.read(cx).value().trim().trim_matches('"'))
}

/// 执行一次 Scoop 操作：写入活动记录、后台跑子进程、回写结果与库存快照。
pub(crate) fn perform(
    state: Entity<Manager>,
    root: PathBuf,
    operation: Option<(Operation, Vec<String>)>,
    window: &mut Window,
    cx: &mut App,
) {
    if state.read(cx).busy {
        return;
    }
    if !scoop::script(&root).is_file() {
        Workspace::notify_error(anyhow!("请先选择 Scoop 安装"), window, cx);
        return;
    }
    let read_only = operation
        .as_ref()
        .is_some_and(|(operation, _)| *operation == Operation::Status);
    let targets = operation
        .as_ref()
        .map(|(_, values)| values.clone())
        .unwrap_or_default();
    // 任务栏与 Alt-Tab 都能看到进度标签，切走后再回来不必靠猜。
    if let Some((operation, values)) = operation.as_ref() {
        window.set_window_title(&format!("环境管理 · SuperBay · {}", operation.label()));
        let status = if values.is_empty() {
            format!("正在{}", operation.label())
        } else {
            format!("正在{} {} 项", operation.label(), values.len())
        };
        if let Some(owner) = state
            .read(cx)
            .owner
            .as_ref()
            .and_then(|weak| weak.upgrade())
        {
            owner.update(cx, |workspace, _| workspace.set_tray_status(Some(&status)));
        }
    }
    let activity = operation.as_ref().map(|(operation, values)| {
        let operation = *operation;
        let values = values.clone();
        state.update(cx, |state, cx| {
            if state.inventory_root.as_ref() != Some(&root) {
                state.versions.clear();
                state.multiple.clear();
                state.selected = None;
                state.anchor = None;
                state.results = None;
                state.result_root = None;
                state.result_checked.clear();
                state.marks.clear();
                state.pane = Pane::Inventory;
            }
            state.busy = true;
            if !read_only && !values.is_empty() {
                state.marks.clear();
                for value in &values {
                    state.marks.insert(
                        package_name(value),
                        Mark {
                            state: TaskState::Running,
                        },
                    );
                }
            }
            let id = state.begin_activity(operation.label(), &values);
            cx.notify();
            id
        })
    });
    window.refresh();

    let (sender, receiver) = async_channel::unbounded::<scoop::Event>();
    let job_root = root.clone();
    let job_operation = operation.clone();
    let job = cx.background_executor().spawn(async move {
        let read_only = job_operation
            .as_ref()
            .is_some_and(|(operation, _)| *operation == Operation::Status);
        let output = job_operation.map(|(operation, values)| {
            let result = if operation == Operation::Status {
                scoop::status(&job_root)
            } else {
                scoop::execute_many_stream(&job_root, operation, &values, Some(sender.clone()))
            };
            result.map(|(rows, details)| (operation, rows, details))
        });
        let _ = sender.send(scoop::Event::Finished).await;
        (
            output,
            (!read_only).then(|| scoop::inventory(&job_root)),
            job_root,
        )
    });

    let pump_state = state.clone();
    let pump_targets = targets;
    window
        .spawn(cx, async move |cx| {
            while let Ok(event) = receiver.recv().await {
                match event {
                    scoop::Event::Log(line) => {
                        let _ = cx.update(|_window, cx| {
                            pump_state.update(cx, |state, cx| {
                                if let Some(activity) =
                                    activity.and_then(|id| state.activity_mut(id))
                                {
                                    activity.log.push_str(&line);
                                    activity.log.push('\n');
                                    trim_log(&mut activity.log);
                                }
                                cx.notify();
                            });
                        });
                    }
                    scoop::Event::Progress { index, failed } => {
                        let package = pump_targets.get(index).map(|value| package_name(value));
                        let _ = cx.update(|_window, cx| {
                            pump_state.update(cx, |state, cx| {
                                if let Some(activity) =
                                    activity.and_then(|id| state.activity_mut(id))
                                {
                                    activity.done += 1;
                                    if failed && let Some(package) = &package {
                                        activity.failed.push(package.clone());
                                    }
                                }
                                if let Some(package) = &package
                                    && let Some(mark) = state.marks.get_mut(package)
                                {
                                    mark.state = if failed {
                                        TaskState::Failed
                                    } else {
                                        TaskState::Done
                                    };
                                }
                                cx.notify();
                            });
                        });
                    }
                    scoop::Event::Finished => break,
                }
            }
            let (output, versions, root) = job.await;
            let _ = cx.update(|window, cx| {
                window.set_window_title("环境管理 · SuperBay");
                if let Some(owner) = pump_state
                    .read(cx)
                    .owner
                    .as_ref()
                    .and_then(|weak| weak.upgrade())
                {
                    owner.update(cx, |workspace, _| workspace.set_tray_status(None));
                }
                pump_state.update(cx, |state, cx| {
                    state.busy = false;
                    match output {
                        Some(Ok((operation, rows, details))) => match operation {
                            Operation::Status => {
                                let count = rows.len();
                                state.results = Some((operation, rows.into()));
                                state.result_root = Some(root.clone());
                                state.result_checked.clear();
                                state.pane = Pane::Results;
                                if let Some(id) = activity {
                                    state.finish_activity(
                                        id,
                                        TaskState::Done,
                                        format!("{count} 项结果"),
                                        Vec::new(),
                                        details,
                                    );
                                }
                            }
                            _ => {
                                // 软件源刚同步过：旧索引已过期，下次打开搜索页重建。
                                if operation == Operation::Sync {
                                    state.index_root = None;
                                }
                                let mut failed = Vec::new();
                                for row in &rows {
                                    let package = package_name(&row.name);
                                    let ok = row.note == "已完成";
                                    if !ok {
                                        failed.push(package.clone());
                                    }
                                    if let Some(mark) = state.marks.get_mut(&package) {
                                        mark.state = if ok {
                                            TaskState::Done
                                        } else {
                                            TaskState::Failed
                                        };
                                    }
                                }
                                for mark in state.marks.values_mut() {
                                    if mark.state == TaskState::Running {
                                        mark.state = TaskState::Failed;
                                    }
                                }
                                let success = rows.len().saturating_sub(failed.len());
                                let summary = if failed.is_empty() {
                                    format!("{success} 项已完成")
                                } else {
                                    let hint = scoop::classify_failure(&details);
                                    format!("{success} 项完成 · {} 项失败：{hint}", failed.len())
                                };
                                // 长任务多半跑在用户已经把窗口切走的时候，
                                // 结局要么进活动条，要么进系统通知中心，不重复。
                                crate::notify::scoop_task(
                                    window,
                                    cx,
                                    if failed.is_empty() {
                                        "Scoop 任务完成"
                                    } else {
                                        "Scoop 任务部分失败"
                                    },
                                    summary.clone(),
                                );
                                if let Some(id) = activity {
                                    state.finish_activity(
                                        id,
                                        if failed.is_empty() {
                                            TaskState::Done
                                        } else {
                                            TaskState::Failed
                                        },
                                        summary,
                                        failed,
                                        details,
                                    );
                                }
                            }
                        },
                        Some(Err(error)) => {
                            let message = format!("{error:#}");
                            crate::notify::scoop_task(
                                window,
                                cx,
                                "Scoop 任务失败",
                                message.clone(),
                            );
                            window.push_notification(message.clone(), cx);
                            for mark in state.marks.values_mut() {
                                if mark.state == TaskState::Running {
                                    mark.state = TaskState::Failed;
                                }
                            }
                            if let Some(id) = activity {
                                state.finish_activity(
                                    id,
                                    TaskState::Failed,
                                    scoop::classify_failure(&message).to_owned(),
                                    Vec::new(),
                                    message,
                                );
                            }
                        }
                        None => {}
                    }
                    match versions {
                        Some(Ok(versions)) => {
                            if !state.selected.as_ref().is_some_and(|(package, version)| {
                                versions.iter().any(|item| {
                                    *package == item.package && *version == item.version
                                })
                            }) {
                                state.selected = versions
                                    .iter()
                                    .find(|item| item.current)
                                    .or_else(|| versions.first())
                                    .map(|item| (item.package.clone(), item.version.clone()));
                            }
                            state.versions = versions;
                            state.inventory_root = Some(root.clone());
                            spawn_size_pass(pump_state.clone(), root.clone(), window, cx);
                            state.anchor = state.selected.clone();
                            state.multiple.retain(|(package, version)| {
                                state.versions.iter().any(|item| {
                                    item.package == *package && item.version == *version
                                })
                            });
                        }
                        Some(Err(error)) => {
                            state.versions.clear();
                            state.inventory_root = None;
                            window.push_notification(
                                format!("读取 Scoop 软件列表失败：{error:#}"),
                                cx,
                            );
                        }
                        None => {}
                    }
                    cx.notify();
                });
                window.refresh();
            });
        })
        .detach();
}

/// 首屏库存出现后，在后台递归统计各版本体积并回填，不阻塞列表渲染。
fn spawn_size_pass(
    state: Entity<Manager>,
    root: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let task = cx
        .background_executor()
        .spawn(async move { super::cache::sizes(&root) });
    window
        .spawn(cx, async move |cx| {
            let sizes = task.await;
            let _ = cx.update(|_, cx| {
                state.update(cx, |manager, cx| {
                    for (package, version, size) in sizes {
                        if let Some(item) = manager
                            .versions
                            .iter_mut()
                            .find(|item| item.package == package && item.version == version)
                        {
                            item.size_bytes = size;
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
}
