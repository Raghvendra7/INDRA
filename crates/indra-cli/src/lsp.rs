//! Minimal JSON-RPC Language Server Protocol (LSP) server for IND-RA.

use std::io::{self, BufRead, Write};

use ind_syntax::Span;

pub fn run_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let _ = serve(&mut reader, &mut writer);
}

pub fn serve<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<()> {
    while let Some(body) = read_message(reader)? {
        let method = extract_json_str(&body, "method");
        let id = extract_json_id(&body);
        match method.as_deref() {
            Some("initialize") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let resp = format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{{\"capabilities\":{{\"textDocumentSync\":1}}}}}}"
                );
                write_message(writer, &resp)?;
            }
            Some("shutdown") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":null}}");
                write_message(writer, &resp)?;
            }
            Some("exit") => break,
            Some("textDocument/didOpen") | Some("textDocument/didChange") => {
                if let (Some(uri), Some(text)) = (
                    extract_json_str(&body, "uri"),
                    extract_json_str(&body, "text"),
                ) {
                    let diags = collect_lsp_diagnostics(&text);
                    let notif = format!(
                        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[{}]}}}}",
                        escape_json(&uri),
                        diags.join(",")
                    );
                    write_message(writer, &notif)?;
                }
            }
            _ => {
                if let Some(id_str) = id {
                    let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":null}}");
                    write_message(writer, &resp)?;
                }
            }
        }
    }
    Ok(())
}

fn collect_lsp_diagnostics(src: &str) -> Vec<String> {
    match ind_syntax::parse(src) {
        Ok(prog) => ind_types::check(&prog)
            .into_iter()
            .map(|d| format_lsp_diag(&d.code, &d.message, d.span))
            .collect(),
        Err(e) => vec![format_lsp_diag("E0000", &e.message, e.span)],
    }
}

fn format_lsp_diag(code: &str, message: &str, span: Span) -> String {
    let sl = span.start.line.saturating_sub(1);
    let sc = span.start.col.saturating_sub(1);
    let el = span.end.line.saturating_sub(1);
    let ec = span.end.col.saturating_sub(1);
    format!(
        "{{\"range\":{{\"start\":{{\"line\":{sl},\"character\":{sc}}},\"end\":{{\"line\":{el},\"character\":{ec}}}}},\"severity\":1,\"code\":\"{}\",\"source\":\"indra\",\"message\":\"{}\"}}",
        escape_json(code),
        escape_json(message)
    )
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

fn extract_json_id(json: &str) -> Option<String> {
    let needle = "\"id\"";
    let idx = json.find(needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let rest = after_key[colon + 1..].trim_start();
    if let Some(after_quote) = rest.strip_prefix('"') {
        let mut s = String::from("\"");
        for c in after_quote.chars() {
            s.push(c);
            if c == '"' {
                return Some(s);
            }
        }
        None
    } else {
        let num: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        if num.is_empty() {
            None
        } else {
            Some(num)
        }
    }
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
    fn lsp_initialize_and_publish_diagnostics() {
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///bad.ind","text":"fn main() { print(unknown_var) }"}}}"#;
        let shutdown = r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(init),
            frame(open),
            frame(shutdown),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"textDocumentSync\":1"));
        assert!(text.contains("textDocument/publishDiagnostics"));
        assert!(text.contains("E0001"));
    }
}
