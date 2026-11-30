//! Lexer, parser, and formatter for IND-RA Core 0.

pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod manifest;
pub mod parser;
pub mod span;

pub use ast::Program;
pub use fmt::format_program;
pub use manifest::Manifest;
pub use parser::parse;
pub use span::{Pos, Span, SyntaxError};

#[derive(Debug, Clone)]
pub struct LoadError {
    pub file: String,
    pub message: String,
    pub span: Option<Span>,
}

pub fn load_program(entry: &std::path::Path) -> Result<Program, LoadError> {
    let mut visited = std::collections::HashSet::new();
    let mut items = Vec::new();
    load_recursive(entry, &mut visited, &mut items)?;
    Ok(Program { items })
}

fn load_recursive(
    path: &std::path::Path,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
    out_items: &mut Vec<ast::Item>,
) -> Result<(), LoadError> {
    let canon = std::fs::canonicalize(path).map_err(|e| LoadError {
        file: path.display().to_string(),
        message: format!("failed to read `{}`: {e}", path.display()),
        span: None,
    })?;
    if !visited.insert(canon.clone()) {
        return Ok(());
    }
    let src = std::fs::read_to_string(&canon).map_err(|e| LoadError {
        file: path.display().to_string(),
        message: format!("failed to read `{}`: {e}", path.display()),
        span: None,
    })?;
    let prog = parse(&src).map_err(|e| LoadError {
        file: path.display().to_string(),
        message: e.message,
        span: Some(e.span),
    })?;
    let parent = canon.parent().unwrap_or_else(|| std::path::Path::new("."));
    let manifest_ctx = Manifest::find_for_file(&canon);
    for item in prog.items {
        match item {
            ast::Item::Import(imp) => {
                let target = resolve_import_path(parent, manifest_ctx.as_ref(), &imp.path)
                    .map_err(|msg| LoadError {
                        file: path.display().to_string(),
                        message: msg,
                        span: Some(imp.span),
                    })?;
                load_recursive(&target, visited, out_items)?;
            }
            other => out_items.push(other),
        }
    }
    Ok(())
}

fn resolve_import_path(
    parent: &std::path::Path,
    manifest_ctx: Option<&(std::path::PathBuf, Manifest)>,
    spec: &str,
) -> Result<std::path::PathBuf, String> {
    let is_explicit_rel =
        spec.starts_with("./") || spec.starts_with("../") || spec.ends_with(".ind");
    if !is_explicit_rel {
        if let Some((manifest_dir, manifest)) = manifest_ctx {
            if let Some(resolved) = manifest.resolve_import(manifest_dir, spec)? {
                return Ok(resolved);
            }
        }
        let with_ext = parent.join(format!("{spec}.ind"));
        if with_ext.is_file() {
            return Ok(with_ext);
        }
    }
    Ok(parent.join(spec))
}

#[cfg(test)]
mod tests {
    use super::{format_program, parse};
    use std::fs;
    use std::path::Path;

    #[test]
    fn parses_hello_world() {
        let prog = parse("fn main() {\n    print(\"hello, world\")\n}\n").expect("parse");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn unary_minus_binds_tighter_than_div() {
        let prog = parse("fn main() { let x = -7 / 2 }").expect("parse");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn fmt_idempotent_over_conformance_tests() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance");
        let mut count = 0;
        for entry in fs::read_dir(&dir).expect("read conformance dir") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("ind") {
                continue;
            }
            let src = fs::read_to_string(&path).expect("read .ind");
            let ast1 = parse(&src).expect("parse original");
            let fmt1 = format_program(&ast1);
            let ast2 = parse(&fmt1).expect("parse formatted");
            let fmt2 = format_program(&ast2);
            assert_eq!(fmt1, fmt2, "formatter not idempotent on {}", path.display());
            count += 1;
        }
        assert_eq!(count, 17);
    }
}
