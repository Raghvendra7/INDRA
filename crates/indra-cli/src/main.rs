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
        "check" | "build" | "fmt" => {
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
    let src = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("indra: failed to read `{path}`: {e}");
            process::exit(1);
        }
    };
    let program = match ind_syntax::parse(&src) {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "{path}:{}:{}: error: {}",
                e.span.start.line, e.span.start.col, e.message
            );
            process::exit(1);
        }
    };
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
