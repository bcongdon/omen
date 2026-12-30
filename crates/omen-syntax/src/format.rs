//! Canonical formatter.
//!
//! The printer walks the tree and the token stream in lockstep. Every token is
//! emitted by [`Formatter::token`], which also emits the comments around it, so
//! no comment can be lost wherever it appears. The only tokens ever dropped are
//! optional trailing commas.

use crate::ast::*;
use crate::doc::Doc;
use crate::parser::parse;
use crate::token::{TokenKind, Tokens};
use omen_diag::{Code, Diagnostic, Exit, Op, Phase, Response, SourceFile, Span};
use std::collections::BTreeMap;

/// Moving a comment can change which groups break, so layout is iterated until
/// it stops changing. Real files settle on the first or second pass.
const MAX_PASSES: usize = 12;

/// Formats one module. Returns its syntax errors if it does not parse.
pub fn format_source(file: &SourceFile) -> Result<String, Vec<Diagnostic>> {
    parse_clean(file)?;
    // Set by the first pass, which alone may drop the braces of an `else if`.
    let mut original = None;
    let mut current = file.text.clone();
    for _ in 0..MAX_PASSES {
        let source = SourceFile::new(file.path.clone(), current);
        let (tree, tokens) = parse_clean(&source).map_err(|_| internal(file, "does not parse"))?;
        let (next, tokens, dropped) = print(&source.text, &tree, tokens);
        let kept = signature(&source.text, &tokens, &dropped);
        if *original.get_or_insert_with(|| kept.clone()) != kept {
            return Err(internal(file, "changed tokens or comments"));
        }
        if next == source.text {
            return Ok(next);
        }
        current = next;
    }
    Err(internal(file, "did not settle"))
}

/// Runs `omen fmt` on one file of an already validated request.
pub fn respond(entry: &str, files: &BTreeMap<String, String>, check: bool) -> Response {
    let Some(text) = files.get(entry) else {
        let missing =
            Diagnostic::new(Code::ERequest, format!("The entry file `{entry}` was not supplied."));
        return Response::new(Op::Fmt, vec![missing.context("entry", entry)], None);
    };
    match format_source(&SourceFile::new(entry, text.clone())) {
        Err(diagnostics) => Response::new(Op::Fmt, diagnostics, None),
        Ok(formatted) if !check => Response::new(Op::Fmt, Vec::new(), Some(formatted)),
        Ok(formatted) if formatted == *text => {
            Response::new(Op::Fmt, Vec::new(), Some(format!("{entry} is in canonical form.\n")))
        }
        Ok(_) => {
            let summary = format!(
                "{entry} is not in canonical form. Run `omen fmt` for the canonical text.\n"
            );
            let mut response = Response::new(Op::Fmt, Vec::new(), Some(summary));
            response.exit = Exit::Mismatch;
            response
        }
    }
}

fn parse_clean(file: &SourceFile) -> Result<(File, Tokens), Vec<Diagnostic>> {
    let parsed = parse(file);
    if parsed.diagnostics.is_empty() {
        Ok((parsed.file, parsed.tokens))
    } else {
        Err(parsed.diagnostics)
    }
}

fn internal(file: &SourceFile, what: &str) -> Vec<Diagnostic> {
    let message = format!("Formatting `{}` {what}. The file was left alone.", file.path);
    vec![Diagnostic::in_phase(Code::EInternal, Phase::Syntax, message)]
}

/// Everything formatting must preserve: tokens except trailing commas and the
/// `dropped` ones, and comments.
fn signature(text: &str, tokens: &Tokens, dropped: &[usize]) -> (Vec<String>, Vec<String>) {
    use TokenKind::*;
    let list = &tokens.list;
    let kept = list.iter().enumerate().filter(|(i, _)| !dropped.contains(i));
    let kept = kept.filter(|(i, token)| {
        let closes = |k| matches!(k, RParen | RBrace | RBracket | Gt | Pipe | Ge | OrOr);
        !(token.kind == Comma && list.get(i + 1).is_some_and(|next| closes(next.kind)))
    });
    (
        kept.map(|(_, token)| token.span.text(text).to_string()).collect(),
        tokens.comments.iter().map(|span| span.text(text).to_string()).collect(),
    )
}

/// The text, the tokens it was made from and the indices of the dropped ones.
fn print(text: &str, file: &File, tokens: Tokens) -> (String, Tokens, Vec<usize>) {
    let mut formatter = Formatter { text, tokens, pos: 0, led: None, dropped: Vec::new() };
    let printed = formatter.file(file).print();
    (printed, formatter.tokens, formatter.dropped)
}

struct Formatter<'a> {
    text: &'a str,
    tokens: Tokens,
    pos: usize,
    /// Token whose leading comments were already placed by a caller.
    led: Option<usize>,
    /// Braces of `else { if .. }`, printed as `else if ..`.
    dropped: Vec<usize>,
}

use TokenKind as T;

macro_rules! docs {
    ($($doc:expr),* $(,)?) => { Doc::Concat(vec![$($doc),*]) };
}

impl Formatter<'_> {
    // ---- tokens and comments --------------------------------------------

    fn kind(&self) -> TokenKind {
        self.tokens.list[self.pos].kind
    }

    fn line_breaks(&self, from: usize, to: usize) -> usize {
        self.text[from..to].bytes().filter(|b| *b == b'\n').count()
    }

    /// The comment sharing a line with the end of token `index`, if any.
    fn trailing_of(&self, index: usize) -> Option<Span> {
        let next = self.tokens.list.get(index + 1)?;
        let first = *self.tokens.comments[next.comments.clone()].first()?;
        (self.line_breaks(self.tokens.list[index].span.end, first.start) == 0).then_some(first)
    }

    /// Comments on their own lines before the current token.
    fn own_comments(&self) -> Vec<Span> {
        let token = &self.tokens.list[self.pos];
        let mut comments = self.tokens.comments[token.comments.clone()].to_vec();
        if self.pos > 0 && self.trailing_of(self.pos - 1).is_some() {
            comments.remove(0);
        }
        comments
    }

    /// Places the current token's comments here, optionally keeping blank lines.
    fn lead(&mut self, keep_blanks: bool) -> Doc {
        let mut docs = Vec::new();
        let mut end = match self.pos.checked_sub(1) {
            Some(i) => self.trailing_of(i).unwrap_or(self.tokens.list[i].span).end,
            None => 0,
        };
        for comment in self.own_comments() {
            if keep_blanks && self.line_breaks(end, comment.start) > 1 {
                docs.push(Doc::Blank);
            }
            docs.push(Doc::Own(comment.text(self.text).to_string()));
            end = comment.end;
        }
        if keep_blanks && self.line_breaks(end, self.tokens.list[self.pos].span.start) > 1 {
            docs.push(Doc::Blank);
        }
        self.led = Some(self.pos);
        Doc::Concat(docs)
    }

    /// Emits the next token and its comments.
    fn token(&mut self) -> Doc {
        let mut docs = Vec::new();
        if self.led != Some(self.pos) {
            docs.push(self.lead(false));
        }
        docs.push(Doc::text(self.tokens.list[self.pos].span.text(self.text)));
        docs.push(self.trailing());
        self.pos += 1;
        Doc::Concat(docs)
    }

    fn trailing(&self) -> Doc {
        self.trailing_of(self.pos)
            .map_or(Doc::Nil, |c| Doc::Trailing(c.text(self.text).to_string()))
    }

    /// Emits `count` tokens separated by spaces.
    fn words(&mut self, count: usize) -> Doc {
        let mut docs = Vec::new();
        for i in 0..count {
            if i > 0 {
                docs.push(Doc::text(" "));
            }
            docs.push(self.token());
        }
        Doc::Concat(docs)
    }

    /// Drops an optional trailing comma but keeps its comments.
    fn skip_comma(&mut self) -> Doc {
        if self.kind() != T::Comma {
            return Doc::Nil;
        }
        let docs = docs![self.lead(false), self.trailing()];
        self.pos += 1;
        docs
    }

    /// `open items close`, on one line or with one item per line.
    fn bracketed<X>(
        &mut self,
        edge: Doc,
        items: &[X],
        element: impl Fn(&mut Self, &X) -> Doc,
    ) -> Doc {
        let (parts, forced) = self.bracket_parts(edge, items, element);
        if forced { Doc::broken(parts) } else { Doc::group(parts) }
    }

    fn bracket_parts<X>(
        &mut self,
        edge: Doc,
        items: &[X],
        element: impl Fn(&mut Self, &X) -> Doc,
    ) -> (Doc, bool) {
        let open = self.token();
        let mut inner = Vec::new();
        if !items.is_empty() {
            inner.push(edge.clone());
        }
        for (i, item) in items.iter().enumerate() {
            inner.push(element(self, item));
            if i + 1 < items.len() {
                inner.push(self.token());
                inner.push(Doc::Line);
            } else {
                inner.push(self.skip_comma());
            }
        }
        inner.push(self.lead(false));
        let edge = if items.is_empty() { Doc::Nil } else { edge };
        let parts = docs![open, Doc::indent(Doc::Concat(inner)), edge, self.token()];
        let forced = parts.must_break();
        (parts, forced)
    }

    fn inline_list<X>(&mut self, items: &[X], element: impl Fn(&mut Self, &X) -> Doc) -> Doc {
        let mut docs = vec![self.token()];
        for (i, item) in items.iter().enumerate() {
            docs.push(element(self, item));
            if i + 1 < items.len() {
                docs.push(self.token());
                docs.push(Doc::text(" "));
            } else {
                docs.push(self.skip_comma());
            }
        }
        docs.push(self.token());
        Doc::Concat(docs)
    }

    // ---- items ----------------------------------------------------------

    fn file(&mut self, file: &File) -> Doc {
        let mut docs = Vec::new();
        for item in &file.items {
            docs.push(self.lead(true));
            docs.push(self.item(item));
            docs.push(Doc::Hard);
        }
        docs.push(self.lead(true));
        Doc::Concat(docs)
    }

    fn item(&mut self, item: &Item) -> Doc {
        let public = if item.public { docs![self.token(), Doc::text(" ")] } else { Doc::Nil };
        let body = match &item.kind {
            ItemKind::Import { .. } => docs![self.words(4), self.token()],
            ItemKind::Xray { .. } => docs![self.words(2), self.token()],
            ItemKind::Data { ty, .. } => {
                docs![self.words(2), self.token(), Doc::text(" "), self.ty(ty), self.token()]
            }
            ItemKind::Let { ty, value, .. } => {
                docs![self.words(2), self.annotation(ty), self.assign(value), self.token()]
            }
            ItemKind::Report { value, .. } => {
                docs![self.words(2), self.assign(value), self.token()]
            }
            ItemKind::Provide { hook, value } => {
                docs![
                    self.words(1),
                    Doc::text(" "),
                    self.path(hook),
                    self.assign(value),
                    self.token()
                ]
            }
            ItemKind::Unit { value, .. } => {
                let words = self.words(2);
                let value = value.as_ref().map_or(Doc::Nil, |v| self.assign(v));
                docs![words, value, self.token()]
            }
            ItemKind::Type { params, ty, predicate, .. } => docs![
                self.words(2),
                if params.is_empty() {
                    Doc::Nil
                } else {
                    self.inline_list(params, |f, _| f.token())
                },
                Doc::text(" "),
                self.token(),
                Doc::text(" "),
                self.ty(ty),
                match predicate {
                    Some(predicate) => {
                        docs![Doc::text(" "), self.token(), Doc::text(" "), self.expr(predicate)]
                    }
                    None => Doc::Nil,
                },
                self.token(),
            ],
            ItemKind::Group { lets, .. } => {
                let open = docs![self.words(2), Doc::text(" "), self.token()];
                let mut inner = Vec::new();
                for (i, item) in lets.iter().enumerate() {
                    inner.push(Doc::Hard);
                    inner.push(self.lead(i > 0));
                    inner.push(self.words(if item.public { 3 } else { 2 }));
                    inner.push(self.annotation(&item.ty));
                    inner.push(self.assign(&item.value));
                    inner.push(self.token());
                }
                inner.push(self.lead(false));
                docs![open, Doc::indent(Doc::Concat(inner)), Doc::Hard, self.token()]
            }
            ItemKind::Require { condition } => {
                docs![self.token(), Doc::text(" "), self.expr(condition), self.token()]
            }
            ItemKind::Sensor { param, ret, body, .. } => docs![
                self.words(2),
                self.bracketed(Doc::Soft, std::slice::from_ref(param), Self::field),
                Doc::text(" "),
                self.token(),
                Doc::text(" "),
                self.ty(ret),
                Doc::text(" "),
                self.words(2),
                Doc::text(" "),
                self.block(body),
            ],
            ItemKind::Credal { axes, bounds, .. } => docs![
                self.words(2),
                self.inline_list(axes, Self::path),
                Doc::text(" "),
                self.words(2),
                Doc::text(" "),
                self.bracketed(Doc::Line, bounds, Self::expr),
            ],
            ItemKind::Struct { usage, fields, .. } => {
                let words = if *usage == Usage::Unrestricted { 2 } else { 3 };
                docs![
                    self.words(words),
                    Doc::text(" "),
                    self.bracketed(Doc::Line, fields, Self::field)
                ]
            }
            ItemKind::Enum { variants, .. } => {
                docs![
                    self.words(2),
                    Doc::text(" "),
                    self.bracketed(Doc::Line, variants, Self::variant)
                ]
            }
            ItemKind::Fn(decl) => self.fn_decl(decl),
            ItemKind::Policy { param, ret, body, .. } => docs![
                self.words(2),
                self.bracketed(Doc::Soft, std::slice::from_ref(param), Self::field),
                Doc::text(" "),
                self.token(),
                Doc::text(" "),
                self.ty(ret),
                Doc::text(" "),
                self.block(body),
            ],
            ItemKind::Check { body, .. } => docs![self.words(3), Doc::text(" "), self.block(body)],
            ItemKind::Reject { body, .. } => docs![self.words(2), Doc::text(" "), self.block(body)],
        };
        docs![public, body]
    }

    fn annotation(&mut self, ty: &Option<Type>) -> Doc {
        match ty {
            Some(ty) => docs![self.token(), Doc::text(" "), self.ty(ty)],
            None => Doc::Nil,
        }
    }

    fn assign(&mut self, value: &Expr) -> Doc {
        docs![Doc::text(" "), self.token(), Doc::text(" "), self.expr(value)]
    }

    fn fn_decl(&mut self, decl: &FnDecl) -> Doc {
        docs![
            self.words(if decl.stochastic { 3 } else { 2 }),
            self.bracketed(Doc::Soft, &decl.params, Self::field),
            Doc::text(" "),
            self.token(),
            Doc::text(" "),
            self.ty(&decl.ret),
            match &decl.introduces {
                Some(kinds) => docs![
                    Doc::text(" "),
                    self.token(),
                    Doc::text(" "),
                    self.inline_list(kinds, |f, _| f.token()),
                ],
                None => Doc::Nil,
            },
            match &decl.needs {
                Some(needs) => docs![
                    Doc::text(" "),
                    self.token(),
                    Doc::text(" "),
                    self.bracketed(Doc::Line, needs, Self::ty),
                ],
                None => Doc::Nil,
            },
            Doc::text(" "),
            self.block(&decl.body),
        ]
    }

    fn field(&mut self, field: &Field) -> Doc {
        docs![self.token(), self.token(), Doc::text(" "), self.ty(&field.ty)]
    }

    fn variant(&mut self, variant: &Variant) -> Doc {
        let name = self.token();
        let args = if variant.args.is_empty() {
            Doc::Nil
        } else {
            self.inline_list(&variant.args, Self::ty)
        };
        docs![name, args]
    }

    // ---- types ----------------------------------------------------------

    fn path(&mut self, path: &Path) -> Doc {
        Doc::Concat((0..path.segments.len() * 2 - 1).map(|_| self.token()).collect())
    }

    fn ty(&mut self, ty: &Type) -> Doc {
        docs![
            self.path(&ty.path),
            if ty.args.is_empty() { Doc::Nil } else { self.inline_list(&ty.args, Self::type_arg) },
            self.units(&ty.units),
            match &ty.epoch {
                Some(epoch) => {
                    docs![Doc::text(" "), self.token(), Doc::text(" "), self.expr(epoch)]
                }
                None => Doc::Nil,
            },
            match &ty.standing {
                Some(kinds) => docs![
                    Doc::text(" "),
                    self.token(),
                    Doc::text(" "),
                    self.inline_list(kinds, |f, _| f.token()),
                ],
                None => Doc::Nil,
            },
        ]
    }

    fn units(&mut self, units: &[UnitFactor]) -> Doc {
        Doc::Concat(units.iter().map(|u| docs![self.token(), self.path(&u.path)]).collect())
    }

    fn type_arg(&mut self, arg: &TypeArg) -> Doc {
        match arg {
            TypeArg::Type(ty) => self.ty(ty),
            TypeArg::Nat(_) => self.token(),
            TypeArg::Reciprocal { units, .. } => docs![self.token(), self.units(units)],
        }
    }

    // ---- blocks and patterns --------------------------------------------

    fn block(&mut self, block: &Block) -> Doc {
        let open_forced = is_tall(block);
        let parts = self.block_parts(block);
        if open_forced { Doc::broken(parts) } else { Doc::group(parts) }
    }

    fn block_parts(&mut self, block: &Block) -> Doc {
        let open = self.token();
        let mut inner = vec![Doc::Line];
        for (i, statement) in block.lets.iter().enumerate() {
            inner.push(self.lead(i > 0));
            inner.push(docs![
                self.token(),
                Doc::text(" "),
                self.pattern(&statement.pattern),
                self.annotation(&statement.ty),
                self.assign(&statement.value),
                self.token(),
            ]);
            inner.push(Doc::Hard);
        }
        inner.push(self.lead(!block.lets.is_empty()));
        inner.push(self.expr(&block.result));
        inner.push(self.lead(false));
        docs![open, Doc::indent(Doc::Concat(inner)), Doc::Line, self.token()]
    }

    fn pattern(&mut self, pattern: &Pattern) -> Doc {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Bind(_) => self.token(),
            PatternKind::Unit => docs![self.token(), self.token()],
            PatternKind::Paren(inner) => docs![self.token(), self.pattern(inner), self.token()],
            PatternKind::Tuple(items) if items.len() == 1 => {
                docs![self.token(), self.pattern(&items[0]), self.token(), self.token()]
            }
            PatternKind::Tuple(items) => self.inline_list(items, Self::pattern),
            PatternKind::Ctor { path, args } => docs![
                self.path(path),
                if args.is_empty() { Doc::Nil } else { self.inline_list(args, Self::pattern) },
            ],
            PatternKind::Record { path, fields } => docs![
                self.path(path),
                Doc::text(" "),
                self.bracketed(Doc::Line, fields, |f, _| f.token()),
            ],
        }
    }

    // ---- expressions ----------------------------------------------------

    fn expr(&mut self, expr: &Expr) -> Doc {
        match &expr.kind {
            ExprKind::Path(path) => self.path(path),
            ExprKind::Number(number) => {
                let parts = 1 + number.unit.as_ref().map_or(0, |u| 2 * u.segments.len());
                Doc::Concat((0..parts).map(|_| self.token()).collect())
            }
            ExprKind::Str(_) | ExprKind::Bool(_) => self.token(),
            ExprKind::Hole => docs![self.token()],
            ExprKind::Unit => docs![self.token(), self.token()],
            ExprKind::Paren(inner) if hugs(inner) => {
                docs![self.token(), self.expr(inner), self.token()]
            }
            ExprKind::Paren(inner) => {
                self.bracketed(Doc::Soft, std::slice::from_ref(&**inner), Self::expr)
            }
            ExprKind::Tuple(items) if items.len() == 1 => {
                docs![self.token(), self.expr(&items[0]), self.token(), self.token()]
            }
            ExprKind::Tuple(items) | ExprKind::List(items) => {
                self.bracketed(Doc::Soft, items, Self::expr)
            }
            ExprKind::Record { path, base, fields } => {
                let fields = fields.iter().map(|field| (true, &field.value));
                let entries: Vec<(bool, &Expr)> =
                    base.iter().map(|base| (false, &**base)).chain(fields).collect();
                docs![
                    self.path(path),
                    Doc::text(" "),
                    self.bracketed(Doc::Line, &entries, |f, (named, value)| {
                        if *named {
                            docs![f.token(), f.token(), Doc::text(" "), f.expr(value)]
                        } else {
                            docs![f.token(), f.expr(value)]
                        }
                    }),
                ]
            }
            ExprKind::Block(block) => self.block(block),
            ExprKind::Lambda { params, body } => {
                docs![self.inline_list(params, |f, _| f.token()), Doc::text(" "), self.expr(body)]
            }
            ExprKind::If { cond, then_block, else_block } => {
                let (parts, tall) = self.if_parts(cond, then_block, else_block);
                // All branches of a chain break together.
                if tall { Doc::broken(parts) } else { Doc::group(parts) }
            }
            ExprKind::Match { scrutinee, arms } => docs![
                self.token(),
                Doc::text(" "),
                self.expr(scrutinee),
                Doc::text(" "),
                Doc::broken(
                    self.bracket_parts(Doc::Hard, arms, |f, arm| {
                        docs![
                            f.pattern(&arm.pattern),
                            Doc::text(" "),
                            f.token(),
                            Doc::text(" "),
                            f.expr(&arm.body),
                        ]
                    })
                    .0
                ),
            ],
            ExprKind::Decide { epoch, policy, view } => docs![
                self.words(2),
                Doc::text(" "),
                self.expr(epoch),
                Doc::text(" "),
                self.path(policy),
                self.arguments(std::slice::from_ref(&**view)),
            ],
            ExprKind::Update { prior, log, likelihood, variance } => {
                let mut docs = Vec::new();
                for (i, path) in [prior, log, likelihood].into_iter().enumerate() {
                    if i > 0 {
                        docs.push(Doc::text(" "));
                    }
                    docs.push(self.token());
                    docs.push(Doc::text(" "));
                    docs.push(self.path(path));
                }
                if let Some(variance) = variance {
                    docs.push(self.arguments(std::slice::from_ref(&**variance)));
                }
                Doc::Concat(docs)
            }
            ExprKind::Belief { value, epoch } => docs![
                self.token(),
                self.token(),
                self.expr(value),
                Doc::text(" "),
                self.token(),
                Doc::text(" "),
                self.token(),
                self.expr(epoch),
                self.skip_comma(),
                self.token(),
            ],
            ExprKind::Call { callee, args } => docs![self.expr(callee), self.arguments(args)],
            ExprKind::Field { base, .. } => docs![self.expr(base), self.token(), self.token()],
            ExprKind::Index { base, index } => {
                docs![self.expr(base), self.token(), self.expr(index), self.token()]
            }
            ExprKind::Unary { operand, .. } => docs![self.token(), self.expr(operand)],
            ExprKind::Binary { op, .. } => self.binary(expr, op.precedence()),
            ExprKind::Error => unreachable!("files with syntax errors are not formatted"),
        }
    }

    /// An `if` and the chain it heads, ungrouped, and whether it must break.
    fn if_parts(&mut self, cond: &Expr, then_block: &Block, else_block: &Block) -> (Doc, bool) {
        let head = docs![
            self.token(),
            Doc::text(" "),
            self.expr(cond),
            Doc::text(" "),
            self.block_parts(then_block),
            Doc::text(" "),
            self.token(),
            Doc::text(" "),
        ];
        let nested = match &else_block.result.kind {
            ExprKind::If { cond, then_block: then, else_block: rest }
                if else_block.lets.is_empty() && self.chains(else_block) =>
            {
                Some((cond, then, rest))
            }
            _ => None,
        };
        let Some((cond, then, rest)) = nested else {
            let tall = is_tall(then_block) || is_tall(else_block);
            return (docs![head, self.block_parts(else_block)], tall);
        };
        let braced = self.kind() == T::LBrace;
        if braced {
            self.dropped.push(self.pos);
            self.pos += 1;
        }
        let (parts, _) = self.if_parts(cond, then, rest);
        let mut close = Doc::Nil;
        if braced {
            self.dropped.push(self.pos);
            close = self.trailing();
            self.pos += 1;
        }
        (docs![head, parts, close], true)
    }

    /// Whether the braces around a nested `if` can go. A comment inside them
    /// keeps them, so that it stays where it was written.
    fn chains(&self, block: &Block) -> bool {
        let inner = block.result.span;
        if block.span == inner {
            return true; // Written without braces.
        }
        let after_else = self.tokens.list[self.pos - 1].span.end;
        let around = |at| {
            (after_else..inner.start).contains(&at) || (inner.end..block.span.end).contains(&at)
        };
        !self.tokens.comments.iter().any(|c| around(c.start))
    }

    /// A chain of equally tight operators breaks after every operator or none.
    fn binary(&mut self, expr: &Expr, precedence: u8) -> Doc {
        let mut operands = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary { op, lhs, rhs, .. } = &first.kind {
            if op.precedence() != precedence {
                break;
            }
            operands.push(&**rhs);
            first = lhs;
        }
        let head = self.expr(first);
        let mut rest = Vec::new();
        for operand in operands.into_iter().rev() {
            rest.push(Doc::text(" "));
            rest.push(self.token());
            rest.push(Doc::Line);
            rest.push(self.expr(operand));
        }
        Doc::group(docs![head, Doc::indent(Doc::Concat(rest))])
    }

    fn arguments(&mut self, args: &[Expr]) -> Doc {
        let Some(last) = args.last().filter(|_| self.can_hug(args)) else {
            return self.bracketed(Doc::Soft, args, Self::expr);
        };
        let mut docs = vec![self.token()];
        for arg in &args[..args.len() - 1] {
            docs.push(self.expr(arg));
            docs.push(self.token());
            docs.push(Doc::text(" "));
        }
        docs.push(self.expr(last));
        docs.push(self.skip_comma());
        docs.push(self.token());
        Doc::Concat(docs)
    }

    /// Lets a final block-like argument open on the call's own line.
    fn can_hug(&self, args: &[Expr]) -> bool {
        let Some((last, before)) = args.split_last() else { return false };
        let block_lambda = |e: &Expr| match &e.kind {
            ExprKind::Lambda { body, .. } => matches!(body.kind, ExprKind::Block(_)),
            _ => false,
        };
        if !(block_lambda(last) || before.is_empty() && hugs(last)) {
            return false;
        }
        let start = self.tokens.list[self.pos].span.start;
        let lead = Span::new(start, last.span.start);
        let commented =
            self.tokens.comments.iter().any(|c| c.start >= lead.start && c.start < lead.end);
        !commented && before.iter().all(|e| !hugs(e)) && self.flat_width(lead) <= 60
    }

    /// Token text width in a span, independent of the current layout.
    fn flat_width(&self, span: Span) -> usize {
        let from = self.pos;
        self.tokens.list[from..]
            .iter()
            .take_while(|t| t.span.start < span.end)
            .map(|t| t.span.text(self.text).chars().count() + 1)
            .sum()
    }
}

/// Block-like expressions that bring their own line breaks.
fn hugs(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Block(_)
        | ExprKind::If { .. }
        | ExprKind::Match { .. }
        | ExprKind::Record { .. }
        | ExprKind::List(_) => true,
        ExprKind::Lambda { body, .. } => hugs(body),
        _ => false,
    }
}

/// Blocks with statements or nested branching never sit on one line.
fn is_tall(block: &Block) -> bool {
    let result = block.result.unparen();
    !block.lets.is_empty()
        || matches!(result.kind, ExprKind::If { .. } | ExprKind::Match { .. } | ExprKind::Block(_))
}
