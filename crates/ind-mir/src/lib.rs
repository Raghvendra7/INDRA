//! Mid-level IR (MIR) and AST-to-MIR lowering for IND-RA.

pub mod ir;
pub mod lower;

pub use ir::*;
pub use lower::lower;

#[cfg(test)]
mod tests {
    use super::lower;
    use ind_syntax::parse;
    use std::fs;
    use std::path::Path;

    #[test]
    fn lowers_all_conformance_programs_to_mir() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance");
        for entry in fs::read_dir(&dir).expect("read conformance dir") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("ind") {
                continue;
            }
            let src = fs::read_to_string(&path).expect("read .ind");
            let ast = parse(&src).expect("parse");
            let mir = lower(&ast).expect("lower to MIR");
            assert!(
                mir.functions.iter().any(|f| f.name == "main"),
                "missing main in {}",
                path.display()
            );
        }
    }
}
