//! Random plans give the same bits compiled, in loops, and lane by lane.

use omen_jit::Jit;
use omen_vm::plan::{
    Arith, Check, Column, Frame, Function, Id, Kernel, Limit, Loops, Number, Plan, Relation, Step,
};
use omen_vm::{LANES, WorldExecutor};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }

    fn pick<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }

    fn number(&mut self) -> f64 {
        let odd = [0.0, -0.0, 5e-324, f64::MAX, f64::INFINITY, f64::NAN, 9_007_199_254_740_992.0];
        match self.below(12) {
            0 => self.pick(&odd),
            1..=4 => self.below(7) as f64 - 3.0,
            _ => (self.next() >> 11) as f64 / (1u64 << 53) as f64 * 8.0 - 4.0,
        }
    }
}

const ARITH: [Arith; 6] = [Arith::Add, Arith::Sub, Arith::Mul, Arith::Div, Arith::Max, Arith::Min];
const RELATIONS: [Relation; 6] =
    [Relation::Lt, Relation::Le, Relation::Gt, Relation::Ge, Relation::Eq, Relation::Ne];
const FUNCTIONS: [Function; 10] = [
    Function::Negate,
    Function::Abs,
    Function::Floor,
    Function::Ceil,
    Function::Round,
    Function::Sqrt,
    Function::Exp,
    Function::Ln,
    Function::NormalCdf,
    Function::NormalIcdf,
];

fn plan(rng: &mut Rng) -> Plan {
    let numbers: Vec<bool> = (0..1 + rng.below(6)).map(|_| rng.below(3) == 0).collect();
    let masks = rng.below(4);
    let mut plan = Plan { numbers, masks, ..Plan::default() };
    let (mut values, mut truths): (Vec<Id>, Vec<Id>) = (Vec::new(), Vec::new());
    let add = |plan: &mut Plan, step: Step| {
        let of = |id: Id| plan.same[id as usize];
        let same = match step {
            Step::Number(at) => plan.numbers[at as usize],
            Step::Mask(_) => false,
            Step::Const(_) | Step::Fill(_) => true,
            Step::Apply(_, a) | Step::Not(a) => of(a),
            Step::Arith(_, a, b)
            | Step::Test(_, a, b)
            | Step::And(a, b)
            | Step::Without(a, b)
            | Step::Or(a, b) => of(a) && of(b),
            Step::Select { mask, yes, no } => of(mask) && of(yes) && of(no),
        };
        plan.steps.push(step);
        plan.same.push(same);
        plan.steps.len() as Id - 1
    };
    for at in 0..plan.numbers.len() {
        values.push(add(&mut plan, Step::Number(at as u32)));
    }
    values.push(add(&mut plan, Step::Const(rng.number().to_bits())));
    truths.push(add(&mut plan, Step::Fill(rng.below(2) == 0)));
    for at in 0..masks {
        truths.push(add(&mut plan, Step::Mask(at as u32)));
    }
    for _ in 0..rng.below(60) {
        let (a, b) = (rng.pick(&values), rng.pick(&values));
        let (p, q) = (rng.pick(&truths), rng.pick(&truths));
        let step = match rng.below(14) {
            0..=6 => Step::Arith(rng.pick(&ARITH), a, b),
            7 => Step::Apply(rng.pick(&FUNCTIONS), a),
            8 | 9 => Step::Test(rng.pick(&RELATIONS), a, b),
            10 => rng.pick(&[Step::And(p, q), Step::Without(p, q), Step::Or(p, q), Step::Not(p)]),
            11 => Step::Const(rng.number().to_bits()),
            _ => Step::Select { mask: p, yes: a, no: b },
        };
        let id = add(&mut plan, step);
        if step.is_mask() { truths.push(id) } else { values.push(id) }
    }
    for _ in 0..rng.below(4) {
        let path = (rng.below(2) == 0).then(|| rng.pick(&truths));
        let limit = if rng.below(4) == 0 { Limit::Whole } else { Limit::Finite };
        plan.checks.push(Check { value: rng.pick(&values), path, limit });
    }
    for _ in 0..rng.below(5) {
        let id = rng.pick(&values);
        plan.columns.push(id);
        if plan.same[id as usize] {
            plan.ones.push(id);
        }
        plan.bits.push(rng.pick(&truths));
    }
    plan
}

#[derive(Clone, Copy)]
enum One {
    Number(f64),
    Truth(bool),
}

/// The meaning of a plan in one lane: what each step gives, and whether every
/// check holds.
fn alone(plan: &Plan, numbers: &[Number<'_>], masks: &[u64], lane: usize) -> (Vec<One>, bool) {
    let mut all: Vec<One> = Vec::new();
    for step in &plan.steps {
        let number = |id: Id| match all[id as usize] {
            One::Number(x) => x,
            One::Truth(_) => panic!("a truth value where a number belongs"),
        };
        let truth = |id: Id| match all[id as usize] {
            One::Truth(x) => x,
            One::Number(_) => panic!("a number where a truth value belongs"),
        };
        all.push(match *step {
            Step::Const(bits) => One::Number(f64::from_bits(bits)),
            Step::Number(at) => One::Number(match numbers[at as usize] {
                Number::One(x) => x,
                Number::All(all) => all[lane],
            }),
            Step::Mask(at) => One::Truth(masks[at as usize] >> lane & 1 == 1),
            Step::Arith(op, a, b) => {
                let (a, b) = (number(a), number(b));
                One::Number(match op {
                    Arith::Add => a + b,
                    Arith::Sub => a - b,
                    Arith::Mul => a * b,
                    Arith::Div => a / b,
                    Arith::Max if a >= b => a,
                    Arith::Min if a <= b => a,
                    Arith::Max | Arith::Min => b,
                })
            }
            Step::Apply(function, a) => One::Number(function.apply(number(a))),
            Step::Test(relation, a, b) => {
                let (a, b) = (number(a), number(b));
                One::Truth(match relation {
                    Relation::Lt => a < b,
                    Relation::Le => a <= b,
                    Relation::Gt => a > b,
                    Relation::Ge => a >= b,
                    Relation::Eq => a == b,
                    Relation::Ne => a != b,
                })
            }
            Step::Fill(value) => One::Truth(value),
            Step::And(a, b) => One::Truth(truth(a) && truth(b)),
            Step::Without(a, b) => One::Truth(truth(a) && !truth(b)),
            Step::Or(a, b) => One::Truth(truth(a) || truth(b)),
            Step::Not(a) => One::Truth(!truth(a)),
            Step::Select { mask, yes, no } => {
                One::Number(if truth(mask) { number(yes) } else { number(no) })
            }
        });
    }
    let holds = plan.checks.iter().all(|check| {
        let reached = check.path.is_none_or(|p| matches!(all[p as usize], One::Truth(true)));
        !reached
            || matches!(all[check.value as usize], One::Number(x) if x.abs() < check.limit.bound())
    });
    (all, holds)
}

/// Every NaN is alike: no result that counts is one.
fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
}

#[test]
fn compiled_plans_give_the_bits_of_each_lane() {
    let jit = Jit::eager();
    if !jit.works() {
        eprintln!("no code generator for this host");
        return;
    }
    let mut failed = 0;
    let cases = 1_500;
    for case in 0..cases {
        let mut rng = Rng(case);
        let plan = plan(&mut rng);
        let columns: Vec<Column> =
            plan.numbers.iter().map(|_| std::array::from_fn(|_| rng.number())).collect();
        let given: Vec<Number<'_>> = plan
            .numbers
            .iter()
            .zip(&columns)
            .map(|(same, all)| if *same { Number::One(all[0]) } else { Number::All(all) })
            .collect();
        let masks: Vec<u64> = (0..plan.masks).map(|_| rng.next()).collect();
        let live = match rng.below(3) {
            0 => u64::MAX,
            1 => 1 << rng.below(LANES),
            _ => rng.next() | 1,
        };
        let lanes: Vec<(Vec<One>, bool)> =
            (0..LANES).map(|lane| alone(&plan, &given, &masks, lane)).collect();
        let expected = (0..LANES).all(|lane| live >> lane & 1 == 0 || lanes[lane].1);
        failed += u64::from(!expected);
        let kernels: [(&str, Box<dyn Kernel>); 2] =
            [("loops", Box::new(Loops(plan.clone()))), ("jit", jit.compile(&plan).unwrap())];
        for (name, kernel) in kernels {
            let mut columns = vec![[7.0; LANES]; plan.columns.len()];
            let (mut ones, mut bits) = (vec![7.0; plan.ones.len()], vec![7; plan.bits.len()]);
            let held = kernel.run(&mut Frame {
                live,
                numbers: &given,
                masks: &masks,
                columns: &mut columns,
                ones: &mut ones,
                bits: &mut bits,
            });
            assert_eq!(held, expected, "case {case}, {name}: {plan:?}");
            if !held {
                continue;
            }
            for (lane, (steps, _)) in lanes.iter().enumerate() {
                let is =
                    |id: Id, got: f64| matches!(steps[id as usize], One::Number(x) if same(x, got));
                for (id, all) in plan.columns.iter().zip(&columns) {
                    assert!(is(*id, all[lane]), "case {case}, {name}, {lane}, {id}: {plan:?}");
                }
                for (id, one) in plan.ones.iter().zip(&ones) {
                    assert!(is(*id, *one), "case {case}, {name}, {lane}, {id}: {plan:?}");
                }
                for (id, word) in plan.bits.iter().zip(&bits) {
                    let got = word >> lane & 1 == 1;
                    let fits = matches!(steps[*id as usize], One::Truth(x) if x == got);
                    assert!(fits, "case {case}, {name}, {lane}, {id}: {plan:?}");
                }
            }
        }
    }
    let spent = jit.spent();
    assert_eq!((spent.compiled, spent.refused), (cases, 0));
    assert!(failed > 100 && failed < cases - 100, "{failed} of {cases} plans failed a check");
}
