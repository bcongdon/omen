//! Exhaustive and useful patterns.

use crate::ty::Ty;
use omen_hir::Builtin;
use omen_hir::hir::{Definition, Pattern, PatternKind, Program, SymbolId};

/// A pattern reduced to constructors.
#[derive(Clone, Debug)]
pub(crate) enum Shape {
    Any,
    Con(Con, Vec<Shape>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Con {
    Bool(bool),
    Product,
    Variant(SymbolId),
    Builtin(Builtin),
}

pub(crate) fn shape(pattern: &Pattern) -> Shape {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Bind(_) | PatternKind::Error => Shape::Any,
        PatternKind::Bool(value) => Shape::Con(Con::Bool(*value), Vec::new()),
        PatternKind::Unit => Shape::Con(Con::Product, Vec::new()),
        PatternKind::Tuple(items) => Shape::Con(Con::Product, items.iter().map(shape).collect()),
        // Record patterns only bind names, so they always match.
        PatternKind::Record { .. } => Shape::Any,
        PatternKind::Variant { variant, args } => {
            Shape::Con(Con::Variant(*variant), args.iter().map(shape).collect())
        }
        PatternKind::BuiltinVariant { variant, args } => {
            Shape::Con(Con::Builtin(*variant), args.iter().map(shape).collect())
        }
    }
}

/// Every constructor of a type with its payload, or `None` when there is no finite list.
fn constructors(
    ty: &Ty,
    program: &Program,
    payload: &dyn Fn(SymbolId) -> Vec<Ty>,
) -> Option<Vec<(Con, Vec<Ty>)>> {
    let builtin = |name: &str, args: Vec<Ty>| {
        (Con::Builtin(Builtin::lookup(name).expect("prelude constructor")), args)
    };
    Some(match ty {
        Ty::Bool => vec![(Con::Bool(true), vec![]), (Con::Bool(false), vec![])],
        Ty::Unit => vec![(Con::Product, vec![])],
        Ty::Tuple(items) => vec![(Con::Product, items.clone())],
        Ty::Option(item) => {
            vec![builtin("None", vec![]), builtin("Some", vec![(**item).clone()])]
        }
        Ty::By(_, item) => {
            vec![builtin("Reached", vec![(**item).clone()]), builtin("Pending", vec![])]
        }
        Ty::Weekday => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            .into_iter()
            .map(|day| builtin(day, vec![]))
            .collect(),
        Ty::Nominal(id) => match &program.symbol(*id).def {
            Definition::Enum { variants } => {
                variants.iter().map(|v| (Con::Variant(*v), payload(*v))).collect()
            }
            _ => return None,
        },
        _ => return None,
    })
}

pub(crate) struct Cover<'a> {
    pub program: &'a Program,
    pub payload: &'a dyn Fn(SymbolId) -> Vec<Ty>,
}

impl Cover<'_> {
    /// A value of `types` matched by `row` and by no row of `matrix`, as text.
    pub fn witness(
        &self,
        matrix: &[Vec<Shape>],
        row: &[Shape],
        types: &[Ty],
    ) -> Option<Vec<String>> {
        let (Some(head), Some(ty)) = (row.first(), types.first()) else {
            return matrix.is_empty().then(Vec::new);
        };
        let specialize = |con: Con, arity: usize, row: &[Shape]| -> Option<Vec<Shape>> {
            let mut fields = match &row[0] {
                Shape::Any => vec![Shape::Any; arity],
                Shape::Con(c, args) if *c == con && args.len() == arity => args.clone(),
                Shape::Con(..) => return None,
            };
            fields.extend_from_slice(&row[1..]);
            Some(fields)
        };
        let all = constructors(ty, self.program, self.payload);
        let try_con = |con: Con, args: &[Ty]| {
            let row = specialize(con, args.len(), row)?;
            let matrix: Vec<_> =
                matrix.iter().filter_map(|r| specialize(con, args.len(), r)).collect();
            let types: Vec<Ty> = args.iter().chain(&types[1..]).cloned().collect();
            let mut found = self.witness(&matrix, &row, &types)?;
            let rest = found.split_off(args.len());
            Some(std::iter::once(self.show(con, &found)).chain(rest).collect())
        };
        match (head, all) {
            (Shape::Con(con, args), Some(all)) => {
                let (_, types) = all.iter().find(|(c, t)| c == con && t.len() == args.len())?;
                try_con(*con, types)
            }
            (Shape::Con(..), None) => None,
            // A column nobody looks at is skipped. Trying its constructors would
            // take exponential time in the width of a tuple.
            (Shape::Any, Some(all))
                if all.is_empty() || matrix.iter().any(|r| matches!(r[0], Shape::Con(..))) =>
            {
                all.iter().find_map(|(con, args)| try_con(*con, args))
            }
            (Shape::Any, _) => {
                let rest: Vec<_> = matrix
                    .iter()
                    .filter(|r| matches!(r[0], Shape::Any))
                    .map(|r| r[1..].to_vec())
                    .collect();
                let mut found = self.witness(&rest, &row[1..], &types[1..])?;
                found.insert(0, "_".into());
                Some(found)
            }
        }
    }

    fn show(&self, con: Con, args: &[String]) -> String {
        let name = match con {
            Con::Bool(value) => value.to_string(),
            Con::Product => String::new(),
            Con::Variant(id) => self.program.symbol(id).name.clone(),
            Con::Builtin(builtin) => builtin.name().into(),
        };
        if args.is_empty() && con != Con::Product {
            name
        } else {
            format!("{name}({})", args.join(", "))
        }
    }
}
