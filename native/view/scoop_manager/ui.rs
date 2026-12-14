//! 环境管理与完整 Scoop 管理共用的呈现原语。
//!
//! 只放纯视觉构件（状态标签、统计卡、环境图标、分组标题），不承载任何
//! 包管理逻辑；版本读取、安装、更新等仍复用 [`super::perform`]。

use gpui::{App, ClipboardItem, Div, Hsla, ParentElement, SharedString, Styled, Window, div, px};
use gpui_component::{Sizable, StyledExt, WindowExt, button::Button, h_flex, tag::Tag};

use crate::scoop::{Env, Version};
use crate::view::icons::{Glyph, glyph_xs};

/// 紧凑列表行高，Hub 与完整管理保持一致。
pub(super) const ROW_HEIGHT: f32 = 30.;

/// 行内操作按钮统一尺寸：固定紧凑高度、一致水平内边距、内容居中；
/// 变体（ghost / outline / danger）只负责颜色与描边，不再各自撑开尺寸。
pub(super) fn action_button(button: Button) -> Button {
    button
        .xsmall()
        .h(px(20.))
        .px_1p5()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
}

/// 行内图标语义着色：可用时按含义上色，禁用时保持中性，避免出现
/// 「看着能点、其实点不动」的误导；颜色取自主题，深浅色自动适配。
pub(super) fn tint(button: Button, enabled: bool, color: Hsla) -> Button {
    if enabled {
        button.text_color(color)
    } else {
        button
    }
}

/// 工具栏按钮统一尺寸：标准高度、一致内边距、圆角与悬停指针。
pub(super) fn standard_button(button: Button) -> Button {
    button
        .h(px(32.))
        .px_3()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
}

/// 侧栏分组标题（运行时 / 服务 / 其他）：小图标 + 文字，与大标题拉开层级。
pub(super) fn section_label(icon: Glyph, text: &'static str, muted: Hsla) -> Div {
    h_flex()
        .px_2()
        .pt_3()
        .pb_1p5()
        .gap_1p5()
        .items_center()
        .text_xs()
        .text_color(muted)
        .child(glyph_xs(icon))
        .child(text)
}

/// 每个环境类别对应的语义图标：数据库归数据库、语言运行时归终端、网络服务归
/// 地球、未分类归收件箱。组件库没有语言专属 Logo，也不硬塞彩色标识。
pub(super) fn env_icon(env: Env) -> Glyph {
    match env {
        Env::Nginx => Glyph::Globe,
        Env::Other => Glyph::Inbox,
        Env::Mysql | Env::Mariadb | Env::Postgres | Env::Redis => Glyph::Database,
        Env::Python | Env::Node | Env::Java | Env::Go | Env::Php => Glyph::Terminal,
    }
}

/// 版本状态标签：当前 / 已冻结 / 历史，使用低饱和度描边样式。
pub(super) fn status_tag(item: &Version) -> Tag {
    let tag = if item.held {
        Tag::warning().outline()
    } else if item.current {
        Tag::info().outline()
    } else {
        Tag::secondary()
    };
    tag.small().child(status_text(item))
}

fn status_text(item: &Version) -> &'static str {
    if item.held {
        "已冻结"
    } else if item.current {
        "当前"
    } else {
        "历史"
    }
}

/// 首页统计卡片：图标 + 标题同排，数值独占一行，提示语收在底部。
pub(super) fn stat_card(
    icon: Glyph,
    title: &'static str,
    value: String,
    hint: &'static str,
    theme: &gpui_component::Theme,
) -> Div {
    let muted = theme.muted_foreground;
    div()
        .min_w(px(150.))
        .flex_1()
        .rounded(px(12.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .p_4()
        .gap_1p5()
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .text_color(muted)
                .child(glyph_xs(icon))
                .child(div().text_xs().child(title)),
        )
        .child(div().text_xl().font_semibold().child(value))
        .child(div().text_xs().text_color(muted).child(hint))
}

/// 把一段文本写入系统剪贴板，并弹出统一的复制提示。
///
/// 活动记录在 Hub 与完整管理窗两处复用同一链路，避免各自维护剪贴板写入逻辑。
pub(super) fn copy_log(text: &str, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    window.push_notification("命令输出已复制", cx);
}

/// 列表栅格容器：通栏、统一间距与左右内边距。
pub(crate) fn columns() -> Div {
    h_flex().w_full().gap_3().pl_4().pr(px(16.))
}

/// 定宽列表单元格，内容超长截断。
pub(crate) fn cell(content: impl Into<SharedString>, width: f32) -> Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .truncate()
        .child(content.into())
}
