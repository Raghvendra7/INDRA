//! Diagnostic representation and JSON formatting.

use ind_syntax::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: String,
    pub severity: String,
    pub message: String,
    pub span: Span,
}

impl Diagnostic {
    pub fn error(code: impl Into<String>, message: impl Into<String>, span: Span) -> Self {
        Self {
            code: code.into(),
            severity: "error".to_string(),
            message: message.into(),
            span,
        }
    }

    pub fn to_json(&self, file: &str) -> String {
        format!(
            "{{\"code\":\"{}\",\"severity\":\"{}\",\"message\":\"{}\",\"span\":{{\"file\":\"{}\",\"start\":[{},{}],\"end\":[{},{}]}},\"causes\":[],\"fixes\":[]}}",
            escape_json(&self.code),
            escape_json(&self.severity),
            escape_json(&self.message),
            escape_json(file),
            self.span.start.line,
            self.span.start.col,
            self.span.end.line,
            self.span.end.col,
        )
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
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}
