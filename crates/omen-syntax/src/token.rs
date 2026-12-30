//! Tokens and the comments between them.

use omen_diag::Span;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// Any identifier, including words the parser treats as keywords by position.
    Ident,
    Number,
    Str,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Lt,
    Le,
    Gt,
    Ge,
    EqEq,
    Ne,
    Eq,
    FatArrow,
    Arrow,
    Plus,
    Minus,
    Star,
    Slash,
    Bang,
    AndAnd,
    OrOr,
    Pipe,
    At,
    Comma,
    Semi,
    Colon,
    Dot,
    /// Before the base of a record update.
    DotDot,
    /// A hole: an expression still to be written.
    Question,
    /// Already reported by the lexer.
    Error,
    Eof,
}

impl TokenKind {
    pub fn describe(self) -> &'static str {
        use TokenKind::*;
        match self {
            Ident => "a name",
            Number => "a number",
            Str => "a string",
            LParen => "`(`",
            RParen => "`)`",
            LBrace => "`{`",
            RBrace => "`}`",
            LBracket => "`[`",
            RBracket => "`]`",
            Lt => "`<`",
            Le => "`<=`",
            Gt => "`>`",
            Ge => "`>=`",
            EqEq => "`==`",
            Ne => "`!=`",
            Eq => "`=`",
            FatArrow => "`=>`",
            Arrow => "`->`",
            Plus => "`+`",
            Minus => "`-`",
            Star => "`*`",
            Slash => "`/`",
            Bang => "`!`",
            AndAnd => "`&&`",
            OrOr => "`||`",
            Pipe => "`|`",
            At => "`@`",
            Comma => "`,`",
            Semi => "`;`",
            Colon => "`:`",
            Dot => "`.`",
            DotDot => "`..`",
            Question => "`?`",
            Error => "an invalid token",
            Eof => "end of file",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    /// Indexes into [`Tokens::comments`] for comments directly before this token.
    pub comments: Range<usize>,
}

/// A token stream ending in exactly one `Eof`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub list: Vec<Token>,
    /// Comment spans in source order, from `//` up to the line terminator.
    pub comments: Vec<Span>,
}
