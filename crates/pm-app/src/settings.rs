//! User settings kept in `~/.config/paramod/settings.toml` (the file the AI config also reads).
//! Only the keys the app owns are touched, so an `api_key` line and comments survive a save.
//!
//! `sheet_size = "A3"`: the sheet drawings use when they have no `sheet` line.
//! `theme = "system" | "light" | "dark"`: the colour theme (default `system`, follows the OS).
use crate::theme::ThemeMode;
use pm_core::SheetSize;
use std::path::PathBuf;
use std::sync::OnceLock;

const KEY: &str = "sheet_size";
const THEME_KEY: &str = "theme";

static OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Use this file instead of the real one (the self-test must not touch the user's settings).
pub fn use_file(path: PathBuf) {
    let _ = OVERRIDE.set(path);
}

pub fn path() -> Option<PathBuf> {
    if let Some(p) = OVERRIDE.get() {
        return Some(p.clone());
    }
    if let Some(p) = std::env::var_os("PARAMOD_SETTINGS") {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/paramod/settings.toml"))
}

/// The top-level `key` value in settings text (before any `[table]`), quotes and comment removed.
fn parse_key(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            break;
        }
        if let Some((k, v)) = l.split_once('=')
            && k.trim() == key
        {
            let v = v.split('#').next().unwrap_or("").trim().trim_matches(['"', '\'']);
            return Some(v.to_string());
        }
    }
    None
}

/// The `sheet_size` value in settings text (top-level only, before any `[table]`).
pub fn parse_sheet(text: &str) -> Option<SheetSize> {
    SheetSize::parse(&parse_key(text, KEY)?)
}

/// The `theme` value in settings text.
pub fn parse_theme(text: &str) -> Option<ThemeMode> {
    ThemeMode::parse(&parse_key(text, THEME_KEY)?)
}

/// The settings text with `key = "value"` set: replaced in place, or added before the first table.
fn with_key(text: &str, key: &str, value: &str) -> String {
    let new = format!("{key} = \"{value}\"");
    let mut out: Vec<String> = vec![];
    let (mut done, mut in_table) = (false, false);
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            if !done && !in_table {
                out.push(new.clone());
                done = true;
            }
            in_table = true;
        }
        let is_key = !in_table && l.split_once('=').is_some_and(|(k, _)| k.trim() == key);
        if is_key {
            if !done {
                out.push(new.clone());
                done = true;
            }
            continue;
        }
        out.push(line.to_string());
    }
    if !done {
        out.push(new);
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// The settings text with `sheet_size` set.
pub fn with_sheet(text: &str, size: SheetSize) -> String {
    with_key(text, KEY, size.name())
}

/// The settings text with `theme` set.
pub fn with_theme(text: &str, mode: ThemeMode) -> String {
    with_key(text, THEME_KEY, mode.name())
}

pub fn load_sheet() -> Option<SheetSize> {
    parse_sheet(&std::fs::read_to_string(path()?).ok()?)
}

pub fn save_sheet(size: SheetSize) -> std::io::Result<PathBuf> {
    save_with(|old| with_sheet(old, size))
}

pub fn load_theme() -> Option<ThemeMode> {
    parse_theme(&std::fs::read_to_string(path()?).ok()?)
}

pub fn save_theme(mode: ThemeMode) -> std::io::Result<PathBuf> {
    save_with(|old| with_theme(old, mode))
}

fn save_with(f: impl FnOnce(&str) -> String) -> std::io::Result<PathBuf> {
    let p = path().ok_or_else(|| std::io::Error::other("no home directory"))?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    std::fs::write(&p, f(&old))?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_key_and_ignores_tables_and_junk() {
        assert_eq!(parse_sheet("sheet_size = \"A3\"\n"), Some(SheetSize::A3));
        assert_eq!(parse_sheet("api_key = \"x\"\nsheet_size='archd' # big\n"), Some(SheetSize::ArchD));
        assert_eq!(parse_sheet("[other]\nsheet_size = \"A3\"\n"), None);
        assert_eq!(parse_sheet("sheet_size = \"Huge\"\n"), None);
        assert_eq!(parse_sheet(""), None);
    }

    #[test]
    fn writing_keeps_other_lines() {
        let t = "# mine\napi_key = \"sk-1\"\nmodel = \"m\"\n";
        let w = with_sheet(t, SheetSize::A4);
        assert_eq!(w, "# mine\napi_key = \"sk-1\"\nmodel = \"m\"\nsheet_size = \"A4\"\n");
        let w2 = with_sheet(&w, SheetSize::Tabloid);
        assert_eq!(w2, "# mine\napi_key = \"sk-1\"\nmodel = \"m\"\nsheet_size = \"Tabloid\"\n");
        assert_eq!(parse_sheet(&w2), Some(SheetSize::Tabloid));
        // before the first table, not inside it
        let t = "api_key = \"k\"\n[extra]\nx = 1\n";
        let w = with_sheet(t, SheetSize::A1);
        assert_eq!(w, "api_key = \"k\"\nsheet_size = \"A1\"\n[extra]\nx = 1\n");
        assert_eq!(with_sheet("", SheetSize::Letter), "sheet_size = \"Letter\"\n");
    }

    #[test]
    fn theme_key_round_trips_beside_the_sheet() {
        let t = "api_key = \"k\"\nsheet_size = \"A4\"\n";
        let w = with_theme(t, ThemeMode::Dark);
        assert_eq!(w, "api_key = \"k\"\nsheet_size = \"A4\"\ntheme = \"dark\"\n");
        assert_eq!(parse_theme(&w), Some(ThemeMode::Dark));
        assert_eq!(parse_sheet(&w), Some(SheetSize::A4));
        let w2 = with_theme(&w, ThemeMode::System);
        assert_eq!(parse_theme(&w2), Some(ThemeMode::System));
        assert_eq!(parse_theme("theme = \"neon\"\n"), None);
        assert_eq!(parse_theme("[x]\ntheme = \"dark\"\n"), None);
    }
}
