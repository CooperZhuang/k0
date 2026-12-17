//! Tokenizer for K0.

use crate::diag::{Diag, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Int(i64),
    Str(String),
    Ident(String),
    True,
    False,
    Let,
    Use,
    Type,
    Match,
    When,
    As,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Dot,
    Backslash,
    Colon,
    Semi,
    Question,
    Equals,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    Bang,
    PlusPlus,
    FatArrow,
    Pipe,
    Eof,
}

impl Tok {
    pub fn describe(&self) -> String {
        match self {
            Tok::Int(n) => format!("integer `{n}`"),
            Tok::Str(_) => "string literal".to_string(),
            Tok::Ident(s) => format!("identifier `{s}`"),
            Tok::True => "keyword `true`".to_string(),
            Tok::False => "keyword `false`".to_string(),
            Tok::Let => "keyword `let`".to_string(),
            Tok::Use => "keyword `use`".to_string(),
            Tok::Type => "keyword `type`".to_string(),
            Tok::Match => "keyword `match`".to_string(),
            Tok::When => "keyword `when`".to_string(),
            Tok::As => "keyword `as`".to_string(),
            Tok::LParen => "`(`".to_string(),
            Tok::RParen => "`)`".to_string(),
            Tok::LBracket => "`[`".to_string(),
            Tok::RBracket => "`]`".to_string(),
            Tok::LBrace => "`{`".to_string(),
            Tok::RBrace => "`}`".to_string(),
            Tok::Comma => "`,`".to_string(),
            Tok::Dot => "`.`".to_string(),
            Tok::Backslash => "`\\`".to_string(),
            Tok::Colon => "`:`".to_string(),
            Tok::Semi => "`;`".to_string(),
            Tok::Question => "`?`".to_string(),
            Tok::Equals => "`=`".to_string(),
            Tok::Plus => "`+`".to_string(),
            Tok::Minus => "`-`".to_string(),
            Tok::Star => "`*`".to_string(),
            Tok::Slash => "`/`".to_string(),
            Tok::Percent => "`%`".to_string(),
            Tok::EqEq => "`==`".to_string(),
            Tok::NotEq => "`!=`".to_string(),
            Tok::Lt => "`<`".to_string(),
            Tok::Le => "`<=`".to_string(),
            Tok::Gt => "`>`".to_string(),
            Tok::Ge => "`>=`".to_string(),
            Tok::AndAnd => "`&&`".to_string(),
            Tok::OrOr => "`||`".to_string(),
            Tok::Bang => "`!`".to_string(),
            Tok::PlusPlus => "`++`".to_string(),
            Tok::FatArrow => "`=>`".to_string(),
            Tok::Pipe => "`|`".to_string(),
            Tok::Eof => "end of input".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Tok,
    pub span: Span,
}

pub fn lex(src: &str) -> Result<Vec<Token>, Diag> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out = Vec::new();

    while i < len {
        let b = bytes[i];
        // Whitespace. Newlines are whitespace; ';' separates top-level items.
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Identifiers and keywords (ASCII only).
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            let kind = match word {
                "true" => Tok::True,
                "false" => Tok::False,
                "let" => Tok::Let,
                "use" => Tok::Use,
                "type" => Tok::Type,
                "match" => Tok::Match,
                "when" => Tok::When,
                "as" => Tok::As,
                _ => Tok::Ident(word.to_string()),
            };
            out.push(Token {
                kind,
                span: Span::new(start, i),
            });
            continue;
        }
        // Integer literals.
        if b.is_ascii_digit() {
            let start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                return Err(Diag::new(
                    "E0004",
                    "floating-point literals are not supported; K0 has only Int",
                    Span::new(start, i + 2),
                ));
            }
            if i < len && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                let mut end = i + 1;
                while end < len && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                    end += 1;
                }
                return Err(Diag::new(
                    "E0004",
                    format!(
                        "invalid integer literal `{}`: digits cannot be followed by `{}`",
                        &src[start..i],
                        &src[i..end]
                    ),
                    Span::new(start, end),
                ));
            }
            let text = &src[start..i];
            let value: i64 = text.parse().map_err(|_| {
                Diag::new(
                    "E0004",
                    format!("integer literal `{text}` does not fit in a 64-bit signed integer"),
                    Span::new(start, i),
                )
            })?;
            out.push(Token {
                kind: Tok::Int(value),
                span: Span::new(start, i),
            });
            continue;
        }
        // String literals.
        if b == b'"' {
            let start = i;
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < len {
                let c = src[i..].chars().next().unwrap();
                if c == '"' {
                    i += 1;
                    closed = true;
                    break;
                }
                if c == '\\' {
                    let esc_start = i;
                    i += 1;
                    if i >= len {
                        return Err(Diag::new(
                            "E0002",
                            "unterminated string literal",
                            Span::new(start, len),
                        ));
                    }
                    let e = src[i..].chars().next().unwrap();
                    i += e.len_utf8();
                    match e {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        '0' => value.push('\0'),
                        '\\' => value.push('\\'),
                        '"' => value.push('"'),
                        'u' => {
                            if i >= len || bytes[i] != b'{' {
                                return Err(Diag::new(
                                    "E0003",
                                    "invalid unicode escape: expected `\\u{...}`",
                                    Span::new(esc_start, i),
                                ));
                            }
                            i += 1;
                            let hex_start = i;
                            while i < len && bytes[i] != b'}' {
                                i += 1;
                            }
                            if i >= len {
                                return Err(Diag::new(
                                    "E0003",
                                    "unterminated unicode escape: expected `}`",
                                    Span::new(esc_start, i),
                                ));
                            }
                            let digits = &src[hex_start..i];
                            i += 1; // '}'
                            if digits.is_empty()
                                || digits.len() > 6
                                || !digits.bytes().all(|h| h.is_ascii_hexdigit())
                            {
                                return Err(Diag::new(
                                    "E0003",
                                    format!("invalid unicode escape `\\u{{{digits}}}`"),
                                    Span::new(esc_start, i),
                                ));
                            }
                            let cp = u32::from_str_radix(digits, 16).unwrap_or(0x110000);
                            match char::from_u32(cp) {
                                Some(ch) => value.push(ch),
                                None => {
                                    return Err(Diag::new(
                                        "E0003",
                                        format!("invalid unicode code point `{digits}` in escape"),
                                        Span::new(esc_start, i),
                                    ));
                                }
                            }
                        }
                        other => {
                            return Err(Diag::new(
                                "E0003",
                                format!("invalid escape sequence `\\{other}`"),
                                Span::new(esc_start, i),
                            ));
                        }
                    }
                    continue;
                }
                // Raw characters (including newlines) are allowed inside strings.
                value.push(c);
                i += c.len_utf8();
            }
            if !closed {
                return Err(Diag::new(
                    "E0002",
                    "unterminated string literal",
                    Span::new(start, len),
                ));
            }
            out.push(Token {
                kind: Tok::Str(value),
                span: Span::new(start, i),
            });
            continue;
        }

        // Operators and punctuation, longest match first.
        // Compare raw bytes rather than slicing `&str`: a following multi-byte
        // UTF-8 character must fall through to the E0001 path, not panic on a
        // non-char-boundary slice.
        let start = i;
        let two_tok = if i + 1 < len {
            match (bytes[i], bytes[i + 1]) {
                (b'=', b'=') => Some(Tok::EqEq),
                (b'!', b'=') => Some(Tok::NotEq),
                (b'<', b'=') => Some(Tok::Le),
                (b'>', b'=') => Some(Tok::Ge),
                (b'&', b'&') => Some(Tok::AndAnd),
                (b'|', b'|') => Some(Tok::OrOr),
                (b'+', b'+') => Some(Tok::PlusPlus),
                (b'=', b'>') => Some(Tok::FatArrow),
                _ => None,
            }
        } else {
            None
        };
        if let Some(kind) = two_tok {
            i += 2;
            out.push(Token {
                kind,
                span: Span::new(start, i),
            });
            continue;
        }
        let one = match b {
            b'(' => Some(Tok::LParen),
            b')' => Some(Tok::RParen),
            b'[' => Some(Tok::LBracket),
            b']' => Some(Tok::RBracket),
            b'{' => Some(Tok::LBrace),
            b'}' => Some(Tok::RBrace),
            b'|' => Some(Tok::Pipe),
            b',' => Some(Tok::Comma),
            b'.' => Some(Tok::Dot),
            b'\\' => Some(Tok::Backslash),
            b':' => Some(Tok::Colon),
            b';' => Some(Tok::Semi),
            b'?' => Some(Tok::Question),
            b'=' => Some(Tok::Equals),
            b'+' => Some(Tok::Plus),
            b'-' => Some(Tok::Minus),
            b'*' => Some(Tok::Star),
            b'/' => Some(Tok::Slash),
            b'%' => Some(Tok::Percent),
            b'!' => Some(Tok::Bang),
            b'<' => Some(Tok::Lt),
            b'>' => Some(Tok::Gt),
            _ => None,
        };
        if let Some(kind) = one {
            i += 1;
            out.push(Token {
                kind,
                span: Span::new(start, i),
            });
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        let hint = match ch {
            '&' => " (use `&&`)",
            _ => "",
        };
        return Err(Diag::new(
            "E0001",
            format!("unexpected character {:?}{hint}", ch),
            Span::new(start, start + ch.len_utf8()),
        ));
    }

    out.push(Token {
        kind: Tok::Eof,
        span: Span::new(len, len),
    });
    Ok(out)
}
