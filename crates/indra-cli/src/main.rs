//! `indra` command line entry point.

use std::env;
use std::fs;
use std::process;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: indra <run|check|build|fmt> <file.ind>");
        process::exit(2);
    }

    match args[0].as_str() {
        "run" => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: indra run <file.ind>");
                process::exit(2);
            };
            cmd_run(path);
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
        "build" | "fmt" => {
            eprintln!("indra: subcommand `{}` not implemented yet", args[0]);
            process::exit(2);
        }
        other => {
            eprintln!("indra: unknown subcommand `{other}`");
            process::exit(2);
        }
    }
}

fn cmd_run(path: &str) {
    let src = read_source(path);
    let program = parse_source(path, &src);
    if let Err(e) = ind_interp::run(&program) {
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
    let src = read_source(path);
    let program = match ind_syntax::parse(&src) {
        Ok(p) => p,
        Err(e) => {
            if json {
                let d = ind_types::Diagnostic::error("E0000", e.message, e.span);
                println!("{}", d.to_json(path));
            } else {
                eprintln!(
                    "{path}:{}:{}: error: {}",
                    e.span.start.line, e.span.start.col, e.message
                );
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
