//! `pm` headless CLI: build, check, params, mcp.
use anyhow::{Context, Result, bail};
use pm_core::Severity;
use pm_engine::{Engine, ExportFormat};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "pm: paramod command line

usage:
  pm build <file.pmod> --out <dir> [--step] [--stl] [--pdf] [--svg] [--png] [--sheet <name>]
      Write exports to <dir>. With no format flag: step, pdf and png.
      --sheet sets the paper for drawings with no `sheet` line: Letter (default), Tabloid,
      A4, A3, A2, A1, ArchC, ArchD.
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
        match e.export_to(f, None, &out.join(format!("{stem}.{ext}"))) {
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
