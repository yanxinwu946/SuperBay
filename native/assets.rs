//! 资源装配层。
//!
//! SuperBay 需要少量组件库未内置的语义图标（软件包、版本栈、服务、数据库、
//! 卸载、清理、安装、更新、冻结）。这里用一个极小的 [`AssetSource`] 包装
//! `gpui_component_assets::Assets`：命中自有图标就返回自有字节，其余路径原样
//! 委托给组件库资源包，因此组件库的 86 个图标与字体仍按原路径解析。
//!
//! 自有图标与组件库图标同源同风格（Lucide 24×24、`stroke="currentColor"`、
//! `stroke-width="2"`、圆角端点），在任何尺寸与任何前景色下都能无缝混用。

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

/// 自有图标清单：路径 → 字节。路径与组件库保持一致的前缀语义，
/// 放在 `icons/app/` 命名空间下，避免将来组件库新增同名图标时冲突。
static BUNDLED: &[(&str, &[u8])] = &[
    (
        "icons/app/package.svg",
        include_bytes!("../assets/icons/app/package.svg"),
    ),
    (
        "icons/app/layers.svg",
        include_bytes!("../assets/icons/app/layers.svg"),
    ),
    (
        "icons/app/server.svg",
        include_bytes!("../assets/icons/app/server.svg"),
    ),
    (
        "icons/app/home.svg",
        include_bytes!("../assets/icons/app/home.svg"),
    ),
    (
        "icons/app/grid.svg",
        include_bytes!("../assets/icons/app/grid.svg"),
    ),
    (
        "icons/app/monitor.svg",
        include_bytes!("../assets/icons/app/monitor.svg"),
    ),
    (
        "icons/app/keyboard.svg",
        include_bytes!("../assets/icons/app/keyboard.svg"),
    ),
    (
        "icons/app/power.svg",
        include_bytes!("../assets/icons/app/power.svg"),
    ),
    (
        "icons/app/database.svg",
        include_bytes!("../assets/icons/app/database.svg"),
    ),
    (
        "icons/app/trash.svg",
        include_bytes!("../assets/icons/app/trash.svg"),
    ),
    (
        "icons/app/eraser.svg",
        include_bytes!("../assets/icons/app/eraser.svg"),
    ),
    (
        "icons/app/download.svg",
        include_bytes!("../assets/icons/app/download.svg"),
    ),
    (
        "icons/app/update.svg",
        include_bytes!("../assets/icons/app/update.svg"),
    ),
    (
        "icons/app/freeze.svg",
        include_bytes!("../assets/icons/app/freeze.svg"),
    ),
];

/// 资源源：自有图标优先，其余委托给组件库资源包。
pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = BUNDLED.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_component_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut entries: Vec<SharedString> = gpui_component_assets::Assets
            .list(path)?
            .into_iter()
            .collect();
        for (name, _) in BUNDLED {
            let dir = name.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
            if dir == path && !entries.iter().any(|entry| entry.as_ref() == *name) {
                entries.push((*name).into());
            }
        }
        Ok(entries)
    }
}
