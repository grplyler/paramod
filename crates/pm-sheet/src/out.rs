//! SVG and PDF writers. PDF is hand-rolled: standard Helvetica fonts, vector paths, real text.
use crate::canvas::{Align, Item};
use crate::font::{text_w, win_byte};
use std::fmt::Write as _;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn num(v: f64) -> String {
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.to_string() }
}

/// `w_mm` x `h_mm` is the paper; items are in layout units, `k` paper mm each.
pub fn svg(w_mm: f64, h_mm: f64, k: f64, items: &[Item]) -> String {
    let (w, h) = (w_mm / k, h_mm / k);
    let mut o = String::new();
    let _ = write!(
        o,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}mm\" height=\"{}mm\" viewBox=\"0 0 {} {}\">\n",
        num(w_mm),
        num(h_mm),
        num(w),
        num(h)
    );
    let _ = writeln!(o, "<rect width=\"{}\" height=\"{}\" fill=\"#fff\"/>", num(w), num(h));
    let _ = writeln!(o, "<g stroke-linecap=\"butt\" stroke-linejoin=\"round\" fill=\"none\" stroke=\"#000\">");
    for it in items {
        match it {
            Item::Line { a, b, w: lw, dash, gray } => {
                let g = (*gray * 255.0).round() as u8;
                let _ = write!(
                    o,
                    "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke-width=\"{}\"",
                    num(a[0]),
                    num(h - a[1]),
                    num(b[0]),
                    num(h - b[1]),
                    num(*lw)
                );
                if g != 0 {
                    let _ = write!(o, " stroke=\"#{g:02x}{g:02x}{g:02x}\"");
                }
                if !dash.is_empty() {
                    let d: Vec<String> = dash.iter().map(|v| num(*v)).collect();
                    let _ = write!(o, " stroke-dasharray=\"{}\"", d.join(" "));
                }
                o.push_str("/>\n");
            }
            Item::Poly { pts, fill } => {
                let g = (*fill * 255.0).round() as u8;
                let p: Vec<String> = pts.iter().map(|p| format!("{},{}", num(p[0]), num(h - p[1]))).collect();
                let _ = writeln!(o, "<polygon points=\"{}\" fill=\"#{g:02x}{g:02x}{g:02x}\" stroke=\"none\"/>", p.join(" "));
            }
            Item::Text { x, y, s, size, bold, align } => {
                let anchor = match align {
                    Align::L => "start",
                    Align::C => "middle",
                    Align::R => "end",
                };
                let _ = writeln!(
                    o,
                    "<text x=\"{}\" y=\"{}\" font-size=\"{}\" text-anchor=\"{}\" font-family=\"Helvetica, Arial, sans-serif\"{} fill=\"#000\" stroke=\"none\">{}</text>",
                    num(*x),
                    num(h - y),
                    num(*size),
                    anchor,
                    if *bold { " font-weight=\"bold\"" } else { "" },
                    esc(s)
                );
            }
        }
    }
    o.push_str("</g>\n</svg>\n");
    o
}

const PT: f64 = 72.0 / 25.4;

fn content(items: &[Item], k: f64) -> Vec<u8> {
    let mut o: Vec<u8> = Vec::new();
    let push = |o: &mut Vec<u8>, s: String| o.extend_from_slice(s.as_bytes());
    push(&mut o, format!("q {:.6} 0 0 {:.6} 0 0 cm 1 J 1 j\n", PT * k, PT * k));
    for it in items {
        match it {
            Item::Line { a, b, w: lw, dash, gray } => {
                let d: Vec<String> = dash.iter().map(|v| num(*v)).collect();
                push(
                    &mut o,
                    format!(
                        "{} w {} G [{}] 0 d {} {} m {} {} l S\n",
                        num(*lw),
                        num(*gray as f64),
                        d.join(" "),
                        num(a[0]),
                        num(a[1]),
                        num(b[0]),
                        num(b[1])
                    ),
                );
            }
            Item::Poly { pts, fill } if pts.len() >= 3 => {
                let mut s = format!("{} g ", num(*fill as f64));
                for (i, p) in pts.iter().enumerate() {
                    let _ = write!(s, "{} {} {} ", num(p[0]), num(p[1]), if i == 0 { "m" } else { "l" });
                }
                s.push_str("h f\n");
                push(&mut o, s);
            }
            _ => {}
        }
    }
    for it in items {
        if let Item::Text { x, y, s, size, bold, align } = it {
            let tw = text_w(s, *size, *bold);
            let x0 = match align {
                Align::L => *x,
                Align::C => x - tw / 2.0,
                Align::R => x - tw,
            };
            push(&mut o, format!("0 g BT /{} {} Tf {} {} Td (", if *bold { "F2" } else { "F1" }, num(*size), num(x0), num(*y)));
            for c in s.chars() {
                match win_byte(c) {
                    b @ (b'(' | b')' | b'\\') => {
                        o.push(b'\\');
                        o.push(b);
                    }
                    b => o.push(b),
                }
            }
            o.extend_from_slice(b") Tj ET\n");
        }
    }
    o.extend_from_slice(b"Q\n");
    o
}

pub struct PdfPage<'a> {
    pub w_mm: f64,
    pub h_mm: f64,
    /// Paper mm per layout unit of `items`.
    pub k: f64,
    pub items: &'a [Item],
    pub title: &'a str,
}

pub fn pdf(pages: &[PdfPage]) -> Vec<u8> {
    // object numbers: 1 catalog, 2 pages, 3 F1, 4 F2, 5 info, 6 outlines, then per page (page, content), then outline items
    let n = pages.len();
    let page_obj = |i: usize| 7 + i * 2;
    let content_obj = |i: usize| 8 + i * 2;
    let item_obj = |i: usize| 7 + n * 2 + i;
    let mut objs: Vec<Vec<u8>> = Vec::new();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R /PageMode /UseOutlines /ViewerPreferences << /PrintScaling /None >> >>".to_vec());
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", page_obj(i))).collect();
    objs.push(format!("<< /Type /Pages /Count {} /Kids [{}] >>", n, kids.join(" ")).into_bytes());
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec());
    objs.push(b"<< /Title (paramod drawing) /Producer (pm-sheet) >>".to_vec());
    if n == 0 {
        objs.push(b"<< /Type /Outlines /Count 0 >>".to_vec());
    } else {
        objs.push(format!("<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>", item_obj(0), item_obj(n - 1), n).into_bytes());
    }
    for (i, p) in pages.iter().enumerate() {
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
                p.w_mm * PT,
                p.h_mm * PT,
                content_obj(i)
            )
            .into_bytes(),
        );
        let data = content(p.items, p.k);
        let mut c = format!("<< /Length {} >>\nstream\n", data.len()).into_bytes();
        c.extend_from_slice(&data);
        c.extend_from_slice(b"endstream");
        objs.push(c);
    }
    for (i, p) in pages.iter().enumerate() {
        let mut s = format!("<< /Title ({}) /Parent 6 0 R /Dest [{} 0 R /Fit]", pdf_text(p.title), page_obj(i));
        if i > 0 {
            let _ = write!(s, " /Prev {} 0 R", item_obj(i - 1));
        }
        if i + 1 < n {
            let _ = write!(s, " /Next {} 0 R", item_obj(i + 1));
        }
        s.push_str(" >>");
        objs.push(s.into_bytes());
    }
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{}\n%%EOF\n", objs.len() + 1, xref).as_bytes());
    out
}

fn pdf_text(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii() && !c.is_control()).map(|c| if matches!(c, '(' | ')' | '\\') { ' ' } else { c }).collect()
}
