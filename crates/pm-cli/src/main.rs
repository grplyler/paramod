//! `pm` headless CLI: build, check, params, motion, bench, mcp.
use anyhow::{Context, Result, bail};
use pm_core::Severity;
use pm_engine::{Engine, ExportFormat, ViewPreset};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "pm: paramod command line

usage:
  pm build <file.pmod> --out <dir> [--step] [--stl] [--pdf] [--svg] [--png] [--sheet <name>] [--section <cut>]
      Write exports to <dir>. With no format flag: step, pdf and png.
      --sheet sets the paper for drawings with no `sheet` line: Letter (default), Tabloid,
      A4, A3, A2, A1, ArchC, ArchD.
      --section cuts the PNG: AXIS=OFFSET in model units, like x=12.5, plus optional ,flip ,nocaps
      ,hatch (flip hides the other side).
  pm motion <file.pmod> --out <dir> [--study <name>] [--frames N] [--gif] [--view <v>] [--size WxH]
            [--section <cut>]
      Solve a motion study and write rendered frames (<study>-0000.png ...), N evenly spaced
      (default: all, at most 120); --gif also writes <study>.gif. View: front back left right top
      bottom iso (default iso); size defaults to 640x480.
  pm bench <file.pmod>     Print build, motion solve and render timings.
  pm check <file.pmod>     Print diagnostics and a model summary; exit 1 on errors.
  pm params <file.pmod>    List the model's params.
  pm mcp [file.pmod]       Serve MCP over stdio (for Claude Code and other agents).";

fn diagnostics(e: &Engine, src_name: &str) -> usize {
    let mut errors = 0;
    for d in e.diagnostics() {
        let sev = match d.severity {
            Severity::Error => {
                errors += 1;
                "error"
            }
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        if d.line > 0 {
            eprintln!("{src_name}:{}:{}: {sev}: {}", d.line, d.col, d.message);
        } else {
            eprintln!("{src_name}: {sev}: {}", d.message);
        }
    }
    errors
}

fn open(file: &str) -> Result<Engine> {
    Engine::open(Path::new(file)).with_context(|| format!("cannot read {file}"))
}

fn print_summary(e: &Engine) {
    let s = e.summary();
    println!(
        "{} part(s), unit {}, bounds {:?} .. {:?}, {} error(s), {} warning(s)",
        s.parts.len(),
        s.unit,
        s.bounds_min.map(|v| (v * 1000.0).round() / 1000.0),
        s.bounds_max.map(|v| (v * 1000.0).round() / 1000.0),
        s.errors,
        s.warnings
    );
    for p in &s.parts {
        let name = if p.path.is_empty() { p.name.clone() } else { format!("{}/{}", p.path.join("/"), p.name) };
        println!("  {} [{}] {} tris, size {:.2} x {:.2} x {:.2}, volume {:.2}", name, p.backend, p.triangles, p.size[0], p.size[1], p.size[2], p.volume);
    }
}

fn cmd_build(args: &[String]) -> Result<ExitCode> {
    let mut file = None;
    let mut out = PathBuf::from(".");
    let mut fmts: Vec<ExportFormat> = vec![];
    let mut sheet = None;
    let mut section = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" | "-o" => out = PathBuf::from(it.next().context("--out needs a directory")?),
            "--step" => fmts.push(ExportFormat::Step),
            "--stl" => fmts.push(ExportFormat::Stl),
            "--pdf" => fmts.push(ExportFormat::Pdf),
            "--svg" => fmts.push(ExportFormat::Svg),
            "--png" => fmts.push(ExportFormat::Png),
            "--sheet" => {
                let n = it.next().context("--sheet needs a size name")?;
                sheet = Some(pm_core::SheetSize::parse(n).with_context(|| format!("unknown sheet `{n}` (Letter Tabloid A4 A3 A2 A1 ArchC ArchD)"))?);
            }
            "--section" => section = Some(pm_engine::parse_section(it.next().context("--section needs AXIS=OFFSET")?)?),
            f if f.starts_with('-') => bail!("unknown option {f}\n\n{USAGE}"),
            f => file = Some(f.to_string()),
        }
    }
    let file = file.context("build needs a .pmod file")?;
    if fmts.is_empty() {
        fmts = vec![ExportFormat::Step, ExportFormat::Pdf, ExportFormat::Png];
    }
    let mut e = open(&file)?;
    if let Some(s) = sheet {
        e.set_default_sheet(s);
    }
    if diagnostics(&e, &file) > 0 {
        eprintln!("not exporting: the model has errors");
        return Ok(ExitCode::from(1));
    }
    std::fs::create_dir_all(&out)?;
    let stem = Path::new(&file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "model".into());
    let mut failed = false;
    for f in fmts {
        let ext = match f {
            ExportFormat::Step => "step",
            ExportFormat::Stl => "stl",
            ExportFormat::Pdf => "pdf",
            ExportFormat::Svg => "svg",
            ExportFormat::Png => "png",
        };
        let path = out.join(format!("{stem}.{ext}"));
        let done = match (f, section) {
            (ExportFormat::Png, Some(sec)) => e.render_png_at(ViewPreset::Iso, 1600, 1200, None, Some(sec)).and_then(|b| Ok(std::fs::write(&path, b)?)).map(|_| vec![path.clone()]),
            _ => e.export_to(f, None, &path),
        };
        match done {
            Ok(paths) => paths.iter().for_each(|p| println!("wrote {}", p.display())),
            Err(err) => {
                eprintln!("{ext}: {err}");
                failed = true;
            }
        }
    }
    Ok(if failed { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

fn cmd_check(args: &[String]) -> Result<ExitCode> {
    let file = args.first().context("check needs a .pmod file")?;
    let e = open(file)?;
    let errors = diagnostics(&e, file);
    print_summary(&e);
    Ok(if errors > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

fn cmd_params(args: &[String]) -> Result<ExitCode> {
    let file = args.first().context("params needs a .pmod file")?;
    let e = open(file)?;
    for p in e.params() {
        let kind = match &p.kind {
            pm_core::ParamKind::Number { min, max, .. } => match (min, max) {
                (Some(a), Some(b)) => format!("number {a}..{b}"),
                _ => "number".into(),
            },
            pm_core::ParamKind::Bool => "bool".into(),
            pm_core::ParamKind::Choice(c) => format!("choice {}", c.join("|")),
            pm_core::ParamKind::Text => "text".into(),
        };
        let v = match &p.value {
            pm_core::Value::Num(n) => n.to_string(),
            pm_core::Value::Bool(b) => b.to_string(),
            pm_core::Value::Str(s) => format!("{s:?}"),
        };
        println!("{} = {v}  [{kind}]  {}", p.name, p.doc);
    }
    Ok(if diagnostics(&e, file) > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

fn parse_view(s: &str) -> Result<ViewPreset> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "front" => ViewPreset::Front,
        "back" => ViewPreset::Back,
        "left" => ViewPreset::Left,
        "right" => ViewPreset::Right,
        "top" => ViewPreset::Top,
        "bottom" => ViewPreset::Bottom,
        "iso" => ViewPreset::Iso,
        o => bail!("unknown view `{o}` (front back left right top bottom iso)"),
    })
}

fn cmd_motion(args: &[String]) -> Result<ExitCode> {
    let (mut file, mut out, mut study, mut frames, mut gif) = (None, PathBuf::from("."), String::new(), None::<usize>, false);
    let (mut view, mut size, mut section) = (ViewPreset::Iso, (640u32, 480u32), None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" | "-o" => out = PathBuf::from(it.next().context("--out needs a directory")?),
            "--study" => study = it.next().context("--study needs a name")?.clone(),
            "--frames" => frames = Some(it.next().context("--frames needs a count")?.parse().context("--frames needs a whole number")?),
            "--gif" => gif = true,
            "--view" => view = parse_view(it.next().context("--view needs a name")?)?,
            "--size" => {
                let v = it.next().context("--size needs WxH")?;
                let (w, h) = v.split_once(['x', 'X']).context("--size needs WxH, like 640x480")?;
                size = (w.parse().context("bad width")?, h.parse().context("bad height")?);
            }
            "--section" => section = Some(pm_engine::parse_section(it.next().context("--section needs AXIS=OFFSET")?)?),
            f if f.starts_with('-') => bail!("unknown option {f}\n\n{USAGE}"),
            f => file = Some(f.to_string()),
        }
    }
    let file = file.context("motion needs a .pmod file")?;
    let e = open(&file)?;
    if diagnostics(&e, &file) > 0 {
        eprintln!("not running: the model has errors");
        return Ok(ExitCode::from(1));
    }
    let r = e.run_motion(&study)?;
    println!("study `{}` of mechanism `{}`: {} frames, mobility {}, solved in {:.1} ms, max residual {:.2e}", r.study.name, r.mechanism, r.frames.len(), r.mobility, r.solve_ms, r.max_residual);
    for n in &r.notes {
        eprintln!("note: {n}");
    }
    let total = r.frames.len();
    let n = frames.unwrap_or(total.min(120)).clamp(1, total);
    let idx: Vec<usize> = (0..n).map(|k| if n == 1 { 0 } else { k * (total - 1) / (n - 1) }).collect();
    std::fs::create_dir_all(&out)?;
    let stem: String = r.study.name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let mut kept = vec![];
    e.render_motion_frames(view, size.0, size.1, &r, &idx, section, |i, f| {
        let p = out.join(format!("{stem}-{i:04}.png"));
        std::fs::write(&p, pm_render::encode_png(&f)?)?;
        if gif {
            kept.push(f);
        }
        Ok(())
    })?;
    println!("wrote {n} frame(s) to {}", out.display());
    if gif {
        // Playback rate follows the sampled frames: N frames over the study's duration.
        let fps = if total > 1 && n > 1 { (n - 1) as f64 / r.study.duration.max(1e-9) } else { r.study.fps };
        let p = out.join(format!("{stem}.gif"));
        std::fs::write(&p, pm_engine::encode_gif(&kept, fps)?)?;
        println!("wrote {}", p.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_bench(args: &[String]) -> Result<ExitCode> {
    let file = args.first().context("bench needs a .pmod file")?;
    let src = std::fs::read_to_string(file).with_context(|| format!("cannot read {file}"))?;
    let t = std::time::Instant::now();
    let mut e = Engine::new();
    e.set_source(src);
    let build = t.elapsed();
    let errors = diagnostics(&e, file);
    let s = e.summary();
    println!("build:   {:>9.1} ms  ({} parts, {} triangles, {} error(s))", build.as_secs_f64() * 1e3, s.parts.len(), s.parts.iter().map(|p| p.triangles).sum::<usize>(), errors);
    for (mech, st) in e.motions() {
        let t = std::time::Instant::now();
        match e.run_motion(&st.name) {
            Ok(r) => println!(
                "motion:  {:>9.1} ms  study `{}` ({mech}): {} frames, {} study, mobility {}, residual {:.2e}, wall {:.1} ms",
                r.solve_ms,
                st.name,
                r.frames.len(),
                if st.kind == pm_core::StudyKind::Dynamic { "dynamic" } else { "kinematic" },
                r.mobility,
                r.max_residual,
                t.elapsed().as_secs_f64() * 1e3
            ),
            Err(err) => println!("motion:  study `{}` failed: {err}", st.name),
        }
    }
    let t = std::time::Instant::now();
    match e.render_png(ViewPreset::Iso, 960, 720) {
        Ok(_) => println!("render:  {:>9.1} ms  960x720 iso PNG (includes renderer start-up)", t.elapsed().as_secs_f64() * 1e3),
        Err(err) => println!("render:  failed: {err}"),
    }
    if let Some((_, st)) = e.motions().first() {
        let r = e.run_motion(&st.name)?;
        let n = r.frames.len().min(10);
        let idx: Vec<usize> = (0..n).map(|k| if n <= 1 { 0 } else { k * (r.frames.len() - 1) / (n - 1) }).collect();
        let t = std::time::Instant::now();
        let mut ok = 0;
        if e.render_motion_frames(ViewPreset::Iso, 640, 480, &r, &idx, None, |_, _| {
            ok += 1;
            Ok(())
        })
        .is_ok()
        {
            println!("frames:  {:>9.1} ms  {ok} frames at 640x480 ({:.1} ms each, one renderer)", t.elapsed().as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3 / ok.max(1) as f64);
        }
    }
    Ok(if errors > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

fn cmd_mcp(args: &[String]) -> Result<ExitCode> {
    let e = match args.first() {
        Some(f) => open(f)?,
        None => Engine::new(),
    };
    pm_mcp::serve_stdio(e.shared())?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("build") => cmd_build(&args[1..]),
        Some("check") => cmd_check(&args[1..]),
        Some("params") => cmd_params(&args[1..]),
        Some("motion") => cmd_motion(&args[1..]),
        Some("bench") => cmd_bench(&args[1..]),
        Some("mcp") => cmd_mcp(&args[1..]),
        Some("-h" | "--help" | "help") | None => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        Some(o) => Err(anyhow::anyhow!("unknown command `{o}`\n\n{USAGE}")),
    };
    r.unwrap_or_else(|e| {
        eprintln!("pm: {e:#}");
        ExitCode::from(2)
    })
}
