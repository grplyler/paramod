use super::*;
use std::time::Instant;

pub(super) fn spec() -> ToolSpec {
    ToolSpec {
        name: "build_and_validate",
        description: "Optionally replace source, then return diagnostics, part quality, sampled interference and clearance, a motion report (first study by default) and an optional PNG. Samples can miss small or transient overlaps. Errors never report old geometry.",
        input_schema: json!({"type":"object","properties":{
            "source":{"type":"string","description":"Complete new Pmod source. Omit to check the current build."},
            "clearance":{"type":"number","minimum":0,"description":"Required gap in model units, 0 permits contact"},
            "samples":{"type":"integer","minimum":2,"maximum":241,"description":"Evenly spaced poses to check, default 9"},
            "study":{"type":"string","description":"Study to solve and sample, defaults to first if present"},
            "preview":{"type":"boolean","description":"Include PNG, default true"},
            "view":{"type":"string","enum":VIEWS},
            "width":{"type":"integer","minimum":64,"maximum":2048},
            "height":{"type":"integer","minimum":64,"maximum":2048}
        }}),
        mutates: true,
    }
}

pub(super) fn run(engine: &SharedEngine, args: &Json) -> Result<ToolOutput, String> {
    let view = parse_view(args.get("view").and_then(Json::as_str).unwrap_or("iso"))?;
    let clearance = args
        .get("clearance")
        .map(Json::as_f64)
        .unwrap_or(Some(0.0))
        .filter(|n| *n >= 0.0)
        .ok_or("clearance must be a non-negative number")?;
    let samples = dim_arg(args, "samples", 9, 2, 241) as usize;
    let preview = args.get("preview").and_then(Json::as_bool).unwrap_or(true);
    let mut e = lock(engine);
    let before = e.mesh_builds();
    let start = Instant::now();
    if args.get("source").is_some() {
        e.set_source(str_arg(args, "source")?);
    }
    let mut report = json!({"diagnostics":e.diagnostics(),"definitions_built":e.mesh_builds()-before,
        "build_ms":round3(start.elapsed().as_secs_f64()*1000.0)});
    if e.diagnostics().iter().any(|d| d.severity == Severity::Error) {
        report["status"] = json!("source_error");
        return Ok(ToolOutput::err(report.to_string()));
    }
    let summary = e.summary();
    let empty = summary.parts.is_empty() || summary.parts.iter().any(|p| p.triangles == 0);
    report["quality"] = json!({"all_brep": !empty && summary.parts.iter().all(|p|p.backend=="brep"),
        "faceted_parts":summary.parts.iter().enumerate().filter(|(_,p)|p.backend=="sdf").map(|(i,_)|i).collect::<Vec<_>>(),
        "empty_parts":summary.parts.iter().enumerate().filter(|(_,p)|p.triangles==0).map(|(i,_)|i).collect::<Vec<_>>()});
    report["model"] = json!(summary);
    if empty {
        report["status"] = json!("missing_geometry");
        return Ok(ToolOutput::err(report.to_string()));
    }
    let mut error = false;
    let motion = if !e.motions().is_empty() || args.get("study").is_some() {
        let study = args.get("study").and_then(Json::as_str).unwrap_or("");
        match e.run_motion(study) {
            Ok(r) => {
                report["motion"] = motion_report(&e, &r, 5, None)?;
                Some(r)
            }
            Err(err) => {
                report["motion_error"] = json!(err.to_string());
                error = true;
                None
            }
        }
    } else {
        None
    };
    let check = crate::clearance::check(&e, motion.as_deref(), samples, clearance);
    report["status"] = json!(if error {
        "motion_error"
    } else if check["interferences"] != 0 || check["clearance_violations"] != 0 {
        "conflicts"
    } else if check["incomplete"] == true {
        "incomplete"
    } else {
        "no_sampled_conflicts"
    });
    report["clearance"] = check;
    let mut image_png = None;
    if preview {
        let (w, h) = (dim_arg(args, "width", 640, 64, 2048), dim_arg(args, "height", 480, 64, 2048));
        match e.render_png(view, w, h) {
            Ok(png) => image_png = Some(png),
            Err(err) => report["preview_error"] = json!(err.to_string()),
        }
    }
    Ok(ToolOutput { text: report.to_string(), image_png, is_error: error })
}
