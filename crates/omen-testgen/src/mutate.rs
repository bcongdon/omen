//! Token and module mutation, which look for panics and compiler defects.

use crate::rng::Rng;
use omen_diag::SourceFile;
use omen_mir::{Module, Op};

/// Deletes, duplicates or replaces one token, often with another of its kind so
/// that the result still parses and sometimes checks.
pub fn tokens(rng: &mut Rng, text: &str) -> String {
    let (tokens, _) = omen_syntax::lex(&SourceFile::new("m.omn", text));
    let list = &tokens.list;
    if list.len() < 2 {
        return text.to_string();
    }
    let at = rng.below(list.len() - 1);
    let (start, end) = (list[at].span.start, list[at].span.end);
    let own = &text[start..end];
    let fixed = [
        "",
        "{",
        "}",
        "(",
        ")",
        ";",
        ",",
        "|",
        "@",
        "\"",
        "$",
        ".",
        "let",
        "é",
        "0",
        "1",
        "2",
        "-",
        "!",
        "==",
        "&&",
        "*",
        "/",
        "9223372036854775807",
        "1000000000.Days",
        "0.00000000000000000001",
        "now",
        "latent",
        "None",
        "decide",
        "oracle",
        "shadow",
    ];
    let new = match rng.below(10) {
        0 => format!("{own} {own}"),
        1 | 2 => fixed[rng.below(fixed.len())].to_string(),
        _ => {
            let same: Vec<_> = list.iter().filter(|t| t.kind == list[at].kind).collect();
            let other = same[rng.below(same.len())].span;
            text[other.start..other.end].to_string()
        }
    };
    format!("{}{new}{}", &text[..start], &text[end..])
}

/// Changes line breaks and comments between tokens, which must change nothing.
pub fn layout(rng: &mut Rng, text: &str) -> String {
    let (tokens, _) = omen_syntax::lex(&SourceFile::new("m.omn", text));
    let mut out = text.to_string();
    for token in tokens.list.iter().rev() {
        // Only where there is already space, since `5.USD` may hold none.
        if !text[..token.span.start].ends_with(char::is_whitespace) {
            continue;
        }
        match rng.below(12) {
            0 => out.insert(token.span.start, '\n'),
            1 => out.insert_str(token.span.start, " // shifted\n"),
            2 => out.insert_str(token.span.start, "  "),
            _ => {}
        }
    }
    out
}

/// One structural change to a module, which usually breaks a promise the
/// verifier has to notice.
pub fn module(rng: &mut Rng, module: &mut Module) {
    let codes = module.codes.len();
    if codes == 0 {
        return;
    }
    let code = rng.below(codes);
    let len = module.codes[code].ops.len();
    let donor: Vec<Op> = module.codes.iter().flat_map(|c| c.ops.iter().cloned()).collect();
    match rng.below(12) {
        0 if len > 0 => {
            module.codes[code].ops.remove(rng.below(len));
        }
        1 if len > 0 => {
            let at = rng.below(len);
            let op = module.codes[code].ops[at].clone();
            module.codes[code].ops.insert(at, op);
        }
        2 if len > 1 => module.codes[code].ops.swap(rng.below(len), rng.below(len)),
        3..=5 if len > 0 => {
            module.codes[code].ops[rng.below(len)] = donor[rng.below(donor.len())].clone();
        }
        6 => module.codes.swap(code, rng.below(codes)),
        7 => {
            let code = &mut module.codes[code];
            match rng.below(3) {
                0 => code.params = code.params.wrapping_add(1),
                1 => code.stack = rng.below(3) as u32,
                _ => {
                    code.slots.pop();
                }
            }
        }
        8 => match rng.below(5) {
            0 => drop(module.constants.pop()),
            1 => drop(module.types.pop()),
            2 => drop(module.sites.pop().zip(module.keys.pop())),
            3 => drop(module.sources.pop()),
            _ => {
                let n = module.constants.len();
                if n > 1 {
                    module.constants.swap(rng.below(n), rng.below(n));
                }
            }
        },
        9 => {
            if let Some(c) = module.comparisons.first_mut() {
                match rng.below(3) {
                    0 => c.model.0 = rng.below(codes) as u32,
                    1 => c.acts.clear(),
                    _ => c.site.0 = rng.below(module.sites.len() + 1) as u32,
                }
            }
        }
        10 => {
            let target = omen_mir::CodeId(rng.below(codes) as u32);
            if let Some(p) = module.policies.first_mut() {
                p.natural = target;
            } else if let Some(r) = module.roots.first_mut() {
                r.code = target;
            }
        }
        _ => {
            let n = module.types.len();
            if n > 1 {
                module.types.swap(rng.below(n), rng.below(n));
            }
        }
    }
}

/// Byte-level damage to an encoded module, which reaches every index.
pub fn bytes(rng: &mut Rng, bytes: &mut Vec<u8>) {
    for _ in 0..1 + rng.below(3) {
        let at = rng.below(bytes.len().max(1));
        match rng.below(5) {
            0 if !bytes.is_empty() => bytes[at] ^= 1 << rng.below(8),
            1 if !bytes.is_empty() => bytes[at] = bytes[at].wrapping_add(1),
            2 if !bytes.is_empty() => bytes[at] = bytes[at].wrapping_sub(1),
            3 => bytes.insert(at.min(bytes.len()), rng.below(256) as u8),
            _ => bytes.truncate(at.max(1)),
        }
    }
}
