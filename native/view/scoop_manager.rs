mod cache;
mod engine;
mod hub;
mod panels;
mod search;
mod state;
mod ui;

pub(super) use engine::{batch_targets, input_root, package_name, perform, version_key};
pub(super) use state::{BoundMap, BoundTool, Manager, Sort, TaskState};
pub(super) use ui::{cell, columns};

use std::collections::{HashMap, HashSet};

use gpui::{
    Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowOptions, prelude::*, px, size,
};
use gpui_component::{Root, WindowExt};

use crate::{scoop, view::Workspace};

gpui::actions!(
    scoop_window,
    [
        CloseManager,
        FindPackage,
        RefreshPackages,
        MoveUp,
        MoveDown,
        ToggleCheck,
        ToggleDetail,
        UninstallRow,
        FocusFilter
    ]
);

impl Workspace {
    /// 打开环境管理面板：按运行时/服务类型分组的轻量视图，底层仍复用 Scoop。
    pub(super) fn runtime_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.hub_window
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let Some(settings) = &self.settings else {
            return;
        };
        let root = scoop::detect(settings.scoop_root());
        // 直接从目录元数据算出绑定运行时数量与「包 → 工具」反向索引，随窗口传入；
        // 避免新窗口在父更新租约内同步渲染时再 read Workspace 造成重复借用。
        let mut bindings: BoundMap = HashMap::new();
        let bound = self
            .catalog
            .entries
            .iter()
            .filter(|entry| {
                let Some(versions) = entry
                    .metadata
                    .runtime
                    .get("versions")
                    .and_then(|value| value.as_object())
                else {
                    return false;
                };
                for (family, reference) in versions {
                    let package = reference["package"].as_str().unwrap_or_default();
                    if package.is_empty() {
                        continue;
                    }
                    let version = reference["version"].as_str().unwrap_or_default();
                    bindings
                        .entry(package.to_owned())
                        .or_default()
                        .push(BoundTool {
                            name: entry.name.clone(),
                            family: family.clone(),
                            version: version.to_owned(),
                        });
                }
                !versions.is_empty()
            })
            .count();
        let favorites: HashSet<String> = settings.favorite_packages().into_iter().collect();
        let workspace = cx.weak_entity();
        let display = window.display(cx);
        let display_id = display.as_ref().map(|display| display.id());
        let area = display
            .as_ref()
            .map(|display| display.bounds().size)
            .unwrap_or(size(px(1160.), px(760.)));
        let preferred = size(
            px(1120.).min(area.width - px(48.)),
            px(740.).min(area.height - px(84.)),
        );
        let bounds = Bounds::centered(display_id, preferred, cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("环境管理 · SuperBay".into()),
                    ..Default::default()
                }),
                display_id,
                window_min_size: Some(size(
                    px(780.).min(preferred.width),
                    px(500.).min(preferred.height),
                )),
                is_resizable: true,
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| {
                    hub::HubView::new(workspace, root, bound, bindings, favorites, window, cx)
                });
                let manager = view.read(cx).state.clone();
                window.on_window_should_close(cx, move |window, cx| {
                    if manager.read(cx).busy {
                        window.push_notification("Scoop 操作完成后即可关闭", cx);
                        false
                    } else {
                        true
                    }
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        cx.spawn_in(window, async move |this, cx| match opened.await {
            Ok(handle) => {
                let _ = cx.update(|_, cx| {
                    let _ = this.update(cx, |this, _| this.hub_window = Some(handle));
                });
            }
            Err(error) => {
                let _ = cx.update(|window, cx| Self::notify_error(error, window, cx));
            }
        })
        .detach();
    }

    /// 持久化收藏置顶的软件包名（Hub 内星标切换后回写配置）。
    pub(super) fn set_favorites(&mut self, packages: &[String]) {
        if let Some(settings) = self.settings.as_mut() {
            let _ = settings.set_favorite_packages(packages);
        }
    }
}
