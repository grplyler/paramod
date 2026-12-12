//! Colours and metrics for the dark professional look. One place, so every widget agrees.
use gpui::{Hsla, Rgba, rgb, rgba};

pub struct Theme;

#[allow(dead_code)]
impl Theme {
    pub fn bg() -> Rgba {
        rgb(0x17191d)
    }
    /// Panels (side panel, chat, drawer).
    pub fn panel() -> Rgba {
        rgb(0x1e2126)
    }
    /// Bars (title/tool bar, status bar, tab strips).
    pub fn bar() -> Rgba {
        rgb(0x22262c)
    }
    /// Inputs, code editor, list wells.
    pub fn well() -> Rgba {
        rgb(0x15171a)
    }
    pub fn raised() -> Rgba {
        rgb(0x2a2f36)
    }
    pub fn hover() -> Rgba {
        rgb(0x323842)
    }
    pub fn active() -> Rgba {
        rgb(0x3a414c)
    }
    pub fn border() -> Rgba {
        rgb(0x2e333a)
    }
    pub fn border_strong() -> Rgba {
        rgb(0x3d434c)
    }
    pub fn text() -> Rgba {
        rgb(0xd7dae0)
    }
    pub fn text_muted() -> Rgba {
        rgb(0x8b929c)
    }
    pub fn text_faint() -> Rgba {
        rgb(0x5f6670)
    }
    pub fn accent() -> Rgba {
        rgb(0x4c8dff)
    }
    pub fn accent_soft() -> Rgba {
        rgba(0x4c8dff33)
    }
    pub fn selection() -> Rgba {
        rgba(0x4c8dff40)
    }
    pub fn error() -> Rgba {
        rgb(0xe5534b)
    }
    pub fn warning() -> Rgba {
        rgb(0xd29922)
    }
    pub fn info() -> Rgba {
        rgb(0x58a6ff)
    }
    pub fn ok() -> Rgba {
        rgb(0x3fb950)
    }

    // Syntax colours for the code editor.
    pub fn syn_keyword() -> Hsla {
        rgb(0xc678dd).into()
    }
    pub fn syn_number() -> Hsla {
        rgb(0xd19a66).into()
    }
    pub fn syn_string() -> Hsla {
        rgb(0x98c379).into()
    }
    pub fn syn_comment() -> Hsla {
        rgb(0x5c6370).into()
    }
    pub fn syn_call() -> Hsla {
        rgb(0x61afef).into()
    }
    pub fn syn_plain() -> Hsla {
        rgb(0xd7dae0).into()
    }

    pub fn mono_font() -> &'static str {
        if cfg!(target_os = "macos") {
            "Menlo"
        } else if cfg!(target_os = "windows") {
            "Consolas"
        } else {
            "DejaVu Sans Mono"
        }
    }
}
