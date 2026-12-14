mod engine;
mod hub;
mod panels;
mod state;
mod ui;

pub(super) use engine::{batch_targets, input_root, perform, version_key};
pub(super) use state::{Manager, TaskState};
pub(super) use ui::{cell, columns};

use std::collections::HashSet;

use gpui::{
    Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowOptions, prelude::*, px, size,
};
use gpui_component::{Root, WindowExt};

use crate::{scoop, view::Workspace};

gpui::actions!(scoop_window, [CloseManager, FindPackage, RefreshPackages]);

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
        // 直接从目录元数据算出绑定运行时数量，随窗口传入；避免新窗口在父更新
        // 租约内同步渲染时再 read Workspace 造成重复借用。
        let bound = self
            .catalog
            .entries
            .iter()
            .filter(|entry| {
                entry
                    .metadata
                    .runtime
                    .get("versions")
                    .and_then(|value| value.as_object())
                    .is_some_and(|versions| !versions.is_empty())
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
        match cx.open_window(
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
                let view =
                    cx.new(|cx| hub::HubView::new(workspace, root, bound, favorites, window, cx));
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
        ) {
            Ok(handle) => self.hub_window = Some(handle),
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    /// 持久化收藏置顶的软件包名（Hub 内星标切换后回写配置）。
    pub(super) fn set_favorites(&mut self, packages: &[String]) {
        if let Some(settings) = self.settings.as_mut() {
            let _ = settings.set_favorite_packages(packages);
        }
    }
}
