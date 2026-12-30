//! Named sets of scenario weights: `credal C(Axis, ...) { bound, ... }`.

use crate::env::Env;
use crate::feasible::{Constraint, Overflow, feasible};
use crate::rational::Rational;
use omen_diag::{Code, Diagnostic, Span};
use omen_hir::hir::{Credal, Definition, Expr, ExprKind, ModuleId, Prim, SymbolId};

/// More joint cells than any analyst bounds by hand.
const CELLS: usize = 4096;

/// A checked, nonempty set.
#[derive(Clone, Debug)]
pub struct CredalSet {
    /// Scenario enums. A cell picks one variant of each, the last varying fastest.
    pub axes: Vec<SymbolId>,
    /// Bounds over one weight per cell.
    pub bounds: Vec<Constraint>,
}

/// `coefficients . weights + constant`.
struct Affine {
    coefficients: Vec<Rational>,
    constant: Rational,
}

impl Affine {
    fn zero(cells: usize) -> Affine {
        Affine { coefficients: vec![Rational::ZERO; cells], constant: Rational::ZERO }
    }

    fn is_constant(&self) -> bool {
        self.coefficients.iter().all(|c| *c == Rational::ZERO)
    }

    fn scale(mut self, by: Rational) -> Option<Affine> {
        for c in &mut self.coefficients {
            *c = c.mul(by)?;
        }
        self.constant = self.constant.mul(by)?;
        Some(self)
    }

    fn add(mut self, other: Affine) -> Option<Affine> {
        for (c, o) in self.coefficients.iter_mut().zip(other.coefficients) {
            *c = c.add(o)?;
        }
        self.constant = self.constant.add(other.constant)?;
        Some(self)
    }
}

struct Checker<'c, 'a> {
    env: &'c Env<'a>,
    module: ModuleId,
    /// Variant counts of each axis.
    sizes: Vec<usize>,
    axes: Vec<SymbolId>,
    cells: usize,
}

type Checked<X> = Result<X, Box<Diagnostic>>;

/// Validates one declaration and proves that some weighting satisfies it.
pub(crate) fn check(
    env: &Env<'_>,
    module: ModuleId,
    name: Span,
    credal: &Credal,
    out: &mut Vec<Diagnostic>,
) -> Option<CredalSet> {
    let mut checker = Checker { env, module, sizes: Vec::new(), axes: Vec::new(), cells: 1 };
    if let Err(d) = checker.axes(&credal.axes) {
        out.push(*d);
        return None;
    }
    let mut bounds = Vec::new();
    let found = out.len();
    for bound in &credal.bounds {
        match checker.bound(bound) {
            Ok(bound) => bounds.push(bound),
            Err(d) => out.push(*d),
        }
    }
    if out.len() != found {
        return None;
    }
    match feasible(&bounds, checker.cells) {
        Ok(Some(_)) => Some(CredalSet { axes: checker.axes, bounds }),
        Ok(None) => {
            let message = "No weighting satisfies these bounds: weights are nonnegative, sum to one and must meet all of them together.";
            out.push(
                env.error(module, Code::ERefinement, name, message, "empty set")
                    .help("Loosen or delete a bound. `omen guide policies` shows the form."),
            );
            None
        }
        Err(Overflow) => {
            out.push(*checker.overflow(name));
            None
        }
    }
}

impl Checker<'_, '_> {
    fn error(
        &self,
        code: Code,
        span: Span,
        message: impl Into<String>,
        label: &str,
    ) -> Box<Diagnostic> {
        Box::new(self.env.error(self.module, code, span, message, label))
    }

    fn overflow(&self, span: Span) -> Box<Diagnostic> {
        let message = "These bounds leave the range of exact arithmetic.";
        self.error(Code::ENumeric, span, message, "overflow")
    }

    fn name(&self, id: SymbolId) -> &str {
        &self.env.hir.symbol(id).name
    }

    fn axes(&mut self, written: &[(SymbolId, Span)]) -> Checked<()> {
        for (id, span) in written {
            let Definition::Enum { variants } = &self.env.hir.symbol(*id).def else {
                return Err(self.error(Code::EType, *span, "An axis is an enum.", "not an enum"));
            };
            if !self.env.is_plain_enum(*id) {
                let message = "A scenario enum's members carry no data.";
                return Err(self.error(Code::EType, *span, message, "has payloads"));
            }
            if self.axes.contains(id) {
                let message = format!("`{}` is listed twice.", self.name(*id));
                return Err(self.error(Code::EScenario, *span, message, "repeated axis"));
            }
            self.axes.push(*id);
            self.sizes.push(variants.len());
            self.cells = self.cells.saturating_mul(variants.len());
            if self.cells > CELLS {
                let message = format!("These axes make more than {CELLS} joint cells.");
                return Err(self.error(Code::EBudget, *span, message, "too many cells"));
            }
        }
        Ok(())
    }

    /// One comparison, as `affine >= 0` or `affine == 0`.
    fn bound(&self, expr: &Expr) -> Checked<Constraint> {
        let message = "A bound is one comparison of cell weights with `<=`, `>=` or `==`.";
        let ExprKind::Prim { op, args } = &expr.kind else {
            return Err(self.error(Code::EType, expr.span, message, "not a comparison"));
        };
        let (low, high) = match op {
            Prim::Ge | Prim::Eq => (&args[1], &args[0]),
            Prim::Le => (&args[0], &args[1]),
            Prim::Lt | Prim::Gt => {
                let message = "A bound cannot be strict: use `<=` or `>=`.";
                return Err(self.error(Code::EType, expr.span, message, "strict bound"));
            }
            _ => return Err(self.error(Code::EType, expr.span, message, "not a comparison")),
        };
        let (low, high) = (self.affine(low)?, self.affine(high)?);
        let difference = low.scale(Rational::ONE.neg()).and_then(|low| high.add(low));
        let difference = difference.ok_or_else(|| self.overflow(expr.span))?;
        Ok(Constraint {
            coefficients: difference.coefficients,
            constant: difference.constant,
            equal: *op == Prim::Eq,
        })
    }

    fn affine(&self, expr: &Expr) -> Checked<Affine> {
        match &expr.kind {
            ExprKind::Number { text, unit: None } => {
                let mut found = Affine::zero(self.cells);
                found.constant = Rational::parse(text).ok_or_else(|| self.overflow(expr.span))?;
                Ok(found)
            }
            ExprKind::Symbol(_) | ExprKind::Tuple(_) => self.cell(expr),
            ExprKind::Prim { op, args } => self.arithmetic(*op, args, expr.span),
            _ => Err(self.not_affine(expr.span)),
        }
    }

    fn not_affine(&self, span: Span) -> Box<Diagnostic> {
        let message = "A bound combines cell weights and numbers with `+ - * /`, and nothing else.";
        self.error(Code::EType, span, message, "not allowed in a bound")
    }

    fn arithmetic(&self, op: Prim, args: &[Expr], span: Span) -> Checked<Affine> {
        if !matches!(op, Prim::Neg | Prim::Add | Prim::Sub | Prim::Mul | Prim::Div) {
            return Err(self.not_affine(span));
        }
        let mut values = args.iter().map(|a| self.affine(a)).collect::<Checked<Vec<_>>>()?;
        let second = if op == Prim::Neg { None } else { values.pop() };
        let first = values.pop().ok_or_else(|| self.not_affine(span))?;
        let minus = Rational::ONE.neg();
        let result = match (op, second) {
            (Prim::Neg, _) => first.scale(minus),
            (Prim::Add, Some(second)) => first.add(second),
            (Prim::Sub, Some(second)) => second.scale(minus).and_then(|s| first.add(s)),
            (Prim::Mul, Some(second)) if second.is_constant() => first.scale(second.constant),
            (Prim::Mul, Some(second)) if first.is_constant() => second.scale(first.constant),
            (Prim::Div, Some(second)) if second.is_constant() => {
                if second.constant == Rational::ZERO {
                    let message = "This divides by zero.";
                    return Err(self.error(Code::ENumeric, span, message, "zero divisor"));
                }
                Rational::ONE.div(second.constant).and_then(|by| first.scale(by))
            }
            _ => {
                let message =
                    "A bound is linear: one side of a product, and every divisor, is a number.";
                return Err(self.error(Code::EType, span, message, "not linear"));
            }
        };
        result.ok_or_else(|| self.overflow(span))
    }

    /// A variant for one axis, or a tuple of variants in axis order.
    fn cell(&self, expr: &Expr) -> Checked<Affine> {
        let items = match &expr.kind {
            ExprKind::Tuple(items) if self.axes.len() > 1 => items.as_slice(),
            _ => std::slice::from_ref(expr),
        };
        let mut index = 0;
        let mut fits = items.len() == self.axes.len();
        for ((item, axis), size) in items.iter().zip(&self.axes).zip(&self.sizes) {
            let found = match item.kind {
                ExprKind::Symbol(id) => match self.env.hir.symbol(id).def {
                    Definition::Variant { parent, index, .. } if parent == *axis => Some(index),
                    _ => None,
                },
                _ => None,
            };
            fits &= found.is_some();
            index = index * size + found.unwrap_or(0) as usize;
        }
        if !fits {
            let axes: Vec<&str> = self.axes.iter().map(|a| self.name(*a)).collect();
            let form = if axes.len() == 1 {
                format!("a variant of `{}`", axes[0])
            } else {
                format!("a tuple with one variant each of `{}`", axes.join("`, `"))
            };
            let message = format!("A cell here is {form}.");
            return Err(self.error(Code::EScenario, expr.span, message, "not a cell"));
        }
        let mut found = Affine::zero(self.cells);
        found.coefficients[index] = Rational::ONE;
        Ok(found)
    }
}
