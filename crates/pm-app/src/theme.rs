//! Colours and metrics, two themes behind one vocabulary (docs/ui.md). Nothing else in the app names
//! a colour: every `Theme::*()` call resolves against the active mode when it is called, so a theme
//! switch repaints the whole window with no restart.
//!
//! `ThemeMode::System` follows the OS appearance: the workspace feeds it through
//! `Theme::set_os_appearance` (once at start, then from `observe_window_appearance`).
use gpui::{BoxShadow, Hsla, Rgba, WindowAppearance, point, px, rgb};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub struct Theme;

/// Which palette the window uses. Saved as `theme = "system" | "light" | "dark"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    /// Follow the OS appearance, live.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];

    pub fn name(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    pub fn parse(s: &str) -> Option<ThemeMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" | "auto" => Some(ThemeMode::System),
            "light" => Some(ThemeMode::Light),
            "dark" => Some(ThemeMode::Dark),
            _ => None,
        }
    }

    fn code(self) -> u8 {
        self as u8
    }
}

/// One theme's colours, `0xRRGGBB`. Alpha tokens carry their alpha beside the colour.
pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub bar: u32,
    pub well: u32,
    pub raised: u32,
    pub hover: u32,
    pub active: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_muted: u32,
    pub text_faint: u32,
    pub accent: u32,
    pub accent_fill: u32,
    pub on_accent: u32,
    pub accent_soft_alpha: f32,
    pub selection_alpha: f32,
    pub error: u32,
    pub warning: u32,
    pub ok: u32,
    pub info: u32,
    pub scrim: u32,
    pub scrim_alpha: f32,
    pub shadow: u32,
    pub shadow_alpha: f32,
    pub syn_keyword: u32,
    pub syn_number: u32,
    pub syn_string: u32,
    pub syn_comment: u32,
    pub syn_call: u32,
}

pub const DARK: Palette = Palette {
    bg: 0x131518,
    panel: 0x1a1d21,
    bar: 0x1f2227,
    well: 0x111316,
    raised: 0x262a30,
    hover: 0x2c3138,
    active: 0x353b44,
    border: 0x2a2e35,
    border_strong: 0x3a4049,
    text: 0xe3e6ea,
    text_muted: 0x9aa1ab,
    // Spec value #7f8792 reaches 4.39:1 on `bar`; nudged to pass 4.5:1 on every surface it sits on.
    text_faint: 0x818994,
    accent: 0x5b9bff,
    accent_fill: 0x2f6feb,
    on_accent: 0xffffff,
    accent_soft_alpha: 0.18,
    selection_alpha: 0.30,
    error: 0xf0655d,
    warning: 0xd9a336,
    ok: 0x46c05a,
    info: 0x5b9bff,
    scrim: 0x000000,
    scrim_alpha: 0.50,
    shadow: 0x000000,
    shadow_alpha: 0.45,
    syn_keyword: 0xc678dd,
    syn_number: 0xd19a66,
    syn_string: 0x98c379,
    syn_comment: 0x7f8792,
    syn_call: 0x61afef,
};

pub const LIGHT: Palette = Palette {
    bg: 0xe9ebee,
    panel: 0xf6f7f8,
    bar: 0xeceef1,
    well: 0xffffff,
    raised: 0xffffff,
    hover: 0xe3e6ea,
    active: 0xd6dae0,
    border: 0xd5d9de,
    border_strong: 0xbcc2ca,
    text: 0x1c2026,
    text_muted: 0x5a626d,
    // Spec #69717c is 4.25:1 on `bar`; darkened to pass 4.5:1.
    text_faint: 0x656d77,
    accent: 0x1f5fd6,
    accent_fill: 0x2563d9,
    on_accent: 0xffffff,
    accent_soft_alpha: 0.12,
    selection_alpha: 0.22,
    // Spec #c9362f, #96690a, #1f8a3b are 4.46, 4.18 and 3.80:1 on `bar` (the status bar);
    // darkened just enough to reach 4.5:1 there.
    error: 0xc7362f,
    warning: 0x8f640a,
    ok: 0x1a7a33,
    info: 0x1f5fd6,
    scrim: 0x1c2026,
    scrim_alpha: 0.28,
    shadow: 0x1c2026,
    shadow_alpha: 0.16,
    syn_keyword: 0x8839b8,
    syn_number: 0xa05a12,
    syn_string: 0x2f7d32,
    syn_comment: 0x69717c,
    syn_call: 0x1f5fd6,
};

/// Gizmo axis hues (X, Y, Z). Same in both themes: they sit on the 3D backdrop, not on a panel.
pub const AXIS: [u32; 3] = [0xe5484d, 0x7dc83a, 0x3b82f6];
/// Letter colour on a filled axis ball.
pub const ON_AXIS: u32 = 0x14161a;

static MODE: AtomicU8 = AtomicU8::new(0);
static OS_DARK: AtomicBool = AtomicBool::new(true);

pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

fn pal() -> &'static Palette {
    palette(Theme::is_dark())
}

/// `c` with its alpha replaced.
pub fn with_alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

fn c(v: u32) -> Rgba {
    rgb(v)
}

fn c_a(v: u32, a: f32) -> Rgba {
    with_alpha(rgb(v), a)
}

#[allow(dead_code)]
impl Theme {
    // ---- mode ------------------------------------------------------------------------------
    pub fn mode() -> ThemeMode {
        match MODE.load(Ordering::Relaxed) {
            1 => ThemeMode::Light,
            2 => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }
    pub fn set_mode(m: ThemeMode) {
        MODE.store(m.code(), Ordering::Relaxed);
    }
    /// The OS appearance (`Window::appearance()`); only matters while the mode is `System`.
    pub fn set_os_appearance(a: WindowAppearance) {
        OS_DARK.store(
            matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark),
            Ordering::Relaxed,
        );
    }
    /// The palette in force right now.
    pub fn is_dark() -> bool {
        match Self::mode() {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => OS_DARK.load(Ordering::Relaxed),
        }
    }

    // ---- surfaces --------------------------------------------------------------------------
    /// Window, gutters behind panels.
    pub fn bg() -> Rgba {
        c(pal().bg)
    }
    /// Side panel, chat, drawer.
    pub fn panel() -> Rgba {
        c(pal().panel)
    }
    /// Toolbar, status bar, tab strips.
    pub fn bar() -> Rgba {
        c(pal().bar)
    }
    /// Inputs, code editor, lists.
    pub fn well() -> Rgba {
        c(pal().well)
    }
    /// Buttons, menus, dialogs.
    pub fn raised() -> Rgba {
        c(pal().raised)
    }
    pub fn hover() -> Rgba {
        c(pal().hover)
    }
    /// Pressed, or the "on" state of a toggle.
    pub fn active() -> Rgba {
        c(pal().active)
    }
    /// Hairlines between regions.
    pub fn border() -> Rgba {
        c(pal().border)
    }
    /// Control outlines.
    pub fn border_strong() -> Rgba {
        c(pal().border_strong)
    }

    // ---- text ------------------------------------------------------------------------------
    pub fn text() -> Rgba {
        c(pal().text)
    }
    pub fn text_muted() -> Rgba {
        c(pal().text_muted)
    }
    /// Hints, placeholders, units, disabled content.
    pub fn text_faint() -> Rgba {
        c(pal().text_faint)
    }

    // ---- accent ----------------------------------------------------------------------------
    /// Selection marks, links, active tab, focus ring.
    pub fn accent() -> Rgba {
        c(pal().accent)
    }
    /// Primary button, slider fill, switch on.
    pub fn accent_fill() -> Rgba {
        c(pal().accent_fill)
    }
    /// Text and icons on `accent_fill`.
    pub fn on_accent() -> Rgba {
        c(pal().on_accent)
    }
    /// Selected row tint.
    pub fn accent_soft() -> Rgba {
        c_a(pal().accent, pal().accent_soft_alpha)
    }
    /// Text selection.
    pub fn selection() -> Rgba {
        c_a(pal().accent, pal().selection_alpha)
    }

    // ---- semantic --------------------------------------------------------------------------
    pub fn error() -> Rgba {
        c(pal().error)
    }
    pub fn warning() -> Rgba {
        c(pal().warning)
    }
    pub fn ok() -> Rgba {
        c(pal().ok)
    }
    pub fn info() -> Rgba {
        c(pal().info)
    }

    // ---- floating --------------------------------------------------------------------------
    /// Behind dialogs.
    pub fn scrim() -> Rgba {
        c_a(pal().scrim, pal().scrim_alpha)
    }
    /// Floating bars over the viewport: `bar` at 92%.
    pub fn overlay() -> Rgba {
        with_alpha(Self::bar(), 0.92)
    }
    pub fn shadow() -> Rgba {
        c_a(pal().shadow, pal().shadow_alpha)
    }
    /// The one shadow menus, dialogs and floating bars cast: 0 8 px offset, 24 px blur.
    pub fn box_shadow() -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: Self::shadow().into(),
            offset: point(px(0.), px(8.)),
            blur_radius: px(24.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// A text-colour wash for faint structure (grid lines, current-line highlight).
    pub fn wash(alpha: f32) -> Rgba {
        with_alpha(Self::text(), alpha)
    }

    // ---- syntax (code editor) ----------------------------------------------------------------
    pub fn syn_keyword() -> Hsla {
        c(pal().syn_keyword).into()
    }
    pub fn syn_number() -> Hsla {
        c(pal().syn_number).into()
    }
    pub fn syn_string() -> Hsla {
        c(pal().syn_string).into()
    }
    pub fn syn_comment() -> Hsla {
        c(pal().syn_comment).into()
    }
    pub fn syn_call() -> Hsla {
        c(pal().syn_call).into()
    }
    pub fn syn_plain() -> Hsla {
        Self::text().into()
    }

    // ---- sketch canvas ---------------------------------------------------------------------
    /// Canvas background.
    pub fn sk_bg() -> Rgba {
        Self::well()
    }
    /// Grid line, minor (3% of `text`).
    pub fn sk_grid() -> Rgba {
        Self::wash(0.03)
    }
    /// Grid line, every fifth (8% of `text`).
    pub fn sk_grid_major() -> Rgba {
        Self::wash(0.08)
    }
    /// Geometry that still has freedom.
    pub fn sk_under() -> Rgba {
        Self::accent()
    }
    /// Fully constrained geometry.
    pub fn sk_full() -> Rgba {
        Self::text()
    }
    /// Conflicting or failed constraints.
    pub fn sk_conflict() -> Rgba {
        Self::error()
    }
    /// Construction geometry (drawn dashed).
    pub fn sk_construction() -> Rgba {
        Self::warning()
    }
    /// Selected entities.
    pub fn sk_selected() -> Rgba {
        Self::accent_fill()
    }
    /// The entity under the pointer.
    pub fn sk_hover() -> Rgba {
        with_alpha(Self::accent_fill(), 0.6)
    }
    /// Rubber-band preview of the entity being drawn.
    pub fn sk_preview() -> Rgba {
        with_alpha(Self::accent(), 0.8)
    }
    /// Dimension lines and arrows.
    pub fn sk_dim() -> Rgba {
        Self::text_muted()
    }

    // ---- gizmo -----------------------------------------------------------------------------
    /// Hue of axis `i` (0 = X, 1 = Y, 2 = Z).
    pub fn axis(i: usize) -> Rgba {
        c(AXIS[i.min(2)])
    }
    /// Letter on a filled axis ball.
    pub fn on_axis() -> Rgba {
        c(ON_AXIS)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(v: f64) -> f64 {
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }
    fn rgb3(v: u32) -> [f64; 3] {
        [(v >> 16) & 255, (v >> 8) & 255, v & 255].map(|x| x as f64 / 255.0)
    }
    fn luma(c: [f64; 3]) -> f64 {
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    }
    fn ratio(a: [f64; 3], b: [f64; 3]) -> f64 {
        let (la, lb) = (luma(a), luma(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }
    fn over(fg: u32, a: f32, bg: u32) -> [f64; 3] {
        let (f, b) = (rgb3(fg), rgb3(bg));
        [0, 1, 2].map(|i| f[i] * a as f64 + b[i] * (1.0 - a as f64))
    }

    /// Every text token on every surface it is drawn on, both themes, 4.5:1.
    #[test]
    fn text_tokens_meet_4_5_on_their_surfaces() {
        for (name, p) in [("dark", &DARK), ("light", &LIGHT)] {
            let mut bad = vec![];
            let mut chk = |what: &str, fg: [f64; 3], bg: [f64; 3]| {
                let r = ratio(fg, bg);
                if r < 4.5 {
                    bad.push(format!("{name}: {what} {r:.2}"));
                }
            };
            let all = [
                ("bg", p.bg),
                ("panel", p.panel),
                ("bar", p.bar),
                ("well", p.well),
                ("raised", p.raised),
                ("hover", p.hover),
            ];
            // Primary and secondary text sit on every surface (and on the active fill: segmented
            // control's chosen segment, "on" toggle pills).
            for (s, bgc) in all.iter().chain([("active", p.active)].iter()) {
                chk(&format!("text on {s}"), rgb3(p.text), rgb3(*bgc));
            }
            for (s, bgc) in &all {
                chk(&format!("text_muted on {s}"), rgb3(p.text_muted), rgb3(*bgc));
            }
            // Hints, placeholders and units: panels, bars, wells (disabled content is exempt).
            for (s, bgc) in [("panel", p.panel), ("bar", p.bar), ("well", p.well)] {
                chk(&format!("text_faint on {s}"), rgb3(p.text_faint), rgb3(bgc));
            }
            // Accent and semantic colours as text or marks on panels, bars, wells, menus.
            for (s, bgc) in [("panel", p.panel), ("bar", p.bar), ("well", p.well), ("raised", p.raised)] {
                for (t, fg) in [
                    ("accent", p.accent),
                    ("error", p.error),
                    ("warning", p.warning),
                    ("ok", p.ok),
                    ("info", p.info),
                ] {
                    chk(&format!("{t} on {s}"), rgb3(fg), rgb3(bgc));
                }
            }
            // Selected rows: text over the accent tint, on panel, well, raised.
            for (s, bgc) in [("panel", p.panel), ("well", p.well), ("raised", p.raised)] {
                let tint = over(p.accent, p.accent_soft_alpha, bgc);
                chk(&format!("text on accent_soft/{s}"), rgb3(p.text), tint);
                // Secondary text in a selected row: lists live on panels and wells, not in menus.
                if s != "raised" {
                    chk(&format!("text_muted on accent_soft/{s}"), rgb3(p.text_muted), tint);
                }
                let sel = over(p.accent, p.selection_alpha, bgc);
                chk(&format!("text on selection/{s}"), rgb3(p.text), sel);
            }
            chk("on_accent on accent_fill", rgb3(p.on_accent), rgb3(p.accent_fill));
            // Code: syntax colours on the well.
            for (t, fg) in [
                ("keyword", p.syn_keyword),
                ("number", p.syn_number),
                ("string", p.syn_string),
                ("comment", p.syn_comment),
                ("call", p.syn_call),
            ] {
                chk(&format!("syntax {t} on well"), rgb3(fg), rgb3(p.well));
            }
            assert!(bad.is_empty(), "contrast below 4.5:1:\n{}", bad.join("\n"));
        }
        // The axis letter on each filled gizmo ball.
        for (i, a) in AXIS.iter().enumerate() {
            let r = ratio(rgb3(ON_AXIS), rgb3(*a));
            assert!(r >= 4.5, "axis {i}: {r:.2}");
        }
    }

    #[test]
    fn control_marks_meet_3_to_1_on_their_surfaces() {
        // Non-text: control outlines against their surface, the primary fill against the panel.
        for (name, p) in [("dark", &DARK), ("light", &LIGHT)] {
            assert!(ratio(rgb3(p.accent_fill), rgb3(p.panel)) >= 3.0, "{name}: accent_fill");
            assert!(ratio(rgb3(p.accent), rgb3(p.well)) >= 3.0, "{name}: focus ring");
        }
    }

    #[test]
    fn mode_resolves_against_the_os_only_for_system() {
        Theme::set_mode(ThemeMode::System);
        Theme::set_os_appearance(WindowAppearance::Light);
        assert!(!Theme::is_dark());
        Theme::set_os_appearance(WindowAppearance::VibrantDark);
        assert!(Theme::is_dark());
        Theme::set_mode(ThemeMode::Light);
        assert!(!Theme::is_dark());
        assert_eq!(Theme::bg(), rgb(0xe9ebee));
        Theme::set_mode(ThemeMode::Dark);
        assert_eq!(Theme::bg(), rgb(0x131518));
        Theme::set_mode(ThemeMode::System);
        assert_eq!(ThemeMode::parse("Dark"), Some(ThemeMode::Dark));
        assert_eq!(ThemeMode::parse("nope"), None);
    }
}
