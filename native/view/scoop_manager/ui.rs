//! 环境管理与完整 Scoop 管理共用的呈现原语。
//!
//! 只放纯视觉构件（状态标签、统计卡、环境图标、分组标题），不承载任何
//! 包管理逻辑；版本读取、安装、更新等仍复用 [`super::perform`]。

use gpui::{App, ClipboardItem, Div, Hsla, ParentElement, SharedString, Styled, Window, div, px};
use gpui_component::{Sizable, StyledExt, WindowExt, button::Button, h_flex};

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

/// 行内图标取色：图标自己有 `text_color` 时不再跟随按钮文字色，
/// 所以「可用 / 不可用」必须在取色这一层算清楚，禁用态压成弱化的中性灰。
pub(super) fn shade(enabled: bool, color: Hsla, theme: &gpui_component::Theme) -> Hsla {
    if enabled {
        color
    } else {
        theme.muted_foreground.opacity(0.55)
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

/// 版本状态标签：当前 / 已冻结 / 历史，浅底圆点胶囊。
///
/// 早先用描边胶囊，深色底上看着像一个可以点进去的输入框；改成
/// 「圆点承担颜色、文字保持中性同色」之后，状态和可点区域一眼能分开。
/// 标签宽度随文字自适应，窄列里也不会被定宽容器拉变形。
pub(super) fn status_tag(item: &Version, theme: &gpui_component::Theme) -> Div {
    let (label, color) = if item.held {
        ("已冻结", theme.warning)
    } else if item.current {
        ("当前", theme.primary)
    } else {
        ("历史", theme.muted_foreground)
    };

    h_flex()
        .h(px(20.))
        // 统一最小宽度：同列里「当前」「已冻结」「历史」字数不同，
        // 不设下限就会一排参差不齐。
        .min_w(px(58.))
        .px_2()
        .gap_1()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded_full()
        .bg(color.opacity(0.1))
        .child(div().w(px(5.)).h(px(5.)).rounded_full().bg(color))
        .child(div().text_xs().text_color(color).child(label))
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
