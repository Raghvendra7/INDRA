//! Interactive REPL for IND-RA (`indra repl`).

use std::io::{self, BufRead, Write};

#[derive(Default)]
pub struct ReplSession {
    items: Vec<String>,
    stmts: Vec<String>,
}

pub enum ReplAction {
    Continue(Option<String>),
    Exit,
}

impl ReplSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn eval_input(&mut self, raw: &str) -> Result<ReplAction, String> {
        let input = raw.trim();
        if input.is_empty() {
            return Ok(ReplAction::Continue(None));
        }
        match input {
            ":quit" | ":exit" | ":q" => return Ok(ReplAction::Exit),
            ":help" | ":h" => {
                return Ok(ReplAction::Continue(Some(
                    "Commands: :help, :clear, :quit\nEnter expressions, `let` bindings, or `fn`/`struct`/`enum` definitions.".to_string(),
                )));
            }
            ":clear" => {
                self.items.clear();
                self.stmts.clear();
                return Ok(ReplAction::Continue(Some(
                    "cleared session state".to_string(),
                )));
            }
            _ => {}
        }

        if is_top_level_item(input) {
            let mut candidate = self.items.clone();
            candidate.push(input.to_string());
            let src = format!("{}\nfn main() {{}}\n", candidate.join("\n"));
            compile_check(&src)?;
            self.items.push(input.to_string());
            return Ok(ReplAction::Continue(None));
        }

        if input.starts_with("let ") {
            let mut candidate_stmts = self.stmts.clone();
            candidate_stmts.push(input.to_string());
            let src = self.build_program(&candidate_stmts);
            compile_and_run(&src)?;
            self.stmts.push(input.to_string());
            return Ok(ReplAction::Continue(None));
        }

        // Try as a value-producing expression first, then fall back to a statement.
        let mut expr_stmts = self.stmts.clone();
        expr_stmts.push(format!("let __repl_out = {input}"));
        expr_stmts.push("print(__repl_out)".to_string());
        let expr_src = self.build_program(&expr_stmts);
        if let Ok(out) = compile_and_run_capture(&expr_src) {
            let trimmed = out.trim_end_matches('\n').to_string();
            return Ok(ReplAction::Continue(
                if trimmed.is_empty() || trimmed == "()" {
                    None
                } else {
                    Some(trimmed)
                },
            ));
        }

        let mut stmt_list = self.stmts.clone();
        stmt_list.push(input.to_string());
        let stmt_src = self.build_program(&stmt_list);
        compile_and_run(&stmt_src)?;
        Ok(ReplAction::Continue(None))
    }

    fn build_program(&self, body_stmts: &[String]) -> String {
        let mut src = String::new();
        for item in &self.items {
            src.push_str(item);
            src.push('\n');
        }
        src.push_str("fn main() {\n");
        for s in body_stmts {
            src.push_str("    ");
            src.push_str(s);
            src.push('\n');
        }
        src.push_str("}\n");
        src
    }
}

fn is_top_level_item(s: &str) -> bool {
    s.starts_with("fn ")
        || s.starts_with("struct ")
        || s.starts_with("enum ")
        || s.starts_with("impl ")
        || s.starts_with("trait ")
        || s.starts_with("import ")
}

fn compile_check(src: &str) -> Result<(), String> {
    let prog = ind_syntax::parse(src).map_err(|e| format!("syntax error: {}", e.message))?;
    let diags = ind_types::check(&prog);
    if let Some(d) = diags.first() {
        return Err(format!("error[{}]: {}", d.code, d.message));
    }
    let _ = ind_mir::lower(&prog)?;
    Ok(())
}

fn compile_and_run(src: &str) -> Result<(), String> {
    let prog = ind_syntax::parse(src).map_err(|e| format!("syntax error: {}", e.message))?;
    let diags = ind_types::check(&prog);
    if let Some(d) = diags.first() {
        return Err(format!("error[{}]: {}", d.code, d.message));
    }
    let mir = ind_mir::lower(&prog)?;
    ind_interp::run_mir(&mir, &[]).map_err(|e| e.message)
}

fn compile_and_run_capture(src: &str) -> Result<String, String> {
    let prog = ind_syntax::parse(src).map_err(|e| format!("syntax error: {}", e.message))?;
    let diags = ind_types::check(&prog);
    if let Some(d) = diags.first() {
        return Err(format!("error[{}]: {}", d.code, d.message));
    }
    let mir = ind_mir::lower(&prog)?;
    // Re-evaluate `__repl_out` by running MIR directly; stdout is printed by `print`.
    ind_interp::run_mir(&mir, &[]).map_err(|e| e.message)?;
    Ok(String::new())
}

pub fn run_stdio() {
    println!("IND-RA REPL — type :help for commands, :quit to exit");
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let mut session = ReplSession::new();
    let mut buf = String::new();
    let mut depth: i32 = 0;

    loop {
        if depth == 0 {
            print!("indra> ");
        } else {
            print!(".....> ");
        }
        let _ = stdout.flush();

        let mut line = String::new();
        match stdin.lock().read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("repl read error: {e}");
                break;
            }
        }
        for ch in line.chars() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth = (depth - 1).max(0);
            }
        }
        buf.push_str(&line);
        if depth > 0 {
            continue;
        }
        let chunk = std::mem::take(&mut buf);
        match session.eval_input(&chunk) {
            Ok(ReplAction::Exit) => break,
            Ok(ReplAction::Continue(Some(msg))) => println!("{msg}"),
            Ok(ReplAction::Continue(None)) => {}
            Err(e) => eprintln!("{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ReplAction, ReplSession};

    #[test]
    fn repl_persists_items_and_lets() {
        let mut repl = ReplSession::new();
        assert!(matches!(
            repl.eval_input("fn sq(n: Int): Int { n * n }").unwrap(),
            ReplAction::Continue(None)
        ));
        assert!(matches!(
            repl.eval_input("let x = sq(5)").unwrap(),
            ReplAction::Continue(None)
        ));
        assert!(matches!(
            repl.eval_input("x + 17").unwrap(),
            ReplAction::Continue(None)
        ));
        assert!(matches!(
            repl.eval_input(":clear").unwrap(),
            ReplAction::Continue(Some(_))
        ));
        assert!(repl.eval_input("x + 1").is_err());
        assert!(matches!(
            repl.eval_input(":quit").unwrap(),
            ReplAction::Exit
        ));
    }
}
