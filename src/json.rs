//! Strict JSON for the prelude `Json` ADT. K0 has only signed 64-bit integer
//! numbers, so fractional/exponent numbers are rejected with a clear message.
//! Parser nesting is bounded (256) so hostile input cannot overflow the host
//! stack; strings decode the full JSON escape set including surrogate pairs.

use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

const MAX_DEPTH: usize = 256;

pub fn parse(source: &str) -> Result<Json, String> {
    let mut p = Parser {
        chars: source.chars().collect(),
        pos: 0,
        depth: 0,
    };
    let value = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.chars.len() {
        return Err("unexpected trailing characters".to_string());
    }
    Ok(value)
}

pub fn stringify(value: &Json) -> String {
    let mut out = String::new();
    write_json(value, &mut out);
    out
}

fn write_json(value: &Json, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => {
            let _ = write!(out, "{n}");
        }
        Json::Str(s) => write_json_string(s, out),
        Json::Arr(xs) => {
            out.push('[');
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(x, out);
            }
            out.push(']');
        }
        Json::Obj(fields) => {
            out.push('{');
            for (i, (key, x)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_string(key, out);
                out.push(':');
                write_json(x, out);
            }
            out.push('}');
        }
    }
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\n' | '\r' | '\t')) {
            self.pos += 1;
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, String> {
        let mut rest = self.chars[self.pos..].iter().copied();
        for expected in word.chars() {
            if rest.next() != Some(expected) {
                return Err(format!("invalid literal, expected `{word}`"));
            }
        }
        self.pos += word.chars().count();
        Ok(value)
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        let Some(c) = self.peek() else {
            return Err("unexpected end of input".to_string());
        };
        match c {
            'n' => self.literal("null", Json::Null),
            't' => self.literal("true", Json::Bool(true)),
            'f' => self.literal("false", Json::Bool(false)),
            '"' => self.parse_string().map(Json::Str),
            '[' => self.parse_array(),
            '{' => self.parse_object(),
            '-' | '0'..='9' => self.parse_number(),
            _ => Err(format!("unexpected character {}", c.escape_default())),
        }
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        match self.peek() {
            Some('0') => {
                self.pos += 1;
                if matches!(self.peek(), Some('0'..='9')) {
                    return Err("leading zeros are not allowed".to_string());
                }
            }
            Some('1'..='9') => {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.pos += 1;
                }
            }
            _ => return Err("invalid number".to_string()),
        }
        if matches!(self.peek(), Some('.' | 'e' | 'E')) {
            return Err(
                "fractional/exponent JSON numbers are not supported (K0 Int only)".to_string(),
            );
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        text.parse::<i64>()
            .map(Json::Num)
            .map_err(|_| format!("invalid number `{text}` (must fit in a signed 64-bit integer)"))
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..4 {
            let Some(c) = self.bump() else {
                return Err("incomplete \\u escape in string".to_string());
            };
            let digit = c
                .to_digit(16)
                .ok_or_else(|| format!("invalid hex digit {} in \\u escape", c.escape_default()))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.bump() != Some('"') {
            return Err("expected string".to_string());
        }
        let mut out = String::new();
        loop {
            let Some(c) = self.bump() else {
                return Err("unterminated string".to_string());
            };
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let Some(e) = self.bump() else {
                        return Err("unterminated string escape".to_string());
                    };
                    match e {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let code = self.parse_hex4()?;
                            let scalar = if (0xD800..=0xDBFF).contains(&code) {
                                if self.bump() != Some('\\') || self.bump() != Some('u') {
                                    return Err("unpaired high surrogate in string".to_string());
                                }
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid low surrogate in string".to_string());
                                }
                                0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00)
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err("unpaired low surrogate in string".to_string());
                            } else {
                                code
                            };
                            let Some(ch) = char::from_u32(scalar) else {
                                return Err("invalid Unicode escape in string".to_string());
                            };
                            out.push(ch);
                        }
                        _ => return Err("invalid string escape".to_string()),
                    }
                }
                c if (c as u32) < 0x20 => {
                    return Err("unescaped control character in string".to_string());
                }
                c => out.push(c),
            }
        }
    }

    fn enter(&mut self) -> Result<(), String> {
        if self.depth >= MAX_DEPTH {
            return Err(format!("JSON nesting exceeds limit {MAX_DEPTH}"));
        }
        self.depth += 1;
        Ok(())
    }

    fn parse_array(&mut self) -> Result<Json, String> {
        self.expect('[')?;
        self.enter()?;
        let mut xs = Vec::new();
        self.skip_ws();
        if self.peek() == Some(']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Json::Arr(xs));
        }
        loop {
            xs.push(self.parse_value()?);
            self.skip_ws();
            match self.bump() {
                Some(',') => {}
                Some(']') => break,
                _ => return Err("expected `,` or `]`".to_string()),
            }
        }
        self.depth -= 1;
        Ok(Json::Arr(xs))
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.expect('{')?;
        self.enter()?;
        let mut fields = Vec::new();
        self.skip_ws();
        if self.peek() == Some('}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Json::Obj(fields));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(':')?;
            let value = self.parse_value()?;
            fields.push((key, value));
            self.skip_ws();
            match self.bump() {
                Some(',') => {}
                Some('}') => break,
                _ => return Err("expected `,` or `}`".to_string()),
            }
        }
        self.depth -= 1;
        Ok(Json::Obj(fields))
    }

    fn expect(&mut self, expected: char) -> Result<(), String> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected `{expected}`"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_serializes_json() {
        let value = parse("{\"a\":[1,true,null],\"b\":\"hi\\n\"}").unwrap();
        assert_eq!(
            value,
            Json::Obj(vec![
                (
                    "a".to_string(),
                    Json::Arr(vec![Json::Num(1), Json::Bool(true), Json::Null])
                ),
                ("b".to_string(), Json::Str("hi\n".to_string())),
            ])
        );
        assert_eq!(stringify(&value), "{\"a\":[1,true,null],\"b\":\"hi\\n\"}");
        assert_eq!(
            parse("\"\\u0041\\u00e9\\ud83d\\ude00\"").unwrap(),
            Json::Str("Aé😀".to_string())
        );
        assert_eq!(
            stringify(&Json::Str("a\"b\\c\n\u{1}".to_string())),
            "\"a\\\"b\\\\c\\n\\u0001\""
        );
    }

    #[test]
    fn rejects_invalid_json_without_panicking() {
        for bad in [
            "[1,]",
            "{\"a\":1,}",
            "01",
            "1.5",
            "1e3",
            "\"\\ud800\"",
            "\"unterminated",
            "[",
            "null x",
            "9223372036854775808",
        ] {
            assert!(parse(bad).is_err(), "should reject {bad:?}");
        }
        let deep = "[".repeat(1000) + &"]".repeat(1000);
        assert!(parse(&deep).is_err());
    }
}
