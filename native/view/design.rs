//! Shared visual language for every SuperBay surface.
//!
//! One coherent set of tokens (radii, spacing, colour roles) so the workspace,
//! the settings page, the Scoop workbench and every dialog feel like parts of
//! the same product instead of separately styled tools.

use gpui::{Div, Hsla, ParentElement, Styled, div, px};
use gpui_component::{Icon, IconName, Sizable, StyledExt, h_flex};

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

/// Section header used inside cards: icon tile and title.
pub(super) fn section_head(icon: IconName, title: impl Into<String>, tone: Tone) -> Div {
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
                .child(Icon::new(icon).small()),
        )
        .child(div().text_sm().font_semibold().child(title.into()))
}
