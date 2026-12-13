//! Embedded assets: the Lucide icon set vendored in `assets/icons/` (ISC, see its LICENSE),
//! served to gpui as `icons/<name>.svg`.
use anyhow::Result;
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        /// (name, svg) of every vendored icon.
        pub const ICONS: &[(&str, &str)] = &[
            $(($name, include_str!(concat!("../assets/icons/", $name, ".svg")))),*
        ];
    };
}

icons!(
    "monitor", "sun", "moon", "chevron-down", "chevron-right", "chevron-up", "pencil", "x", "plus",
    "minus", "trash-2", "eye", "eye-off", "panel-left", "panel-bottom", "panel-right", "check",
    "eraser", "play", "pause", "skip-back", "skip-forward", "rotate-ccw", "maximize", "circle",
    "info", "triangle-alert", "copy", "search", "ellipsis", "folder-open", "file-plus", "save",
    "download", "sliders-horizontal",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg"));
        Ok(name
            .and_then(|n| ICONS.iter().find(|(k, _)| *k == n))
            .map(|(_, svg)| Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.trim_end_matches('/') != "icons" {
            return Ok(vec![]);
        }
        Ok(ICONS.iter().map(|(n, _)| SharedString::from(format!("icons/{n}.svg"))).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_stroke_svg_and_loads_by_path() {
        for (name, svg) in ICONS {
            assert!(svg.contains("<svg") && svg.contains("stroke=\"currentColor\""), "{name}");
            assert!(svg.contains("stroke-width=\"2.25\""), "{name}: 1.5 px at 16 px");
            let got = Assets.load(&format!("icons/{name}.svg")).unwrap().unwrap();
            assert_eq!(got.as_ref(), svg.as_bytes());
        }
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
    }
}
