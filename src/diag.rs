//! Source positions and compiler/runtime diagnostics.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Span {
        Span {
            start,
            end: end.max(start),
        }
    }

    pub fn merge(a: Span, b: Span) -> Span {
        Span::new(a.start.min(b.start), a.end.max(b.end))
    }

    pub fn zero() -> Span {
        Span { start: 0, end: 0 }
    }
}

#[derive(Clone, Debug)]
pub struct Trace {
    pub function: String,
    pub span: Option<Span>,
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub code: &'static str,
    pub message: String,
    pub span: Option<Span>,
    pub notes: Vec<String>,
    pub trace: Vec<Trace>,
}

impl Diag {
    pub fn new(code: &'static str, message: impl Into<String>, span: Span) -> Diag {
        Diag {
            code,
            message: message.into(),
            span: Some(span),
            notes: Vec::new(),
            trace: Vec::new(),
        }
    }

    pub fn bare(code: &'static str, message: impl Into<String>) -> Diag {
        Diag {
            code,
            message: message.into(),
            span: None,
            notes: Vec::new(),
            trace: Vec::new(),
        }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Diag {
        self.notes.push(note.into());
        self
    }
}

/// Maps byte offsets to 1-based line/column pairs.
#[derive(Clone, Debug)]
pub struct Source {
    pub name: String,
    pub text: String,
    line_starts: Vec<usize>,
}

impl Source {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Source {
        let text = text.into();
        let mut line_starts = vec![0usize];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Source {
            name: name.into(),
            text,
            line_starts,
        }
    }

    /// 1-based (line, column). Column counts Unicode scalar values.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let mut off = offset.min(self.text.len());
        while off > 0 && !self.text.is_char_boundary(off) {
            off -= 1;
        }
        let line_idx = match self.line_starts.binary_search(&off) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts[line_idx];
        let col = self.text[line_start..off].chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Text of a 1-based line, without the trailing newline.
    pub fn line_text(&self, line: usize) -> Option<&str> {
        if line == 0 || line > self.line_starts.len() {
            return None;
        }
        let start = self.line_starts[line - 1];
        let mut end = self
            .line_starts
            .get(line)
            .copied()
            .unwrap_or(self.text.len());
        while end > start && matches!(self.text.as_bytes()[end - 1], b'\n' | b'\r') {
            end -= 1;
        }
        Some(&self.text[start..end])
    }

    /// End column (exclusive, 1-based) for a span on its starting line.
    pub fn span_end_col(&self, span: Span) -> usize {
        let start = span.start.min(self.text.len());
        let (line, _) = self.line_col(start);
        let end = span.end.min(self.text.len()).max(start);
        let (end_line, end_col) = self.line_col(end);
        if end_line == line {
            end_col
        } else {
            let line_len = self.line_text(line).map(|s| s.chars().count()).unwrap_or(0);
            line_len + 1
        }
    }
}

pub fn render_diag(diag: &Diag, source: Option<&Source>) -> String {
    let mut out = String::new();
    out.push_str(&format!("error[{}]: {}\n", diag.code, diag.message));
    if let (Some(span), Some(src)) = (diag.span, source) {
        let (line, col) = src.line_col(span.start);
        out.push_str(&format!(" --> {}:{}:{}\n", src.name, line, col));
        let width = line.to_string().len().max(1);
        if let Some(text) = src.line_text(line) {
            out.push_str(&format!("{} |\n", " ".repeat(width)));
            out.push_str(&format!("{} | {}\n", line, text));
            let end_col = src.span_end_col(span);
            let caret_len = end_col.saturating_sub(col).max(1);
            // Keep the caret aligned with the displayed line, counting chars.
            let prefix: String = text.chars().take(col.saturating_sub(1)).collect();
            let pad: String = prefix
                .chars()
                .map(|c| if c == '\t' { '\t' } else { ' ' })
                .collect();
            out.push_str(&format!(
                "{} | {}{}\n",
                " ".repeat(width),
                pad,
                "^".repeat(caret_len)
            ));
        }
    } else if let Some(span) = diag.span {
        let _ = span;
    }
    for note in &diag.notes {
        out.push_str(&format!(" = {note}\n"));
    }
    if !diag.trace.is_empty() {
        for frame in &diag.trace {
            let loc = match (frame.span, source) {
                (Some(s), Some(src)) => {
                    let (l, c) = src.line_col(s.start);
                    format!(" ({}:{}:{})", src.name, l, c)
                }
                _ => String::new(),
            };
            out.push_str(&format!("  at {}{}\n", frame.function, loc));
        }
    }
    out
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn diag_json(diag: &Diag, source: Option<&Source>) -> String {
    let mut out = String::from("{\"ok\":false,\"error\":{");
    out.push_str(&format!(
        "\"code\":{},\"message\":{}",
        json_escape(diag.code),
        json_escape(&diag.message)
    ));
    if let (Some(span), Some(src)) = (diag.span, source) {
        let (line, col) = src.line_col(span.start);
        let (end_line, end_col) = src.line_col(span.end);
        out.push_str(&format!(
            ",\"line\":{},\"col\":{},\"endLine\":{},\"endCol\":{}",
            line, col, end_line, end_col
        ));
    } else if let Some(span) = diag.span {
        let _ = span;
    }
    if !diag.notes.is_empty() {
        out.push_str(",\"notes\":[");
        for (i, n) in diag.notes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&json_escape(n));
        }
        out.push(']');
    }
    if !diag.trace.is_empty() {
        out.push_str(",\"trace\":[");
        for (i, frame) in diag.trace.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!("{{\"function\":{}", json_escape(&frame.function)));
            if let (Some(span), Some(src)) = (frame.span, source) {
                let (line, col) = src.line_col(span.start);
                out.push_str(&format!(",\"line\":{},\"col\":{}", line, col));
            }
            out.push('}');
        }
        out.push(']');
    }
    out.push_str("}}");
    out
}
