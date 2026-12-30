//! Signatures of every declaration, and resolution of written types.

use crate::constant::{Bound, Const, Interval};
use crate::credal::CredalSet;
use crate::rational::Rational;
use crate::ty::{Dim, Dom, Money, Ty, Unit};
use omen_diag::{Code, Diagnostic, Phase, SourceFile, SourceMap, Span};
use omen_hir::Builtin;
use omen_hir::hir::{
    self, Definition, ModuleId, Prim, Program, SiteId, SymbolId, TypeHead, UnitOp, UnitPart,
    UnitPartKind, Usage,
};
use std::collections::BTreeMap;

/// Exact factors that bring the operands of an operator to one scale, by the
/// operator's site. Operators whose operands already agree have none.
pub(crate) type Scales = BTreeMap<SiteId, [Rational; 2]>;

/// What inference knows about one expression.
#[derive(Clone, Debug)]
pub(crate) struct Info {
    pub ty: Ty,
    /// Closed compile-time value, ignoring provenance.
    pub konst: Option<Const>,
    pub iv: Interval,
    /// Constructor of a law that conjugate updating can recognize.
    pub family: Option<Builtin>,
    pub integral: bool,
    /// Number of items of a list.
    pub len: Interval,
    /// The name a list goes by. Equal names hold equal lists.
    pub list: Option<ListId>,
    /// The list this integer, or every value of this law, is a position of.
    pub within: Option<ListId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListId {
    Place(hir::LocalId, Vec<String>),
    Symbol(SymbolId),
}

#[derive(Clone, Debug)]
pub(crate) enum Sig {
    /// Not checked yet, or its declaration has errors.
    Unknown,
    Data(Ty),
    Const {
        info: Box<Info>,
        /// Names a hidden draw from this law, as in `guess(uniform(..), "..")`.
        uncertain: bool,
    },
    /// Scales of the `where` clause, which is evaluated without its table.
    Alias(Scales),
    /// What one of this unit is: itself, or the product it abbreviates.
    Unit(Dim),
    Struct {
        usage: Usage,
        fields: Vec<(String, Ty)>,
    },
    Enum {
        usage: Usage,
    },
    Variant {
        parent: SymbolId,
        args: Vec<Ty>,
    },
    Fn {
        params: Vec<Ty>,
        ret: Ty,
    },
    Credal(CredalSet),
    /// Policies and sensors.
    Cell {
        param: Ty,
        ret: Ty,
    },
}

pub(crate) struct Env<'a> {
    pub hir: &'a Program,
    pub sources: &'a SourceMap,
    pub sigs: Vec<Sig>,
    /// Declared units with a factor, as multiples of units that stand alone.
    pub scaled: BTreeMap<SymbolId, (Rational, Dim)>,
}

/// A product of two dimensions, with the factors its operands need first.
pub(crate) struct Product {
    pub dim: Dim,
    pub factors: [Rational; 2],
}

enum Arg {
    Ty(Ty),
    Nat(String),
    Dim(Dim),
}

pub(crate) fn wider(a: Usage, b: Usage) -> Usage {
    match (a, b) {
        (Usage::Linear, _) | (_, Usage::Linear) => Usage::Linear,
        (Usage::Affine, _) | (_, Usage::Affine) => Usage::Affine,
        _ => Usage::Unrestricted,
    }
}

impl<'a> Env<'a> {
    pub fn source(&self, module: ModuleId) -> &'a SourceFile {
        self.sources.get(&self.hir.module(module).path).expect("every module has a source")
    }

    pub fn error(
        &self,
        module: ModuleId,
        code: Code,
        span: Span,
        message: impl Into<String>,
        label: impl Into<String>,
    ) -> Diagnostic {
        Diagnostic::in_phase(code, Phase::Types, message).at(self.source(module), span, label)
    }

    pub fn sig(&self, id: SymbolId) -> &Sig {
        &self.sigs[id.0 as usize]
    }

    pub fn show(&self, ty: &Ty) -> String {
        ty.show(self.hir)
    }

    pub fn payload(&self, variant: SymbolId) -> Vec<Ty> {
        match self.sig(variant) {
            Sig::Variant { args, .. } => args.clone(),
            _ => Vec::new(),
        }
    }

    pub fn usage(&self, ty: &Ty) -> Usage {
        let found = std::cell::Cell::new(Usage::Unrestricted);
        ty.has(&|t| {
            if let Ty::Nominal(id) = t
                && let Sig::Struct { usage, .. } | Sig::Enum { usage } = self.sig(*id)
            {
                found.set(wider(found.get(), *usage));
            }
            false
        });
        found.get()
    }

    /// Number of values of a finite type, saturating.
    pub fn cardinality(&self, ty: &Ty) -> Option<u64> {
        let product = |items: &mut dyn Iterator<Item = &Ty>| {
            let mut total = 1u64;
            for item in items {
                total = total.saturating_mul(self.cardinality(item)?);
            }
            Some(total)
        };
        Some(match ty {
            Ty::Unit => 1,
            Ty::Bool => 2,
            Ty::Weekday => 7,
            Ty::Option(item) => self.cardinality(item)?.saturating_add(1),
            Ty::Tuple(items) => product(&mut items.iter())?,
            Ty::Nominal(id) => match (&self.hir.symbol(*id).def, self.sig(*id)) {
                (Definition::Enum { variants }, _) => {
                    let mut total = 0u64;
                    for variant in variants {
                        total = total.saturating_add(product(&mut self.payload(*variant).iter())?);
                    }
                    total
                }
                (_, Sig::Struct { fields, .. }) => product(&mut fields.iter().map(|(_, t)| t))?,
                _ => return None,
            },
            _ => return None,
        })
    }

    /// An enum whose members carry nothing, as scenarios and draw keys need.
    pub fn is_plain_enum(&self, id: SymbolId) -> bool {
        match &self.hir.symbol(id).def {
            Definition::Enum { variants } => variants.iter().all(|v| self.payload(*v).is_empty()),
            _ => false,
        }
    }

    // ---- units --------------------------------------------------------

    /// One `unit` as an exact multiple of units that stand alone.
    pub fn base(&self, unit: Unit) -> (Rational, Dim) {
        let seconds = |n| (Rational::int(n), Dim::of(Unit::Seconds));
        match unit {
            Unit::Minutes => seconds(60),
            Unit::Hours => seconds(3_600),
            Unit::Days => seconds(86_400),
            Unit::Weeks => seconds(604_800),
            Unit::Declared(id) => match self.scaled.get(&id) {
                Some(known) => known.clone(),
                None => (Rational::ONE, Dim::of(unit)),
            },
            _ => (Rational::ONE, Dim::of(unit)),
        }
    }

    /// A dimension in units that stand alone. `None` when the factor overflows.
    pub fn bases(&self, dim: &Dim) -> Option<(Rational, Dim)> {
        let one = (Rational::ONE, Dim::default());
        dim.exponents().try_fold(one, |(factor, all), (unit, power)| {
            let (own, base) = self.base(unit);
            Some((factor.mul(own.powi(power.into())?)?, all.times(&base, power)))
        })
    }

    /// How many of `to` one of `from` is, when both measure the same thing.
    pub fn ratio(&self, from: &Dim, to: &Dim) -> Option<Rational> {
        let ((a, one), (b, other)) = (self.bases(from)?, self.bases(to)?);
        if one == other { a.div(b) } else { None }
    }

    /// `a * b^power`. A dimension never holds two scales of one base, so `b`
    /// takes the scales of `a`. A unit defined over a compound, as in
    /// `1000 * Wh / Hours`, comes apart when the other side shares a part.
    pub fn product(&self, a: &Dim, b: &Dim, power: i32) -> Option<Product> {
        let shares = |unit: Unit, other: &Dim| {
            let (_, base) = self.base(unit);
            other.power(unit) == 0
                && other.exponents().any(|(o, _)| {
                    let (_, theirs) = self.base(o);
                    base.exponents().any(|(u, _)| theirs.power(u) != 0)
                })
        };
        let single = |unit: Unit| {
            let base = self.base(unit).1;
            let mut parts = base.exponents();
            matches!((parts.next(), parts.next()), (Some((_, 1)), None))
        };
        let open = |dim: &Dim, other: &Dim| {
            let start = (Rational::ONE, Dim::default());
            dim.exponents().try_fold(start, |(factor, all), (unit, power)| {
                if single(unit) || !shares(unit, other) {
                    return Some((factor, all.times(&Dim::of(unit), power)));
                }
                let (own, base) = self.base(unit);
                Some((factor.mul(own.powi(power.into())?)?, all.times(&base, power)))
            })
        };
        let ((left, a), (mut right, b)) = (open(a, b)?, open(b, a)?);
        let mut dim = a.clone();
        for (unit, exponent) in b.exponents() {
            let (own, base) = self.base(unit);
            let same = a
                .exponents()
                .map(|(u, _)| u)
                .find(|u| *u != unit && single(unit) && self.base(*u).1 == base);
            let target = match same {
                Some(target) => {
                    let each = own.div(self.base(target).0)?;
                    right = right.mul(each.powi(exponent.into())?)?;
                    target
                }
                None => unit,
            };
            dim = dim.times(&Dim::of(target), exponent.checked_mul(power)?);
        }
        Some(Product { dim, factors: [left, right] })
    }

    /// Resolves a declaration, in the order that its parts are known.
    pub fn unit(
        &mut self,
        id: SymbolId,
        value: &Option<Vec<UnitPart>>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Sig {
        let own = Dim::of(Unit::Declared(id));
        let Some(parts) = value else { return Sig::Unit(own) };
        let symbol = self.hir.symbol(id);
        let Some((factor, dim)) = self.unit_value(symbol.module, parts, true, diagnostics) else {
            return Sig::Unknown;
        };
        let span = parts[0].span.to(parts[parts.len() - 1].span);
        let mut refuse = |message: &str, label: &str, help: &str| {
            let d = self.error(symbol.module, Code::EUnit, span, message, label).help(help);
            diagnostics.push(d);
            Sig::Unknown
        };
        if dim.is_none() {
            return refuse(
                "A unit is defined from other units. This is a plain number.",
                "no unit left",
                "Name what it counts: `unit Dozen = 12 * Egg;`. A plain ratio is a `let`.",
            );
        }
        if factor == Rational::ONE {
            return Sig::Unit(dim);
        }
        let Some((scale, base)) =
            self.bases(&dim).and_then(|(own, base)| Some((factor.mul(own)?, base)))
        else {
            return refuse(
                "The factor of this unit is out of range.",
                "too large",
                "Define it from a unit nearer its own size.",
            );
        };
        self.scaled.insert(id, (scale, base));
        Sig::Unit(own)
    }

    /// The factor and dimension of a unit written as a product. A `factor` is
    /// allowed only in a declaration.
    pub fn unit_value(
        &self,
        module: ModuleId,
        parts: &[UnitPart],
        factor: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<(Rational, Dim)> {
        let mut found = (Rational::ONE, Dim::default());
        for (index, part) in parts.iter().enumerate() {
            let power = if part.op == UnitOp::Mul { 1 } else { -1 };
            let refuse = |message: &str, label: &str, help: &str| {
                self.error(module, Code::EUnit, part.span, message, label).help(help)
            };
            match &part.kind {
                UnitPartKind::Number(text) => {
                    let value = Rational::parse(text);
                    let leading = index == 0 && value == Some(Rational::ONE);
                    if !factor && !leading {
                        diagnostics.push(refuse(
                            "`convert` takes a unit, without a number.",
                            "delete this",
                            "Write `convert(x, kWh)` or `convert(x, USD / kWh)`, or declare a `unit` with that factor.",
                        ));
                        return None;
                    }
                    if value.is_some_and(|v| v <= Rational::ZERO) {
                        diagnostics.push(refuse(
                            "The factor of a unit is more than zero.",
                            "not positive",
                            "A unit is a size to measure with. Put a sign on the quantity.",
                        ));
                        return None;
                    }
                    let next =
                        value.and_then(|v| v.powi(power.into())).and_then(|v| found.0.mul(v));
                    let Some(next) = next else {
                        diagnostics.push(refuse(
                            "The factor of this unit is out of range.",
                            "too large",
                            "Define it from a unit nearer its own size.",
                        ));
                        return None;
                    };
                    found.0 = next;
                }
                UnitPartKind::Unit(TypeHead::Error) => return None,
                UnitPartKind::Unit(head) => {
                    let ty = hir::Type {
                        head: *head,
                        args: Vec::new(),
                        units: Vec::new(),
                        epoch: None,
                        standing: None,
                        span: part.span,
                    };
                    let dim = match self.resolve(module, &ty, true, diagnostics) {
                        Ty::Num(_, dim) if !dim.is_none() => dim,
                        Ty::Error => return None,
                        other => {
                            let shown = self.show(&other);
                            let message = format!("`{shown}` is not a unit.");
                            let d =
                                self.error(module, Code::EUnit, part.span, message, "not a unit");
                            diagnostics.push(d);
                            return None;
                        }
                    };
                    match self.product(&found.1, &dim, power) {
                        Some(Product { dim, factors: [Rational::ONE, Rational::ONE] }) => {
                            found.1 = dim;
                        }
                        _ => {
                            diagnostics.push(self.two_scales(module, part.span));
                            return None;
                        }
                    }
                }
                UnitPartKind::Other => {
                    let d = if factor {
                        refuse(
                            "A unit is an exact number times other units. This is a value.",
                            "not a number or a unit",
                            "A rate that someone measured or guessed can change, so it is a value too: `let rate = fact(1.08.USD, \"...\") / 1.EUR;`.",
                        )
                    } else {
                        refuse(
                            "`convert` takes a unit here.",
                            "not a unit",
                            "Write `convert(x, kWh)` or `convert(x, USD / kWh)`.",
                        )
                    };
                    diagnostics.push(d);
                    return None;
                }
            }
        }
        Some(found)
    }

    fn two_scales(&self, module: ModuleId, span: Span) -> Diagnostic {
        let message = "This names two units of one dimension, such as `Days` and `Weeks`.";
        self.error(module, Code::EUnit, span, message, "mixed scales")
            .help("Use one of them throughout. A value takes the other with `convert(x, U)`.")
    }

    // ---- refinements --------------------------------------------------

    /// Bounds every value of a type satisfies.
    pub fn interval(&self, ty: &Ty) -> Interval {
        match ty {
            Ty::Prob(_) => Interval::unit(),
            Ty::Refined(id, base) => {
                let mut bounds = self.interval(base);
                if let Definition::Alias { predicate: Some(p), .. } = &self.hir.symbol(*id).def {
                    implied(&p.value, p.this, self.scales(*id), &mut bounds);
                }
                bounds
            }
            _ => Interval::default(),
        }
    }

    pub fn info(&self, ty: Ty) -> Info {
        Info {
            iv: self.interval(&ty),
            integral: ty.base() == Ty::Int,
            konst: None,
            family: None,
            len: Interval::default(),
            list: None,
            within: None,
            ty,
        }
    }

    fn scales(&self, id: SymbolId) -> &Scales {
        static NONE: Scales = BTreeMap::new();
        match self.sig(id) {
            Sig::Alias(scales) => scales,
            _ => &NONE,
        }
    }

    /// Whether a value of a refinement's base satisfies its predicate.
    pub fn satisfies(&self, id: SymbolId, info: &Info) -> Option<bool> {
        match &self.hir.symbol(id).def {
            Definition::Alias { predicate: Some(p), .. } => {
                holds(&p.value, p.this, info, self.scales(id))
            }
            _ => Some(true),
        }
    }

    // ---- written types ------------------------------------------------

    /// The unit that a tax basis can be about.
    fn money(&self, ty: &Ty) -> Option<Money> {
        let Ty::Num(Dom::Any, dim) = ty else { return None };
        let mut units = dim.exponents();
        match (units.next()?, units.next()) {
            ((Unit::Usd, 1), None) => Some(Money::Usd),
            ((Unit::Declared(id), 1), None) if !self.scaled.contains_key(&id) => {
                Some(Money::Declared(id))
            }
            _ => None,
        }
    }

    /// Resolves a type. Epochs and provenance sets are left to grading, which
    /// accepts them only on the outside of parameters, results and `let`s.
    pub fn resolve(
        &self,
        module: ModuleId,
        ty: &hir::Type,
        graded: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Ty {
        let mut resolver = Resolver { env: self, module, diagnostics };
        if !graded {
            resolver.no_grade(ty);
        }
        resolver.ty(ty, &[])
    }
}

struct Resolver<'r, 'a> {
    env: &'r Env<'a>,
    module: ModuleId,
    diagnostics: &'r mut Vec<Diagnostic>,
}

impl Resolver<'_, '_> {
    fn error(&mut self, code: Code, span: Span, message: impl Into<String>, label: &str) -> Ty {
        self.diagnostics.push(self.env.error(self.module, code, span, message, label));
        Ty::Error
    }

    fn no_grade(&mut self, ty: &hir::Type) {
        if ty.epoch.is_some() || ty.standing.is_some() {
            let d = self
                .env
                .error(
                    self.module,
                    Code::EType,
                    ty.span,
                    "Epochs and provenance sets go on a whole parameter, result or `let`.",
                    "not allowed here",
                )
                .help("Move `@ ...` and `/ {...}` to the outside of the function's type.");
            self.diagnostics.push(d);
        }
    }

    fn ty(&mut self, ty: &hir::Type, params: &[Arg]) -> Ty {
        for arg in &ty.args {
            if let hir::TypeArg::Type(inner) = arg {
                self.no_grade(inner);
            }
        }
        let args: Vec<Arg> = ty
            .args
            .iter()
            .map(|arg| match arg {
                hir::TypeArg::Type(inner) => Arg::Ty(self.ty(inner, params)),
                hir::TypeArg::Nat(text) => Arg::Nat(text.clone()),
                hir::TypeArg::Reciprocal(units) => {
                    let mut dim = Dim::default();
                    for (op, head) in units {
                        self.factor(&mut dim, *op, *head, params, ty.span);
                    }
                    Arg::Dim(dim)
                }
            })
            .collect();
        let head = self.head(ty, args, params);
        if ty.units.is_empty() || head.is_error() {
            return head;
        }
        let Ty::Num(dom, mut dim) = head else {
            let shown = self.env.show(&head);
            return self.error(
                Code::EUnit,
                ty.span,
                format!("`{shown}` cannot carry a unit."),
                "units multiply numbers",
            );
        };
        for (op, head) in &ty.units {
            self.factor(&mut dim, *op, *head, params, ty.span);
        }
        Ty::Num(dom, dim)
    }

    fn factor(&mut self, dim: &mut Dim, op: UnitOp, head: TypeHead, params: &[Arg], span: Span) {
        let power = if op == UnitOp::Mul { 1 } else { -1 };
        let factor = match head {
            TypeHead::Param(i) => match params.get(i as usize) {
                Some(Arg::Ty(Ty::Num(_, dim)) | Arg::Dim(dim)) => Some(dim.clone()),
                _ => None,
            },
            TypeHead::Error => return,
            head => {
                let bare = hir::Type {
                    head,
                    args: Vec::new(),
                    units: Vec::new(),
                    epoch: None,
                    standing: None,
                    span,
                };
                match self.ty(&bare, params) {
                    Ty::Num(_, dim) => Some(dim),
                    Ty::Error => return,
                    _ => None,
                }
            }
        };
        match factor {
            Some(factor) => match self.env.product(dim, &factor, power) {
                Some(Product { dim: next, factors: [Rational::ONE, Rational::ONE] }) => *dim = next,
                _ => {
                    let d = self.env.two_scales(self.module, span);
                    self.diagnostics.push(d);
                }
            },
            None => {
                self.error(
                    Code::EUnit,
                    span,
                    "This type multiplies by something that is not a unit.",
                    "not a unit",
                );
            }
        }
    }

    fn head(&mut self, ty: &hir::Type, args: Vec<Arg>, params: &[Arg]) -> Ty {
        let span = ty.span;
        match ty.head {
            TypeHead::Error => Ty::Error,
            TypeHead::Param(i) => match params.get(i as usize) {
                Some(Arg::Ty(ty)) => ty.clone(),
                Some(Arg::Dim(dim)) => Ty::Num(Dom::Any, dim.clone()),
                // Checking the alias itself, before any use.
                _ => Ty::Hole,
            },
            TypeHead::Symbol(id) => {
                let symbol = self.env.hir.symbol(id);
                match &symbol.def {
                    Definition::Alias { params: names, ty, predicate } => {
                        if names.len() != args.len() {
                            let message = format!(
                                "`{}` takes {} type arguments, found {}.",
                                symbol.name,
                                names.len(),
                                args.len()
                            );
                            return self.error(
                                Code::EType,
                                span,
                                message,
                                "wrong number of arguments",
                            );
                        }
                        let base = Resolver {
                            env: self.env,
                            module: symbol.module,
                            diagnostics: &mut Vec::new(),
                        }
                        .ty(ty, &args);
                        match predicate {
                            Some(_) if !base.is_error() => Ty::Refined(id, Box::new(base)),
                            _ => base,
                        }
                    }
                    Definition::Unit { .. } if args.is_empty() => match self.env.sig(id) {
                        Sig::Unit(dim) => Ty::Num(Dom::Any, dim.clone()),
                        _ => Ty::Error,
                    },
                    _ if !args.is_empty() => self.error(
                        Code::EType,
                        span,
                        format!("`{}` takes no type arguments.", symbol.name),
                        "delete the arguments",
                    ),
                    _ => Ty::Nominal(id),
                }
            }
            TypeHead::Builtin(builtin) => self.builtin(builtin, args, span),
        }
    }

    fn builtin(&mut self, builtin: Builtin, mut args: Vec<Arg>, span: Span) -> Ty {
        let name = builtin.name();
        let nat = |text: &str| text.parse::<u32>().ok();
        let boxed = |arg: Arg| match arg {
            Arg::Ty(ty) => Some(Box::new(ty)),
            _ => None,
        };
        let form = match name {
            "Simplex" => "Simplex<3>",
            "List" | "Option" | "Dist" | "Series" | "Record" => "one type, as in `List<Bool>`",
            "Map" | "By" => "two types, as in `By<Date, Date>`",
            "Vec" => "Vec<Real, 3>",
            "PreTax" | "AfterTax" => "a money unit, as in `PreTax<USD>`",
            "RealUSD" => "a year, as in `RealUSD<2026>`",
            "Rate" => "a unit, as in `Rate<1/Year>`",
            _ => "no arguments",
        };
        let result = match (name, args.len()) {
            ("Unit", 0) => Some(Ty::Unit),
            ("Bool", 0) => Some(Ty::Bool),
            ("Int", 0) => Some(Ty::Int),
            ("Rat", 0) => Some(Ty::plain(Dom::Rat)),
            ("Real", 0) => Some(Ty::plain(Dom::Real)),
            ("String", 0) => Some(Ty::Str),
            ("Date", 0) => Some(Ty::Date),
            ("Prob", 0) => Some(Ty::Prob(Dom::Any)),
            (_, 0) => Unit::of(builtin).map(Ty::quantity),
            ("Simplex", 1) => match &args[0] {
                Arg::Nat(n) => nat(n).filter(|n| *n > 0).map(Ty::Simplex),
                _ => None,
            },
            ("RealUSD", 1) => match &args[0] {
                Arg::Nat(year) => nat(year).map(|y| Ty::quantity(Unit::RealUsd(y))),
                _ => None,
            },
            ("PreTax" | "AfterTax", 1) => match &args[0] {
                Arg::Ty(Ty::Error) => Some(Ty::Error),
                Arg::Ty(ty) if self.env.money(ty).is_some() => self.env.money(ty).map(|money| {
                    Ty::quantity(if name == "PreTax" {
                        Unit::PreTax(money)
                    } else {
                        Unit::AfterTax(money)
                    })
                }),
                _ => {
                    return self.error(
                        Code::EUnit,
                        span,
                        format!("`{name}` is about `USD` or a declared unit without a factor."),
                        "unsupported base",
                    );
                }
            },
            ("Rate", 1) => match args.remove(0) {
                Arg::Dim(dim) | Arg::Ty(Ty::Num(_, dim)) => Some(Ty::Num(Dom::Any, dim)),
                Arg::Ty(Ty::Error) => Some(Ty::Error),
                _ => None,
            },
            ("List", 1) => boxed(args.remove(0)).map(Ty::List),
            ("Option", 1) => boxed(args.remove(0)).map(Ty::Option),
            ("Dist", 1) => boxed(args.remove(0)).map(Ty::Dist),
            ("Series", 1) => boxed(args.remove(0)).map(Ty::Series),
            ("Record", 1) => boxed(args.remove(0)).map(Ty::Record),
            ("Vec", 2) => match (args.remove(0), &args[0]) {
                (Arg::Ty(ty), Arg::Nat(n)) => nat(n).map(|n| Ty::Vec(Box::new(ty), n)),
                _ => None,
            },
            ("Map" | "By", 2) => {
                let (a, b) = (boxed(args.remove(0)), boxed(args.remove(0)));
                a.zip(b).map(|(a, b)| if name == "By" { Ty::By(a, b) } else { Ty::Map(a, b) })
            }
            _ => None,
        };
        result.unwrap_or_else(|| {
            self.error(Code::EType, span, format!("`{name}` takes {form}."), "malformed type")
        })
    }
}

/// Operand `i` of an operator, on the scale the operator works in.
fn scaled(value: Interval, scales: &Scales, operator: &hir::Expr, i: usize) -> Interval {
    match scales.get(&operator.site) {
        Some(factors) => value.mul(Interval::exactly(factors[i])),
        None => value,
    }
}

/// The other side of a comparison, on the scale of the left operand, or of the
/// right one when `flipped`.
pub(crate) fn against(
    other: Interval,
    scales: &Scales,
    operator: &hir::Expr,
    flipped: bool,
) -> Interval {
    let Some([left, right]) = scales.get(&operator.site) else { return other };
    let (mine, theirs) = if flipped { (right, left) } else { (left, right) };
    theirs.div(*mine).map_or(Interval::default(), |by| other.mul(Interval::exactly(by)))
}

/// Evaluates a pure numeric predicate operand.
fn operand(expr: &hir::Expr, this: hir::LocalId, info: &Info, scales: &Scales) -> Interval {
    match &expr.kind {
        hir::ExprKind::Local(id) if *id == this => {
            info.konst.as_ref().and_then(Const::number).map_or(info.iv, Interval::exactly)
        }
        hir::ExprKind::Number { text, .. } => {
            Rational::parse(text).map_or(Interval::default(), Interval::exactly)
        }
        hir::ExprKind::Prim { op, args } => {
            let at = |i: usize| scaled(operand(&args[i], this, info, scales), scales, expr, i);
            match op {
                Prim::Neg => at(0).neg(),
                Prim::Add => at(0).add(at(1)),
                Prim::Sub => at(0).add(at(1).neg()),
                Prim::Mul => at(0).mul(at(1)),
                Prim::Div => at(0).div(at(1)),
                _ => Interval::default(),
            }
        }
        _ => Interval::default(),
    }
}

/// Three-valued truth of a refinement predicate.
fn holds(expr: &hir::Expr, this: hir::LocalId, info: &Info, scales: &Scales) -> Option<bool> {
    match &expr.kind {
        hir::ExprKind::Bool(value) => Some(*value),
        hir::ExprKind::Case { scrutinee, arms, .. } => {
            let on = |truth: bool| {
                let arm = arms.iter().find(|a| match a.pattern.kind {
                    hir::PatternKind::Bool(value) => value == truth,
                    _ => false,
                })?;
                holds(&arm.body, this, info, scales)
            };
            match holds(scrutinee, this, info, scales) {
                Some(truth) => on(truth),
                None => on(true).filter(|a| Some(*a) == on(false)),
            }
        }
        hir::ExprKind::Prim { op, args } => {
            let at = |i: usize| scaled(operand(&args[i], this, info, scales), scales, expr, i);
            match op {
                Prim::Not => holds(&args[0], this, info, scales).map(|b| !b),
                Prim::Lt => at(0).below(at(1), false),
                Prim::Le => at(0).below(at(1), true),
                Prim::Gt => at(1).below(at(0), false),
                Prim::Ge => at(1).below(at(0), true),
                Prim::Eq | Prim::Ne => {
                    let (a, b) = (at(0), at(1));
                    let apart = a.below(b, false) == Some(true) || b.below(a, false) == Some(true);
                    let point = |i: Interval| i.lo.is_some() && i.lo == i.hi;
                    let equal = if apart {
                        Some(false)
                    } else if point(a) && a == b {
                        Some(true)
                    } else {
                        None
                    };
                    equal.map(|e| e == (*op == Prim::Eq))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Narrows `bounds` with the comparisons a true predicate implies.
fn implied(expr: &hir::Expr, this: hir::LocalId, scales: &Scales, bounds: &mut Interval) {
    match &expr.kind {
        hir::ExprKind::Case { scrutinee, arms, origin: hir::CaseOrigin::And } => {
            implied(scrutinee, this, scales, bounds);
            implied(&arms[0].body, this, scales, bounds);
        }
        hir::ExprKind::Prim { op, args } => {
            let is_self = |e: &hir::Expr| matches!(e.kind, hir::ExprKind::Local(id) if id == this);
            let nothing = Info {
                ty: Ty::Hole,
                konst: None,
                iv: Interval::default(),
                family: None,
                integral: false,
                len: Interval::default(),
                list: None,
                within: None,
            };
            let (flipped, other) = match args.as_slice() {
                [a, b] if is_self(a) => (false, b),
                [a, b] if is_self(b) => (true, a),
                _ => return,
            };
            let other = operand(other, this, &nothing, scales);
            *bounds = bounds.meet(compared(*op, flipped, against(other, scales, expr, flipped)));
        }
        _ => {}
    }
}

/// Values `x` with `x op other`, or `other op x` when flipped.
pub(crate) fn compared(op: Prim, flipped: bool, other: Interval) -> Interval {
    let below = |closed: bool| Interval {
        lo: None,
        hi: other.hi.map(|b| Bound { value: b.value, closed: b.closed && closed }),
    };
    let above = |closed: bool| Interval {
        lo: other.lo.map(|b| Bound { value: b.value, closed: b.closed && closed }),
        hi: None,
    };
    match (op, flipped) {
        (Prim::Lt, false) | (Prim::Gt, true) => below(false),
        (Prim::Le, false) | (Prim::Ge, true) => below(true),
        (Prim::Gt, false) | (Prim::Lt, true) => above(false),
        (Prim::Ge, false) | (Prim::Le, true) => above(true),
        (Prim::Eq, _) => other,
        _ => Interval::default(),
    }
}
