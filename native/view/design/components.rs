//! Reusable layout pieces for settings-like surfaces.
//!
//! Every control here reads its colours from [`Tone`](super::Tone) and its
//! spacing from this file, so a page never invents its own card, divider or
//! setting row. Pages keep only the content; the shape comes from here.

use gpui::{
    AnyElement, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::{Disableable, h_flex, switch::Switch, v_flex};

use super::{RADIUS_LG, Tone, section_head};
use crate::view::icons::Glyph;

/// One settings line: label and hint on the left, control on the right.
pub(crate) fn row(
    label: impl Into<SharedString>,
    hint: Option<&'static str>,
    tone: Tone,
    control: impl IntoElement,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .gap_6()
        .py_3()
        .child(
            v_flex()
                .w(px(196.))
                .flex_shrink_0()
                .gap_0p5()
                .child(div().text_sm().text_color(tone.ink).child(label.into()))
                .when_some(hint, |this, hint| {
                    this.child(div().text_xs().text_color(tone.muted).child(hint))
                }),
        )
        .child(h_flex().flex_1().min_w_0().justify_end().child(control))
        .into_any_element()
}

/// A group of rows, separated by hairlines; the last row keeps no tail.
pub(crate) fn rows(tone: Tone, items: Vec<AnyElement>) -> impl IntoElement {
    let last = items.len().saturating_sub(1);
    v_flex().children(items.into_iter().enumerate().map(move |(index, item)| {
        div()
            .when(index != last, |this| {
                this.border_b_1().border_color(tone.line)
            })
            .child(item)
    }))
}

/// Standard card: icon tile, title, optional description and a body.
pub(crate) fn card(
    tone: Tone,
    icon: Glyph,
    title: impl Into<String>,
    description: Option<&'static str>,
    body: impl IntoElement,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .rounded(px(RADIUS_LG))
        .border_1()
        .border_color(tone.line)
        .bg(tone.surface)
        .child(div().px_5().pt_4().pb_3().child(section_head(
            icon,
            title.into(),
            description,
            tone,
        )))
        .child(div().px_5().pb_4().child(body))
}

/// Segmented-control shell: inset track, ghost/primary buttons inside.
pub(crate) fn segments(tone: Tone, items: Vec<AnyElement>) -> impl IntoElement {
    h_flex()
        .gap_1()
        .p_1()
        .rounded(px(10.))
        .bg(tone.inset)
        .children(items)
}

/// A switch with its label and explanation, used across settings pages.
pub(crate) fn switch_row(
    id: &'static str,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    tone: Tone,
    on_toggle: impl Fn(&bool, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    h_flex()
        .w_full()
        .gap_6()
        .items_center()
        .py_3()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().text_color(tone.ink).child(title.into()))
                .child(
                    div()
                        .text_xs()
                        .text_color(tone.muted)
                        .child(description.into()),
                ),
        )
        .child(
            Switch::new(id)
                .checked(checked)
                .disabled(disabled)
                .on_click(on_toggle),
        )
        .into_any_element()
}

/// Inline notice for warnings and hints inside a card.
pub(crate) fn notice(tone: Tone, color: Hsla, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px_4()
        .py_3()
        .rounded(px(10.))
        .border_1()
        .border_color(tone.line)
        .bg(tone.surface)
        .text_xs()
        .text_color(color)
        .child(text.into())
}
