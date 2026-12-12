//! The six bundled examples lay out with nothing flagged: no overlapping text, no label stuck on
//! linework, everything fits.
use std::path::Path;

fn lint_of(name: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(format!("{name}.pmod"));
    let eng = pm_engine::Engine::open(&path).expect("open example");
    let sheets = eng.sheets(None).expect("sheets");
    assert!(!sheets.is_empty());
    sheets.iter().flat_map(|s| s.lint.iter().map(|l| format!("{name}: {l}"))).collect()
}

#[test]
fn examples_lint_empty() {
    let mut all = vec![];
    for n in ["bracket", "housing", "enclosure", "gear", "wall", "pavilion"] {
        all.extend(lint_of(n));
    }
    assert!(all.is_empty(), "{all:#?}");
}
