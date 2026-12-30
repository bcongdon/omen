//! Holes, and names already in scope that could stand where a program is stuck.
//!
//! A candidate is only ever offered after the whole program, with the
//! candidate written in, went back through the checker and nothing new was
//! wrong. That covers types, units, timing, sources, effects and resources at
//! once. No candidate adds a draw, an oracle or a reading of its own.

use crate::check::{Checked, examine};
use crate::env::{Env, Sig};
use crate::infer::{Table, fits};
use crate::rows::{Label, Rows, list};
use crate::sources::Owner;
use crate::ty::Ty;
use omen_diag::{Code, Diagnostic, Edit, Fix};
use omen_hir::Standing;
use omen_hir::hir::{
    Definition, Expr, ExprKind, Function, LocalId, ModuleId, Program, Scope, SiteId,
};
use std::collections::{BTreeMap, BTreeSet};

/// What the uses of one hole require of it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Need {
    /// Dates by which it must be public.
    pub public: BTreeSet<String>,
    /// Dates by which it must have happened.
    pub happened: BTreeSet<String>,
    /// Kinds of source it may rest on. `None` allows all.
    pub sources: Option<Vec<Standing>>,
    /// Resources left for it to use up.
    pub held: Vec<String>,
}

impl Need {
    pub fn only(&mut self, allowed: &[Standing]) {
        match &mut self.sources {
            Some(known) => known.retain(|k| allowed.contains(k)),
            none => *none = Some(allowed.to_vec()),
        }
    }

    pub fn merge(&mut self, other: Need) {
        self.public.extend(other.public);
        self.happened.extend(other.happened);
        self.held.extend(other.held);
        if let Some(allowed) = other.sources {
            self.only(&allowed);
        }
    }
}

pub(crate) type Needs = BTreeMap<(Owner, SiteId), Need>;

/// A place in the source where another expression might belong.
pub(crate) struct Gap {
    code: Code,
    file: String,
    start: usize,
    end: usize,
    /// Expressions of a fitting type, best guess first.
    names: Vec<String>,
}

/// Full checks spent on one program, and names offered for one place.
const TRIES: usize = 64;
const OFFERED: usize = 5;
/// Names collected for one place.
const COLLECTED: usize = 24;

/// Everything a body can be asked about.
pub(crate) struct Bodies<'c, 'a> {
    pub env: &'c Env<'a>,
    pub tables: &'c BTreeMap<Owner, Table>,
    pub rows: &'c Rows<'c, 'a>,
}

struct Body<'c> {
    owner: Owner,
    module: ModuleId,
    scope: &'c Scope,
    expr: &'c Expr,
}

fn bodies(program: &Program) -> Vec<Body<'_>> {
    let mut found = Vec::new();
    for id in &program.order {
        let symbol = program.symbol(*id);
        if let Some(expr) = crate::check::body_of(&symbol.def) {
            let owner = Owner::Symbol(*id);
            found.push(Body { owner, module: symbol.module, scope: &symbol.scope, expr });
        }
    }
    for (index, root) in program.roots.iter().enumerate() {
        let owner = Owner::Root(index as u32);
        found.push(Body { owner, module: root.module, scope: &root.scope, expr: &root.value });
    }
    for (index, provide) in program.provides.iter().enumerate() {
        let owner = Owner::Provide(index as u32);
        let (scope, expr) = (&provide.scope, &provide.value);
        found.push(Body { owner, module: provide.module, scope, expr });
    }
    for (index, require) in program.requires.iter().enumerate() {
        let owner = Owner::Require(index as u32);
        let (scope, expr) = (&require.scope, &require.value);
        found.push(Body { owner, module: require.module, scope, expr });
    }
    found
}

fn find<'e>(expr: &'e Expr, wanted: &impl Fn(&Expr) -> bool) -> Option<&'e Expr> {
    if wanted(expr) {
        return Some(expr);
    }
    expr.children().into_iter().find_map(|child| find(child, wanted))
}

impl Bodies<'_, '_> {
    /// Adds one error per hole. Those of a root stay with the root, since a
    /// `reject` block may expect them.
    pub fn report(
        &self,
        needs: &Needs,
        graded: bool,
        outside: &mut Vec<Diagnostic>,
        inside: &mut [Vec<Diagnostic>],
    ) {
        for body in bodies(self.env.hir) {
            for (site, want) in &self.tables[&body.owner].holes {
                let Some(hole) = find(body.expr, &|e| e.site == *site) else { continue };
                let need = needs.get(&(body.owner, *site)).cloned().unwrap_or_default();
                let d = self.describe(&body, hole, want.as_ref(), need, graded);
                match body.owner {
                    Owner::Root(index) => inside[index as usize].push(d),
                    _ => outside.push(d),
                }
            }
        }
    }

    fn describe(
        &self,
        body: &Body<'_>,
        hole: &Expr,
        want: Option<&Ty>,
        mut need: Need,
        graded: bool,
    ) -> Diagnostic {
        let words = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>().join(" and ");
        let function = match body.owner {
            Owner::Symbol(id) => match &self.env.hir.symbol(id).def {
                Definition::Fn(f) => Some(f),
                _ => None,
            },
            _ => None,
        };
        if let Some(Function { introduces: Some(allowed), .. }) = function {
            need.only(allowed);
        }
        let mut message = match want {
            Some(ty) => format!("This hole needs `{}`", self.env.show(ty)),
            None => "This hole could have any type".to_string(),
        };
        if !need.public.is_empty() {
            message += &format!(", public by {}", words(&need.public));
        }
        if !need.happened.is_subset(&need.public) {
            message += &format!(", about something that has happened by {}", words(&need.happened));
        }
        message += ".";
        let sources = need.sources.as_ref().map(|kinds| {
            let kinds: Vec<_> = kinds.iter().map(|k| k.as_str()).collect();
            if kinds.is_empty() { "none".to_string() } else { kinds.join(", ") }
        });
        if let Some(kinds) = &sources {
            message += &format!(" Sources it may rest on: {kinds}.");
        }
        let effects = self.effects(body, function);
        if let Some(effects) = &effects {
            message += &format!(" Effects it may perform: {effects}.");
        }
        if !need.held.is_empty() {
            message += &format!(" It must use up `{}`.", need.held.join("`, `"));
        }
        let or = |set: &BTreeSet<String>| {
            if !graded {
                "unknown until the other errors are fixed".to_string()
            } else if set.is_empty() {
                "any".to_string()
            } else {
                words(set)
            }
        };
        let mut d = self
            .env
            .error(body.module, Code::EType, hole.span, message, "still to be written")
            .context("kind", "hole")
            .context("expected", want.map_or("any".into(), |ty| self.env.show(ty)))
            .context("public", or(&need.public))
            .context("happened", or(&need.happened))
            .context("sources", sources.unwrap_or_else(|| "any".into()))
            .context("effects", effects.unwrap_or_else(|| "any".into()))
            .context("held", need.held.join(", "));
        if let Some((_, unit)) = want.and_then(Ty::number) {
            d = d.context("unit", unit.show(self.env.hir));
        }
        if want.is_none() {
            d = d.help("Say what it is, for example `let price: USD = ?;`.");
        }
        d
    }

    /// Effects a body may have, when something fixes them.
    fn effects(&self, body: &Body<'_>, function: Option<&Function>) -> Option<String> {
        let row = match body.owner {
            Owner::Root(_) => return None,
            Owner::Provide(_) | Owner::Require(_) => String::new(),
            Owner::Symbol(id) => match &self.env.hir.symbol(id).def {
                Definition::Fn(_) => {
                    let needs = function?.needs.as_ref()?;
                    list(self.rows.allowed(needs), self.env)
                }
                Definition::Policy(_) => "Sample, Believe, Scenario, Data".into(),
                _ => String::new(),
            },
        };
        Some(if row.is_empty() { "none".into() } else { row })
    }

    /// Places worth trying other names at: holes, and values known too late.
    pub fn gaps(&self, diagnostics: &[Diagnostic]) -> Vec<Gap> {
        let mut found: Vec<Gap> = Vec::new();
        for body in bodies(self.env.hir) {
            let file = &self.env.source(body.module).path;
            let table = &self.tables[&body.owner];
            for d in diagnostics.iter().filter(|d| d.is_error()) {
                let hole = d.context.get("kind").is_some_and(|k| k == "hole");
                let late = d.code == Code::EClairvoyance;
                let Some(at) = d.primary.as_ref().filter(|p| p.file == *file && (hole || late))
                else {
                    continue;
                };
                let here = |e: &Expr| e.span.start == at.start && e.span.end == at.end;
                let Some(expr) = find(body.expr, &here) else { continue };
                // Every root that reaches a place reports it again.
                if found.iter().any(|g| (&g.file, g.start, g.end) == (file, at.start, at.end)) {
                    continue;
                }
                // Replacing an act or a draw would change what the model is about.
                let acts =
                    |e: &Expr| matches!(e.kind, ExprKind::Decide { .. } | ExprKind::Perform { .. });
                let ty = table.ty(expr);
                if ty.is_error() || find(expr, &acts).is_some() {
                    continue;
                }
                let text = &self.env.source(body.module).text[at.start..at.end];
                let mut names = self.names(&body, ty);
                names.retain(|n| n != text);
                let (start, end) = (at.start, at.end);
                found.push(Gap { code: d.code, file: file.clone(), start, end, names });
            }
        }
        found
    }

    /// Names in scope with a fitting type. The checker has the last word, so
    /// this may name too much.
    fn names(&self, body: &Body<'_>, want: &Ty) -> Vec<String> {
        let program = self.env.hir;
        let table = &self.tables[&body.owner];
        let suits = |ty: &Ty, want: &Ty| {
            !ty.is_error() && (fits(ty, want) || fits(&ty.base(), &want.base()))
        };
        // Innermost first.
        let locals = (0..body.scope.locals.len() as u32).rev().map(LocalId);
        let mut values: Vec<(String, Ty)> = locals
            .map(|id| (body.scope.local(id).name.clone(), table.local(id).clone()))
            .filter(|(name, _)| name != "_")
            .collect();
        let own = |id: &omen_hir::hir::SymbolId| {
            Owner::Symbol(*id) != body.owner
                && (program.symbol(*id).module == body.module || program.symbol(*id).public)
        };
        for id in program.order.iter().rev().filter(|id| own(id)) {
            let ty = match self.env.sig(*id) {
                Sig::Const { info, .. } => info.ty.clone(),
                Sig::Data(ty) => ty.clone(),
                _ => continue,
            };
            values.push((program.symbol(*id).name.clone(), ty));
        }
        let mut names: Vec<String> = Vec::new();
        let mut add = |name: String| {
            if names.len() < COLLECTED && !names.contains(&name) {
                names.push(name);
            }
        };
        for (name, ty) in &values {
            if suits(ty, want) {
                add(name.clone());
            }
        }
        for id in program.order.iter().rev().filter(|id| own(id)) {
            let Sig::Fn { params, ret } = self.env.sig(*id) else { continue };
            let row = &self.rows.rows[id.0 as usize];
            // With new arguments a function could make a new draw.
            let draws = row.iter().any(|l| !matches!(l, Label::Data(_) | Label::Scenario(_)));
            if !suits(ret, want) || draws && !params.is_empty() {
                continue;
            }
            let name = &program.symbol(*id).name;
            let mut calls = vec![Vec::new()];
            for param in params {
                let fitting: Vec<&String> =
                    values.iter().filter(|(_, ty)| suits(ty, param)).map(|(n, _)| n).collect();
                let longer = calls.iter().flat_map(|args: &Vec<String>| {
                    fitting.iter().take(2).map(|n| {
                        let mut args = args.clone();
                        args.push((*n).clone());
                        args
                    })
                });
                calls = longer.take(4).collect();
            }
            calls.into_iter().for_each(|args| add(format!("{name}({})", args.join(", "))));
        }
        names
    }
}

/// Findings by place. Text after `from` has moved by `by` bytes.
fn places(found: &[Diagnostic], file: &str, from: usize, by: isize) -> Vec<(Code, String, usize)> {
    let place = |d: &Diagnostic| {
        let Some(at) = &d.primary else { return (d.code, String::new(), 0) };
        let moved = at.file == file && at.start >= from;
        let start = if moved { at.start.saturating_add_signed(by) } else { at.start };
        (d.code, at.file.clone(), start)
    };
    found.iter().map(place).collect()
}

/// Adds the names that make a gap disappear and nothing else go wrong.
pub(crate) fn suggest(
    entry: &str,
    files: &BTreeMap<String, String>,
    checked: &mut Checked,
    gaps: &[Gap],
) {
    let mut tries = 0;
    for gap in gaps {
        let Some(text) = files.get(&gap.file) else { continue };
        let mut offered = Vec::new();
        for name in &gap.names {
            if tries == TRIES || offered.len() == OFFERED {
                break;
            }
            tries += 1;
            let mut trial = files.clone();
            let changed = format!("{}{name}{}", &text[..gap.start], &text[gap.end..]);
            trial.insert(gap.file.clone(), changed);
            let by = name.len() as isize - (gap.end - gap.start) as isize;
            let mut before = places(&checked.diagnostics, &gap.file, gap.end, by);
            before.retain(|p| *p != (gap.code, gap.file.clone(), gap.start));
            let (after, _, graded) = examine(omen_hir::check(entry, &trial));
            let after = places(&after.diagnostics, "", 0, 0);
            if graded && after.iter().all(|p| before.contains(p)) {
                offered.push(name.clone());
            }
        }
        let Some(d) = checked.diagnostics.iter_mut().find(|d| {
            let at = d.primary.as_ref().map(|p| (p.file.as_str(), p.start, p.end));
            d.code == gap.code && at == Some((gap.file.as_str(), gap.start, gap.end))
        }) else {
            continue;
        };
        if offered.is_empty() {
            continue;
        }
        d.context.insert("candidates".into(), offered.join(", "));
        for name in &offered {
            let (file, start, end) = (gap.file.clone(), gap.start, gap.end);
            let edit = Edit { file, start, end, text: name.clone() };
            let title = format!("It could be `{name}`, which fits and adds no error.");
            d.fixes.push(Fix::suggest(title, vec![edit]));
        }
    }
}
