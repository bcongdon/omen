//! Builds programs backward from a target type, so that most of them check.
//!
//! The one thing typing alone cannot see is time. `public` in a [`Scope`] means
//! the expression must be visible to the decision, so only dated draws, sensor
//! readings, revealed values and names bound from those may appear.

use crate::ast::*;
use crate::rat::Rat;
use crate::rng::Rng;

/// Draw sites per program, which bounds the worlds an interpreter visits.
const SITES: usize = 6;
/// Interior nodes per program.
const BUDGET: usize = 70;

#[derive(Clone, Default)]
struct Scope {
    vars: Vec<(String, Ty, bool)>,
    public: bool,
    /// The decision is dated later, so later draws are public to it.
    later: bool,
    shadow: bool,
    scenario: bool,
    /// A sensor input, which must have happened by now.
    past: bool,
    /// The stochastic function being written.
    namespace: Option<usize>,
}

impl Scope {
    fn private(&self) -> Scope {
        Scope { public: false, ..self.clone() }
    }
}

struct Gen {
    rng: Rng,
    program: Program,
    budget: usize,
    names: usize,
    /// Whether each helper only reads public values.
    public_fns: Vec<bool>,
}

fn bx(ty: Ty, kind: Kind) -> Expr {
    Expr::new(ty, kind)
}

impl Gen {
    fn fresh(&mut self) -> String {
        self.names += 1;
        format!("v{}", self.names)
    }

    fn constant(&mut self, ty: Ty, prob: bool, value: Rat) -> usize {
        let known = self
            .program
            .consts
            .iter()
            .position(|c| c.ty == ty && c.prob == prob && c.value == value);
        known.unwrap_or_else(|| {
            self.program.consts.push(Const { ty, prob, value });
            self.program.consts.len() - 1
        })
    }

    fn prob(&mut self) -> usize {
        let choices = [(1, 4), (1, 2), (3, 4), (1, 3), (1, 5), (7, 8), (0, 1), (1, 1)];
        let (n, d) = if self.rng.chance(85) {
            *self.rng.pick(&choices[..6])
        } else {
            *self.rng.pick(&choices[6..])
        };
        self.constant(Ty::Rat, true, Rat::new(n, d))
    }

    fn simplex(&mut self, n: usize) -> usize {
        let weights: &[&[i64]] = match n {
            2 => &[&[1, 1], &[1, 3], &[2, 1], &[4, 1]],
            3 => &[&[1, 1, 1], &[2, 1, 1], &[1, 2, 5], &[1, 0, 1]],
            _ => &[&[1, 1, 1, 1], &[1, 2, 3, 2], &[3, 0, 0, 1]],
        };
        let row = *self.rng.pick(weights);
        let total: i64 = row.iter().sum();
        let row: Vec<Rat> = row.iter().map(|w| Rat::new(*w, total)).collect();
        let known = self.program.simplexes.iter().position(|w| *w == row);
        known.unwrap_or_else(|| {
            self.program.simplexes.push(row);
            self.program.simplexes.len() - 1
        })
    }

    fn number(&mut self, ty: &Ty) -> Expr {
        let value = match ty {
            Ty::Usd => Rat::new(1 + self.rng.below(40) as i64, *self.rng.pick(&[1, 1, 2, 4])),
            Ty::Share => Rat::int(1 + self.rng.below(5) as i64),
            Ty::Case => Rat::new(1 + self.rng.below(5) as i64, *self.rng.pick(&[1, 1, 2, 4])),
            Ty::Price => Rat::new(1 + self.rng.below(9) as i64, *self.rng.pick(&[1, 2])),
            Ty::Int => Rat::int(self.rng.below(3) as i64),
            _ => Rat::new(1 + self.rng.below(12) as i64, *self.rng.pick(&[1, 1, 2, 3, 7])),
        };
        let k = self.constant(ty.clone(), false, value);
        bx(ty.clone(), Kind::Const(k))
    }

    /// A draw of the wanted type, reusing a site often so that keys couple.
    fn draw(&mut self, ty: &Ty, scope: &Scope) -> Option<Expr> {
        if !matches!(ty, Ty::Bool | Ty::Color | Ty::Rat | Ty::Int) {
            return None;
        }
        let fits = |law: &Law| {
            matches!(
                (law, ty),
                (Law::Bernoulli(_), Ty::Bool)
                    | (Law::Colors(_), Ty::Color)
                    | (Law::Values(..), Ty::Rat)
                    | (Law::UniformInt(..), Ty::Int)
            )
        };
        let known = self.known_sites(scope, fits);
        let full = self.program.sites.len() >= SITES;
        if !known.is_empty() && (full || self.rng.chance(45)) {
            let i = *self.rng.pick(&known);
            return Some(bx(ty.clone(), Kind::Draw(i)));
        }
        if full {
            return None;
        }
        let when = self.when(scope);
        let law = match ty {
            Ty::Bool => Law::Bernoulli(self.prob()),
            Ty::Color => {
                let n = 2 + self.rng.below(2);
                Law::Colors(self.simplex(n))
            }
            Ty::Int => {
                let low = self.rng.below(2) as i64;
                Law::UniformInt(low, (low + 1 + self.rng.below(2) as i64).min(2))
            }
            _ => {
                let n = 2 + self.rng.below(2);
                let w = self.simplex(n);
                let mut values = Vec::new();
                while values.len() < n {
                    let value = Rat::new(self.rng.below(20) as i64, 2);
                    let k = self.constant(Ty::Rat, false, value);
                    if !values.contains(&k) {
                        values.push(k);
                    }
                }
                Law::Values(w, values)
            }
        };
        Some(bx(ty.clone(), Kind::Draw(self.new_site(law, when, scope))))
    }

    /// The sites with a fitting law that an expression here may read again.
    fn known_sites(&self, scope: &Scope, fits: impl Fn(&Law) -> bool) -> Vec<usize> {
        let visible = |when: When| match when {
            When::Now => true,
            When::Later => !scope.past && (!scope.public || scope.later),
            When::Latent | When::Believe => !scope.public,
        };
        (0..self.program.sites.len())
            .filter(|i| {
                let s = &self.program.sites[*i];
                s.namespace == scope.namespace && fits(&s.law) && visible(s.when)
            })
            .collect()
    }

    fn when(&mut self, scope: &Scope) -> When {
        if scope.public {
            if scope.later && self.rng.chance(40) { When::Later } else { When::Now }
        } else {
            let dated = if scope.past { When::Now } else { When::Later };
            *self.rng.pick(&[When::Now, When::Latent, When::Latent, When::Believe, dated])
        }
    }

    fn new_site(&mut self, law: Law, when: When, scope: &Scope) -> usize {
        let i = self.program.sites.len();
        // A key may repeat across namespaces and stages, which are other addresses.
        let stage = |w: When| w == When::Believe;
        let address = |s: &Site, key: &str| {
            s.namespace == scope.namespace && stage(s.when) == stage(when) && s.key == key
        };
        let mut key = match self.rng.below(3) {
            0 => format!("(\"s{i}\", 1)"),
            _ => format!("\"s{i}\""),
        };
        if i > 0 && self.rng.chance(30) {
            let other = self.program.sites[self.rng.below(i)].key.clone();
            if !self.program.sites.iter().any(|s| address(s, &other)) {
                key = other;
            }
        }
        self.program.sites.push(Site { key, namespace: scope.namespace, law, when });
        i
    }

    /// A site with exactly this law, often one already there.
    fn site(&mut self, law: Law, scope: &Scope) -> Option<usize> {
        let known = self.known_sites(scope, |l| *l == law);
        let full = self.program.sites.len() >= SITES;
        if !known.is_empty() && (full || self.rng.chance(45)) {
            return Some(*self.rng.pick(&known));
        }
        if full {
            return None;
        }
        let mut when = self.when(scope);
        // A history is resampled with a date, never from a belief.
        if matches!(law, Law::Window(..) | Law::Blocks { .. }) && when == When::Believe {
            when = When::Latent;
        }
        Some(self.new_site(law, when, scope))
    }

    fn var(&mut self, ty: &Ty, scope: &Scope) -> Option<Expr> {
        let fits: Vec<String> = scope
            .vars
            .iter()
            .filter(|(_, t, public)| t == ty && (*public || !scope.public))
            .map(|v| v.0.clone())
            .collect();
        (!fits.is_empty()).then(|| bx(ty.clone(), Kind::Var(self.rng.pick(&fits).clone())))
    }

    fn actions(&self) -> usize {
        self.program.policy.as_ref().map_or(2, |p| p.actions)
    }

    fn shadow(&mut self, scope: &Scope) -> Option<Expr> {
        if !scope.shadow || scope.public {
            return None;
        }
        let ty = self.program.policy.as_ref()?.view.clone();
        let view = match ty {
            Ty::Unit => bx(Ty::Unit, Kind::Unit),
            Ty::Bool => bx(Ty::Bool, Kind::Bool(self.rng.chance(50))),
            _ => bx(Ty::Color, Kind::Variant(self.rng.pick(&COLORS))),
        };
        Some(bx(Ty::Act, Kind::Shadow(view)))
    }

    fn scenario_test(&mut self, axis: usize) -> Expr {
        let member = *self.rng.pick(&AXES[axis].1[..self.program.axes[axis]]);
        // Any axis-typed node only ever appears under this comparison.
        let scenario = bx(Ty::Unit, Kind::Scenario(axis));
        bx(Ty::Bool, Kind::Bin(Bin::Eq, scenario, bx(Ty::Unit, Kind::Variant(member))))
    }

    fn leaf(&mut self, ty: &Ty, scope: &Scope) -> Expr {
        if self.rng.chance(40)
            && let Some(e) = self.var(ty, scope)
        {
            return e;
        }
        if self.rng.chance(60)
            && let Some(e) = self.draw(ty, scope)
        {
            return e;
        }
        match ty {
            Ty::Unit => bx(Ty::Unit, Kind::Unit),
            Ty::Bool => {
                let axes: Vec<usize> = (0..2).filter(|a| self.program.axes[*a] > 0).collect();
                if scope.scenario && !scope.public && !axes.is_empty() && self.rng.chance(50) {
                    let axis = *self.rng.pick(&axes);
                    return self.scenario_test(axis);
                }
                if self.rng.chance(40)
                    && let Some(shadow) = self.shadow(scope)
                {
                    let act = *self.rng.pick(&ACTS[..self.actions()]);
                    let act = bx(Ty::Act, Kind::Variant(act));
                    return bx(Ty::Bool, Kind::Bin(Bin::Eq, shadow, act));
                }
                self.var(ty, scope).unwrap_or_else(|| bx(Ty::Bool, Kind::Bool(self.rng.chance(50))))
            }
            Ty::Color => bx(Ty::Color, Kind::Variant(self.rng.pick(&COLORS))),
            Ty::Act => {
                if self.rng.chance(30)
                    && let Some(e) = self.shadow(scope)
                {
                    return e;
                }
                let n = self.actions();
                bx(Ty::Act, Kind::Variant(self.rng.pick(&ACTS[..n])))
            }
            // Sums of bare literals fold into numbers that need a source.
            Ty::Int => self.number(ty),
            Ty::Rat | Ty::Usd | Ty::Share | Ty::Case | Ty::Price => {
                if self.rng.chance(12) {
                    bx(ty.clone(), Kind::Small(0))
                } else {
                    self.number(ty)
                }
            }
            Ty::Opt(inner) => {
                let inner = self.leaf(inner, scope);
                let some = bx(ty.clone(), Kind::Some(inner));
                // A bare `None` has no element type, so it only appears beside one.
                if self.rng.chance(35) {
                    let c = self.leaf(&Ty::Bool, scope);
                    bx(ty.clone(), Kind::If(c, some, bx(ty.clone(), Kind::None)))
                } else {
                    some
                }
            }
            Ty::Tup(items) => {
                let items = items.iter().map(|t| self.leaf(t, scope)).collect();
                bx(ty.clone(), Kind::Tup(items))
            }
            Ty::Rec => {
                let flag = self.leaf(&Ty::Bool, scope);
                let cash = self.leaf(&Ty::Usd, scope);
                bx(Ty::Rec, Kind::Rec(Box::new(flag), Box::new(cash)))
            }
            Ty::List(item, n) => {
                let items = (0..*n).map(|_| self.leaf(item, scope)).collect();
                bx(ty.clone(), Kind::ListLit(items))
            }
        }
    }

    fn data_ty(&mut self) -> Ty {
        let simple = [Ty::Bool, Ty::Int, Ty::Rat, Ty::Usd, Ty::Color];
        match self.rng.below(10) {
            0 => Ty::Opt(Box::new(self.rng.pick(&simple).clone())),
            1 => Ty::Tup(vec![self.rng.pick(&simple).clone(), self.rng.pick(&simple).clone()]),
            2 => Ty::Rec,
            3 => self.count_ty(),
            4 if self.program.policy.is_some() => Ty::Act,
            _ => self.rng.pick(&simple).clone(),
        }
    }

    /// One of the two units that count the same thing.
    fn count_ty(&mut self) -> Ty {
        if self.rng.chance(50) { Ty::Share } else { Ty::Case }
    }

    /// A pattern that always matches, with the names it binds.
    fn pattern(&mut self, ty: &Ty, scope: &mut Scope) -> Pat {
        match ty {
            Ty::Tup(items) if self.rng.chance(70) => {
                Pat::Tup(items.iter().map(|t| self.pattern(t, scope)).collect())
            }
            Ty::Rec if self.rng.chance(50) => {
                let (flag, cash) = ("flag".to_string(), "cash".to_string());
                scope.vars.push((flag.clone(), Ty::Bool, scope.public));
                scope.vars.push((cash.clone(), Ty::Usd, scope.public));
                Pat::Rec(flag, cash)
            }
            _ => {
                let name = self.fresh();
                scope.vars.push((name.clone(), ty.clone(), scope.public));
                Pat::Var(name)
            }
        }
    }

    fn block(&mut self, ty: &Ty, depth: usize, scope: &Scope) -> Expr {
        let mut inner = scope.clone();
        let mut lets = Vec::new();
        // A named list, which later reads share.
        if self.rng.chance(15) {
            let item = self.item_ty();
            let n = 2 + self.rng.below(3);
            let value = self.list(&item, n, depth, &inner);
            let name = self.fresh();
            inner.vars.push((name.clone(), Ty::List(Box::new(item), n), inner.public));
            lets.push((Pat::Var(name), value));
        }
        for _ in 0..1 + self.rng.below(2) {
            let bound = self.data_ty();
            let value = self.expr(&bound, depth, &inner);
            // A second `Rec` pattern would shadow the first one's names.
            let pat = if inner.vars.iter().any(|v| v.0 == "flag") && bound == Ty::Rec {
                let name = self.fresh();
                inner.vars.push((name.clone(), bound.clone(), inner.public));
                Pat::Var(name)
            } else {
                self.pattern(&bound, &mut inner)
            };
            lets.push((pat, value));
        }
        let tail = self.expr(ty, depth, &inner);
        bx(ty.clone(), Kind::Let(lets, tail))
    }

    fn matched(&mut self, ty: &Ty, depth: usize, scope: &Scope) -> Expr {
        let choice = self.rng.below(3);
        if choice == 0 {
            let scrutinee = self.expr(&Ty::Color, depth, scope);
            let arms =
                COLORS.iter().map(|c| (Pat::Variant(c), self.expr(ty, depth, scope))).collect();
            return bx(ty.clone(), Kind::Match(scrutinee, arms));
        }
        if choice == 1 && self.program.policy.is_some() {
            let scrutinee = self.expr(&Ty::Act, depth, scope);
            let n = self.actions();
            let arms =
                ACTS[..n].iter().map(|a| (Pat::Variant(a), self.expr(ty, depth, scope))).collect();
            return bx(ty.clone(), Kind::Match(scrutinee, arms));
        }
        let inner = self.rng.pick(&[Ty::Bool, Ty::Rat, Ty::Usd, Ty::Int]).clone();
        let option = Ty::Opt(Box::new(inner.clone()));
        let scrutinee = self.expr(&option, depth, scope);
        let name = self.fresh();
        let mut with = scope.clone();
        with.vars.push((name.clone(), inner, scope.public));
        let arms = vec![
            (Pat::Some(Box::new(Pat::Var(name))), self.expr(ty, depth, &with)),
            (Pat::None, self.expr(ty, depth, scope)),
        ];
        bx(ty.clone(), Kind::Match(scrutinee, arms))
    }

    fn fold(&mut self, ty: &Ty, depth: usize, scope: &Scope) -> Expr {
        let element = self.rng.pick(&[ty.clone(), Ty::Bool, Ty::Int]).clone();
        let list = if self.rng.chance(60) {
            let n = 1 + self.rng.below(3);
            let items = (0..n).map(|_| self.expr(&element, depth, scope)).collect();
            bx(Ty::List(Box::new(element.clone()), n), Kind::ListLit(items))
        } else {
            let n = 1 + self.rng.below(4);
            self.list(&element, n, depth, scope)
        };
        let init = self.expr(ty, depth, scope);
        let (acc, item) = (self.fresh(), self.fresh());
        let mut inner = scope.clone();
        inner.vars.push((acc.clone(), ty.clone(), scope.public));
        inner.vars.push((item.clone(), element, scope.public));
        let body = self.expr(ty, depth, &inner);
        bx(ty.clone(), Kind::Fold(list, init, acc, item, body))
    }

    fn item_ty(&mut self) -> Ty {
        self.rng.pick(&[Ty::Bool, Ty::Int, Ty::Rat, Ty::Usd, Ty::Rec, Ty::Case]).clone()
    }

    /// A module list of this type, written with constants.
    fn shelf(&mut self, item: &Ty, n: usize) -> usize {
        let ty = Ty::List(Box::new(item.clone()), n);
        let known: Vec<usize> =
            (0..self.program.lists.len()).filter(|i| self.program.lists[*i].ty == ty).collect();
        if !known.is_empty() && self.rng.chance(60) {
            return *self.rng.pick(&known);
        }
        let mut items = Vec::new();
        for _ in 0..n {
            items.push(match item {
                Ty::Bool => bx(Ty::Bool, Kind::Bool(self.rng.chance(50))),
                Ty::Color => bx(Ty::Color, Kind::Variant(self.rng.pick(&COLORS))),
                Ty::Rec => {
                    let flag = bx(Ty::Bool, Kind::Bool(self.rng.chance(50)));
                    let cash = self.number(&Ty::Usd);
                    bx(Ty::Rec, Kind::Rec(Box::new(flag), Box::new(cash)))
                }
                _ => self.number(item),
            });
        }
        self.program.lists.push(bx(ty, Kind::ListLit(items)));
        self.program.lists.len() - 1
    }

    /// A list of `n` items whose length the checker can tell.
    fn list(&mut self, item: &Ty, n: usize, depth: usize, scope: &Scope) -> Expr {
        let ty = Ty::List(Box::new(item.clone()), n);
        if self.rng.chance(30)
            && let Some(e) = self.var(&ty, scope)
        {
            return e;
        }
        if depth == 0 || self.budget == 0 || self.rng.chance(20) {
            if self.rng.chance(50) {
                let list = self.shelf(item, n);
                return bx(ty, Kind::Shelf(list, false));
            }
            return self.leaf(&ty, scope);
        }
        self.budget -= 1;
        let d = depth - 1;
        match self.rng.below(12) {
            0 => {
                let items = (0..n).map(|_| self.expr(item, d, scope)).collect();
                bx(ty, Kind::ListLit(items))
            }
            1 | 2 => {
                let from = self.item_ty();
                let list = self.list(&from, n, d, scope);
                let name = self.fresh();
                let mut inner = scope.clone();
                inner.vars.push((name.clone(), from, scope.public));
                let body = self.expr(item, d, &inner);
                bx(ty, Kind::Map(list, name, body))
            }
            3 | 4 => {
                let from = self.item_ty();
                let list = self.list(&from, n, d, scope);
                let init = self.expr(item, d, scope);
                let (acc, name) = (self.fresh(), self.fresh());
                let mut inner = scope.clone();
                inner.vars.push((acc.clone(), item.clone(), scope.public));
                inner.vars.push((name.clone(), from, scope.public));
                let body = self.expr(item, d, &inner);
                bx(ty, Kind::Scan(list, init, acc, name, body))
            }
            // Blocks of one or two items, from a history of any length that has them.
            9 => {
                let size = 1 + self.rng.below(n.min(2));
                let from = size + self.rng.below(2);
                let list = self.shelf(item, from);
                match self.site(Law::Blocks { list, size, count: n }, scope) {
                    Some(site) => bx(ty, Kind::Bootstrap(site)),
                    None => {
                        let list = self.shelf(item, n);
                        bx(ty, Kind::Shelf(list, false))
                    }
                }
            }
            // A longer list, from a place where `n` items fit.
            5..=8 if n <= 2 => {
                let from = n + 1 + self.rng.below(2);
                if self.rng.chance(80) {
                    let list = self.shelf(item, from);
                    if let Some(site) = self.site(Law::Window(list, n), scope) {
                        return bx(ty, Kind::Bootstrap(site));
                    }
                }
                let list = self.list(item, from, d, scope);
                let start = self.position((from - n).min(2) + 1, scope);
                bx(ty, Kind::Window(list, start, n))
            }
            _ => {
                let list = self.shelf(item, n);
                bx(ty, Kind::Shelf(list, false))
            }
        }
    }

    /// A position below `n` that the checker can prove: written in place, or
    /// drawn from a law whose range fits.
    fn position(&mut self, n: usize, scope: &Scope) -> Expr {
        if n > 1
            && self.rng.chance(35)
            && let Some(site) = self.site(Law::UniformInt(0, (n as i64 - 1).min(2)), scope)
        {
            return bx(Ty::Int, Kind::Draw(site));
        }
        bx(Ty::Int, Kind::Pos(self.rng.below(n) as i64))
    }

    /// Any position at all, for `get`.
    fn loose_position(&mut self, n: usize, depth: usize, scope: &Scope) -> Expr {
        match self.rng.below(4) {
            0 => self.expr(&Ty::Int, depth, scope),
            1 => {
                let i = self.expr(&Ty::Int, depth, scope);
                bx(Ty::Int, Kind::Neg(i))
            }
            _ => bx(Ty::Int, Kind::Pos(self.rng.below(n + 2) as i64 - 1)),
        }
    }

    fn get(&mut self, item: &Ty, depth: usize, scope: &Scope) -> Expr {
        let n = 2 + self.rng.below(3);
        let list = self.list(item, n, depth, scope);
        let i = self.loose_position(n, depth, scope);
        bx(Ty::Opt(Box::new(item.clone())), Kind::Get(list, i))
    }

    fn at(&mut self, item: &Ty, depth: usize, scope: &Scope) -> Expr {
        let n = 1 + self.rng.below(4);
        let list = self.list(item, n, depth, scope);
        let i = self.position(n, scope);
        bx(item.clone(), Kind::At(list, i))
    }

    /// A row drawn by position, uniformly or by weight.
    fn pick(&mut self, item: &Ty, depth: usize, scope: &Scope) -> Option<Expr> {
        let n = 2 + self.rng.below(3);
        let weights = self.rng.chance(40).then(|| self.simplex(n));
        let site = self.site(Law::Position(n, weights), scope)?;
        // Through a function the length is unknown, and only the name proves it.
        let list = if self.rng.chance(20) {
            let list = self.shelf(item, n);
            bx(Ty::List(Box::new(item.clone()), n), Kind::Shelf(list, true))
        } else {
            self.list(item, n, depth, scope)
        };
        let name = self.fresh();
        let index = self.rng.chance(30).then(|| self.fresh());
        Some(bx(item.clone(), Kind::Pick { site, list, name, index }))
    }

    /// A value read out of a list.
    fn listed(&mut self, ty: &Ty, depth: usize, scope: &Scope) -> Expr {
        match self.rng.below(9) {
            0 | 1 => self.at(ty, depth, scope),
            2 => {
                let item = self.item_ty();
                let option = self.get(&item, depth, scope);
                let name = self.fresh();
                let mut with = scope.clone();
                with.vars.push((name.clone(), item, scope.public));
                let arms = vec![
                    (Pat::Some(Box::new(Pat::Var(name))), self.expr(ty, depth, &with)),
                    (Pat::None, self.expr(ty, depth, scope)),
                ];
                bx(ty.clone(), Kind::Match(option, arms))
            }
            3..=5 => self.pick(ty, depth, scope).unwrap_or_else(|| self.at(ty, depth, scope)),
            6 if matches!(ty, Ty::Int | Ty::Rat | Ty::Usd) => {
                let len = *ty == Ty::Int && self.rng.chance(30);
                let item = if len { self.item_ty() } else { ty.clone() };
                let n = 1 + self.rng.below(4);
                let list = self.list(&item, n, depth, scope);
                bx(ty.clone(), Kind::Total(len, list))
            }
            7 if matches!(ty, Ty::Bool | Ty::Usd) => {
                let row = match self.pick(&Ty::Rec, depth, scope) {
                    Some(row) if self.rng.chance(50) => row,
                    _ => self.at(&Ty::Rec, depth, scope),
                };
                bx(ty.clone(), Kind::Field(row, usize::from(*ty == Ty::Usd)))
            }
            _ => self.fold(ty, depth, scope),
        }
    }

    /// A record with some fields of another replaced.
    fn update(&mut self, depth: usize, scope: &Scope) -> Expr {
        let base = self.expr(&Ty::Rec, depth, scope);
        let mut order = if self.rng.chance(50) { vec![0, 1] } else { vec![1, 0] };
        order.truncate(1 + self.rng.below(2));
        let fields = order
            .into_iter()
            .map(|i| {
                let ty = if i == 0 { Ty::Bool } else { Ty::Usd };
                (i, self.expr(&ty, depth, scope))
            })
            .collect();
        bx(Ty::Rec, Kind::Update(base, fields))
    }

    /// The exact prelude functions.
    fn math(&mut self, ty: &Ty, depth: usize, scope: &Scope) -> Expr {
        let choice = self.rng.below(4);
        if choice == 0 {
            let a = self.expr(ty, depth, scope);
            return bx(ty.clone(), Kind::Un(Un::Abs, a));
        }
        if choice == 1 && *ty != Ty::Rat {
            let op = *self.rng.pick(&[Un::Floor, Un::Ceil, Un::Round]);
            // Rounding a plain number is how a `Rat` becomes an `Int`.
            let from = if *ty == Ty::Int { Ty::Rat } else { ty.clone() };
            let a = self.expr(&from, depth, scope);
            return bx(ty.clone(), Kind::Un(op, a));
        }
        if choice == 2 && *ty == Ty::Rat {
            let a = self.expr(ty, depth.min(1), scope);
            return bx(ty.clone(), Kind::Pow(a, 1 + self.rng.below(3) as u32));
        }
        let len = *ty == Ty::Int && self.rng.chance(50);
        let element = if len { self.data_ty() } else { ty.clone() };
        // A bare `None` or an empty list would leave the element type open.
        let element = if matches!(element, Ty::Opt(_)) { Ty::Bool } else { element };
        let items: Vec<Expr> =
            (0..1 + self.rng.below(3)).map(|_| self.expr(&element, depth, scope)).collect();
        let split = self.rng.below(items.len());
        bx(ty.clone(), Kind::List { len, items, split })
    }

    fn call(&mut self, ty: &Ty, depth: usize, scope: &Scope) -> Option<Expr> {
        let fits: Vec<usize> = (0..self.program.fns.len())
            .filter(|i| self.program.fns[*i].body.ty == *ty)
            .filter(|i| self.public_fns[*i] || !scope.public)
            .collect();
        if fits.is_empty() {
            return None;
        }
        let f = *self.rng.pick(&fits);
        let params: Vec<Ty> = self.program.fns[f].params.iter().map(|p| p.1.clone()).collect();
        let args = params.iter().map(|t| self.expr(t, depth, scope)).collect();
        Some(bx(ty.clone(), Kind::Call(f, args)))
    }

    fn expr(&mut self, ty: &Ty, depth: usize, scope: &Scope) -> Expr {
        if depth == 0 || self.budget == 0 || self.rng.chance(30) {
            return self.leaf(ty, scope);
        }
        self.budget -= 1;
        let d = depth - 1;
        let choice = self.rng.below(20);
        match choice {
            0 | 1 => {
                let c = self.expr(&Ty::Bool, d, scope);
                let a = self.expr(ty, d, scope);
                let b = self.expr(ty, d, scope);
                return bx(ty.clone(), Kind::If(c, a, b));
            }
            2 => return self.block(ty, d, scope),
            3 => return self.matched(ty, d, scope),
            4 => {
                if let Some(e) = self.call(ty, d, scope) {
                    return e;
                }
            }
            5 if matches!(ty, Ty::Bool | Ty::Int | Ty::Rat | Ty::Usd) => {
                return self.fold(ty, d, scope);
            }
            6 if matches!(ty, Ty::Int | Ty::Rat | Ty::Usd) => return self.math(ty, d, scope),
            7 | 8 if matches!(ty, Ty::Bool | Ty::Int | Ty::Rat | Ty::Usd) => {
                return self.listed(ty, d, scope);
            }
            _ => {}
        }
        match ty {
            Ty::Bool => match self.rng.below(7) {
                0 => {
                    let a = self.expr(ty, d, scope);
                    bx(Ty::Bool, Kind::Not(a))
                }
                1 | 2 => {
                    let a = self.expr(ty, d, scope);
                    let b = self.expr(ty, d, scope);
                    let kind = if self.rng.chance(50) { Kind::And(a, b) } else { Kind::Or(a, b) };
                    bx(Ty::Bool, kind)
                }
                3 => {
                    let t = self.rng.pick(&[Ty::Bool, Ty::Color]).clone();
                    let t = if self.program.policy.is_some() && self.rng.chance(40) {
                        Ty::Act
                    } else {
                        t
                    };
                    let op = *self.rng.pick(&[Bin::Eq, Bin::Ne]);
                    let a = self.expr(&t, d, scope);
                    let b = self.expr(&t, d, scope);
                    bx(Ty::Bool, Kind::Bin(op, a, b))
                }
                4 => {
                    let rec = self.expr(&Ty::Rec, d, scope);
                    bx(Ty::Bool, Kind::Field(rec, 0))
                }
                _ => {
                    let t = self.rng.pick(&[Ty::Int, Ty::Rat, Ty::Usd]).clone();
                    let ops = [Bin::Lt, Bin::Le, Bin::Gt, Bin::Ge, Bin::Eq, Bin::Ne];
                    let op = *self.rng.pick(&ops);
                    // Counts compare across their two units.
                    let (t, u) = if self.rng.chance(25) {
                        (self.count_ty(), self.count_ty())
                    } else {
                        (t.clone(), t)
                    };
                    let a = self.expr(&t, d, scope);
                    let b = self.expr(&u, d, scope);
                    bx(Ty::Bool, Kind::Bin(op, a, b))
                }
            },
            Ty::Rat | Ty::Usd => match self.rng.below(8) {
                0 => {
                    let a = self.expr(ty, d, scope);
                    bx(ty.clone(), Kind::Neg(a))
                }
                1 => {
                    let a = self.expr(ty, d, scope);
                    let b = self.expr(&Ty::Rat, d, scope);
                    bx(ty.clone(), Kind::Bin(Bin::Mul, a, b))
                }
                2 => {
                    let a = self.expr(ty, d, scope);
                    let b = self.number(&Ty::Rat);
                    bx(ty.clone(), Kind::Bin(Bin::Div, a, b))
                }
                3 if *ty == Ty::Usd => {
                    let count = self.count_ty();
                    let a = self.expr(&count, d, scope);
                    let b = self.expr(&Ty::Price, d, scope);
                    let (a, b) = if self.rng.chance(50) { (a, b) } else { (b, a) };
                    bx(Ty::Usd, Kind::Bin(Bin::Mul, a, b))
                }
                3 if self.rng.chance(50) => {
                    let (above, below) = (self.count_ty(), self.count_ty());
                    let a = self.expr(&above, d, scope);
                    let b = self.number(&below);
                    bx(Ty::Rat, Kind::Bin(Bin::Div, a, b))
                }
                3 | 4 if *ty == Ty::Usd => {
                    let rec = self.expr(&Ty::Rec, d, scope);
                    bx(Ty::Usd, Kind::Field(rec, 1))
                }
                n => {
                    let op = [Bin::Add, Bin::Sub, Bin::Max, Bin::Min][n % 4];
                    let a = self.expr(ty, d, scope);
                    let b = self.expr(ty, d, scope);
                    bx(ty.clone(), Kind::Bin(op, a, b))
                }
            },
            Ty::Int => {
                let op = *self.rng.pick(&[Bin::Add, Bin::Max, Bin::Min]);
                let a = self.expr(ty, d, scope);
                let b = self.expr(ty, d, scope);
                bx(Ty::Int, Kind::Bin(op, a, b))
            }
            Ty::Share | Ty::Case => {
                let other = self.count_ty();
                if self.rng.chance(30) {
                    let a = self.expr(&other, d, scope);
                    return bx(ty.clone(), Kind::Convert(a));
                }
                let op = *self.rng.pick(&[Bin::Add, Bin::Sub, Bin::Max, Bin::Min]);
                let a = self.expr(ty, d, scope);
                let b = self.expr(&other, d, scope);
                bx(ty.clone(), Kind::Bin(op, a, b))
            }
            Ty::Opt(inner) if self.rng.chance(30) => self.get(inner, d, scope),
            Ty::Opt(inner) if self.rng.chance(70) => {
                let inner = self.expr(inner, d, scope);
                bx(ty.clone(), Kind::Some(inner))
            }
            Ty::Tup(items) => {
                let items = items.iter().map(|t| self.expr(t, d, scope)).collect();
                bx(ty.clone(), Kind::Tup(items))
            }
            Ty::Rec if self.rng.chance(35) => self.update(d, scope),
            Ty::Rec if self.rng.chance(30) => self.at(ty, d, scope),
            Ty::Rec => {
                let flag = self.expr(&Ty::Bool, d, scope);
                let cash = self.expr(&Ty::Usd, d, scope);
                bx(Ty::Rec, Kind::Rec(Box::new(flag), Box::new(cash)))
            }
            _ => self.leaf(ty, scope),
        }
    }

    fn functions(&mut self) {
        for i in 0..self.rng.below(3) {
            let stochastic = self.rng.chance(35);
            let public = self.rng.chance(30);
            let params: Vec<(String, Ty)> = (0..self.rng.below(3))
                .map(|_| {
                    let choices = [Ty::Bool, Ty::Rat, Ty::Usd, Ty::Int, Ty::Case];
                    let ty = self.rng.pick(&choices).clone();
                    (self.fresh(), ty)
                })
                .collect();
            let ret = self.rng.pick(&[Ty::Bool, Ty::Rat, Ty::Usd, Ty::Int]).clone();
            let scope = Scope {
                vars: params.iter().map(|(n, t)| (n.clone(), t.clone(), public)).collect(),
                public,
                namespace: stochastic.then_some(i),
                ..Scope::default()
            };
            let body = self.expr(&ret, 3, &scope);
            self.public_fns.push(public);
            self.program.fns.push(Func { stochastic, params, body });
        }
    }

    fn policy(&mut self) {
        let view = self.rng.pick(&[Ty::Unit, Ty::Unit, Ty::Bool, Ty::Color]).clone();
        let actions = 2 + usize::from(self.rng.chance(35));
        self.program.policy = Some(Policy { view: view.clone(), actions, body: Ty::Act.least() });
        let mut scope = Scope::default();
        if view != Ty::Unit {
            scope.vars.push(("view".into(), view, true));
        }
        // Mostly a mixed baseline, which gives EDT support.
        let body = if self.rng.chance(75) {
            let p = self.constant(Ty::Rat, true, Rat::new(1, 2));
            let site = self.program.sites.len();
            let key = format!("\"habit{site}\"");
            let law = Law::Bernoulli(p);
            self.program.sites.push(Site { key, namespace: None, law, when: When::Latent });
            let c = bx(Ty::Bool, Kind::Draw(site));
            let a = self.expr(&Ty::Act, 2, &scope);
            let other = (0..actions).find(|i| a != bx(Ty::Act, Kind::Variant(ACTS[*i])));
            let b = bx(Ty::Act, Kind::Variant(ACTS[other.unwrap_or(0)]));
            bx(Ty::Act, Kind::If(c, a, b))
        } else {
            self.expr(&Ty::Act, 3, &scope)
        };
        self.program.policy.as_mut().expect("just set").body = body;
    }

    /// What the decision sees.
    fn view(&mut self, later: bool, scope: &Scope) -> Expr {
        let ty = self.program.policy.as_ref().expect("a policy").view.clone();
        if ty == Ty::Unit {
            return bx(Ty::Unit, Kind::Unit);
        }
        let public = Scope { public: true, later, shadow: false, scenario: false, ..scope.clone() };
        let upstream = Scope { shadow: false, scenario: false, ..scope.private() };
        match self.rng.below(4) {
            0 if ty == Ty::Bool => {
                let n = self.program.sensors.len();
                let (yes, no) = (self.prob(), self.prob());
                self.program.sensors.push(Sensor { yes, no });
                let hidden = self.expr(
                    &Ty::Bool,
                    2,
                    &Scope { scenario: false, past: true, ..scope.private() },
                );
                bx(Ty::Bool, Kind::Measure(n, hidden))
            }
            1 => {
                let inner = self.expr(&ty, 2, &upstream);
                bx(ty, Kind::Oracle(inner))
            }
            2 => self.expr(&ty, 2, &public),
            _ => self.draw(&ty, &public).unwrap_or_else(|| self.expr(&ty, 1, &public)),
        }
    }

    fn observation(&mut self, scope: &Scope) -> (Pat, Expr) {
        let quiet = Scope { shadow: false, scenario: false, ..scope.private() };
        let seen = match self.draw(&Ty::Bool, &quiet) {
            Some(draw) => {
                let other = self.expr(&Ty::Bool, 1, &quiet);
                bx(Ty::Bool, Kind::Or(draw, other))
            }
            None => self.expr(&Ty::Bool, 2, &quiet),
        };
        (Pat::Wild, bx(Ty::Unit, Kind::Observe(seen)))
    }

    /// A model with one decision, and the scope its payoff was written in.
    fn decision(&mut self, ret: &Ty) -> Expr {
        let later = self.rng.chance(20);
        let mut scope = Scope { later, ..Scope::default() };
        let mut lets = Vec::new();
        if self.rng.chance(35) {
            let ty = self.data_ty();
            let ty = if ty == Ty::Act { Ty::Bool } else { ty };
            let value = self.expr(&ty, 2, &scope);
            let name = self.fresh();
            scope.vars.push((name.clone(), ty, false));
            lets.push((Pat::Var(name), value));
        }
        if self.rng.chance(15) {
            lets.push(self.observation(&scope));
        }
        let view = self.view(later, &scope);
        let mut act = bx(Ty::Act, Kind::Decide { later, view });
        if self.rng.chance(20) {
            let public = Scope { public: true, later, ..scope.clone() };
            let guard =
                self.draw(&Ty::Bool, &public).unwrap_or_else(|| self.expr(&Ty::Bool, 1, &public));
            let idle = self.leaf(&Ty::Act, &Scope::default());
            act = bx(Ty::Act, Kind::If(guard, act, idle));
        }
        lets.push((Pat::Var("a".into()), act));
        scope.vars.push(("a".into(), Ty::Act, false));
        scope.shadow = true;
        scope.scenario = true;
        let choice = bx(Ty::Act, Kind::Var("a".into()));
        let n = self.actions();
        let first = bx(Ty::Act, Kind::Variant(self.rng.pick(&ACTS[..n])));
        let test = bx(Ty::Bool, Kind::Bin(Bin::Eq, choice, first));
        let yes = self.expr(ret, 3, &scope);
        let no = self.expr(ret, 3, &scope);
        let mut tail = bx(ret.clone(), Kind::If(test, yes, no));
        for axis in 0..2 {
            if self.program.axes[axis] > 0 {
                let test = self.scenario_test(axis);
                let bonus = self.expr(ret, 2, &scope);
                let zero = bx(ret.clone(), Kind::Small(0));
                let term = bx(ret.clone(), Kind::If(test, bonus, zero));
                tail = bx(ret.clone(), Kind::Bin(Bin::Add, tail, term));
            }
        }
        bx(ret.clone(), Kind::Let(lets, tail))
    }

    fn model(&mut self, body: Expr) -> usize {
        self.program.models.push(Model { body });
        self.program.models.len() - 1
    }

    fn plain(&mut self, ty: &Ty, shadow: bool, scenario: bool, observe: bool) -> usize {
        let scope = Scope { shadow, scenario, ..Scope::default() };
        let mut body = self.expr(ty, 3, &scope);
        if observe && self.rng.chance(25) {
            let seen = self.observation(&scope);
            body = bx(ty.clone(), Kind::Let(vec![seen], body));
        }
        self.model(body)
    }

    fn rule(&mut self) -> (Rule, Option<(usize, usize)>) {
        if self.program.has_axes() {
            let open: Vec<usize> = (0..2).filter(|a| self.program.axes[*a] > 0).collect();
            if open.len() == 1 && self.rng.chance(20) {
                let w = self.simplex(self.program.axes[open[0]]);
                return (Rule::Eu, Some((open[0], w)));
            }
            let mut rules = vec![Rule::Maximin, Rule::Regret, Rule::Admissible];
            if !self.program.credal.is_empty() {
                rules.extend([Rule::Credal, Rule::Credal]);
            }
            return (self.rng.pick(&rules).clone(), None);
        }
        if self.rng.chance(30) {
            let (n, d) = *self.rng.pick(&[(1, 4), (1, 3), (1, 2), (7, 10), (1, 1), (1, 16)]);
            let k = self.constant(Ty::Rat, true, Rat::new(n, d));
            (Rule::CVaR(k), None)
        } else {
            (Rule::Eu, None)
        }
    }

    fn study(&mut self, model: usize) -> Study {
        let theory = *self.rng.pick(&[Theory::Cdt, Theory::Edt, Theory::Fdt]);
        let (rule, prior) = self.rule();
        Study { theory, rule, model, prior }
    }

    fn queries(&mut self) {
        let ret = self.rng.pick(&[Ty::Rat, Ty::Usd]).clone();
        if self.program.policy.is_some() {
            if self.rng.chance(25) {
                for axis in 0..2 {
                    if self.rng.chance(if axis == 0 { 80 } else { 40 }) {
                        self.program.axes[axis] = 2 + usize::from(self.rng.chance(25));
                    }
                }
                if self.program.has_axes() && self.rng.chance(50) {
                    let cells = self.program.cells().len();
                    let cell = self.rng.below(cells);
                    let bound = Rat::new(1, *self.rng.pick(&[2, 3, 4, 8]));
                    self.program.credal.push((cell, bound));
                }
            }
            let body = self.decision(&ret);
            let main = self.model(body);
            for _ in 0..2 + self.rng.below(2) {
                let mut study = self.study(main);
                // Admissibility has a set and no value.
                if matches!(study.rule, Rule::Admissible | Rule::Credal) {
                    study.rule = if self.rng.chance(50) { Rule::Maximin } else { Rule::Regret };
                }
                self.program.queries.push(Query::Value(study));
            }
            let policy = self.program.policy.as_ref().expect("a policy");
            if policy.view == Ty::Unit {
                for _ in 0..2 {
                    let study = self.study(main);
                    self.program.queries.push(Query::Best(study));
                }
            } else if !self.program.has_axes() && self.rng.chance(60) {
                // The same payoff with nothing to see.
                let blind_view = policy.view.least();
                let mut blind = self.program.models[main].body.clone();
                set_view(&mut blind, &blind_view);
                let blind = self.model(blind);
                let theory = *self.rng.pick(&[Theory::Cdt, Theory::Cdt, Theory::Fdt]);
                let study = |model| Study { theory, rule: Rule::Eu, model, prior: None };
                self.program.queries.push(Query::Waiting(study(blind), study(main)));
            }
            // A view-free axis-free model that only reads the procedure.
            if self.rng.chance(40) {
                let m = self.plain(&ret, true, false, false);
                self.program.queries.push(Query::Natural(m));
            }
        }
        for _ in 0..1 + self.rng.below(2) {
            let query = match self.rng.below(5) {
                0 => Query::Expected(self.plain(&ret, false, false, true)),
                1 => Query::Probability(self.plain(&Ty::Bool, false, false, true)),
                2 => Query::Holds(self.plain(&Ty::Bool, false, true, true)),
                3 => Query::Possible(self.plain(&Ty::Bool, false, true, false)),
                _ => {
                    let guard = self.plain(&Ty::Bool, false, false, false);
                    let property = self.plain(&Ty::Bool, false, false, false);
                    Query::When(guard, property)
                }
            };
            self.program.queries.push(query);
        }
    }
}

fn set_view(e: &mut Expr, view: &Expr) {
    if let Kind::Decide { view: seen, .. } = &mut *e.kind {
        *seen = view.clone();
    }
    for child in e.children_mut() {
        set_view(child, view);
    }
}

/// The program of a seed.
pub fn program(seed: u64) -> Program {
    let mut g = Gen {
        rng: Rng::new(seed),
        program: Program::default(),
        budget: BUDGET,
        names: 0,
        public_fns: Vec::new(),
    };
    if g.rng.chance(75) {
        g.policy();
    }
    g.functions();
    g.queries();
    g.program
}
