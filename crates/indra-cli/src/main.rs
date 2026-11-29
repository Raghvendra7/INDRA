//! `indra` command line entry point.

use std::env;
use std::fs;
use std::process::{self, Command};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: indra <run|check|build|fmt> <file.ind>");
        process::exit(2);
    }

    match args[0].as_str() {
        "run" => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: indra run <file.ind> [args...]");
                process::exit(2);
            };
            cmd_run(path, &args[2..]);
        }
        "check" => {
            let mut json = false;
            let mut path: Option<&str> = None;
            for arg in &args[1..] {
                if arg == "--format=json" {
                    json = true;
                } else {
                    path = Some(arg);
                }
            }
            let Some(path) = path else {
                eprintln!("usage: indra check [--format=json] <file.ind>");
                process::exit(2);
            };
            cmd_check(path, json);
        }
        "build" => {
            let mut out_path: Option<String> = None;
            let mut path: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                if args[i] == "-o" {
                    i += 1;
                    out_path = args.get(i).cloned();
                } else {
                    path = Some(args[i].clone());
                }
                i += 1;
            }
            let Some(path) = path else {
                eprintln!("usage: indra build <file.ind> [-o <output>]");
                process::exit(2);
            };
            let exe = out_path.unwrap_or_else(|| "a.out".to_string());
            cmd_build(&path, &exe);
        }
        "fmt" => {
            let mut check_only = false;
            let mut path: Option<&str> = None;
            for arg in &args[1..] {
                if arg == "--check" {
                    check_only = true;
                } else {
                    path = Some(arg);
                }
            }
            let Some(path) = path else {
                eprintln!("usage: indra fmt [--check] <file.ind>");
                process::exit(2);
            };
            cmd_fmt(path, check_only);
        }
        "test" => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: indra test <file.ind>");
                process::exit(2);
            };
            cmd_test(path);
        }
        other => {
            eprintln!("indra: unknown subcommand `{other}`");
            process::exit(2);
        }
    }
}

fn cmd_run(path: &str, prog_args: &[String]) {
    let program = load_entry(path);
    let mir = match ind_mir::lower(&program) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    if let Err(e) = ind_interp::run_mir(&mir, prog_args) {
        if e.is_panic {
            eprintln!("panic: {}", e.message);
            process::exit(101);
        } else {
            eprintln!("error: {}", e.message);
            process::exit(1);
        }
    }
}

fn cmd_check(path: &str, json: bool) {
    let program = match ind_syntax::load_program(std::path::Path::new(path)) {
        Ok(p) => p,
        Err(e) => {
            if json {
                let span = e.span.unwrap_or_else(|| {
                    ind_syntax::Span::new(ind_syntax::Pos::new(1, 1), ind_syntax::Pos::new(1, 1))
                });
                let d = ind_types::Diagnostic::error("E0000", e.message, span);
                println!("{}", d.to_json(&e.file));
            } else if let Some(s) = e.span {
                eprintln!(
                    "{}:{}:{}: error: {}",
                    e.file, s.start.line, s.start.col, e.message
                );
            } else {
                eprintln!("error: {}", e.message);
            }
            process::exit(1);
        }
    };
    let diags = ind_types::check(&program);
    if diags.is_empty() {
        return;
    }
    for d in &diags {
        if json {
            println!("{}", d.to_json(path));
        } else {
            eprintln!(
                "{path}:{}:{}: error[{}]: {}",
                d.span.start.line, d.span.start.col, d.code, d.message
            );
        }
    }
    process::exit(1);
}

fn cmd_build(path: &str, exe: &str) {
    let program = load_entry(path);
    let diags = ind_types::check(&program);
    if !diags.is_empty() {
        for d in &diags {
            eprintln!(
                "{path}:{}:{}: error[{}]: {}",
                d.span.start.line, d.span.start.col, d.code, d.message
            );
        }
        process::exit(1);
    }
    let mir = match ind_mir::lower(&program) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    let c_src = match ind_cg_c::emit_c_mir(&mir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    let c_path = env::temp_dir().join(format!("indra_build_{}.c", process::id()));
    if let Err(e) = fs::write(&c_path, c_src) {
        eprintln!("indra: failed to write temp C file: {e}");
        process::exit(1);
    }
    let output = Command::new("clang")
        .arg("-std=c11")
        .arg("-O1")
        .arg(&c_path)
        .arg("-o")
        .arg(exe)
        .output();
    let _ = fs::remove_file(&c_path);
    match output {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            eprintln!("clang failed:\n{}", String::from_utf8_lossy(&o.stderr));
            process::exit(1);
        }
        Err(e) => {
            eprintln!("indra: failed to invoke clang: {e}");
            process::exit(1);
        }
    }
}

fn cmd_fmt(path: &str, check_only: bool) {
    let src = read_source(path);
    let program = parse_source(path, &src);
    let formatted = ind_syntax::format_program(&program);
    if check_only {
        if formatted != src {
            eprintln!("{path}: not formatted");
            process::exit(1);
        }
        return;
    }
    if formatted != src {
        if let Err(e) = fs::write(path, formatted) {
            eprintln!("indra: failed to write `{path}`: {e}");
            process::exit(1);
        }
    }
}

fn cmd_test(path: &str) {
    let program = load_entry(path);
    let diags = ind_types::check(&program);
    if !diags.is_empty() {
        for d in &diags {
            eprintln!(
                "{path}:{}:{}: error[{}]: {}",
                d.span.start.line, d.span.start.col, d.code, d.message
            );
        }
        process::exit(1);
    }
    let mir = match ind_mir::lower(&program) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    let test_names: Vec<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            ind_syntax::ast::Item::Fn(f) if f.is_test => Some(f.name.clone()),
            _ => None,
        })
        .collect();
    let mut passed = 0usize;
    let mut failed = 0usize;
    for name in &test_names {
        match ind_interp::run_mir_fn(&mir, name, &[]) {
            Ok(()) => {
                println!("test {name} ... ok");
                passed += 1;
            }
            Err(e) => {
                println!("test {name} ... FAILED ({})", e.message);
                failed += 1;
            }
        }
    }
    println!("{passed} passed; {failed} failed");
    if failed > 0 {
        process::exit(1);
    }
}

fn load_entry(path: &str) -> ind_syntax::Program {
    match ind_syntax::load_program(std::path::Path::new(path)) {
        Ok(p) => p,
        Err(e) => {
            if let Some(s) = e.span {
                eprintln!(
                    "{}:{}:{}: error: {}",
                    e.file, s.start.line, s.start.col, e.message
                );
            } else {
                eprintln!("error: {}", e.message);
            }
            process::exit(1);
        }
    }
}

fn read_source(path: &str) -> String {
    match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("indra: failed to read `{path}`: {e}");
            process::exit(1);
        }
    }
}

fn parse_source(path: &str, src: &str) -> ind_syntax::Program {
    match ind_syntax::parse(src) {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "{path}:{}:{}: error: {}",
                e.span.start.line, e.span.start.col, e.message
            );
            process::exit(1);
        }
    }
}
