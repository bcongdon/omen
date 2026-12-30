//! Rewrites that must not change what a program means.

use crate::ast::*;
use crate::rat::Rat;

/// `a && b` as `if a { b } else { false }`, and `||` likewise.
pub fn short_circuits_as_ifs(program: &Program) -> Program {
    fn rewrite(e: &mut Expr) {
        e.children_mut().into_iter().for_each(rewrite);
        let constant = |b| Expr::new(Ty::Bool, Kind::Bool(b));
        *e.kind = match &*e.kind {
            Kind::And(a, b) => Kind::If(a.clone(), b.clone(), constant(false)),
            Kind::Or(a, b) => Kind::If(a.clone(), constant(true), b.clone()),
            _ => return,
        };
    }
    let mut out = program.clone();
    let bodies = out.models.iter_mut().map(|m| &mut m.body);
    let bodies = bodies.chain(out.fns.iter_mut().map(|f| &mut f.body));
    bodies.chain(out.policy.iter_mut().map(|p| &mut p.body)).for_each(rewrite);
    out
}

/// Adds a keyed draw that nothing reads to every model.
pub fn with_unused_draw(program: &Program) -> Program {
    let mut out = program.clone();
    out.consts.push(Const { ty: Ty::Rat, prob: true, value: Rat::new(1, 2) });
    let law = Law::Bernoulli(out.consts.len() - 1);
    let key = "\"unused\"".to_string();
    out.sites.push(Site { key, namespace: None, law, when: When::Now });
    let draw = Expr::new(Ty::Bool, Kind::Draw(out.sites.len() - 1));
    for model in &mut out.models {
        let body = model.body.clone();
        let lets = vec![(Pat::Wild, draw.clone())];
        model.body = Expr::new(body.ty.clone(), Kind::Let(lets, body));
    }
    out
}
