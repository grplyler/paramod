//! Dimension text: decimals for mechanical sheets, feet-inches fractions for architectural ones.
use pm_core::{DraftStyle, Unit};

pub fn unit_name(u: Unit) -> &'static str {
    match u {
        Unit::Mm => "MM",
        Unit::Cm => "CM",
        Unit::M => "M",
        Unit::In => "IN",
        Unit::Ft => "FT",
    }
}

fn trimmed(v: f64, decimals: usize) -> String {
    let s = format!("{:.*}", decimals, v);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

/// `v` on the nearest multiple of `step` when it is within `tol` of it: a faceted circle, a chord
/// cut or a signed-distance mesh measures 46.99 or 100.03 where the part says 47 or 100.
fn snap(v: f64, step: f64, tol: f64) -> f64 {
    let r = (v / step).round() * step;
    if (v - r).abs() <= tol { r } else { v }
}

/// Length text in the file unit. Exact values print as they are (to the style's precision); mesh
/// noise is only snapped away when `approx` says the geometry came from a mesh.
pub fn length(v: f64, unit: Unit, style: DraftStyle, approx: bool) -> String {
    let imperial = matches!(unit, Unit::In | Unit::Ft);
    if style == DraftStyle::Architectural && imperial {
        return feet_inches(v * unit.to_mm() / 25.4);
    }
    match unit {
        Unit::Mm => {
            if !approx {
                trimmed(v, 2)
            } else if style == DraftStyle::Architectural {
                trimmed(v, 0)
            } else {
                trimmed(snap(snap(v, 0.5, 0.1), 0.05, 0.015), 2)
            }
        }
        Unit::Cm => trimmed(v, 2),
        Unit::M => trimmed(v, 3),
        Unit::In | Unit::Ft => trimmed(v, 3),
    }
}

/// Inches (any sign) as `10'-6 1/2"`, rounded to 1/16.
pub fn feet_inches(inches: f64) -> String {
    let neg = inches < 0.0;
    let sixteenths = (inches.abs() * 16.0).round() as i64;
    let (whole, frac) = (sixteenths / 16, sixteenths % 16);
    let (ft, inch) = (whole / 12, whole % 12);
    let frac_s = if frac == 0 {
        String::new()
    } else {
        let g = gcd(frac, 16);
        format!("{}/{}", frac / g, 16 / g)
    };
    let inch_s = match (inch, frac_s.is_empty()) {
        (i, true) => format!("{i}"),
        (0, false) if ft == 0 => frac_s.clone(),
        (i, false) => format!("{i} {frac_s}"),
    };
    let body = if ft > 0 { format!("{ft}'-{inch_s}\"") } else { format!("{inch_s}\"") };
    if neg { format!("-{body}") } else { body }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Standard scales (paper / model), largest first.
pub fn standard_scales(arch_imperial: bool) -> Vec<f64> {
    if arch_imperial {
        [1.0, 0.5, 0.25, 0.125, 1.0 / 12.0, 1.0 / 16.0, 1.0 / 24.0, 1.0 / 32.0, 1.0 / 48.0, 1.0 / 64.0, 1.0 / 96.0, 1.0 / 192.0].to_vec()
    } else {
        vec![
            50.0, 20.0, 10.0, 5.0, 2.0, 1.0, 0.5, 0.2, 0.1, 0.05, 0.02, 0.01, 0.005, 0.002, 0.001, 0.0005, 0.0002, 0.0001,
        ]
    }
}

/// Caption for a scale, e.g. `1:2`, `5:1`, `1/4" = 1'-0"`.
pub fn scale_text(r: f64, arch_imperial: bool) -> String {
    if arch_imperial {
        let table: [(f64, &str); 12] = [
            (1.0, "FULL SIZE"),
            (0.5, "6\" = 1'-0\""),
            (0.25, "3\" = 1'-0\""),
            (0.125, "1 1/2\" = 1'-0\""),
            (1.0 / 12.0, "1\" = 1'-0\""),
            (1.0 / 16.0, "3/4\" = 1'-0\""),
            (1.0 / 24.0, "1/2\" = 1'-0\""),
            (1.0 / 32.0, "3/8\" = 1'-0\""),
            (1.0 / 48.0, "1/4\" = 1'-0\""),
            (1.0 / 64.0, "3/16\" = 1'-0\""),
            (1.0 / 96.0, "1/8\" = 1'-0\""),
            (1.0 / 192.0, "1/16\" = 1'-0\""),
        ];
        if let Some((_, t)) = table.iter().find(|(v, _)| (v - r).abs() < r * 1e-6) {
            return (*t).to_string();
        }
    }
    if !(r.is_finite() && r > 0.0) {
        return "NTS".into();
    }
    if r >= 1.0 { format!("{}:1", trimmed(r, 2)) } else { format!("1:{}", trimmed(1.0 / r, 2)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feet_inches_fractions() {
        assert_eq!(feet_inches(126.5), "10'-6 1/2\"");
        assert_eq!(feet_inches(120.0), "10'-0\"");
        assert_eq!(feet_inches(0.5), "1/2\"");
        assert_eq!(feet_inches(3.0), "3\"");
        assert_eq!(feet_inches(11.99), "1'-0\"");
        assert_eq!(feet_inches(13.25), "1'-1 1/4\"");
    }

    #[test]
    fn decimals() {
        assert_eq!(length(12.0, Unit::Mm, DraftStyle::Mechanical, false), "12");
        assert_eq!(length(12.50, Unit::Mm, DraftStyle::Mechanical, false), "12.5");
        assert_eq!(length(1.25, Unit::In, DraftStyle::Mechanical, false), "1.25");
    }

    #[test]
    fn exact_values_are_not_snapped() {
        for style in [DraftStyle::Mechanical, DraftStyle::Architectural] {
            assert_eq!(length(12.07, Unit::Mm, style, false), "12.07");
            assert_eq!(length(46.99, Unit::Mm, style, false), "46.99");
        }
        // meshed geometry still snaps its noise
        assert_eq!(length(46.99, Unit::Mm, DraftStyle::Mechanical, true), "47");
        assert_eq!(length(100.03, Unit::Mm, DraftStyle::Mechanical, true), "100");
    }

    #[test]
    fn scale_captions() {
        assert_eq!(scale_text(0.5, false), "1:2");
        assert_eq!(scale_text(5.0, false), "5:1");
        assert_eq!(scale_text(1.0 / 48.0, true), "1/4\" = 1'-0\"");
    }
}
