//! Content identity of one code and everything it can reach.
//!
//! A digest names code by what it means and not by where a module keeps it, so
//! an edit elsewhere in a program leaves it alone. Every table index is replaced
//! by the content behind it. Code that touches policies, scenarios, evidence or
//! questions over all worlds has no digest and is never reused between runs.

use crate::module::*;
use omen_types::Rational;

/// Changes with the encoding below.
const DOMAIN: &[u8] = b"omen/slice/1";

type Digest = [u8; 32];

/// By code: its digest, or `None` when it cannot have one.
pub fn digests(module: &Module) -> Vec<Option<Digest>> {
    let mut all = Slices {
        module,
        codes: vec![State::New; module.codes.len()],
        types: vec![State::New; module.types.len()],
    };
    (0..module.codes.len()).map(|index| all.code(CodeId(index as u32))).collect()
}

#[derive(Clone, Copy)]
enum State {
    New,
    /// A cycle, which verified modules do not have.
    Open,
    Done(Option<Digest>),
}

struct Slices<'m> {
    module: &'m Module,
    codes: Vec<State>,
    types: Vec<State>,
}

/// Bytes under construction. Every part is fixed in width or counted.
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn count(&mut self, value: usize) {
        self.0.extend_from_slice(&(value as u64).to_le_bytes());
    }

    fn text(&mut self, text: &str) {
        self.count(text.len());
        self.0.extend_from_slice(text.as_bytes());
    }

    fn rational(&mut self, value: &Rational) {
        self.0.extend_from_slice(&value.numerator().to_le_bytes());
        self.0.extend_from_slice(&value.denominator().to_le_bytes());
    }

    fn finish(self, tag: &[u8]) -> Digest {
        let mut hash = blake3::Hasher::new();
        hash.update(DOMAIN).update(&(tag.len() as u64).to_le_bytes()).update(tag).update(&self.0);
        hash.finalize().into()
    }
}

fn usage(usage: Use) -> u8 {
    match usage {
        Use::Free => 0,
        Use::Affine => 1,
        Use::Linear => 2,
    }
}

fn domain(domain: Domain) -> u8 {
    match domain {
        Domain::Int => 0,
        Domain::Rat => 1,
        Domain::Real => 2,
        Domain::Open => 3,
    }
}

fn law(law: Law) -> u8 {
    match law {
        Law::Bernoulli => 0,
        Law::Categorical => 1,
        Law::Beta => 2,
        Law::Uniform01 => 3,
        Law::UniformInt => 4,
        Law::Normal => 5,
        Law::Gamma => 6,
        Law::Poisson => 7,
        Law::Uniform => 8,
        Law::LogNormal90 => 9,
        Law::WindowStart => 10,
        Law::GaussianCopula => 11,
    }
}

fn binary(op: Binary) -> u8 {
    match op {
        Binary::Add => 0,
        Binary::Sub => 1,
        Binary::Mul => 2,
        Binary::Div => 3,
        Binary::Max => 4,
        Binary::Lt => 5,
        Binary::Le => 6,
        Binary::Gt => 7,
        Binary::Ge => 8,
        Binary::Eq => 9,
        Binary::Ne => 10,
        Binary::Min => 11,
        Binary::Pow => 12,
    }
}

/// `None` for questions about whole populations.
fn pure(op: Pure) -> Option<u8> {
    Some(match op {
        Pure::DateAdd => 0,
        Pure::DateSub => 1,
        Pure::DateDiff => 2,
        Pure::Same => 3,
        Pure::Differs => 4,
        Pure::Before => 5,
        Pure::NotAfter => 6,
        Pure::LaterDate => 7,
        Pure::AfterTax => 10,
        Pure::Weekdays => 11,
        Pure::By => 12,
        Pure::Reached => 13,
        Pure::AsOfCut => 14,
        Pure::Simplex => 15,
        Pure::Mean => 16,
        Pure::Best | Pure::ScoreOf | Pure::ValueOfWaiting => return None,
        Pure::Exp => 17,
        Pure::Ln => 18,
        Pure::Sqrt => 19,
        Pure::NormalCdf => 20,
        Pure::NormalIcdf => 21,
        Pure::Abs => 22,
        Pure::Floor => 23,
        Pure::Ceil => 24,
        Pure::Round => 25,
        Pure::ToInt => 26,
        Pure::Sum => 27,
        Pure::Len => 28,
        Pure::Year => 29,
        Pure::Month => 30,
        Pure::Day => 31,
        Pure::Weekday => 32,
        Pure::Months => 33,
        Pure::Concat => 34,
        Pure::Get => 35,
        Pure::At => 36,
        Pure::Window => 37,
        Pure::UniformIndex => 38,
        Pure::WeightedIndex => 39,
        Pure::Blocks => 40,
        Pure::Joined => 41,
    })
}

fn constant(value: &Value, out: &mut Out) {
    let all = |tag: u8, items: &[Value], out: &mut Out| {
        out.u8(tag);
        out.count(items.len());
        items.iter().for_each(|item| constant(item, out));
    };
    match value {
        Value::Unit => out.u8(0),
        Value::Bool(value) => {
            out.u8(1);
            out.u8(u8::from(*value));
        }
        Value::Number(value) => {
            out.u8(2);
            out.rational(value);
        }
        Value::Date(day) => {
            out.u8(3);
            out.i64(*day);
        }
        Value::Str(text) => {
            out.u8(4);
            out.text(text);
        }
        Value::Variant(tag, args) => {
            out.u8(5);
            out.u32(*tag);
            all(6, args, out);
        }
        Value::Product(items) => all(7, items, out),
        Value::List(items) => all(8, items, out),
        Value::Law(family, args) => {
            out.u8(9);
            out.u8(law(*family));
            all(10, args, out);
        }
    }
}

impl Slices<'_> {
    fn code(&mut self, id: CodeId) -> Option<Digest> {
        match self.codes[id.index()] {
            State::Done(known) => return known,
            State::Open => return None,
            State::New => {}
        }
        self.codes[id.index()] = State::Open;
        let found = self.encode_code(id).map(|out| out.finish(b"code"));
        self.codes[id.index()] = State::Done(found);
        found
    }

    fn encode_code(&mut self, id: CodeId) -> Option<Out> {
        let module = self.module;
        let code = &module.codes[id.index()];
        let mut out = Out::default();
        out.text(&code.name);
        out.text(&code.namespace);
        out.u32(code.params);
        out.count(code.captures.len());
        for capture in &code.captures {
            out.u32(capture.outer.0);
            out.u32(capture.inner.0);
        }
        out.count(code.slots.len());
        code.slots.iter().for_each(|slot| out.u8(usage(*slot)));
        out.u8(code.result.map_or(3, usage));
        out.count(code.ops.len());
        for op in &code.ops {
            self.op(op, &mut out)?;
        }
        Some(out)
    }

    fn nested(&mut self, id: CodeId, out: &mut Out) -> Option<()> {
        out.0.extend_from_slice(&self.code(id)?);
        Some(())
    }

    /// The stable name of a site, and how its draw keys are written.
    fn site(&mut self, id: SiteId, out: &mut Out) -> Option<()> {
        out.text(&self.module.sites[id.index()]);
        let key = self.module.keys[id.index()];
        out.u8(u8::from(key.is_some()));
        match key {
            Some(ty) => self.ty(ty, out),
            None => Some(()),
        }
    }

    fn op(&mut self, op: &Op, out: &mut Out) -> Option<()> {
        let module = self.module;
        // Numbers are the wire order of the instruction, fixed for this version.
        match op {
            Op::Const(id) => {
                out.u8(0);
                constant(&module.constants[id.index()], out);
            }
            Op::Now => out.u8(1),
            Op::Pi => out.u8(2),
            Op::Euler => out.u8(3),
            Op::Copy(slot) => {
                out.u8(4);
                out.u32(slot.0);
            }
            Op::Store(slot) => {
                out.u8(5);
                out.u32(slot.0);
            }
            Op::Drop => out.u8(6),
            Op::Field(index) => {
                out.u8(7);
                out.u32(*index);
            }
            Op::Product { count, usage: own } => {
                out.u8(8);
                out.u32(*count);
                out.u8(usage(*own));
            }
            Op::List(count) => {
                out.u8(9);
                out.u32(*count);
            }
            Op::Variant { tag, count } => {
                out.u8(10);
                out.u32(*tag);
                out.u32(*count);
            }
            Op::Unpack(parts) => {
                out.u8(11);
                out.count(parts.len());
                parts.iter().for_each(|part| out.u8(usage(*part)));
            }
            Op::Test { slot, path, tag } => {
                out.u8(12);
                out.u32(slot.0);
                out.count(path.len());
                path.iter().for_each(|index| out.u32(*index));
                out.u32(*tag);
            }
            Op::Jump(to) => {
                out.u8(13);
                out.u32(*to);
            }
            Op::JumpUnless(to) => {
                out.u8(14);
                out.u32(*to);
            }
            Op::Call(code) => {
                out.u8(15);
                self.nested(*code, out)?;
            }
            Op::Not => out.u8(16),
            Op::Negate(own) => {
                out.u8(17);
                out.u8(domain(*own));
            }
            Op::Binary(op, own) => {
                out.u8(18);
                out.u8(binary(*op));
                out.u8(domain(*own));
            }
            Op::Pure(op) => {
                out.u8(19);
                out.u8(pure(*op)?);
            }
            Op::Law(family, count) => {
                out.u8(20);
                out.u8(law(*family));
                out.u32(*count);
            }
            Op::Event(timing) => {
                out.u8(21);
                out.u8(match timing {
                    Timing::At => 0,
                    Timing::HiddenAt => 1,
                    Timing::Latent => 2,
                });
            }
            Op::Narrow(ty) => {
                out.u8(22);
                self.ty(*ty, out)?;
            }
            Op::Mark(source) => {
                out.u8(23);
                out.text(&module.sources[source.index()].id);
            }
            Op::Fold(code) => {
                out.u8(24);
                self.nested(*code, out)?;
            }
            Op::Scan(code) => {
                out.u8(25);
                self.nested(*code, out)?;
            }
            Op::Map(code) => {
                out.u8(26);
                self.nested(*code, out)?;
            }
            Op::Data(hook) => {
                out.u8(27);
                let hook = &module.hooks[hook.index()];
                out.text(&hook.id);
                self.ty(hook.ty, out)?;
            }
            Op::Sample(site) => {
                out.u8(28);
                self.site(*site, out)?;
            }
            Op::Believe(site) => {
                out.u8(29);
                self.site(*site, out)?;
            }
            Op::Ar1(site) => {
                out.u8(30);
                self.site(*site, out)?;
            }
            Op::Measure(sensor, site) => {
                out.u8(31);
                let sensor = &module.sensors[sensor.index()];
                out.text(&sensor.id);
                self.nested(sensor.kernel, out)?;
                self.site(*site, out)?;
            }
            Op::Latent(latent) => {
                out.u8(32);
                let latent = &module.latents[latent.index()];
                out.text(&latent.id);
                self.nested(latent.law, out)?;
            }
            Op::Update(family, site) => {
                out.u8(33);
                out.u8(law(*family));
                self.site(*site, out)?;
            }
            // Ownership, interventions, scenarios, evidence, whole populations
            // and verdicts are never reused.
            Op::Move(_)
            | Op::Peek(_)
            | Op::Scenario(..)
            | Op::Observe(_)
            | Op::Act(..)
            | Op::Shadow(..)
            | Op::Reduce(..)
            | Op::Belief(..)
            | Op::Stratify(..)
            | Op::Prior(..)
            | Op::Natural(..)
            | Op::Oracle(..)
            | Op::Compare(_)
            | Op::ByPolicy(_)
            | Op::Rank(_)
            | Op::Monotone(_)
            | Op::Assert
            | Op::AssertEq(_)
            | Op::AssertWithin { .. }
            | Op::Vacuous => return None,
        }
        Some(())
    }

    fn ty(&mut self, id: TypeId, out: &mut Out) -> Option<()> {
        let digest = match self.types[id.index()] {
            State::Done(known) => known,
            State::Open => None,
            State::New => {
                self.types[id.index()] = State::Open;
                let found = self.encode_type(id).map(|out| out.finish(b"type"));
                self.types[id.index()] = State::Done(found);
                found
            }
        };
        out.0.extend_from_slice(&digest?);
        Some(())
    }

    fn encode_type(&mut self, id: TypeId) -> Option<Out> {
        let module = self.module;
        let ty = &module.types[id.index()];
        let mut out = Out::default();
        out.text(&ty.schema);
        out.u8(usage(ty.usage));
        match &ty.layout {
            Layout::Unit => out.u8(0),
            Layout::Bool => out.u8(1),
            Layout::Int => out.u8(2),
            Layout::Str => out.u8(3),
            Layout::Date => out.u8(4),
            Layout::Weekday => out.u8(5),
            Layout::Event => out.u8(6),
            Layout::Number(own) => {
                out.u8(7);
                out.u8(domain(*own));
            }
            Layout::Prob(own) => {
                out.u8(8);
                out.u8(domain(*own));
            }
            Layout::Refined { base, predicate } => {
                out.u8(9);
                self.ty(*base, &mut out)?;
                self.nested(*predicate, &mut out)?;
            }
            Layout::List(item) => {
                out.u8(10);
                self.ty(*item, &mut out)?;
            }
            Layout::Map(key, value) => {
                out.u8(11);
                self.ty(*key, &mut out)?;
                self.ty(*value, &mut out)?;
            }
            Layout::Vec(item, count) => {
                out.u8(12);
                self.ty(*item, &mut out)?;
                out.u32(*count);
            }
            Layout::Simplex(count) => {
                out.u8(13);
                out.u32(*count);
            }
            Layout::Option(item) => {
                out.u8(14);
                self.ty(*item, &mut out)?;
            }
            Layout::By(horizon, item) => {
                out.u8(15);
                self.ty(*horizon, &mut out)?;
                self.ty(*item, &mut out)?;
            }
            Layout::Dist(item) => {
                out.u8(16);
                self.ty(*item, &mut out)?;
            }
            Layout::Series(item) => {
                out.u8(17);
                self.ty(*item, &mut out)?;
            }
            Layout::Record(item) => {
                out.u8(18);
                self.ty(*item, &mut out)?;
            }
            Layout::Tuple(items) => {
                out.u8(19);
                out.count(items.len());
                for item in items {
                    self.ty(*item, &mut out)?;
                }
            }
            Layout::Struct { name, fields } => {
                out.u8(20);
                out.text(name);
                out.count(fields.len());
                for (name, ty) in fields {
                    out.text(name);
                    self.ty(*ty, &mut out)?;
                }
            }
            Layout::Enum { name, variants } => {
                out.u8(21);
                out.text(name);
                out.count(variants.len());
                for (name, types) in variants {
                    out.text(name);
                    out.count(types.len());
                    for ty in types {
                        self.ty(*ty, &mut out)?;
                    }
                }
            }
            Layout::Peek(_)
            | Layout::Strata(..)
            | Layout::Study(_)
            | Layout::Table(_)
            | Layout::ByPolicy(..) => {
                return None;
            }
        }
        Some(out)
    }
}
