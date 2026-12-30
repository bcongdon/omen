//! Run-time values. All sharing is through [`Arc`], so results of one world can
//! leave the thread that computed them.

use crate::num::Num;
use omen_mir::{Law, Module, Timing, TypeId, Value};
use omen_types::show_date;
use std::any::Any;
use std::fmt;
use std::sync::Arc;

#[derive(Clone)]
pub enum Val {
    Unit,
    Bool(bool),
    Num(Num),
    /// Days since 1970-01-01.
    Date(i64),
    Str(Arc<str>),
    /// Declaration index and payload, for enums, `Option` and weekdays.
    Variant(u32, Option<Arc<[Val]>>),
    /// Structs, tuples and records.
    Product(Arc<[Val]>),
    List(Arc<[Val]>),
    Law(Arc<Dist>),
    /// When a draw happens. Undated noise has day zero.
    Event(Timing, i64),
    /// A result with its bound. `None` is `Pending`.
    By(Arc<(Val, Option<Val>)>),
    Series(Arc<[Version]>),
    /// One value per member of a scenario enum, in order.
    Strata(Arc<[Val]>),
    /// One action per view, in order: a candidate policy.
    Table(Arc<[Val]>),
    /// Laws and rankings, which only the inference engine reads.
    Opaque(Arc<dyn Any + Send + Sync>),
}

/// One version of an observation in a vintage series.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub id: Arc<str>,
    pub event: i64,
    pub available: i64,
    pub revision: i64,
    /// `None` deletes the observation.
    pub value: Option<Val>,
}

/// A probability law over values.
#[derive(Clone, Debug, PartialEq)]
pub enum Dist {
    /// A constructor with its validated parameters, as written.
    /// `Categorical` holds its outcomes and weights as two lists.
    Named(Law, Vec<Val>),
    /// A weighted sample from a posterior without a closed form. Weights sum
    /// to one. `digest` identifies the fit in draw descriptors.
    Particles { values: Arc<[f64]>, weights: Arc<[f64]>, digest: [u8; 32] },
}

impl Val {
    pub const NONE: Val = Val::Variant(0, None);

    pub fn some(value: Val) -> Val {
        Val::Variant(1, Some(Arc::from([value])))
    }

    pub fn number(&self) -> Option<Num> {
        match self {
            Val::Num(value) => Some(*value),
            _ => None,
        }
    }

    pub fn constant(value: &Value) -> Val {
        let all = |items: &[Value]| items.iter().map(Val::constant).collect::<Vec<_>>();
        match value {
            Value::Unit => Val::Unit,
            Value::Bool(value) => Val::Bool(*value),
            Value::Number(value) => Val::Num(Num::Rat(*value)),
            Value::Date(day) => Val::Date(*day),
            Value::Str(text) => Val::Str(text.as_str().into()),
            Value::Variant(tag, args) if args.is_empty() => Val::Variant(*tag, None),
            Value::Variant(tag, args) => Val::Variant(*tag, Some(all(args).into())),
            Value::Product(fields) => Val::Product(all(fields).into()),
            Value::List(items) => Val::List(all(items).into()),
            Value::Law(law, args) => Val::Law(Arc::new(Dist::Named(*law, all(args)))),
        }
    }

    /// Readable text, with enum members named by the type.
    pub fn show(&self, module: &Module, ty: TypeId) -> String {
        use omen_mir::Layout as L;
        let layout = &module.types[ty.index()].layout;
        let list = |items: &[Val], ty: TypeId| {
            items.iter().map(|v| v.show(module, ty)).collect::<Vec<_>>().join(", ")
        };
        match (self, layout) {
            (_, L::Refined { base, .. }) => self.show(module, *base),
            (Val::Variant(tag, args), L::Enum { variants, .. }) => {
                let Some((name, types)) = variants.get(*tag as usize) else { return "?".into() };
                match args {
                    Some(args) => {
                        let shown = args.iter().zip(types).map(|(v, t)| v.show(module, *t));
                        format!("{name}({})", shown.collect::<Vec<_>>().join(", "))
                    }
                    None => name.clone(),
                }
            }
            (Val::Variant(tag, _), L::Weekday) => {
                ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][*tag as usize % 7].into()
            }
            (Val::Variant(_, Some(args)), L::Option(item)) => {
                format!("Some({})", list(args, *item))
            }
            (Val::Variant(0, None), L::Option(_)) => "None".into(),
            (Val::List(items), L::List(item) | L::Vec(item, _)) => {
                format!("[{}]", list(items, *item))
            }
            (Val::Product(items), L::Tuple(types)) => {
                let shown = items.iter().zip(types).map(|(v, t)| v.show(module, *t));
                format!("({})", shown.collect::<Vec<_>>().join(", "))
            }
            (Val::Product(items), L::Struct { fields, .. }) => {
                let shown = items
                    .iter()
                    .zip(fields)
                    .map(|(v, (n, t))| format!("{n}: {}", v.show(module, *t)));
                format!("{{{}}}", shown.collect::<Vec<_>>().join(", "))
            }
            (Val::By(parts), L::By(_, item)) => match &parts.1 {
                Some(value) => value.show(module, *item),
                None => "Pending".into(),
            },
            _ => self.to_string(),
        }
    }
}

/// Text without type names. Enum members appear by index.
impl fmt::Display for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |f: &mut fmt::Formatter<'_>, open: &str, items: &[Val], close: &str| {
            f.write_str(open)?;
            for (index, item) in items.iter().enumerate() {
                write!(f, "{}{item}", if index == 0 { "" } else { ", " })?;
            }
            f.write_str(close)
        };
        match self {
            Val::Unit => f.write_str("()"),
            Val::Bool(value) => write!(f, "{value}"),
            Val::Num(Num::Rat(value)) => write!(f, "{value}"),
            Val::Num(Num::Real(value)) => write!(f, "{value}"),
            Val::Date(day) => f.write_str(&show_date(*day)),
            Val::Str(text) => write!(f, "{text:?}"),
            Val::Variant(tag, None) => write!(f, "#{tag}"),
            Val::Variant(tag, Some(args)) => list(f, &format!("#{tag}("), args, ")"),
            Val::Product(items) => list(f, "(", items, ")"),
            Val::List(items) => list(f, "[", items, "]"),
            Val::Law(law) => match &**law {
                // A history is long, so its digest stands for it.
                Dist::Named(Law::WindowStart, args) if let [Val::List(rows), count] = &args[..] => {
                    let mut bytes = Vec::new();
                    crate::laws::encode(&args[0], &mut bytes);
                    let digest = &blake3::hash(&bytes).to_hex()[..8];
                    write!(f, "WindowStart({} rows {digest}, {count})", rows.len())
                }
                Dist::Named(law, args) => list(f, &format!("{law:?}("), args, ")"),
                Dist::Particles { values, digest, .. } => {
                    let id = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
                    write!(f, "{} particles of {id:08x}", values.len())
                }
            },
            Val::Event(timing, day) => write!(f, "{timing:?} {}", show_date(*day)),
            Val::By(parts) => match &parts.1 {
                Some(value) => write!(f, "Reached({value})"),
                None => f.write_str("Pending"),
            },
            Val::Series(versions) => write!(f, "a series of {} versions", versions.len()),
            Val::Strata(items) => list(f, "{", items, "}"),
            Val::Table(items) => list(f, "{", items, "}"),
            Val::Opaque(_) => f.write_str("a comparison"),
        }
    }
}

impl fmt::Debug for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Structural equality of first-order values. Numbers compare by value, bounded
/// results by outcome, and laws by their descriptors.
impl PartialEq for Val {
    fn eq(&self, other: &Val) -> bool {
        match (self, other) {
            (Val::Unit, Val::Unit) => true,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Num(a), Val::Num(b)) => a.order(*b).is_eq(),
            (Val::Date(a), Val::Date(b)) => a == b,
            (Val::Str(a), Val::Str(b)) => a == b,
            (Val::Variant(a, x), Val::Variant(b, y)) => a == b && x == y,
            (Val::Product(a), Val::Product(b))
            | (Val::List(a), Val::List(b))
            | (Val::Strata(a), Val::Strata(b))
            | (Val::Table(a), Val::Table(b)) => Arc::ptr_eq(a, b) || a == b,
            (Val::Law(a), Val::Law(b)) => Arc::ptr_eq(a, b) || a == b,
            (Val::Event(a, x), Val::Event(b, y)) => a == b && x == y,
            (Val::By(a), Val::By(b)) => a.1 == b.1,
            (Val::Series(a), Val::Series(b)) => a == b,
            _ => false,
        }
    }
}
