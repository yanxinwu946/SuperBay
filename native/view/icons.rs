//! 语义图标词表。
//!
//! 全项目不直接写 `IconName::X`。每个界面先说清「这是什么概念」（[`Glyph`]），
//! 由词表决定用哪张图：
//!
//! - 同一概念在全项目恒为同一图标，不会出现「Scoop 设置页用画框图标、exe 类型
//!   也用画框图标」这类串味；
//! - 组件库未内置的包管理语义（软件包、版本栈、服务、数据库、卸载、清理、安装、
//!   更新、冻结、首页、网格、显示器）由 `assets/icons/app/*.svg` 补齐，与组件库
//!   的 Lucide 图标同源同风格（24×24、`currentColor`、2px 描边、圆角端点），
//!   任意尺寸与前景色下都可无缝并排；
//! - 尺寸只有两档：整行/整卡/页签用 [`glyph`]（14px），行内标签前缀用
//!   [`glyph_xs`]（12px），不再出现大小混排。
//!
//! 纯操作控件（Chevron、Check、Close、Search、Plus、Copy、Eye…）不是领域概念，
//! 继续直接用组件库 `IconName`，无需经过本词表。

use gpui_component::{Icon, IconName, IconNamed, Sizable};

/// 项目使用的语义图标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Glyph {
    /// 首页 / 总览
    Home,
    /// 软件包：全部软件、Scoop 本体、可执行程序、已安装包
    Package,
    /// 版本栈：版本条目、历史版本
    Layers,
    /// 数据库：MySQL / MariaDB / PostgreSQL / Redis
    Database,
    /// 运行时与命令行：语言运行时、外部终端
    Terminal,
    /// 环境分组 / 后台服务
    Server,
    /// 网络服务：Nginx
    Globe,
    /// 网格视图
    Grid,
    /// 列表视图
    List,
    /// 跟随系统外观
    Monitor,
    /// 安装
    Install,
    /// 更新 / 检查更新
    Update,
    /// 冻结与已冻结状态
    Freeze,
    /// 卸载 / 删除
    Remove,
    /// 托盘
    Tray,
    /// 收藏
    Star,
    /// 最近使用
    Calendar,
    /// 未分类
    Inbox,
    /// 外观主题
    Palette,
    /// 工作区 / 目录
    FolderOpen,
    /// 普通目录
    Folder,
    /// 关于 / 说明
    Info,
    /// 浅色主题
    Light,
    /// 深色主题
    Dark,
    /// 快捷键
    Shortcut,
    /// 开机 / 启动
    Power,
    /// 快捷方式 / 外链
    Link,
}

impl IconNamed for Glyph {
    fn path(self) -> gpui::SharedString {
        let path: &str = match self {
            // 自有 SVG：组件库没有对应语义。
            Self::Home => "icons/app/home.svg",
            Self::Package => "icons/app/package.svg",
            Self::Layers => "icons/app/layers.svg",
            Self::Database => "icons/app/database.svg",
            Self::Server => "icons/app/server.svg",
            Self::Install => "icons/app/download.svg",
            Self::Update => "icons/app/update.svg",
            Self::Freeze => "icons/app/freeze.svg",
            Self::Remove => "icons/app/trash.svg",
            Self::Grid => "icons/app/grid.svg",
            Self::Monitor => "icons/app/monitor.svg",
            Self::Shortcut => "icons/app/keyboard.svg",
            Self::Power => "icons/app/power.svg",
            // 组件库已内置、语义准确的，直接复用，保证图形语言一致。
            Self::Terminal => return IconName::SquareTerminal.path(),
            Self::Globe => return IconName::Globe.path(),
            Self::List => return IconName::Menu.path(),
            Self::Tray => return IconName::PanelBottom.path(),
            Self::Star => return IconName::Star.path(),
            Self::Calendar => return IconName::Calendar.path(),
            Self::Inbox => return IconName::Inbox.path(),
            Self::Palette => return IconName::Palette.path(),
            Self::FolderOpen => return IconName::FolderOpen.path(),
            Self::Folder => return IconName::Folder.path(),
            Self::Info => return IconName::Info.path(),
            Self::Light => return IconName::Sun.path(),
            Self::Dark => return IconName::Moon.path(),
            Self::Link => return IconName::ExternalLink.path(),
        };
        path.into()
    }
}

/// 标准图标（14px）：侧栏导航、页签、统计卡、主操作按钮。
pub(crate) fn glyph(glyph: Glyph) -> Icon {
    Icon::new(glyph).small()
}

/// 行内图标（12px）：标签、次级说明前缀。
pub(crate) fn glyph_xs(glyph: Glyph) -> Icon {
    Icon::new(glyph).xsmall()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource as _;

    /// 词表里每个语义都必须指向一张真实存在的图标：路径拼错时图标会静默消失，
    /// 这类错误只能在测试里拦住。
    const ALL: &[Glyph] = &[
        Glyph::Home,
        Glyph::Package,
        Glyph::Layers,
        Glyph::Database,
        Glyph::Terminal,
        Glyph::Server,
        Glyph::Globe,
        Glyph::Grid,
        Glyph::List,
        Glyph::Monitor,
        Glyph::Install,
        Glyph::Update,
        Glyph::Freeze,
        Glyph::Remove,
        Glyph::Tray,
        Glyph::Star,
        Glyph::Calendar,
        Glyph::Inbox,
        Glyph::Palette,
        Glyph::FolderOpen,
        Glyph::Folder,
        Glyph::Info,
        Glyph::Light,
        Glyph::Dark,
        Glyph::Shortcut,
        Glyph::Power,
        Glyph::Link,
    ];

    #[test]
    fn every_glyph_points_at_a_bundled_icon() {
        for glyph in ALL {
            let path = IconNamed::path(*glyph);
            assert!(
                path.starts_with("icons/") && path.ends_with(".svg"),
                "{glyph:?} 指向了非法路径 {path}"
            );
            let bytes = crate::assets::Assets
                .load(&path)
                .unwrap_or_else(|error| panic!("{glyph:?} 加载失败：{error}"))
                .unwrap_or_else(|| panic!("{glyph:?} 的图标 {path} 不存在"));
            assert!(!bytes.is_empty(), "{glyph:?} 的图标 {path} 为空");
        }
    }

    #[test]
    fn custom_icons_share_the_lucide_geometry() {
        for glyph in ALL {
            let path = IconNamed::path(*glyph);
            if !path.starts_with("icons/app/") {
                continue;
            }
            let bytes = crate::assets::Assets.load(&path).unwrap().unwrap();
            let svg = std::str::from_utf8(&bytes).unwrap();
            for rule in [
                "viewBox=\"0 0 24 24\"",
                "fill=\"none\"",
                "stroke=\"currentColor\"",
                "stroke-width=\"2\"",
                "stroke-linecap=\"round\"",
                "stroke-linejoin=\"round\"",
            ] {
                assert!(svg.contains(rule), "{path} 缺少 {rule}");
            }
        }
    }
}
