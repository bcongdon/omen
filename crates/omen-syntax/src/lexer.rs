//! Source text to tokens. Reports invalid characters, strings and numbers.

use crate::token::{Token, TokenKind, Tokens};
use omen_diag::{Code, Diagnostic, Edit, Fix, SourceFile, Span};

/// Tokenizes a file. Invalid input becomes `Error` tokens plus diagnostics.
pub fn lex(file: &SourceFile) -> (Tokens, Vec<Diagnostic>) {
    let mut lexer = Lexer {
        file,
        text: &file.text,
        pos: 0,
        tokens: Vec::new(),
        comments: Vec::new(),
        first_comment: 0,
        diagnostics: Vec::new(),
    };
    lexer.run();
    (Tokens { list: lexer.tokens, comments: lexer.comments }, lexer.diagnostics)
}

struct Lexer<'a> {
    file: &'a SourceFile,
    text: &'a str,
    pos: usize,
    tokens: Vec<Token>,
    comments: Vec<Span>,
    first_comment: usize,
    diagnostics: Vec<Diagnostic>,
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

impl Lexer<'_> {
    fn byte(&self, ahead: usize) -> u8 {
        self.text.as_bytes().get(self.pos + ahead).copied().unwrap_or(0)
    }

    fn eat_while(&mut self, test: impl Fn(u8) -> bool) {
        while self.pos < self.text.len() && test(self.byte(0)) {
            self.pos += 1;
        }
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        let comments = self.first_comment..self.comments.len();
        self.first_comment = self.comments.len();
        self.tokens.push(Token { kind, span: Span::new(start, self.pos), comments });
    }

    fn error(
        &self,
        span: Span,
        message: impl Into<String>,
        label: impl Into<String>,
    ) -> Diagnostic {
        Diagnostic::new(Code::ESyntax, message).at(self.file, span, label)
    }

    fn run(&mut self) {
        loop {
            self.eat_while(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'));
            let start = self.pos;
            if start == self.text.len() {
                self.push(TokenKind::Eof, start);
                return;
            }
            match self.byte(0) {
                b'/' if self.byte(1) == b'/' => {
                    self.eat_while(|b| b != b'\n');
                    let line = self.text[start..self.pos].trim_end();
                    self.comments.push(Span::new(start, start + line.len()));
                }
                b if is_ident_start(b) => {
                    self.eat_while(is_ident);
                    self.push(TokenKind::Ident, start);
                }
                b if b.is_ascii_digit() => self.number(start),
                b'"' => self.string(start),
                _ => self.punct(start),
            }
        }
    }

    fn number(&mut self, start: usize) {
        self.eat_while(|b| b.is_ascii_digit());
        if self.byte(0) == b'.' && self.byte(1).is_ascii_digit() {
            self.pos += 1;
            self.eat_while(|b| b.is_ascii_digit());
        }
        let end = self.pos;
        if is_ident_start(self.byte(0)) {
            self.eat_while(is_ident);
            let suffix = self.text[end..self.pos].to_string();
            let number = &self.text[start..end];
            let error = self.error(
                Span::new(start, self.pos),
                format!("`{number}{suffix}` is not a number."),
                "invalid number",
            );
            let error = if suffix.starts_with(|c: char| c.is_ascii_uppercase()) && suffix.len() > 1
            {
                error.fix(Fix::suggest(
                    format!("Write a unit suffix after a dot: `{number}.{suffix}`."),
                    vec![Edit::new(self.file, Span::new(end, end), ".")],
                ))
            } else {
                error.help("Numbers are plain decimals. There is no exponent or digit separator.")
            };
            self.diagnostics.push(error);
        } else if self.byte(0) == b'.' && !is_ident_start(self.byte(1)) {
            self.pos += 1;
            let error = self
                .error(
                    Span::new(start, self.pos),
                    "A decimal point needs digits on both sides.",
                    "missing fraction",
                )
                .fix(Fix::suggest(
                    format!("Write `{}.0`.", &self.text[start..end]),
                    vec![Edit::new(self.file, Span::new(self.pos, self.pos), "0")],
                ));
            self.diagnostics.push(error);
        }
        self.push(TokenKind::Number, start);
    }

    fn string(&mut self, start: usize) {
        self.pos += 1;
        loop {
            match self.byte(0) {
                b'"' => {
                    self.pos += 1;
                    break;
                }
                b'\n' | b'\r' | 0 if self.pos >= self.text.len() || self.byte(0) != 0 => {
                    let error = self
                        .error(
                            Span::new(start, self.pos),
                            "This string has no closing quote on its line.",
                            "unterminated string",
                        )
                        .help("Close the string with `\"`, or write a line break as `\\n`.");
                    self.diagnostics.push(error);
                    self.push(TokenKind::Error, start);
                    return;
                }
                b'\\' => self.escape(),
                b if b < 0x20 => {
                    let at = self.pos;
                    self.pos += 1;
                    let error = self
                        .error(
                            Span::new(at, self.pos),
                            "Control characters in strings must be escaped.",
                            "raw control character",
                        )
                        .help(format!("Write `\\u{b:04x}`."));
                    self.diagnostics.push(error);
                }
                _ => {
                    self.pos += self.text[self.pos..].chars().next().map_or(1, char::len_utf8);
                }
            }
        }
        self.push(TokenKind::Str, start);
    }

    fn escape(&mut self) {
        let start = self.pos;
        self.pos += 1;
        let ok = match self.byte(0) {
            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                self.pos += 1;
                true
            }
            b'u' => {
                self.pos += 1;
                match self.hex4() {
                    Some(0xD800..=0xDBFF) => {
                        self.byte(0) == b'\\' && self.byte(1) == b'u' && {
                            self.pos += 2;
                            matches!(self.hex4(), Some(0xDC00..=0xDFFF))
                        }
                    }
                    Some(0xDC00..=0xDFFF) | None => false,
                    Some(_) => true,
                }
            }
            _ => false,
        };
        if !ok {
            // Cover the offending character without crossing the line or the quote.
            if self.pos == start + 1 && !matches!(self.byte(0), b'\n' | b'\r' | 0) {
                self.pos += self.text[self.pos..].chars().next().map_or(0, char::len_utf8);
            }
            let error = self
                .error(
                    Span::new(start, self.pos),
                    "This is not a JSON string escape.",
                    "invalid escape",
                )
                .help("Use `\\\"`, `\\\\`, `\\/`, `\\b`, `\\f`, `\\n`, `\\r`, `\\t` or `\\uXXXX`.");
            self.diagnostics.push(error);
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.text.as_bytes().get(self.pos..self.pos + 4)?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let value = u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
        self.pos += 4;
        Some(value)
    }

    fn punct(&mut self, start: usize) {
        use TokenKind::*;
        let two = match (self.byte(0), self.byte(1)) {
            (b'<', b'=') => Some(Le),
            (b'>', b'=') => Some(Ge),
            (b'=', b'=') => Some(EqEq),
            (b'!', b'=') => Some(Ne),
            (b'=', b'>') => Some(FatArrow),
            (b'-', b'>') => Some(Arrow),
            (b'&', b'&') => Some(AndAnd),
            (b'|', b'|') => Some(OrOr),
            (b'.', b'.') => Some(DotDot),
            _ => None,
        };
        if let Some(kind) = two {
            self.pos += 2;
            return self.push(kind, start);
        }
        let one = match self.byte(0) {
            b'(' => LParen,
            b')' => RParen,
            b'{' => LBrace,
            b'}' => RBrace,
            b'[' => LBracket,
            b']' => RBracket,
            b'<' => Lt,
            b'>' => Gt,
            b'=' => Eq,
            b'+' => Plus,
            b'-' => Minus,
            b'*' => Star,
            b'/' => Slash,
            b'!' => Bang,
            b'|' => Pipe,
            b'@' => At,
            b',' => Comma,
            b';' => Semi,
            b':' => Colon,
            b'.' => Dot,
            b'?' => Question,
            _ => return self.invalid(start),
        };
        self.pos += 1;
        self.push(one, start);
    }

    fn invalid(&mut self, start: usize) {
        let first = self.text[start..].chars().next().unwrap_or('\0');
        self.pos += first.len_utf8();
        // One report for a run such as a non-ASCII word.
        while let Some(c) = self.text[self.pos..].chars().next() {
            if c.is_ascii() || c.is_whitespace() {
                break;
            }
            self.pos += c.len_utf8();
        }
        let shown: String =
            self.text[start..self.pos].chars().flat_map(char::escape_debug).collect();
        let error = self.error(
            Span::new(start, self.pos),
            format!("`{shown}` is not valid here."),
            "invalid character",
        );
        let error = match first {
            '&' => error.help("Logical and is `&&`."),
            '\'' | '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}' => {
                error.help("Strings use straight double quotes.")
            }
            '%' => error.help("Omen has no remainder or percent operator. Write 5% as `0.05`."),
            '#' => error.help("Comments start with `//`."),
            '\u{FEFF}' => error.help("Save the file as UTF-8 without a byte order mark."),
            c if !c.is_ascii() => error.help("Names use ASCII letters, digits and underscores."),
            _ => error,
        };
        self.diagnostics.push(error);
        self.push(TokenKind::Error, start);
    }
}

/// Decodes a string token. Invalid escapes were already reported, so they are kept raw.
pub(crate) fn unescape(token: &str) -> String {
    let body = token.strip_prefix('"').unwrap_or(token);
    let body = body.strip_suffix('"').unwrap_or(body);
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let simple = match rest.as_bytes().get(1) {
            Some(b'"') => Some('"'),
            Some(b'\\') => Some('\\'),
            Some(b'/') => Some('/'),
            Some(b'b') => Some('\u{8}'),
            Some(b'f') => Some('\u{c}'),
            Some(b'n') => Some('\n'),
            Some(b'r') => Some('\r'),
            Some(b't') => Some('\t'),
            _ => None,
        };
        if let Some(c) = simple {
            out.push(c);
            rest = &rest[2..];
            continue;
        }
        let unit = |s: &str| {
            s.strip_prefix("\\u")
                .and_then(|h| h.get(..4))
                .and_then(|h| u16::from_str_radix(h, 16).ok())
        };
        let first = unit(rest);
        let second = rest.get(6..).and_then(unit);
        let decoded = match (first, second) {
            (Some(a), Some(b)) if (0xD800..0xDC00).contains(&a) => {
                char::decode_utf16([a, b]).next().and_then(Result::ok).map(|c| (c, 12))
            }
            (Some(a), _) => char::from_u32(u32::from(a)).map(|c| (c, 6)),
            _ => None,
        };
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('\\');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
