//! 交互动效的唯一来源。
//!
//! 启动器、环境管理和设置窗口开场用同一套“淡入 + 上浮”，内容切换用短淡入，
//! 悬停底色用弹簧。时长和曲线集中在这里，改一次三个窗口一起变，也不用满仓库
//! 找 `Duration::from_millis`。`with_animation` / `with_spring` 自带系统
//! “减少动态效果”判断，开启时直接呈现终态。

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, Div, ElementId, Hsla, Pixels, SpringAnimation,
    SpringConfig, Stateful, div, ease_in_out, prelude::*, px,
};

/// 开场动效时长。
const ENTER: Duration = Duration::from_millis(180);
/// 内容切换的淡入时长。
const SWITCH: Duration = Duration::from_millis(120);
/// 开场时内容从下方 8px 处浮上来。
const RISE: f32 = 8.;
/// 悬停底色的弹簧：略欠阻尼，落定约 180ms，带一点回弹。
const HOVER: SpringConfig = SpringConfig::new(700., 45., 1.);

/// 窗口开场：淡入 + 上浮。`id` 换一个就是一次新的入场（例如重新唤起窗口）。
pub fn enter(id: impl Into<ElementId>, shell: Stateful<Div>) -> impl IntoElement {
    shell.with_animation(
        id,
        Animation::new(ENTER).with_easing(ease_in_out),
        |shell, progress| shell.opacity(progress).top(px((1. - progress) * RISE)),
    )
}

/// 内容切换时的淡入。`from` 是起始透明度——整块换内容从 0 起，详情面板
/// 这类只换局部的从 0.35 起，免得整块消失显得闪。
pub fn fade(id: impl Into<ElementId>, element: Div, from: f32) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(SWITCH).with_easing(ease_in_out),
        move |element, progress| element.opacity(from + (1. - from) * progress),
    )
}

/// 悬停底色独立成一层，用弹簧驱动透明度：进出都柔和，也不会盖掉选中态。
pub fn hover_wash(id: impl Into<ElementId>, bg: Hsla, radius: Pixels, active: bool) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(radius)
        .bg(bg)
        .with_spring(
            id,
            SpringAnimation::new(HOVER)
                .to(if active { 1. } else { 0. })
                .from(0.),
            |wash: Div, value| wash.opacity(value.clamp(0., 1.)),
        )
        .into_any_element()
}
