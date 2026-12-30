//! A plan as Cranelift IR.
//!
//! What is the same in every lane is computed once before the loop. The loop
//! takes two lanes per turn: numbers are `f64x2`, and truth values are `i64x2`
//! with all bits set or none.

use crate::Raw;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    AbiParam, BlockArg, InstBuilder, MemFlagsData, SigRef, Signature, Type, Value, types,
};
use cranelift_codegen::isa::TargetFrontendConfig;
use cranelift_frontend::FunctionBuilder;
use omen_vm::LANES;
use omen_vm::plan::{Arith, Column, Function, Id, Plan, Relation, Step};
use std::mem::{offset_of, size_of};

pub const WORD: Type = types::I64;
const NUMBER: Type = types::F64;
const PAIR: Type = types::F64X2;
const MASKS: Type = types::I64X2;

/// Lanes per turn, and the bytes they take in a column.
const STRIDE: usize = 2;
const BYTES: i64 = (STRIDE * size_of::<f64>()) as i64;

/// A step's value, and the one for a pair of lanes if some use needs that.
#[derive(Clone, Copy, Default)]
struct Held {
    one: Option<Value>,
    pair: Option<Value>,
}

struct Lower<'f> {
    f: FunctionBuilder<'f>,
    unary: SigRef,
    pointer: Type,
    held: Vec<Held>,
}

/// Builds the function of a plan: it takes a [`Raw`] and gives zero if every
/// check held.
pub fn plan(mut f: FunctionBuilder<'_>, plan: &Plan, host: TargetFrontendConfig) {
    let pointer = host.pointer_type();
    let mut unary = Signature::new(host.default_call_conv);
    unary.params.push(AbiParam::new(NUMBER));
    unary.returns.push(AbiParam::new(NUMBER));
    let unary = f.import_signature(unary);
    let entry = f.create_block();
    f.append_block_params_for_function_params(entry);
    f.switch_to_block(entry);
    let raw = f.block_params(entry)[0];
    let mut l = Lower { f, unary, pointer, held: Vec::with_capacity(plan.steps.len()) };
    let field = |l: &mut Lower<'_>, offset: usize, kind: Type| {
        l.f.ins().load(kind, MemFlagsData::trusted(), raw, offset as i32)
    };
    let numbers = field(&mut l, offset_of!(Raw, numbers), pointer);
    let masks = field(&mut l, offset_of!(Raw, masks), pointer);
    let columns = field(&mut l, offset_of!(Raw, columns), pointer);
    let ones = field(&mut l, offset_of!(Raw, ones), pointer);
    let bits = field(&mut l, offset_of!(Raw, bits), pointer);
    let live = field(&mut l, offset_of!(Raw, live), WORD);
    let given = |l: &mut Lower<'_>, from: Value, place: usize, kind: Type| {
        l.f.ins().load(kind, MemFlagsData::trusted(), from, (place * 8) as i32)
    };

    // Which steps some pair of lanes reads.
    let mut paired = vec![false; plan.steps.len()];
    let mut read = |id: Id| paired[id as usize] = true;
    for (step, same) in plan.steps.iter().zip(&plan.same) {
        if !same {
            operands(step).into_iter().flatten().for_each(&mut read);
        }
    }
    let checked = plan.checks.iter().flat_map(|check| [Some(check.value), check.path]);
    checked.flatten().chain(plan.columns.iter().chain(&plan.bits).copied()).for_each(&mut read);

    // Addresses of columns and words of masks, by the step that reads them.
    let mut sources: Vec<Option<Value>> = vec![None; plan.steps.len()];
    for (at, step) in plan.steps.iter().enumerate() {
        let mut held = Held::default();
        match *step {
            Step::Number(place) if !plan.numbers[place as usize] => {
                sources[at] = Some(given(&mut l, numbers, place as usize, pointer));
            }
            Step::Mask(place) => {
                sources[at] = Some(given(&mut l, masks, place as usize, WORD));
            }
            Step::Number(place) => held.one = Some(given(&mut l, numbers, place as usize, NUMBER)),
            _ if plan.same[at] => held.one = Some(l.once(step)),
            _ => {}
        }
        if let Some(one) = held.one.filter(|_| paired[at]) {
            let kind = if step.is_mask() { MASKS } else { PAIR };
            held.pair = Some(l.f.ins().splat(kind, one));
        }
        l.held.push(held);
    }
    for (place, id) in plan.ones.iter().enumerate() {
        let one = l.one(*id);
        l.f.ins().store(MemFlagsData::trusted(), one, ones, (place * 8) as i32);
    }
    let weights = {
        let (low, high) = (l.f.ins().iconst(WORD, 1), l.f.ins().iconst(WORD, 2));
        let low = l.f.ins().splat(MASKS, low);
        l.f.ins().insertlane(low, high, 1)
    };
    let zero = l.f.ins().iconst(WORD, 0);
    let none = l.f.ins().splat(MASKS, zero);

    // The loop carries the offset, the failed lanes and the bits of each mask.
    let body = l.f.create_block();
    let end = l.f.create_block();
    let at = l.f.append_block_param(body, WORD);
    let failed = l.f.append_block_param(body, MASKS);
    let gathered: Vec<Value> =
        plan.bits.iter().map(|_| l.f.append_block_param(body, WORD)).collect();
    let mut first: Vec<BlockArg> = vec![zero.into(), none.into()];
    first.extend(plan.bits.iter().map(|_| BlockArg::from(zero)));
    l.f.ins().jump(body, &first);
    l.f.switch_to_block(body);

    // The lanes of this turn are two neighbouring bits of a word.
    let shift = l.f.ins().ushr_imm_u(at, 3);
    let expand = |l: &mut Lower<'_>, word: Value| {
        let word = l.f.ins().ushr(word, shift);
        let word = l.f.ins().splat(MASKS, word);
        let own = l.f.ins().band(word, weights);
        l.f.ins().icmp(IntCC::Equal, own, weights)
    };
    let here = |l: &mut Lower<'_>, base: Value| {
        let offset = if pointer == WORD { at } else { l.f.ins().ireduce(pointer, at) };
        l.f.ins().iadd(base, offset)
    };
    for (id, step) in plan.steps.iter().enumerate() {
        if plan.same[id] {
            continue;
        }
        let value = match (step, sources[id]) {
            (Step::Number(_), Some(base)) => {
                let address = here(&mut l, base);
                l.f.ins().load(PAIR, MemFlagsData::trusted(), address, 0)
            }
            (Step::Mask(_), Some(word)) => expand(&mut l, word),
            _ => l.twice(step),
        };
        l.held[id].pair = Some(value);
    }
    let mut wrong = failed;
    let lanes = if plan.checks.is_empty() { none } else { expand(&mut l, live) };
    for check in &plan.checks {
        let value = l.pair(check.value);
        let size = l.f.ins().fabs(value);
        let bound = l.f.ins().f64const(check.limit.bound());
        let bound = l.f.ins().splat(PAIR, bound);
        let fine = l.f.ins().fcmp(FloatCC::LessThan, size, bound);
        let reached = match check.path {
            Some(path) => {
                let path = l.pair(path);
                l.f.ins().band(path, lanes)
            }
            None => lanes,
        };
        let bad = l.f.ins().band_not(reached, fine);
        wrong = l.f.ins().bor(wrong, bad);
    }
    for (place, id) in plan.columns.iter().enumerate() {
        let value = l.pair(*id);
        let address = here(&mut l, columns);
        l.f.ins().store(
            MemFlagsData::trusted(),
            value,
            address,
            (place * size_of::<Column>()) as i32,
        );
    }
    let next = l.f.ins().iadd_imm_s(at, BYTES);
    let mut again = vec![next.into(), wrong.into()];
    let mut last = vec![wrong.into()];
    for (word, id) in gathered.iter().zip(&plan.bits) {
        let value = l.pair(*id);
        let own = l.f.ins().vhigh_bits(WORD, value);
        let own = l.f.ins().ishl(own, shift);
        let word = l.f.ins().bor(*word, own);
        again.push(word.into());
        last.push(word.into());
    }
    let bytes = (LANES * size_of::<f64>()) as i64;
    let more = l.f.ins().icmp_imm_u(IntCC::UnsignedLessThan, next, bytes);
    let failed = l.f.append_block_param(end, MASKS);
    let gathered: Vec<Value> =
        plan.bits.iter().map(|_| l.f.append_block_param(end, WORD)).collect();
    l.f.ins().brif(more, body, &again, end, &last);

    l.f.switch_to_block(end);
    for (place, word) in gathered.into_iter().enumerate() {
        l.f.ins().store(MemFlagsData::trusted(), word, bits, (place * 8) as i32);
    }
    let failed = l.f.ins().vhigh_bits(WORD, failed);
    l.f.ins().return_(&[failed]);
    l.f.seal_all_blocks();
    l.f.finalize(host);
}

fn operands(step: &Step) -> [Option<Id>; 3] {
    match *step {
        Step::Const(_) | Step::Number(_) | Step::Mask(_) | Step::Fill(_) => [None, None, None],
        Step::Apply(_, a) | Step::Not(a) => [Some(a), None, None],
        Step::Arith(_, a, b)
        | Step::Test(_, a, b)
        | Step::And(a, b)
        | Step::Without(a, b)
        | Step::Or(a, b) => [Some(a), Some(b), None],
        Step::Select { mask, yes, no } => [Some(mask), Some(yes), Some(no)],
    }
}

/// Greater and less are false for a NaN, as in Rust.
fn relation(relation: Relation) -> FloatCC {
    match relation {
        Relation::Lt => FloatCC::LessThan,
        Relation::Le => FloatCC::LessThanOrEqual,
        Relation::Gt => FloatCC::GreaterThan,
        Relation::Ge => FloatCC::GreaterThanOrEqual,
        Relation::Eq => FloatCC::Equal,
        Relation::Ne => FloatCC::NotEqual,
    }
}

macro_rules! helpers {
    ($($name:ident: $function:ident),*) => {
        $(extern "C" fn $name(x: f64) -> f64 { Function::$function.apply(x) })*
        /// The address of the interpreter's own function.
        fn helper(function: Function) -> usize {
            let own: extern "C" fn(f64) -> f64 = match function {
                $(Function::$function => $name,)*
            };
            own as *const () as usize
        }
    };
}

helpers! {
    negate: Negate, abs: Abs, floor: Floor, ceil: Ceil, round: Round, sqrt: Sqrt, exp: Exp,
    ln: Ln, normal_cdf: NormalCdf, normal_icdf: NormalIcdf
}

impl Lower<'_> {
    fn one(&self, id: Id) -> Value {
        self.held[id as usize].one.expect("a step that is the same in every lane")
    }

    fn pair(&self, id: Id) -> Value {
        self.held[id as usize].pair.expect("a step that some pair reads")
    }

    fn call(&mut self, function: Function, x: Value) -> Value {
        let address = self.f.ins().iconst(self.pointer, helper(function) as i64);
        let call = self.f.ins().call_indirect(self.unary, address, &[x]);
        self.f.inst_results(call)[0]
    }

    /// An operation on numbers, on one or on a pair.
    fn arith(&mut self, op: Arith, a: Value, b: Value) -> Value {
        match op {
            Arith::Add => self.f.ins().fadd(a, b),
            Arith::Sub => self.f.ins().fsub(a, b),
            Arith::Mul => self.f.ins().fmul(a, b),
            Arith::Div => self.f.ins().fdiv(a, b),
            // The machine's own maximum treats zeros and NaN otherwise.
            Arith::Max | Arith::Min => {
                let first = match op {
                    Arith::Max => FloatCC::GreaterThanOrEqual,
                    _ => FloatCC::LessThanOrEqual,
                };
                let first = self.f.ins().fcmp(first, a, b);
                self.choose(first, a, b)
            }
        }
    }

    /// `yes` where the comparison held.
    fn choose(&mut self, mask: Value, yes: Value, no: Value) -> Value {
        if self.f.func.dfg.value_type(yes) == NUMBER {
            return self.f.ins().select(mask, yes, no);
        }
        let mask = self.f.ins().bitcast(PAIR, MemFlagsData::new(), mask);
        self.f.ins().bitselect(mask, yes, no)
    }

    /// A step on what is the same in every lane.
    fn once(&mut self, step: &Step) -> Value {
        match *step {
            Step::Const(bits) => self.f.ins().f64const(f64::from_bits(bits)),
            Step::Arith(op, a, b) => {
                let (a, b) = (self.one(a), self.one(b));
                self.arith(op, a, b)
            }
            Step::Apply(function, a) => {
                let a = self.one(a);
                match function {
                    Function::Negate => self.f.ins().fneg(a),
                    Function::Abs => self.f.ins().fabs(a),
                    Function::Sqrt => self.f.ins().sqrt(a),
                    _ => self.call(function, a),
                }
            }
            Step::Test(op, a, b) => {
                let (a, b) = (self.one(a), self.one(b));
                let holds = self.f.ins().fcmp(relation(op), a, b);
                self.f.ins().bmask(WORD, holds)
            }
            Step::Fill(value) => self.f.ins().iconst(WORD, if value { -1 } else { 0 }),
            Step::And(a, b) => {
                let (a, b) = (self.one(a), self.one(b));
                self.f.ins().band(a, b)
            }
            Step::Without(a, b) => {
                let (a, b) = (self.one(a), self.one(b));
                self.f.ins().band_not(a, b)
            }
            Step::Or(a, b) => {
                let (a, b) = (self.one(a), self.one(b));
                self.f.ins().bor(a, b)
            }
            Step::Not(a) => {
                let a = self.one(a);
                self.f.ins().bnot(a)
            }
            Step::Select { mask, yes, no } => {
                let (mask, yes, no) = (self.one(mask), self.one(yes), self.one(no));
                self.f.ins().select(mask, yes, no)
            }
            Step::Number(_) | Step::Mask(_) => unreachable!("read before"),
        }
    }

    /// A step on two lanes.
    fn twice(&mut self, step: &Step) -> Value {
        match *step {
            Step::Arith(op, a, b) => {
                let (a, b) = (self.pair(a), self.pair(b));
                self.arith(op, a, b)
            }
            Step::Apply(function, a) => {
                let a = self.pair(a);
                match function {
                    Function::Negate => self.f.ins().fneg(a),
                    Function::Abs => self.f.ins().fabs(a),
                    Function::Sqrt => self.f.ins().sqrt(a),
                    _ => {
                        let (low, high) =
                            (self.f.ins().extractlane(a, 0), self.f.ins().extractlane(a, 1));
                        let (low, high) = (self.call(function, low), self.call(function, high));
                        let both = self.f.ins().splat(PAIR, low);
                        self.f.ins().insertlane(both, high, 1)
                    }
                }
            }
            Step::Test(op, a, b) => {
                let (a, b) = (self.pair(a), self.pair(b));
                self.f.ins().fcmp(relation(op), a, b)
            }
            Step::And(a, b) => {
                let (a, b) = (self.pair(a), self.pair(b));
                self.f.ins().band(a, b)
            }
            Step::Without(a, b) => {
                let (a, b) = (self.pair(a), self.pair(b));
                self.f.ins().band_not(a, b)
            }
            Step::Or(a, b) => {
                let (a, b) = (self.pair(a), self.pair(b));
                self.f.ins().bor(a, b)
            }
            Step::Not(a) => {
                let a = self.pair(a);
                self.f.ins().bnot(a)
            }
            Step::Select { mask, yes, no } => {
                let (mask, yes, no) = (self.pair(mask), self.pair(yes), self.pair(no));
                self.choose(mask, yes, no)
            }
            Step::Const(_) | Step::Fill(_) | Step::Number(_) | Step::Mask(_) => {
                unreachable!("the same in every lane, or read before")
            }
        }
    }
}
