//! Shared visual language for settings-like surfaces.
//!
//! Tokens and components here are the single source of shape for the pages
//! already migrated (starting with settings). The workspace, guide and dialogs
//! still carry local styles and move over page by page.

use gpui::{Div, Hsla, ParentElement, Styled, div, px};
use gpui_component::{StyledExt, h_flex, v_flex};

use super::icons::{Glyph, glyph};

mod components;

pub(super) use components::{card, notice, row, rows, segments, switch_row};

/// Cards and panels.
pub(super) const RADIUS_LG: f32 = 14.;

#[derive(Clone, Copy)]
pub(super) struct Tone {
    pub line: Hsla,
    pub muted: Hsla,
    pub surface: Hsla,
    pub inset: Hsla,
    pub accent: Hsla,
    pub selection: Hsla,
    pub ink: Hsla,
    pub sidebar: Hsla,
}

impl Tone {
    pub(super) fn from_theme(theme: &gpui_component::Theme) -> Self {
        Self {
            line: theme.border,
            muted: theme.muted_foreground,
            surface: theme.background,
            inset: theme.muted,
            accent: theme.accent_foreground,
            selection: theme.accent,
            ink: theme.foreground,
            sidebar: theme.sidebar,
        }
    }
}

/// Section header used inside cards: icon tile, title and an optional one-line
/// explanation. Descriptions sit under the title so every card reads the same
/// way, no matter which page it lives on.
pub(super) fn section_head(
    icon: Glyph,
    title: impl Into<String>,
    description: Option<&'static str>,
    tone: Tone,
) -> Div {
    let mut label = v_flex()
        .gap_0p5()
        .child(div().text_sm().font_semibold().child(title.into()));
    if let Some(description) = description {
        label = label.child(div().text_xs().text_color(tone.muted).child(description));
    }
    h_flex()
        .gap_2p5()
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .flex_shrink_0()
                .rounded(px(8.))
                .bg(tone.selection)
                .text_color(tone.accent)
                .child(glyph(icon)),
        )
        .child(label)
}
