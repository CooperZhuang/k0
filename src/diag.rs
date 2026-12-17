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

/// One source file inside a [`Source`] map. `base` is the global byte offset
/// where this file starts, so all AST spans and bytecode debug locations stay
/// plain `Span { start, end }` values.
#[derive(Clone, Debug)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
    pub base: usize,
    line_starts: Vec<usize>,
}

impl SourceFile {
    fn new(name: String, text: String, base: usize) -> SourceFile {
        let mut line_starts = vec![0usize];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        SourceFile {
            name,
            text,
            base,
            line_starts,
        }
    }

    fn local_line_col(&self, offset: usize) -> (usize, usize) {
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

    /// Text of a 1-based local line, without the trailing newline.
    fn line_text(&self, line: usize) -> Option<&str> {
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
}

/// Maps global byte offsets to files and 1-based local line/column pairs.
/// A single-file source is just a map with one file at base 0.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub files: Vec<SourceFile>,
    pub total_len: usize,
}

impl Source {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Source {
        let mut s = Source::default();
        s.add_file(name, text);
        s
    }

    pub fn from_files<I: IntoIterator<Item = (String, String)>>(files: I) -> Source {
        let mut s = Source::default();
        for (name, text) in files {
            s.add_file(name, text);
        }
        s
    }

    /// Append a file and return its global base offset.
    pub fn add_file(&mut self, name: impl Into<String>, text: impl Into<String>) -> usize {
        let base = self.total_len;
        let text = text.into();
        self.total_len += text.len();
        self.files.push(SourceFile::new(name.into(), text, base));
        base
    }

    /// Find the file containing `offset` and the file-local offset.
    pub fn locate(&self, offset: usize) -> Option<(&SourceFile, usize)> {
        if self.files.is_empty() {
            return None;
        }
        let offset = offset.min(self.total_len);
        // Pick the last file whose base is <= offset. Empty files share their
        // base with the following file, so `binary_search` could select the
        // empty file and misattribute the following file's spans.
        let idx = self
            .files
            .partition_point(|f| f.base <= offset)
            .saturating_sub(1);
        let f = &self.files[idx];
        Some((f, offset.saturating_sub(f.base).min(f.text.len())))
    }

    fn start_file(&self, span: Span) -> Option<(&SourceFile, usize)> {
        // A span that starts at total_len (e.g. EOF diagnostic with an empty
        // trailing range) belongs to the last file.
        if self.files.is_empty() {
            return None;
        }
        let offset = span.start.min(self.total_len);
        let idx = self
            .files
            .partition_point(|f| f.base <= offset)
            .saturating_sub(1);
        let f = &self.files[idx];
        Some((f, offset.saturating_sub(f.base).min(f.text.len())))
    }

    /// 1-based (local line, local column) for a global byte offset.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        match self.locate(offset) {
            Some((f, local)) => f.local_line_col(local),
            None => (1, 1),
        }
    }

    /// End column (exclusive, 1-based) for a span, interpreted inside the
    /// file where the span starts.
    pub fn span_end_line_col(&self, span: Span) -> (usize, usize) {
        let Some((f, _start_local)) = self.start_file(span) else {
            return (1, 1);
        };
        let end_global = span.end.max(span.start).min(f.base + f.text.len());
        let end_local = end_global.saturating_sub(f.base).min(f.text.len());
        f.local_line_col(end_local)
    }

    pub fn span_end_col(&self, span: Span) -> usize {
        let Some((f, start_local)) = self.start_file(span) else {
            return 1;
        };
        let (line, _) = f.local_line_col(start_local);
        let (end_line, end_col) = self.span_end_line_col(span);
        if end_line == line {
            end_col
        } else {
            let line_len = f.line_text(line).map(|s| s.chars().count()).unwrap_or(0);
            line_len + 1
        }
    }
}

pub fn render_diag(diag: &Diag, source: Option<&Source>) -> String {
    let mut out = String::new();
    out.push_str(&format!("error[{}]: {}\n", diag.code, diag.message));
    if let (Some(span), Some(src)) = (diag.span, source)
        && let Some((file, local)) = src.start_file(span)
    {
        let (line, col) = file.local_line_col(local);
        out.push_str(&format!(" --> {}:{}:{}\n", file.name, line, col));
        let width = line.to_string().len().max(1);
        if let Some(text) = file.line_text(line) {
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
    }
    for note in &diag.notes {
        out.push_str(&format!(" = {note}\n"));
    }
    if !diag.trace.is_empty() {
        for frame in &diag.trace {
            let loc = match (frame.span, source) {
                (Some(s), Some(src)) => match src.locate(s.start) {
                    Some((file, local)) => {
                        let (l, c) = file.local_line_col(local);
                        format!(" ({}:{}:{})", file.name, l, c)
                    }
                    None => String::new(),
                },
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
    format!(
        "{{\"ok\":false,\"error\":{}}}",
        diag_error_json(diag, source)
    )
}

/// The `{code,message,file,line,...,trace}` error object without the
/// top-level `{"ok":false,"error":...}` wrapper.
pub fn diag_error_json(diag: &Diag, source: Option<&Source>) -> String {
    let mut out = String::from("{");
    out.push_str(&format!(
        "\"code\":{},\"message\":{}",
        json_escape(diag.code),
        json_escape(&diag.message)
    ));
    if let (Some(span), Some(src)) = (diag.span, source)
        && let Some((file, local)) = src.start_file(span)
    {
        let (line, col) = file.local_line_col(local);
        let (end_line, end_col) = src.span_end_line_col(span);
        out.push_str(&format!(
            ",\"file\":{},\"line\":{},\"col\":{},\"endLine\":{},\"endCol\":{}",
            json_escape(&file.name),
            line,
            col,
            end_line,
            end_col
        ));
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
            if let (Some(span), Some(src)) = (frame.span, source)
                && let Some((file, local)) = src.locate(span.start)
            {
                let (line, col) = file.local_line_col(local);
                out.push_str(&format!(
                    ",\"file\":{},\"line\":{},\"col\":{}",
                    json_escape(&file.name),
                    line,
                    col
                ));
            }
            out.push('}');
        }
        out.push(']');
    }
    out.push('}');
    out
}
