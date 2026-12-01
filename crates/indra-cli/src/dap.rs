//! Minimal Debug Adapter Protocol (DAP) stdio server for IND-RA.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};

use ind_syntax::ast::Item;

pub fn run_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let _ = serve(&mut reader, &mut writer);
}

#[derive(Default)]
struct DebugSession {
    seq: usize,
    program_path: Option<String>,
    program_src: Option<String>,
    program_args: Vec<String>,
    stop_on_entry: bool,
    breakpoints: HashMap<String, Vec<usize>>,
    current_line: usize,
    running: bool,
    terminated: bool,
}

impl DebugSession {
    fn next_seq(&mut self) -> usize {
        self.seq += 1;
        self.seq
    }

    fn send_response<W: Write>(
        &mut self,
        writer: &mut W,
        req_seq: usize,
        command: &str,
        success: bool,
        body: &str,
    ) -> io::Result<()> {
        let seq = self.next_seq();
        let msg = format!(
            "{{\"seq\":{seq},\"type\":\"response\",\"request_seq\":{req_seq},\"command\":\"{}\",\"success\":{success},\"body\":{body}}}",
            escape_json(command)
        );
        write_message(writer, &msg)
    }

    fn send_error<W: Write>(
        &mut self,
        writer: &mut W,
        req_seq: usize,
        command: &str,
        message: &str,
    ) -> io::Result<()> {
        let seq = self.next_seq();
        let msg = format!(
            "{{\"seq\":{seq},\"type\":\"response\",\"request_seq\":{req_seq},\"command\":\"{}\",\"success\":false,\"message\":\"{}\"}}",
            escape_json(command),
            escape_json(message)
        );
        write_message(writer, &msg)
    }

    fn send_event<W: Write>(&mut self, writer: &mut W, event: &str, body: &str) -> io::Result<()> {
        let seq = self.next_seq();
        let msg = format!(
            "{{\"seq\":{seq},\"type\":\"event\",\"event\":\"{}\",\"body\":{body}}}",
            escape_json(event)
        );
        write_message(writer, &msg)
    }
}

pub fn serve<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<()> {
    let mut sess = DebugSession::default();
    while let Some(body) = read_message(reader)? {
        let cmd = extract_json_str(&body, "command").unwrap_or_default();
        let req_seq = extract_json_usize(&body, "seq").unwrap_or(0);
        match cmd.as_str() {
            "initialize" => {
                sess.send_response(
                    writer,
                    req_seq,
                    "initialize",
                    true,
                    "{\"supportsConfigurationDoneRequest\":true,\"supportsEvaluateForHovers\":true,\"supportsFunctionBreakpoints\":false,\"supportsStepBack\":false}",
                )?;
                sess.send_event(writer, "initialized", "{}")?;
            }
            "launch" => {
                let Some(prog_path) = extract_json_str(&body, "program") else {
                    sess.send_error(
                        writer,
                        req_seq,
                        "launch",
                        "missing `program` in launch arguments",
                    )?;
                    continue;
                };
                match std::fs::read_to_string(&prog_path) {
                    Ok(src) => {
                        if let Err(e) = ind_syntax::parse(&src) {
                            sess.send_error(writer, req_seq, "launch", &e.message)?;
                            continue;
                        }
                        sess.program_path = Some(prog_path);
                        sess.program_src = Some(src);
                        sess.stop_on_entry =
                            extract_json_bool(&body, "stopOnEntry").unwrap_or(false);
                        sess.current_line =
                            find_main_line(sess.program_src.as_deref().unwrap_or(""));
                        sess.running = true;
                        sess.terminated = false;
                        sess.send_response(writer, req_seq, "launch", true, "{}")?;
                    }
                    Err(e) => {
                        sess.send_error(
                            writer,
                            req_seq,
                            "launch",
                            &format!("failed to read `{prog_path}`: {e}"),
                        )?;
                    }
                }
            }
            "setBreakpoints" => {
                let path = extract_json_str(&body, "path").unwrap_or_default();
                let lines = extract_json_usize_array(&body, "lines");
                let bp_json: Vec<String> = lines
                    .iter()
                    .map(|l| format!("{{\"verified\":true,\"line\":{l}}}"))
                    .collect();
                sess.breakpoints.insert(path, lines);
                sess.send_response(
                    writer,
                    req_seq,
                    "setBreakpoints",
                    true,
                    &format!("{{\"breakpoints\":[{}]}}", bp_json.join(",")),
                )?;
            }
            "configurationDone" => {
                sess.send_response(writer, req_seq, "configurationDone", true, "{}")?;
                if sess.stop_on_entry {
                    sess.send_event(
                        writer,
                        "stopped",
                        "{\"reason\":\"entry\",\"threadId\":1,\"allThreadsStopped\":true}",
                    )?;
                } else if let Some(bp_line) = first_matching_breakpoint(&sess) {
                    sess.current_line = bp_line;
                    sess.send_event(
                        writer,
                        "stopped",
                        "{\"reason\":\"breakpoint\",\"threadId\":1,\"allThreadsStopped\":true}",
                    )?;
                } else {
                    finish_execution(&mut sess, writer)?;
                }
            }
            "threads" => {
                sess.send_response(
                    writer,
                    req_seq,
                    "threads",
                    true,
                    "{\"threads\":[{\"id\":1,\"name\":\"main\"}]}",
                )?;
            }
            "stackTrace" => {
                let path = sess.program_path.as_deref().unwrap_or("main.ind");
                let name = std::path::Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("main.ind");
                let line = sess.current_line.max(1);
                let body_str = format!(
                    "{{\"stackFrames\":[{{\"id\":1,\"name\":\"main\",\"source\":{{\"name\":\"{}\",\"path\":\"{}\"}},\"line\":{line},\"column\":1}}],\"totalFrames\":1}}",
                    escape_json(name),
                    escape_json(path)
                );
                sess.send_response(writer, req_seq, "stackTrace", true, &body_str)?;
            }
            "scopes" => {
                sess.send_response(
                    writer,
                    req_seq,
                    "scopes",
                    true,
                    "{\"scopes\":[{\"name\":\"Locals\",\"variablesReference\":1,\"expensive\":false}]}",
                )?;
            }
            "variables" => {
                let vars = collect_scope_variables(sess.program_src.as_deref().unwrap_or(""));
                sess.send_response(
                    writer,
                    req_seq,
                    "variables",
                    true,
                    &format!("{{\"variables\":[{vars}]}}"),
                )?;
            }
            "evaluate" => {
                let expr = extract_json_str(&body, "expression").unwrap_or_default();
                let result = evaluate_expr(sess.program_src.as_deref().unwrap_or(""), &expr);
                sess.send_response(
                    writer,
                    req_seq,
                    "evaluate",
                    true,
                    &format!(
                        "{{\"result\":\"{}\",\"variablesReference\":0}}",
                        escape_json(&result)
                    ),
                )?;
            }
            "next" | "stepIn" | "stepOut" => {
                sess.current_line += 1;
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
                let total_lines = sess
                    .program_src
                    .as_deref()
                    .map(|s| s.lines().count())
                    .unwrap_or(1);
                if sess.current_line <= total_lines {
                    sess.send_event(
                        writer,
                        "stopped",
                        "{\"reason\":\"step\",\"threadId\":1,\"allThreadsStopped\":true}",
                    )?;
                } else {
                    finish_execution(&mut sess, writer)?;
                }
            }
            "continue" => {
                sess.send_response(
                    writer,
                    req_seq,
                    "continue",
                    true,
                    "{\"allThreadsContinued\":true}",
                )?;
                finish_execution(&mut sess, writer)?;
            }
            "disconnect" | "terminate" => {
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
                if !sess.terminated {
                    sess.terminated = true;
                    sess.send_event(writer, "terminated", "{}")?;
                }
                break;
            }
            _ => {
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
            }
        }
    }
    Ok(())
}

fn find_main_line(src: &str) -> usize {
    if let Ok(prog) = ind_syntax::parse(src) {
        for item in &prog.items {
            if let Item::Fn(f) = item {
                if f.name == "main" {
                    return f.name_span.start.line;
                }
            }
        }
    }
    1
}

fn first_matching_breakpoint(sess: &DebugSession) -> Option<usize> {
    let path = sess.program_path.as_deref()?;
    let bps = sess.breakpoints.get(path)?;
    bps.iter().copied().min()
}

fn collect_scope_variables(src: &str) -> String {
    let mut vars = Vec::new();
    if let Ok(prog) = ind_syntax::parse(src) {
        for item in &prog.items {
            if let Item::Fn(f) = item {
                if f.name == "main" {
                    for stmt in &f.body.stmts {
                        if let ind_syntax::ast::Stmt::Let { name, .. } = stmt {
                            vars.push(format!(
                                "{{\"name\":\"{}\",\"value\":\"<local>\",\"variablesReference\":0}}",
                                escape_json(name)
                            ));
                        }
                    }
                }
            }
        }
    }
    vars.join(",")
}

fn evaluate_expr(src: &str, expr: &str) -> String {
    let trimmed = expr.trim();
    if let Ok(prog) = ind_syntax::parse(src) {
        for item in &prog.items {
            if let Item::Fn(f) = item {
                if f.name == trimmed {
                    return format!("<fn {}>", f.name);
                }
                if f.name == "main" {
                    for stmt in &f.body.stmts {
                        if let ind_syntax::ast::Stmt::Let { name, value, .. } = stmt {
                            if name == trimmed {
                                return format!("{value:?}");
                            }
                        }
                    }
                }
            }
        }
    }
    format!("<expr {trimmed}>")
}

fn finish_execution<W: Write>(sess: &mut DebugSession, writer: &mut W) -> io::Result<()> {
    if sess.terminated {
        return Ok(());
    }
    let mut exit_code = 0i64;
    if let Some(src) = &sess.program_src {
        match ind_syntax::parse(src) {
            Ok(prog) => {
                let diags = ind_types::check(&prog);
                if !diags.is_empty() {
                    exit_code = 1;
                    for d in diags {
                        let msg = format!(
                            "{}:{}: {}: {}\n",
                            d.span.start.line, d.span.start.col, d.code, d.message
                        );
                        sess.send_event(
                            writer,
                            "output",
                            &format!(
                                "{{\"category\":\"stderr\",\"output\":\"{}\"}}",
                                escape_json(&msg)
                            ),
                        )?;
                    }
                } else if let Ok(mir) = ind_mir::lower(&prog) {
                    if let Err(e) = ind_interp::run_mir(&mir, &sess.program_args) {
                        exit_code = if e.is_panic { 101 } else { 1 };
                        let msg = format!("{}\n", e.message);
                        sess.send_event(
                            writer,
                            "output",
                            &format!(
                                "{{\"category\":\"stderr\",\"output\":\"{}\"}}",
                                escape_json(&msg)
                            ),
                        )?;
                    }
                }
            }
            Err(e) => {
                exit_code = 1;
                let msg = format!("{}\n", e.message);
                sess.send_event(
                    writer,
                    "output",
                    &format!(
                        "{{\"category\":\"stderr\",\"output\":\"{}\"}}",
                        escape_json(&msg)
                    ),
                )?;
            }
        }
    }
    sess.terminated = true;
    sess.running = false;
    sess.send_event(writer, "exited", &format!("{{\"exitCode\":{exit_code}}}"))?;
    sess.send_event(writer, "terminated", "{}")?;
    Ok(())
}

fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut content_len: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_len = rest.trim().parse::<usize>().ok();
        }
    }
    let Some(len) = content_len else {
        return Ok(None);
    };
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn write_message<W: Write>(writer: &mut W, body: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    writer.flush()
}

fn extract_json_usize(json: &str, key: &str) -> Option<usize> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let rest = after_key[colon + 1..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<usize>().ok()
}

fn extract_json_bool(json: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let rest = after_key[colon + 1..].trim_start();
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_usize_array(json: &str, key: &str) -> Vec<usize> {
    let needle = format!("\"{key}\"");
    let Some(idx) = json.find(&needle) else {
        return Vec::new();
    };
    let after_key = &json[idx + needle.len()..];
    let Some(colon) = after_key.find(':') else {
        return Vec::new();
    };
    let rest = after_key[colon + 1..].trim_start();
    let Some(open) = rest.strip_prefix('[') else {
        return Vec::new();
    };
    let Some(close) = open.find(']') else {
        return Vec::new();
    };
    open[..close]
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
        .collect()
}

fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    if !after_colon.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = after_colon[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::serve;
    use std::io::Cursor;

    fn frame(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
    }

    #[test]
    fn dap_initialize_launch_breakpoints_continue_and_exit() {
        let dir = std::env::temp_dir().join(format!("indra_dap_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("app.ind");
        std::fs::write(
            &prog,
            "fn main() {\n    let ans = 42\n    let y = ans + 1\n}\n",
        )
        .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":true}}}}",
            prog_str
        );
        let bps = format!(
            "{{\"seq\":3,\"type\":\"request\",\"command\":\"setBreakpoints\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}},\"lines\":[2]}}}}",
            prog_str
        );
        let cfg = r#"{"seq":4,"type":"request","command":"configurationDone"}"#;
        let threads = r#"{"seq":5,"type":"request","command":"threads"}"#;
        let stack =
            r#"{"seq":6,"type":"request","command":"stackTrace","arguments":{"threadId":1}}"#;
        let scopes = r#"{"seq":7,"type":"request","command":"scopes","arguments":{"frameId":1}}"#;
        let vars = r#"{"seq":8,"type":"request","command":"variables","arguments":{"variablesReference":1}}"#;
        let eval = r#"{"seq":9,"type":"request","command":"evaluate","arguments":{"expression":"ans","frameId":1}}"#;
        let cont = r#"{"seq":10,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let disc = r#"{"seq":11,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(&bps),
            frame(cfg),
            frame(threads),
            frame(stack),
            frame(scopes),
            frame(vars),
            frame(eval),
            frame(cont),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"event\":\"initialized\""));
        assert!(text.contains("\"verified\":true,\"line\":2"));
        assert!(text.contains("\"reason\":\"entry\""));
        assert!(text.contains("\"name\":\"main\""));
        assert!(text.contains("\"name\":\"ans\""));
        assert!(text.contains("\"event\":\"exited\",\"body\":{\"exitCode\":0}"));
        assert!(text.contains("\"event\":\"terminated\""));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
