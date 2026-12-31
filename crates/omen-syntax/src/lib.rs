//! Lexer, parser, lossless AST spans, and canonical formatter for Omen.
//!
//! [`parse`] never fails: it returns whatever tree it could build together with
//! `E-SYNTAX` diagnostics. Tokens tile the source, so whitespace and comments can
//! always be recovered from the gaps between them.

pub mod ast;
mod doc;
mod format;
mod lexer;
mod parser;
mod token;

pub use format::{format_source, respond};
pub use lexer::lex;
pub use parser::{ITEM_WORDS, MAX_DEPTH, Parsed, RESERVED, parse};
pub use token::{Token, TokenKind, Tokens};
