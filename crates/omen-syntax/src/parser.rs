//! Recursive descent parser for `docs/spec/GRAMMAR.md`, edition 0.
//!
//! A production that cannot continue records one diagnostic and returns
//! [`Failed`]. The nearest enclosing `let` statement, block or item catches it
//! and resumes at the next boundary, so one mistake produces one report.

use crate::ast::*;
use crate::lexer::{lex, unescape};
use crate::token::{Token, TokenKind, Tokens};
use omen_diag::{Code, Diagnostic, Edit, Fix, SourceFile, Span, closest, sort_diagnostics};

/// Limit on syntax tree height, so no phase can exhaust its stack.
pub const MAX_DEPTH: u32 = 200;

#[derive(Clone, Debug)]
pub struct Parsed {
    pub file: File,
    /// Tokens as the parser consumed them: `>=` and `||` are split where a type
    /// argument list or lambda parameter list ends.
    pub tokens: Tokens,
    pub diagnostics: Vec<Diagnostic>,
}

/// Parses one module.
pub fn parse(file: &SourceFile) -> Parsed {
    let (tokens, diagnostics) = lex(file);
    let mut parser = Parser {
        file,
        tokens,
        pos: 0,
        diagnostics,
        expected: Vec::new(),
        nesting: 0,
        item: None,
        fatal: false,
    };
    let items = parser.items();
    let mut diagnostics = parser.diagnostics;
    sort_diagnostics(&mut diagnostics);
    Parsed {
        file: File { items, span: Span::new(0, file.text.len()) },
        tokens: parser.tokens,
        diagnostics,
    }
}

/// The failure was already reported.
struct Failed;

type Parse<T> = Result<T, Failed>;

struct Parser<'a> {
    file: &'a SourceFile,
    tokens: Tokens,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    /// Descriptions of what would have been accepted at `pos`.
    expected: Vec<&'static str>,
    nesting: u32,
    /// Description and header span of the item being parsed.
    item: Option<(String, Span)>,
    fatal: bool,
}

/// Words that begin an item. Elsewhere all but `let` are ordinary names.
pub const ITEM_WORDS: &[&str] = &[
    "facts",
    "guesses",
    "preferences",
    "sensor",
    "credal",
    "require",
    "import",
    "pub",
    "data",
    "let",
    "type",
    "unit",
    "linear",
    "affine",
    "struct",
    "enum",
    "stochastic",
    "fn",
    "policy",
    "provide",
    "report",
    "xray",
    "check",
    "reject",
];

/// Words that begin or continue an expression, and so can never be read back as a name.
pub const RESERVED: &[&str] =
    &["true", "false", "if", "else", "match", "let", "decide", "update", "belief"];

use TokenKind as T;

impl Parser<'_> {
    // ---- token access -------------------------------------------------

    fn peek(&self) -> &Token {
        &self.tokens.list[self.pos]
    }

    fn kind(&self) -> TokenKind {
        self.peek().kind
    }

    fn nth(&self, ahead: usize) -> &Token {
        let last = self.tokens.list.len() - 1;
        &self.tokens.list[(self.pos + ahead).min(last)]
    }

    fn text_of(&self, token: &Token) -> &str {
        token.span.text(&self.file.text)
    }

    fn text(&self) -> &str {
        self.text_of(self.peek())
    }

    fn start(&self) -> usize {
        self.peek().span.start
    }

    fn previous_end(&self) -> usize {
        self.pos.checked_sub(1).map_or(0, |i| self.tokens.list[i].span.end)
    }

    fn span_from(&self, start: usize) -> Span {
        Span::new(start, self.previous_end().max(start))
    }

    fn bump(&mut self) -> Span {
        let span = self.peek().span;
        if self.kind() != T::Eof {
            self.pos += 1;
        }
        self.expected.clear();
        span
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.kind() == kind
    }

    fn at_word(&self, word: &str) -> bool {
        self.at(T::Ident) && self.text() == word
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            self.expect_note(kind.describe());
            false
        }
    }

    fn eat_word(&mut self, word: &'static str) -> bool {
        if self.at_word(word) {
            self.bump();
            true
        } else {
            self.expect_note(word);
            false
        }
    }

    fn expect_note(&mut self, what: &'static str) {
        if !self.expected.contains(&what) {
            self.expected.push(what);
        }
    }

    fn expect(&mut self, kind: TokenKind) -> Parse<Span> {
        let span = self.peek().span;
        if self.eat(kind) { Ok(span) } else { Err(self.unexpected()) }
    }

    fn expect_word(&mut self, word: &'static str) -> Parse<Span> {
        let span = self.peek().span;
        if self.eat_word(word) { Ok(span) } else { Err(self.unexpected()) }
    }

    /// Splits a two-character token so its first character can be consumed alone.
    fn split(&mut self, first: TokenKind, second: TokenKind) {
        let token = self.tokens.list[self.pos].clone();
        let middle = token.span.start + 1;
        self.tokens.list[self.pos] = Token {
            kind: first,
            span: Span::new(token.span.start, middle),
            comments: token.comments.clone(),
        };
        let after = token.comments.end..token.comments.end;
        self.tokens.list.insert(
            self.pos + 1,
            Token { kind: second, span: Span::new(middle, token.span.end), comments: after },
        );
    }

    /// Closes a type argument list, splitting `>=` as in `List<Bool>= [..]`.
    fn close_angle(&mut self) -> Parse<Span> {
        if self.at(T::Ge) {
            self.split(T::Gt, T::Eq);
        }
        self.expect(T::Gt)
    }

    // ---- diagnostics --------------------------------------------------

    fn describe_found(&self) -> String {
        match self.kind() {
            T::Ident | T::Number | T::Str => format!("`{}`", self.text()),
            kind => kind.describe().to_string(),
        }
    }

    fn report(&mut self, diagnostic: Diagnostic) {
        let mut diagnostic = diagnostic;
        if let Some((name, span)) = &self.item {
            diagnostic.context.insert("item".into(), name.clone());
            diagnostic = diagnostic.related(self.file, *span, format!("while reading `{name}`"));
        }
        self.diagnostics.push(diagnostic);
    }

    fn syntax(
        &self,
        span: Span,
        message: impl Into<String>,
        label: impl Into<String>,
    ) -> Diagnostic {
        Diagnostic::new(Code::ESyntax, message).at(self.file, span, label)
    }

    /// Reports the current token using the accumulated expectations.
    fn unexpected(&mut self) -> Failed {
        self.unexpected_with(|d| d)
    }

    fn unexpected_with(&mut self, extend: impl FnOnce(Diagnostic) -> Diagnostic) -> Failed {
        if self.at(T::Error) || self.fatal {
            return Failed; // The lexer or the depth guard already explained this.
        }
        let expected = std::mem::take(&mut self.expected);
        let words: Vec<String> =
            expected
                .iter()
                .map(|e| {
                    if e.contains('`') || e.contains(' ') {
                        e.to_string()
                    } else {
                        format!("`{e}`")
                    }
                })
                .collect();
        let found = self.describe_found();
        let list = match words.as_slice() {
            [] => "something else".to_string(),
            [one] => one.clone(),
            [head @ .., last] => format!("{} or {last}", head.join(", ")),
        };
        // Something missing at a line end belongs to that line, not to the next one.
        let (here, end) = (self.peek().span, self.previous_end());
        let new_line = self.file.text[end..here.start].contains('\n');
        let missing = self.pos > 0 && (new_line || self.at(T::Eof));
        let span = if missing { Span::new(end, end) } else { here };
        let diagnostic = self
            .syntax(span, format!("Expected {list}, found {found}."), format!("expected {list}"))
            .context("expected", words.join(", "))
            .context("found", found.trim_matches('`'));
        let diagnostic = extend(diagnostic);
        self.report(diagnostic);
        Failed
    }

    fn enter(&mut self) -> Parse<()> {
        self.nesting += 1;
        if self.nesting > MAX_DEPTH { Err(self.too_deep(self.peek().span)) } else { Ok(()) }
    }

    fn leave(&mut self) {
        self.nesting -= 1;
    }

    /// Gives up on the file: recovering inside a runaway nest only repeats the error.
    fn too_deep(&mut self, span: Span) -> Failed {
        if !self.fatal {
            let diagnostic = self
                .syntax(span, format!("This nests more than {MAX_DEPTH} levels deep."), "too deep")
                .context("limit", MAX_DEPTH.to_string())
                .help(
                    "Name intermediate results with `let`, or split the expression into functions.",
                );
            self.report(diagnostic);
            self.fatal = true;
        }
        self.pos = self.tokens.list.len() - 1;
        Failed
    }

    fn make(&mut self, kind: ExprKind, span: Span) -> Parse<Expr> {
        let expr = Expr::new(kind, span);
        if expr.depth > MAX_DEPTH { Err(self.too_deep(span)) } else { Ok(expr) }
    }

    // ---- recovery -----------------------------------------------------

    /// An item keyword in column one is a boundary no matter what is unclosed.
    fn at_item_start(&self) -> bool {
        let token = self.peek();
        token.kind == T::Ident
            && (token.span.start == 0 || self.file.text.as_bytes()[token.span.start - 1] == b'\n')
            && ITEM_WORDS.contains(&self.text())
    }

    fn nesting_since(&self, from: usize) -> i32 {
        let mut depth = 0;
        for token in &self.tokens.list[from..self.pos] {
            match token.kind {
                T::LBrace | T::LParen | T::LBracket => depth += 1,
                T::RBrace | T::RParen | T::RBracket => depth = (depth - 1).max(0),
                _ => {}
            }
        }
        depth
    }

    fn skip_item(&mut self, from: usize) {
        if self.pos == from {
            self.bump();
        }
        let mut depth = self.nesting_since(from);
        // The failing token may already be past the end of the item.
        let finished =
            depth == 0 && self.pos > from && self.tokens.list[self.pos - 1].kind == T::Semi;
        while !finished && !self.at(T::Eof) && !self.at_item_start() {
            match self.kind() {
                T::LBrace | T::LParen | T::LBracket => depth += 1,
                T::RParen | T::RBracket => depth = (depth - 1).max(0),
                T::RBrace => {
                    depth -= 1;
                    if depth <= 0 {
                        self.bump();
                        break;
                    }
                }
                T::Semi if depth == 0 => {
                    self.bump();
                    break;
                }
                _ => {}
            }
            self.bump();
        }
        self.expected.clear();
    }

    /// Moves past a broken statement. `Ok(true)` means the block continues.
    fn skip_statement(&mut self, from: usize) -> Parse<bool> {
        let mut depth = self.nesting_since(from);
        loop {
            match self.kind() {
                T::Eof => return Err(Failed),
                _ if self.at_item_start() => return Err(Failed),
                T::LBrace | T::LParen | T::LBracket => depth += 1,
                T::RBrace if depth == 0 => {
                    self.expected.clear();
                    return Ok(false);
                }
                T::RBrace | T::RParen | T::RBracket => depth = (depth - 1).max(0),
                T::Semi if depth == 0 => {
                    self.bump();
                    return Ok(true);
                }
                _ => {}
            }
            self.bump();
        }
    }

    // ---- lists --------------------------------------------------------

    /// Comma separated values up to `close`, which is consumed. Allows a trailing comma.
    fn list<X>(
        &mut self,
        close: TokenKind,
        mut element: impl FnMut(&mut Self) -> Parse<X>,
    ) -> Parse<Vec<X>> {
        let mut items = Vec::new();
        loop {
            if self.eat(close) {
                return Ok(items);
            }
            items.push(element(self)?);
            if !self.eat(T::Comma) {
                self.expect(close)?;
                return Ok(items);
            }
        }
    }

    /// Like [`Self::list`], but the grammar requires at least one element.
    fn nonempty<X>(
        &mut self,
        close: TokenKind,
        what: &'static str,
        element: impl FnMut(&mut Self) -> Parse<X>,
    ) -> Parse<Vec<X>> {
        if self.at(close) {
            self.expected.clear();
            self.expect_note(what);
            return Err(self.unexpected());
        }
        self.list(close, element)
    }

    // ---- names --------------------------------------------------------

    /// Any identifier, as after a dot.
    fn word(&mut self, what: &'static str) -> Parse<Ident> {
        if self.at(T::Ident) {
            let name = self.text().to_string();
            Ok(Ident { name, span: self.bump() })
        } else {
            self.expect_note(what);
            Err(self.unexpected())
        }
    }

    /// An identifier that introduces or refers to a name.
    fn ident(&mut self, what: &'static str) -> Parse<Ident> {
        if self.at(T::Ident) && (RESERVED.contains(&self.text()) || self.text() == "_") {
            let name = self.text().to_string();
            let span = self.peek().span;
            let mut diagnostic = self
                .syntax(
                    span,
                    format!("`{name}` is reserved and cannot be {what}."),
                    "reserved word",
                )
                .context("expected", what)
                .context("found", name.clone());
            if name == "_" {
                diagnostic = diagnostic.help("Name it, for example `_unused`.");
            }
            self.report(diagnostic);
            return Err(Failed);
        }
        self.word(what)
    }

    /// A name with a required case, for constructors, types and policies.
    fn upper_ident(&mut self, what: &'static str) -> Parse<Ident> {
        let ident = self.ident(what)?;
        if !is_upper(&ident.name) {
            let mut fixed = ident.name.trim_start_matches('_').to_string();
            if let Some(first) = fixed.get(..1).map(str::to_ascii_uppercase) {
                fixed.replace_range(..1, &first);
            }
            let diagnostic = self
                .syntax(
                    ident.span,
                    format!("`{}` must start with an uppercase letter to be {what}.", ident.name),
                    "needs an uppercase initial",
                )
                .help(format!("Rename it to `{fixed}` everywhere it is used."));
            self.report(diagnostic);
        }
        Ok(ident)
    }

    fn path(&mut self, what: &'static str) -> Parse<Path> {
        let first = self.ident(what)?;
        let mut span = first.span;
        let mut segments = vec![first];
        while self.at(T::Dot) {
            self.bump();
            let next = self.word("a name after `.`")?;
            span = span.to(next.span);
            segments.push(next);
        }
        Ok(Path { segments, span })
    }

    fn string(&mut self, what: &'static str) -> Parse<StrLit> {
        if self.at(T::Str) {
            let value = unescape(self.text());
            Ok(StrLit { value, span: self.bump() })
        } else {
            self.expect_note(what);
            Err(self.unexpected())
        }
    }

    // ---- items --------------------------------------------------------

    fn items(&mut self) -> Vec<Item> {
        let mut items = Vec::new();
        while !self.at(T::Eof) {
            let from = self.pos;
            self.item = None;
            match self.item() {
                Ok(item) => items.push(item),
                Err(Failed) => self.skip_item(from),
            }
            self.item = None;
            self.stray_semicolon();
        }
        items
    }

    fn stray_semicolon(&mut self) {
        while self.at(T::Semi) {
            let span = self.bump();
            let diagnostic = self
                .syntax(span, "This `;` ends nothing.", "unneeded semicolon")
                .context("found", ";")
                .fix(Fix::safe("Delete the semicolon.", vec![Edit::new(self.file, span, "")]));
            self.report(diagnostic);
        }
    }

    /// Remembers the item header for diagnostics inside its body.
    fn set_item(&mut self, start: usize, description: String) {
        self.item = Some((description, self.span_from(start)));
    }

    fn end_item(&mut self) -> Parse<()> {
        if self.at(T::Semi) {
            self.bump();
            return Ok(());
        }
        self.missing_semicolon("item")
    }

    /// Reports a missing `;`. Continues as if it were there when a new line follows.
    fn missing_semicolon(&mut self, what: &str) -> Parse<()> {
        self.expect_note(T::Semi.describe());
        let end = self.previous_end();
        let line_break = self.file.text[end..self.start()].contains('\n') || self.at(T::Eof);
        let edit = Edit::new(self.file, Span::new(end, end), ";");
        let title = format!("End the {what} with `;`.");
        let failed = self.unexpected_with(|d| {
            if line_break { d.fix(Fix::suggest(title, vec![edit])) } else { d }
        });
        if line_break && !self.at(T::Error) { Ok(()) } else { Err(failed) }
    }

    fn item(&mut self) -> Parse<Item> {
        let start = self.start();
        let public = self.at_word("pub");
        if public {
            self.bump();
        }
        let word = if self.at(T::Ident) { self.text().to_string() } else { String::new() };
        let root = matches!(
            word.as_str(),
            "import"
                | "provide"
                | "report"
                | "xray"
                | "check"
                | "reject"
                | "require"
                | "facts"
                | "guesses"
                | "preferences"
        );
        if public && root {
            let span = Span::new(start, start + 3);
            let after = Span::new(start, self.start());
            let diagnostic = self
                .syntax(span, format!("`{word}` cannot be public."), "only declarations take `pub`")
                .fix(Fix::suggest("Delete `pub`.", vec![Edit::new(self.file, after, "")]));
            self.report(diagnostic);
        }
        let kind = match word.as_str() {
            "import" => self.import(start)?,
            "data" => {
                self.bump();
                let name = self.ident("a data hook name")?;
                self.set_item(start, format!("data {}", name.name));
                self.expect(T::Colon)?;
                let ty = self.ty()?;
                self.end_item()?;
                ItemKind::Data { name, ty }
            }
            "let" => {
                self.bump();
                let name = self.ident("a constant name")?;
                self.set_item(start, format!("let {}", name.name));
                let ty = if self.eat(T::Colon) { Some(self.ty()?) } else { None };
                self.expect(T::Eq)?;
                let value = self.expr()?;
                self.end_item()?;
                ItemKind::Let { name, ty, value }
            }
            "type" => self.type_decl(start)?,
            "unit" => {
                self.bump();
                let name = self.ident("a unit name")?;
                self.set_item(start, format!("unit {}", name.name));
                let value = if self.eat(T::Eq) { Some(self.expr()?) } else { None };
                self.end_item()?;
                ItemKind::Unit { name, value }
            }
            "linear" | "affine" | "struct" => self.struct_decl(start)?,
            "enum" => {
                self.bump();
                let name = self.upper_ident("an enum name")?;
                self.set_item(start, format!("enum {}", name.name));
                self.expect(T::LBrace)?;
                let variants = self.nonempty(T::RBrace, "a variant", Self::variant)?;
                ItemKind::Enum { name, variants }
            }
            "stochastic" | "fn" => ItemKind::Fn(self.fn_decl(start)?),
            "policy" => self.policy(start)?,
            "provide" => {
                self.bump();
                let hook = self.path("a data hook")?;
                self.set_item(start, format!("provide {}", hook.text()));
                self.expect(T::Eq)?;
                let value = self.expr()?;
                self.end_item()?;
                ItemKind::Provide { hook, value }
            }
            "report" => {
                self.bump();
                let name = self.ident("a report name")?;
                self.set_item(start, format!("report {}", name.name));
                self.expect(T::Eq)?;
                let value = self.expr()?;
                self.end_item()?;
                ItemKind::Report { name, value }
            }
            "xray" => {
                self.bump();
                let report = self.ident("a report name")?;
                self.set_item(start, format!("xray {}", report.name));
                self.end_item()?;
                ItemKind::Xray { report }
            }
            "check" => self.check(start)?,
            "facts" | "guesses" | "preferences" => self.group(start)?,
            "sensor" => self.sensor(start)?,
            "credal" => self.credal(start)?,
            "require" => {
                self.bump();
                self.set_item(start, "require".into());
                let condition = self.expr()?;
                self.end_item()?;
                ItemKind::Require { condition }
            }
            "reject" => {
                self.bump();
                let code = self.string("a diagnostic code string")?;
                self.set_item(start, format!("reject {:?}", code.value));
                let body = self.block()?;
                ItemKind::Reject { code, body }
            }
            _ => return Err(self.not_an_item(&word)),
        };
        Ok(Item { public, kind, span: self.span_from(start) })
    }

    fn not_an_item(&mut self, word: &str) -> Failed {
        self.expected.clear();
        self.expect_note("an item such as `fn`, `let` or `report`");
        let near = closest(word, ITEM_WORDS.iter().copied());
        let hint = match word {
            "module" | "mod" | "use" | "from" | "include" => Some(
                "Modules are files. Import one with `import \"file.omn\" as name;`.".to_string(),
            ),
            "def" | "function" | "func" => Some("Functions are declared with `fn`.".to_string()),
            "const" | "var" | "val" => Some("Constants are declared with `let`.".to_string()),
            "test" | "assert" => Some("Tests are `check exact name { condition }`.".to_string()),
            _ => near.first().map(|w| format!("Did you mean `{w}`?")),
        };
        self.unexpected_with(|d| {
            let d = d.context("items", ITEM_WORDS.join(", "));
            match hint {
                Some(hint) => d.help(hint),
                None => d,
            }
        })
    }

    fn import(&mut self, start: usize) -> Parse<ItemKind> {
        self.bump();
        let path = self.string("a module path string")?;
        self.set_item(start, format!("import {:?}", path.value));
        self.expect_word("as")?;
        let alias = self.ident("a module alias")?;
        self.end_item()?;
        Ok(ItemKind::Import { path, alias })
    }

    fn type_decl(&mut self, start: usize) -> Parse<ItemKind> {
        self.bump();
        let name = self.upper_ident("a type name")?;
        self.set_item(start, format!("type {}", name.name));
        let params = if self.eat(T::Lt) {
            if self.at(T::Gt) {
                self.expect_note("a type parameter");
                return Err(self.unexpected());
            }
            let mut params = vec![self.upper_ident("a type parameter")?];
            while self.eat(T::Comma) && !matches!(self.kind(), T::Gt | T::Ge) {
                params.push(self.upper_ident("a type parameter")?);
            }
            self.close_angle()?;
            params
        } else {
            Vec::new()
        };
        self.expect(T::Eq)?;
        let ty = self.ty()?;
        let predicate = if self.eat_word("where") { Some(self.expr()?) } else { None };
        self.end_item()?;
        Ok(ItemKind::Type { name, params, ty, predicate })
    }

    fn struct_decl(&mut self, start: usize) -> Parse<ItemKind> {
        let usage = match self.text() {
            "linear" => Usage::Linear,
            "affine" => Usage::Affine,
            _ => Usage::Unrestricted,
        };
        if usage != Usage::Unrestricted {
            self.bump();
        }
        self.expect_word("struct")?;
        let name = self.upper_ident("a struct name")?;
        self.set_item(start, format!("struct {}", name.name));
        self.expect(T::LBrace)?;
        let fields = self.list(T::RBrace, |p| p.field("a field name"))?;
        Ok(ItemKind::Struct { usage, name, fields })
    }

    fn field(&mut self, what: &'static str) -> Parse<Field> {
        let name = self.ident(what)?;
        self.expect(T::Colon)?;
        let ty = self.ty()?;
        let span = name.span.to(ty.span);
        Ok(Field { name, ty, span })
    }

    fn variant(&mut self) -> Parse<Variant> {
        let name = self.upper_ident("a variant")?;
        let start = name.span.start;
        let args = if self.eat(T::LParen) {
            self.nonempty(T::RParen, "a payload type", Self::ty)?
        } else {
            Vec::new()
        };
        Ok(Variant { name, args, span: self.span_from(start) })
    }

    fn fn_decl(&mut self, start: usize) -> Parse<FnDecl> {
        let stochastic = self.at_word("stochastic");
        if stochastic {
            self.bump();
        }
        self.expect_word("fn")?;
        let name = self.ident("a function name")?;
        self.set_item(start, format!("fn {}", name.name));
        if self.at(T::Lt) {
            self.expect_note(T::LParen.describe());
            return Err(self.unexpected_with(|d| {
                d.help("Functions take no type parameters in edition 0. Use concrete types.")
            }));
        }
        self.expect(T::LParen)?;
        let params = self.list(T::RParen, |p| p.field("a parameter name"))?;
        if !self.eat(T::Arrow) {
            return Err(
                self.unexpected_with(|d| d.help("Every function declares its result: `-> Type`."))
            );
        }
        let ret = self.ty()?;
        let introduces = if self.eat_word("introduces") {
            self.expect(T::LBrace)?;
            Some(self.list(T::RBrace, |p| p.ident("a provenance kind"))?)
        } else {
            None
        };
        let needs = if self.eat_word("needs") {
            self.expect(T::LBrace)?;
            Some(self.list(T::RBrace, Self::ty)?)
        } else {
            None
        };
        let body = self.block()?;
        Ok(FnDecl { stochastic, name, params, ret, introduces, needs, body })
    }

    fn group(&mut self, start: usize) -> Parse<ItemKind> {
        let (standing, what) = match self.text() {
            "facts" => (GroupKind::Facts, "a citation string"),
            "guesses" => (GroupKind::Guesses, "a rationale string"),
            _ => (GroupKind::Preferences, "a rationale string"),
        };
        self.bump();
        let text = self.string(what)?;
        self.set_item(start, format!("{} {:?}", standing.as_str(), text.value));
        self.expect(T::LBrace)?;
        let mut lets = Vec::new();
        while !self.eat(T::RBrace) {
            let from = self.start();
            let public = self.at_word("pub");
            if public {
                self.bump();
            }
            if !self.eat_word("let") {
                return Err(self.unexpected_with(|d| {
                    d.help("A group holds only declarations: `let rate: Prob = 0.05;`.")
                }));
            }
            let name = self.ident("a constant name")?;
            let ty = if self.eat(T::Colon) { Some(self.ty()?) } else { None };
            self.expect(T::Eq)?;
            let value = self.expr()?;
            if self.at(T::Semi) {
                self.bump();
            } else {
                self.missing_semicolon("declaration")?;
            }
            lets.push(GroupLet { public, name, ty, value, span: self.span_from(from) });
        }
        if lets.is_empty() {
            let span = self.span_from(start);
            let diagnostic = self
                .syntax(span, "This group declares nothing.", "empty group")
                .context("expected", "let")
                .help("Declare at least one named value, or delete the group.");
            self.report(diagnostic);
        }
        Ok(ItemKind::Group { standing, text, lets })
    }

    fn sensor(&mut self, start: usize) -> Parse<ItemKind> {
        self.bump();
        let name = self.ident("a sensor name")?;
        self.set_item(start, format!("sensor {}", name.name));
        self.expect(T::LParen)?;
        let param = self.field("the hidden input")?;
        self.eat(T::Comma);
        self.expect(T::RParen)?;
        self.expect(T::Arrow)?;
        let ret = self.ty()?;
        if !self.eat_word("because") {
            return Err(self.unexpected_with(|d| {
                d.help("A sensor discloses hidden state, so it states why: `because \"weekly lab report\"`.")
            }));
        }
        let rationale = self.string("a rationale string")?;
        let body = self.block()?;
        Ok(ItemKind::Sensor { name, param, ret, rationale, body })
    }

    fn credal(&mut self, start: usize) -> Parse<ItemKind> {
        self.bump();
        let name = self.ident("a credal set name")?;
        self.set_item(start, format!("credal {}", name.name));
        self.expect(T::LParen)?;
        let axes = self.nonempty(T::RParen, "a scenario enum", |p| p.path("a scenario enum"))?;
        if !self.eat_word("because") {
            return Err(self.unexpected_with(|d| {
                d.help("A credal set states where its bounds come from: `because \"urn draw records\"`.")
            }));
        }
        let rationale = self.string("a rationale string")?;
        self.expect(T::LBrace)?;
        let bounds = self.nonempty(T::RBrace, "a bound", Self::expr)?;
        Ok(ItemKind::Credal { name, axes, rationale, bounds })
    }

    fn policy(&mut self, start: usize) -> Parse<ItemKind> {
        self.bump();
        let name = self.upper_ident("a policy name")?;
        self.set_item(start, format!("policy {}", name.name));
        self.expect(T::LParen)?;
        if self.at(T::RParen) {
            self.expect_note("a view parameter");
            return Err(self.unexpected_with(|d| {
                d.help(
                    "A policy has one view parameter. Write `(view: Unit)` when it sees nothing.",
                )
            }));
        }
        let param = self.field("a view parameter")?;
        self.eat(T::Comma);
        if !self.eat(T::RParen) {
            return Err(self.unexpected_with(|d| {
                d.help(
                    "A policy has exactly one view parameter. Bundle several inputs in a struct.",
                )
            }));
        }
        self.expect(T::Arrow)?;
        let ret = self.ty()?;
        let body = self.block()?;
        Ok(ItemKind::Policy { name, param, ret, body })
    }

    fn check(&mut self, start: usize) -> Parse<ItemKind> {
        self.bump();
        let mode = CheckMode::ALL.into_iter().find(|m| self.at_word(m.as_str()));
        let Some(mode) = mode else {
            for mode in CheckMode::ALL {
                self.expect_note(mode.as_str());
            }
            return Err(self.unexpected_with(|d| {
                d.help("Write the mode before the name: `check exact name { condition }`.")
            }));
        };
        self.bump();
        let name = self.ident("a check name")?;
        self.set_item(start, format!("check {} {}", mode.as_str(), name.name));
        let body = self.block()?;
        Ok(ItemKind::Check { mode, name, body })
    }

    // ---- types --------------------------------------------------------

    fn ty(&mut self) -> Parse<Type> {
        self.enter()?;
        let result = self.ty_inner();
        self.leave();
        result
    }

    fn ty_inner(&mut self) -> Parse<Type> {
        let start = self.start();
        if self.at(T::LParen) {
            self.expect_note("a type");
            return Err(self.unexpected_with(|d| {
                d.help("Types have no parentheses. The unit type is `Unit`; name a struct for a product.")
            }));
        }
        let path = self.path("a type")?;
        let mut args = Vec::new();
        if self.eat(T::Lt) {
            loop {
                args.push(self.type_arg()?);
                if !self.eat(T::Comma) || matches!(self.kind(), T::Gt | T::Ge) {
                    break;
                }
            }
            self.close_angle()?;
        }
        let units = self.unit_factors()?;
        let epoch = if self.eat(T::At) { Some(Box::new(self.atom()?)) } else { None };
        let standing = if self.at(T::Slash) && self.nth(1).kind == T::LBrace {
            self.bump();
            self.bump();
            Some(self.nonempty(T::RBrace, "a provenance kind such as `Fact`", |p| {
                p.ident("a provenance kind")
            })?)
        } else {
            None
        };
        if standing.is_some() && self.at(T::At) {
            self.expected.clear();
            self.expect_note("the end of the type");
            return Err(self.unexpected_with(|d| {
                d.help("Write the epoch before the provenance set: `Prob @ day / {Fact}`.")
            }));
        }
        Ok(Type { path, args, units, epoch, standing, span: self.span_from(start) })
    }

    fn unit_factors(&mut self) -> Parse<Vec<UnitFactor>> {
        let mut units = Vec::new();
        loop {
            let op = match self.kind() {
                T::Star => UnitOp::Mul,
                T::Slash if self.nth(1).kind != T::LBrace => UnitOp::Div,
                _ => return Ok(units),
            };
            self.bump();
            units.push(UnitFactor { op, path: self.path("a unit")? });
        }
    }

    fn type_arg(&mut self) -> Parse<TypeArg> {
        if !self.at(T::Number) {
            return self.ty().map(TypeArg::Type);
        }
        let start = self.start();
        let number = Number { text: self.text().to_string(), unit: None, span: self.bump() };
        if !number.is_integral() {
            let diagnostic = self
                .syntax(number.span, "A type index is a natural number.", "not a natural number")
                .context("found", number.text.clone());
            self.report(diagnostic);
        }
        if !self.at(T::Slash) {
            return Ok(TypeArg::Nat(number));
        }
        if number.text != "1" {
            let diagnostic = self
                .syntax(
                    number.span,
                    "A reciprocal unit starts with 1, as in `1/Year`.",
                    "write 1 here",
                )
                .context("found", number.text.clone());
            self.report(diagnostic);
        }
        let units = self.unit_factors()?;
        Ok(TypeArg::Reciprocal { one: number, units, span: self.span_from(start) })
    }

    // ---- blocks and patterns ------------------------------------------

    fn block(&mut self) -> Parse<Block> {
        self.enter()?;
        let result = self.block_inner();
        self.leave();
        result
    }

    fn block_inner(&mut self) -> Parse<Block> {
        let start = self.expect(T::LBrace)?.start;
        let mut lets = Vec::new();
        while self.at_word("let") {
            let from = self.pos;
            match self.let_statement() {
                Ok(statement) => lets.push(statement),
                Err(failed) => {
                    if self.fatal {
                        return Err(failed);
                    }
                    if !self.skip_statement(from)? {
                        break;
                    }
                }
            }
        }
        let from = self.pos;
        let result = match self.block_result(!lets.is_empty()) {
            Ok(result) => result,
            Err(failed) => {
                if self.fatal {
                    return Err(failed);
                }
                let at = self.tokens.list[from].span.start;
                while self.skip_statement(from)? {}
                Expr::new(ExprKind::Error, self.span_from(at))
            }
        };
        self.expect(T::RBrace)?;
        Ok(Block { lets, result: Box::new(result), span: self.span_from(start) })
    }

    fn block_result(&mut self, after_let: bool) -> Parse<Expr> {
        if self.at(T::RBrace) {
            let span = self.peek().span;
            let help = if after_let {
                "End the block with the value it returns, without a semicolon."
            } else {
                "Every block returns a value. Use `()` when there is nothing to say."
            };
            let diagnostic = self
                .syntax(span, "This block has no result.", "expected an expression")
                .context("expected", "an expression")
                .context("found", "}")
                .help(help);
            self.report(diagnostic);
            return Ok(Expr::new(ExprKind::Error, Span::new(span.start, span.start)));
        }
        let expr = self.expr()?;
        if self.at(T::RBrace) {
            return Ok(expr);
        }
        self.expect_note(T::RBrace.describe());
        let span = self.peek().span;
        let next = self.nth(1).kind;
        let edit = Edit::new(self.file, span, "");
        let word = match &expr.kind {
            ExprKind::Path(path) if path.segments.len() == 1 => path.last().name.clone(),
            _ => String::new(),
        };
        let kind_here = self.kind();
        Err(self.unexpected_with(|d| match (kind_here, next) {
            (T::Semi, T::RBrace) => d.fix(Fix::suggest(
                "Delete the `;`. The last expression is the block's value.",
                vec![edit],
            )),
            (T::Semi, _) => {
                d.help("Only `let` statements end with `;`. Name this value: `let x = ...;`.")
            }
            (T::Colon, _) => {
                d.help("A record literal starts with its type: `Lot { shares: 1.Share }`.")
            }
            (T::Eq, _) => d.help("Bindings start with `let`. Comparison is `==`."),
            _ => match word.as_str() {
                "return" => {
                    d.help("There is no `return`. The last expression is the block's value.")
                }
                "for" | "while" | "loop" => {
                    d.help("There are no loops. Use `fold(items, start, |acc, item| next)`.")
                }
                "var" | "const" | "mut" => d.help("Bindings are immutable: `let x = ...;`."),
                _ => d,
            },
        }))
    }

    fn let_statement(&mut self) -> Parse<Let> {
        let start = self.bump().start;
        if self.at_word("mut") && self.nth(1).kind == T::Ident {
            self.expect_note("a pattern");
            return Err(self.unexpected_with(|d| d.help("Bindings are immutable. Delete `mut`.")));
        }
        let pattern = self.pattern()?;
        let ty = if self.eat(T::Colon) { Some(self.ty()?) } else { None };
        self.expect(T::Eq)?;
        let value = self.expr()?;
        if self.at(T::Semi) {
            self.bump();
        } else {
            self.missing_semicolon("statement")?;
        }
        Ok(Let { pattern, ty, value, span: self.span_from(start) })
    }

    fn pattern(&mut self) -> Parse<Pattern> {
        self.enter()?;
        let result = self.pattern_inner();
        self.leave();
        result
    }

    fn pattern_inner(&mut self) -> Parse<Pattern> {
        let start = self.start();
        if self.at_word("_") {
            let span = self.bump();
            return Ok(Pattern { kind: PatternKind::Wildcard, span });
        }
        if self.at(T::LParen) {
            self.bump();
            let kind = if self.eat(T::RParen) {
                PatternKind::Unit
            } else {
                let first = self.pattern()?;
                if self.eat(T::RParen) {
                    PatternKind::Paren(Box::new(first))
                } else {
                    self.expect(T::Comma)?;
                    let mut items = vec![first];
                    items.extend(self.list(T::RParen, Self::pattern)?);
                    PatternKind::Tuple(items)
                }
            };
            return Ok(Pattern { kind, span: self.span_from(start) });
        }
        if !self.at(T::Ident) {
            self.expect_note("a pattern");
            let kind = self.kind();
            return Err(self.unexpected_with(|d| match kind {
                T::Number | T::Str | T::Minus => d.help(
                    "Patterns match constructors, not literals. Compare values with `if x == ...`.",
                ),
                _ => d,
            }));
        }
        if matches!(self.text(), "true" | "false") {
            self.expect_note("a pattern");
            return Err(
                self.unexpected_with(|d| d.help("Branch on a Bool with `if`, not `match`."))
            );
        }
        let path = self.path("a pattern")?;
        if !path.is_upper() {
            if path.segments.len() > 1 {
                let diagnostic = self
                    .syntax(path.span, "A binding is a single name.", "qualified name in a pattern")
                    .context("found", path.text());
                self.report(diagnostic);
                return Err(Failed);
            }
            let ident = path.last().clone();
            return Ok(Pattern { span: ident.span, kind: PatternKind::Bind(ident) });
        }
        let kind = if self.eat(T::LParen) {
            PatternKind::Ctor { path, args: self.nonempty(T::RParen, "a pattern", Self::pattern)? }
        } else if self.eat(T::LBrace) {
            let fields = self.nonempty(T::RBrace, "a field name", |p| {
                let field = p.ident("a field name")?;
                if p.at(T::Colon) {
                    p.expect_note("`,`");
                    p.expect_note("`}`");
                    return Err(p.unexpected_with(|d| {
                        d.help("A record pattern lists field names only. Each binds a variable of that name.")
                    }));
                }
                Ok(field)
            })?;
            PatternKind::Record { path, fields }
        } else {
            PatternKind::Ctor { path, args: Vec::new() }
        };
        Ok(Pattern { kind, span: self.span_from(start) })
    }

    // ---- expressions --------------------------------------------------

    fn expr(&mut self) -> Parse<Expr> {
        self.enter()?;
        let result = self.binary(0);
        self.leave();
        result
    }

    fn binary_op(&self) -> Option<BinaryOp> {
        Some(match self.kind() {
            T::Star => BinaryOp::Mul,
            T::Slash => BinaryOp::Div,
            T::Plus => BinaryOp::Add,
            T::Minus => BinaryOp::Sub,
            T::Lt => BinaryOp::Lt,
            T::Le => BinaryOp::Le,
            T::Gt => BinaryOp::Gt,
            T::Ge => BinaryOp::Ge,
            T::EqEq => BinaryOp::Eq,
            T::Ne => BinaryOp::Ne,
            T::AndAnd => BinaryOp::And,
            T::OrOr => BinaryOp::Or,
            _ => return None,
        })
    }

    /// Precedence climbing. Parses operators binding tighter than `floor`.
    fn binary(&mut self, floor: u8) -> Parse<Expr> {
        let mut lhs = self.prefix()?;
        loop {
            let Some(op) = self.binary_op().filter(|op| op.precedence() > floor) else {
                self.expect_note("an operator");
                return Ok(lhs);
            };
            if let ExprKind::Binary { op: earlier, op_span, .. } = &lhs.kind
                && op.is_comparison()
                && earlier.is_comparison()
            {
                let first = *op_span;
                let span = self.peek().span;
                let diagnostic = self
                    .syntax(span, "Comparisons do not chain.", "second comparison")
                    .related(self.file, first, "first comparison")
                    .context("found", self.text())
                    .help("Join two comparisons with `&&`, or group one side with parentheses.");
                self.report(diagnostic);
                return Err(Failed);
            }
            let op_span = self.bump();
            let rhs = self.binary(op.precedence())?;
            let span = lhs.span.to(rhs.span);
            lhs = self.make(
                ExprKind::Binary { op, op_span, lhs: Box::new(lhs), rhs: Box::new(rhs) },
                span,
            )?;
        }
    }

    fn prefix(&mut self) -> Parse<Expr> {
        let op = match self.kind() {
            T::Bang => UnaryOp::Not,
            T::Minus => UnaryOp::Neg,
            _ => return self.postfix(),
        };
        self.enter()?;
        let start = self.bump().start;
        let operand = self.prefix();
        self.leave();
        let operand = operand?;
        let span = Span::new(start, operand.span.end);
        self.make(ExprKind::Unary { op, operand: Box::new(operand) }, span)
    }

    fn postfix(&mut self) -> Parse<Expr> {
        let mut expr = self.atom()?;
        loop {
            let start = expr.span.start;
            let kind = if self.at(T::LParen) {
                self.bump();
                let args = self.list(T::RParen, Self::expr)?;
                ExprKind::Call { callee: Box::new(expr), args }
            } else if self.at(T::Dot) {
                self.bump();
                let name = self.word("a field name")?;
                ExprKind::Field { base: Box::new(expr), name }
            } else if self.at(T::LBracket) {
                self.bump();
                let index = Box::new(self.expr()?);
                self.expect(T::RBracket)?;
                ExprKind::Index { base: Box::new(expr), index }
            } else {
                return Ok(expr);
            };
            let span = self.span_from(start);
            expr = self.make(kind, span)?;
        }
    }

    fn atom(&mut self) -> Parse<Expr> {
        let start = self.start();
        let kind = match self.kind() {
            T::Number => ExprKind::Number(self.number()?),
            T::Str => ExprKind::Str(self.string("a string")?),
            T::LParen => self.paren()?,
            T::LBracket => {
                self.bump();
                ExprKind::List(self.list(T::RBracket, Self::expr)?)
            }
            T::LBrace => ExprKind::Block(self.block()?),
            T::Question => {
                self.bump();
                ExprKind::Hole
            }
            T::Pipe | T::OrOr => self.lambda()?,
            T::Ident => match self.text() {
                "true" => {
                    self.bump();
                    ExprKind::Bool(true)
                }
                "false" => {
                    self.bump();
                    ExprKind::Bool(false)
                }
                "if" => self.if_expr()?,
                "match" => self.match_expr()?,
                "decide" => self.decide()?,
                "update" => self.update()?,
                "belief" => self.belief()?,
                "else" | "let" | "_" => return Err(self.not_an_expression()),
                _ => {
                    let path = self.path("an expression")?;
                    if path.is_upper() && self.at_record() {
                        self.bump();
                        let base = if self.eat(T::DotDot) {
                            let base = Box::new(self.expr()?);
                            let comma = self.eat(T::Comma);
                            if !comma || self.at(T::RBrace) {
                                self.expected.clear();
                                self.expect_note(if comma { "a field name" } else { "`,`" });
                                return Err(self.unexpected_with(|d| {
                                    d.help("Name the fields to change: `Fund { ..fund, cash: 0.USD }`.")
                                }));
                            }
                            Some(base)
                        } else {
                            None
                        };
                        let fields = self.nonempty(T::RBrace, "a field name", |p| {
                            if p.at(T::DotDot) {
                                p.expect_note("a field name");
                                return Err(p.unexpected_with(|d| {
                                    d.help("The base comes first: `Fund { ..fund, cash: 0.USD }`.")
                                }));
                            }
                            let name = p.ident("a field name")?;
                            p.expect(T::Colon)?;
                            Ok(FieldInit { name, value: p.expr()? })
                        })?;
                        ExprKind::Record { path, base, fields }
                    } else {
                        ExprKind::Path(path)
                    }
                }
            },
            _ => return Err(self.not_an_expression()),
        };
        let span = self.span_from(start);
        self.make(kind, span)
    }

    /// `{ field :` or `{ ..` after an uppercase path starts a record literal.
    fn at_record(&self) -> bool {
        let field = self.nth(1).kind == T::Ident && self.nth(2).kind == T::Colon;
        self.at(T::LBrace) && (field || self.nth(1).kind == T::DotDot)
    }

    fn not_an_expression(&mut self) -> Failed {
        self.expected.clear();
        self.expect_note("an expression");
        let (kind, word, next) = (self.kind(), self.text().to_string(), self.nth(1).kind);
        self.unexpected_with(|d| match (kind, word.as_str()) {
            (T::Dot, _) if next == T::Number => {
                d.help("Write a digit before the decimal point: `0.5`.")
            }
            (T::Ident, "_") => d.help("`_` discards a value in a pattern. It cannot be read."),
            (T::Ident, "let") => d.help(
                "`let` is a statement. Put it at the start of a block: `{ let x = ...; x }`.",
            ),
            (T::Eq, _) => d.help("Comparison is `==`."),
            _ => d,
        })
    }

    fn number(&mut self) -> Parse<Number> {
        let text = self.text().to_string();
        let mut span = self.bump();
        let dot = self.peek().clone();
        let unit = self.nth(1).clone();
        let contiguous = dot.kind == T::Dot && dot.span.start == span.end;
        if !contiguous {
            if dot.kind == T::Dot {
                self.expected.clear();
                self.expect_note("an operator");
                return Err(self.unexpected_with(|d| {
                    d.help("A unit suffix touches its number: `5.USD`, with no space or comment.")
                }));
            }
            return Ok(Number { text, unit: None, span });
        }
        // `5.kWh` has a lowercase prefix. A unit of another module follows its alias.
        if unit.kind == T::Ident && unit.span.start == dot.span.end {
            self.bump();
            let mut segments = vec![self.word("a unit")?];
            let qualified = |p: &Self| {
                let (dot, next) = (p.peek(), p.nth(1));
                p.at(T::Dot)
                    && dot.span.start == p.previous_end()
                    && next.kind == T::Ident
                    && next.span.start == dot.span.end
            };
            if qualified(self) {
                self.bump();
                segments.push(self.word("a unit")?);
            }
            let at = segments[0].span.to(segments[segments.len() - 1].span);
            span = span.to(at);
            return Ok(Number { text, unit: Some(Path { segments, span: at }), span });
        }
        self.bump();
        self.expect_note("a unit such as `USD` directly after the dot");
        Err(self.unexpected())
    }

    fn paren(&mut self) -> Parse<ExprKind> {
        self.bump();
        if self.eat(T::RParen) {
            return Ok(ExprKind::Unit);
        }
        let first = self.expr()?;
        if self.eat(T::RParen) {
            return Ok(ExprKind::Paren(Box::new(first)));
        }
        if !self.eat(T::Comma) {
            return Err(self.unexpected());
        }
        let mut items = vec![first];
        items.extend(self.list(T::RParen, Self::expr)?);
        Ok(ExprKind::Tuple(items))
    }

    fn lambda(&mut self) -> Parse<ExprKind> {
        if self.at(T::OrOr) {
            self.expect_note("a parameter between the bars");
            return Err(self
                .unexpected_with(|d| d.help("A lambda has at least one parameter: `|x| body`.")));
        }
        self.bump();
        let mut params = Vec::new();
        loop {
            let param = if self.at_word("_") {
                Ident { name: "_".into(), span: self.bump() }
            } else {
                self.ident("a lambda parameter")?
            };
            params.push(param);
            if self.at(T::Colon) {
                self.expect_note(T::Comma.describe());
                self.expect_note(T::Pipe.describe());
                return Err(self.unexpected_with(|d| {
                    d.help("Lambda parameters take no types. They are inferred.")
                }));
            }
            if !self.eat(T::Comma) || matches!(self.kind(), T::Pipe | T::OrOr) {
                break;
            }
        }
        if self.at(T::OrOr) {
            self.split(T::Pipe, T::Pipe); // `|a||b| a + b`
        }
        self.expect(T::Pipe)?;
        // A block body is complete by itself. Anything else runs to the enclosing delimiter.
        let body = if self.at(T::LBrace) {
            let start = self.start();
            let block = self.block()?;
            let span = self.span_from(start);
            self.make(ExprKind::Block(block), span)?
        } else {
            self.expr()?
        };
        Ok(ExprKind::Lambda { params, body: Box::new(body) })
    }

    fn if_expr(&mut self) -> Parse<ExprKind> {
        self.bump();
        let cond = Box::new(self.expr()?);
        if self.at_word("then") {
            self.expect_note(T::LBrace.describe());
            return Err(self.unexpected_with(|d| d.help("Write `if condition { a } else { b }`.")));
        }
        let then_block = self.block()?;
        if !self.at_word("else") {
            self.expect_note("else");
            return Err(self.unexpected_with(|d| {
                d.help("`if` is an expression, so both branches must produce a value.")
            }));
        }
        self.bump();
        let else_block = if self.at_word("if") { self.else_if()? } else { self.block()? };
        Ok(ExprKind::If { cond, then_block, else_block })
    }

    /// `else if` means `else { if .. }`: the block spans the nested `if` alone.
    fn else_if(&mut self) -> Parse<Block> {
        self.enter()?;
        let nested = self.atom();
        self.leave();
        let nested = nested?;
        let span = nested.span;
        Ok(Block { lets: Vec::new(), result: Box::new(nested), span })
    }

    fn match_expr(&mut self) -> Parse<ExprKind> {
        self.bump();
        let scrutinee = Box::new(self.expr()?);
        self.expect(T::LBrace)?;
        let arms = self.nonempty(T::RBrace, "a match arm", |p| {
            let pattern = p.pattern()?;
            p.expect(T::FatArrow)?;
            Ok(Arm { pattern, body: p.expr()? })
        })?;
        Ok(ExprKind::Match { scrutinee, arms })
    }

    fn decide(&mut self) -> Parse<ExprKind> {
        self.bump();
        if !self.eat(T::At) {
            return Err(self.unexpected_with(|d| {
                d.help("A decision names its date: `decide @ now Policy(view)`.")
            }));
        }
        let start = self.start();
        let epoch = if self.at(T::LParen) {
            self.bump();
            let inner = self.expr()?;
            self.expect(T::RParen)?;
            ExprKind::Paren(Box::new(inner))
        } else {
            ExprKind::Path(self.path("an epoch such as `now`, or `(` before a longer expression")?)
        };
        let span = self.span_from(start);
        let epoch = Box::new(self.make(epoch, span)?);
        let policy = self.path("a policy")?;
        self.expect(T::LParen)?;
        if self.at(T::RParen) {
            self.expect_note("the policy's view");
            return Err(self.unexpected_with(|d| {
                d.help("Pass the view the policy may read, or `()` for a Unit view: `Policy(())`.")
            }));
        }
        let view = Box::new(self.expr()?);
        self.eat(T::Comma);
        self.expect(T::RParen)?;
        Ok(ExprKind::Decide { epoch, policy, view })
    }

    fn update(&mut self) -> Parse<ExprKind> {
        self.bump();
        let prior = self.path("the name of a prior")?;
        if !self.eat_word("from") {
            return Err(self.unexpected_with(|d| {
                d.help("`update` takes names: `update prior from Log using Bernoulli`. Bind the prior first.")
            }));
        }
        let log = self.path("the name of a log")?;
        self.expect_word("using")?;
        let likelihood = self.path("a likelihood such as `Bernoulli`")?;
        let variance = if likelihood.text() == "Normal" && self.at(T::LParen) {
            self.bump();
            let variance = self.expr()?;
            self.eat(T::Comma);
            self.expect(T::RParen)?;
            Some(Box::new(variance))
        } else {
            None
        };
        Ok(ExprKind::Update { prior, log, likelihood, variance })
    }

    fn belief(&mut self) -> Parse<ExprKind> {
        self.bump();
        self.expect(T::LParen)?;
        let value = Box::new(self.expr()?);
        if !self.eat(T::Pipe) {
            return Err(self.unexpected_with(|d| {
                d.help("A belief states when it is held: `belief(value | @now)`.")
            }));
        }
        self.expect(T::At)?;
        let epoch = Box::new(self.expr()?);
        self.eat(T::Comma);
        self.expect(T::RParen)?;
        Ok(ExprKind::Belief { value, epoch })
    }
}
