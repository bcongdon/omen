//! Typed structural shrinking: every step keeps each node's type, so most
//! candidates still check, and the predicate discards the rest.

use crate::ast::*;

/// Times the predicate may run.
const BUDGET: usize = 3_000;

/// The expressions of a program that can shrink.
fn roots(p: &mut Program) -> Vec<&mut Expr> {
    let policy = p.policy.iter_mut().map(|q| &mut q.body);
    let fns = p.fns.iter_mut().map(|f| &mut f.body);
    p.models.iter_mut().map(|m| &mut m.body).chain(fns).chain(policy).collect()
}

/// The `n`th node in preorder.
fn node<'a>(e: &'a mut Expr, n: &mut usize) -> Option<&'a mut Expr> {
    if *n == 0 {
        return Some(e);
    }
    *n -= 1;
    for child in e.children_mut() {
        if let Some(found) = node(child, n) {
            return Some(found);
        }
    }
    None
}

fn size(e: &Expr) -> usize {
    1 + e.children().into_iter().map(size).sum::<usize>()
}

/// Smaller expressions of the same type.
fn smaller(e: &Expr) -> Vec<Expr> {
    let mut out: Vec<Expr> = Vec::new();
    let least = e.ty.least();
    if *e != least && !matches!(*e.kind, Kind::Small(_) | Kind::Bool(_) | Kind::Variant(_)) {
        // `Unit` typed nodes include axis expressions, which have no default.
        if e.ty != Ty::Unit {
            out.push(least);
        }
    }
    out.extend(e.children().into_iter().filter(|c| c.ty == e.ty).cloned());
    match &*e.kind {
        Kind::Let(lets, tail) => {
            for i in 0..lets.len() {
                let mut names = Vec::new();
                lets[i].0.names(&mut names);
                let used =
                    names.iter().any(|n| tail.uses(n) || lets[i + 1..].iter().any(|l| l.1.uses(n)));
                if !used {
                    let mut rest = lets.clone();
                    rest.remove(i);
                    let kind = if rest.is_empty() {
                        tail.clone()
                    } else {
                        Expr::new(e.ty.clone(), Kind::Let(rest, tail.clone()))
                    };
                    out.push(kind);
                }
            }
        }
        // A walk that keeps one result does not care how long its list is.
        Kind::Fold(list, init, acc, item, body) => {
            out.extend(shorter(list).into_iter().map(|list| {
                let kind = Kind::Fold(list, init.clone(), acc.clone(), item.clone(), body.clone());
                Expr::new(e.ty.clone(), kind)
            }));
        }
        Kind::Total(len, list) => {
            out.extend(
                shorter(list)
                    .into_iter()
                    .map(|list| Expr::new(e.ty.clone(), Kind::Total(*len, list))),
            );
        }
        Kind::Update(base, fields) if fields.len() > 1 => {
            for i in 0..fields.len() {
                let mut rest = fields.clone();
                rest.remove(i);
                out.push(Expr::new(e.ty.clone(), Kind::Update(base.clone(), rest)));
            }
        }
        _ => {}
    }
    out
}

/// A written list without one of its items.
fn shorter(list: &Expr) -> Vec<Expr> {
    let (Kind::ListLit(items), Ty::List(item, n)) = (&*list.kind, &list.ty) else {
        return Vec::new();
    };
    let without = |i| {
        let mut rest = items.clone();
        rest.remove(i);
        Expr::new(Ty::List(item.clone(), n - 1), Kind::ListLit(rest))
    };
    (0..items.len()).filter(|_| items.len() > 1).map(without).collect()
}

/// Reduces a failing program while `fails` holds.
pub fn shrink(mut program: Program, fails: impl Fn(&Program) -> bool) -> Program {
    let mut spent = 0;
    let mut attempt = |candidate: &Program| {
        spent += 1;
        spent <= BUDGET && fails(candidate)
    };
    loop {
        let mut changed = false;
        let mut i = 0;
        while program.queries.len() > 1 && i < program.queries.len() {
            let mut candidate = program.clone();
            candidate.queries.remove(i);
            if attempt(&candidate) {
                (program, changed) = (candidate, true);
            } else {
                i += 1;
            }
        }
        for root in 0..roots(&mut program).len() {
            let mut at = 0;
            while at < size(roots(&mut program)[root]) {
                let found = node(roots(&mut program)[root], &mut { at }).expect("in range").clone();
                let step = smaller(&found).into_iter().find(|small| {
                    let mut candidate = program.clone();
                    *node(roots(&mut candidate)[root], &mut { at }).expect("in range") =
                        small.clone();
                    attempt(&candidate)
                });
                match step {
                    Some(small) => {
                        *node(roots(&mut program)[root], &mut { at }).expect("in range") = small;
                        changed = true;
                    }
                    None => at += 1,
                }
            }
        }
        if !changed {
            return program;
        }
    }
}

/// Source without the declarations nothing mentions.
pub fn minimal_source(program: &Program, roots: Roots<'_>) -> String {
    let mut lines: Vec<String> = program.print(roots).lines().map(String::from).collect();
    loop {
        let name_of = |line: &str| {
            let text = line.trim_start().trim_start_matches("stochastic ");
            let rest = ["let k", "let w", "let l", "fn r", "fn h", "fn m", "sensor n"]
                .iter()
                .find_map(|p| Some((p.split(' ').nth(1)?, text.strip_prefix(p)?)))?;
            let digits: String = rest.1.chars().take_while(char::is_ascii_digit).collect();
            Some(format!("{}{digits}", rest.0))
        };
        let dead = (0..lines.len()).find(|i| {
            name_of(&lines[*i]).is_some_and(|name| {
                !lines.iter().enumerate().any(|(j, line)| {
                    j != *i
                        && line.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word == name)
                })
            })
        });
        match dead {
            Some(i) => lines.remove(i),
            None => break,
        };
    }
    lines.join("\n")
}
