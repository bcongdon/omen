//! Lowering, encoding, and what the verifier refuses.

#[path = "../../omen-syntax/tests/common/mod.rs"]
mod common;

use common::{check_format, omn_blocks, programs};
use omen_diag::{Diagnostic, guide, render_human_all};
use omen_mir::{
    Capture, Compiled, Law, Module, Op, Rank, Search, Slot, SourceKind, Theory, Use, Value, XRay,
    check, verify,
};
use omen_types::Rational;
use std::collections::BTreeMap;

fn compile_files(entry: &str, files: &BTreeMap<String, String>) -> Compiled {
    let checked = check(entry, files);
    let shown = render_human_all(&checked.diagnostics, &checked.sources);
    checked.compiled.unwrap_or_else(|| panic!("{entry}\n{shown}"))
}

fn compile(text: &str) -> Compiled {
    compile_files("m.omn", &BTreeMap::from([("m.omn".to_string(), text.to_string())]))
}

fn all() -> Vec<(String, Compiled)> {
    let files: BTreeMap<String, String> = programs().into_iter().collect();
    files.keys().map(|name| (name.clone(), compile_files(name, &files))).collect()
}

fn ops(module: &Module) -> impl Iterator<Item = &Op> {
    module.codes.iter().flat_map(|c| &c.ops)
}

#[test]
fn every_program_lowers_and_round_trips() {
    let files: BTreeMap<String, String> = programs().into_iter().collect();
    // Layout and comments are not part of a program's identity.
    let formatted: BTreeMap<String, String> = files
        .iter()
        .map(|(name, text)| (name.clone(), format!("// moved\n\n{}", check_format(name, text))))
        .collect();
    for (name, compiled) in all() {
        let bytes = compiled.module.encode();
        assert_eq!(Module::decode(&bytes).unwrap(), compiled.module, "{name}");
        assert_eq!(compile_files(&name, &formatted).digest, compiled.digest, "{name}");
        assert_eq!(compiled.module.sites.len(), compiled.locations.len(), "{name}");
        assert!(bytes.len() < 16 << 10, "{name} takes {} bytes", bytes.len());
    }
}

/// Complete examples compile. A fragment on an error card fails as the card says.
#[test]
fn guide_examples_mean_what_they_say() {
    let mut problems = String::new();
    let mut failing = 0;
    for name in guide::names() {
        let card = guide::card(name).unwrap();
        for (index, block) in omn_blocks(card).into_iter().enumerate() {
            let checked = check("m.omn", &BTreeMap::from([("m.omn".to_string(), block.clone())]));
            if checked.compiled.is_none() {
                let shown = render_human_all(&checked.diagnostics, &checked.sources);
                problems += &format!("{name} example {index}:\n{block}\n{shown}\n");
            }
        }
        for block in omn_blocks(&card.replace("```omn\n", "```x\n").replace("omn-fragment", "omn"))
        {
            let checked = check("m.omn", &BTreeMap::from([("m.omn".to_string(), block.clone())]));
            let codes: Vec<&str> = checked
                .diagnostics
                .iter()
                .filter(|d| Diagnostic::is_error(d))
                .map(|d| d.code.as_str())
                .collect();
            // These two show programs that compile and fail when they run.
            let runtime = matches!(name, "E-NUMERIC" | "E-SUPPORT");
            if name.starts_with("E-") && !runtime {
                failing += 1;
                if codes.is_empty() || codes.iter().any(|code| *code != name) {
                    let shown = render_human_all(&checked.diagnostics, &checked.sources);
                    problems += &format!("{name} fragment gives {codes:?}:\n{block}\n{shown}\n");
                }
            }
        }
    }
    assert!(problems.is_empty(), "{problems}");
    assert!(failing > 10, "{failing}");
}

#[test]
fn expected_values_are_part_of_the_digest() {
    let text = |n: u32| {
        compile(&format!("facts \"f\" {{ let x = 3; }} check exact c {{ assert_eq(x, {n}) }}"))
    };
    assert_ne!(text(3).digest, text(4).digest);
    // They are instructions, not sources.
    assert_eq!(text(3).module.sources.len(), 1);
}

#[test]
fn every_graph_validates() {
    let mut graphs = 0;
    for (name, compiled) in all() {
        for root in &compiled.module.roots {
            let graph = compiled.xray(&root.id).unwrap();
            graph.validate().unwrap_or_else(|e| panic!("{name} {}: {e}", root.id));
            let json = serde_json::to_value(&graph).unwrap();
            assert_eq!(serde_json::from_value::<XRay>(json).unwrap(), graph);
            graphs += 1;
        }
    }
    assert!(graphs > 20, "{graphs}");
}

#[test]
fn graph_validation_rejects_broken_graphs() {
    let compiled = all().into_iter().find(|(n, _)| n == "power_contract_composed.omn").unwrap().1;
    let graph = compiled.xray(compiled.report(None).unwrap()).unwrap();
    let broken = |change: &dyn Fn(&mut XRay)| {
        let mut graph = graph.clone();
        change(&mut graph);
        graph.validate().unwrap_err()
    };
    assert!(broken(&|g| g.nodes.push(g.nodes[0].clone())).contains("two nodes"));
    assert!(broken(&|g| g.edges[0].from = "gone".into()).contains("loose end"));
    assert!(
        broken(&|g| {
            let edge = &mut g.edges[0];
            std::mem::swap(&mut edge.from, &mut edge.to);
        })
        .contains("points backward")
    );
    assert!(broken(&|g| g.roots[0] = "gone".into()).contains("has no node"));
    assert!(broken(&|g| g.edges.clear()).contains("reach no root"));
    assert!(broken(&|g| g.nodes[30].provenance.push("gone".into())).contains("which has no node"));
}

#[test]
fn comparisons_keep_the_theory_apart_from_the_rule() {
    let compiled = all().into_iter().find(|(n, _)| n == "01_newcomb.omn").unwrap().1;
    let module = &compiled.module;
    let theories: Vec<Theory> = module.comparisons.iter().map(|c| c.theory).collect();
    // Once in the checks and once in the reports.
    let each = [Theory::Cdt, Theory::Edt, Theory::Fdt];
    assert_eq!(theories, [each, each].concat());
    for comparison in &module.comparisons {
        assert_eq!((comparison.acts.len(), comparison.shadows.len()), (1, 1));
        assert_eq!(comparison.search, Search::Tables);
    }
    assert_eq!(module.policies[0].id, "01_newcomb.Pick");
    let ranks: Vec<&Op> = ops(module).filter(|op| matches!(op, Op::Rank(_))).collect();
    assert_eq!(ranks, [&Op::Rank(Rank::ExpectedUtility); 6]);
}

#[test]
fn grids_and_tail_shares_are_operands() {
    let compiled = compile(
        "policy Sell(price: Rat) -> Bool { false } let quote = guess(1.5, \"quote\");
        fn rule(t: Rat, price: Rat) -> Bool { price > t }
        fn gain() -> Rat { if decide @ now Sell(quote) { quote } else { 0 } }
        report r = under(CDT, CVaR(guess(0.1, \"tail\")), Grid(Sell, [0, 1], rule), gain());",
    );
    assert!(matches!(compiled.module.comparisons[0].search, Search::Grid { .. }));
    assert!(ops(&compiled.module).any(|op| *op == Op::Rank(Rank::CVaR)));
}

#[test]
fn draws_keep_their_namespace() {
    let files = BTreeMap::from([
        (
            "runs/a.omn".to_string(),
            "import \"../lib/sea.omn\" as sea; report r = sea.swell() && sea.plain();".to_string(),
        ),
        (
            "lib/sea.omn".to_string(),
            "pub stochastic fn swell() -> Bool { sample(\"k\", Bernoulli(1), latent) }
            pub fn plain() -> Bool { sample(\"k\", Bernoulli(1), latent) }"
                .to_string(),
        ),
    ]);
    let compiled = compile_files("runs/a.omn", &files);
    let space = |name: &str| {
        let code = compiled.module.codes.iter().find(|c| c.name == name).unwrap();
        code.namespace.clone()
    };
    assert_eq!(space("lib.sea.swell"), "lib/sea.omn::swell");
    assert_eq!(space("lib.sea.plain"), "lib/sea.omn");
}

#[test]
fn normal_updates_and_priors_lower() {
    let compiled = compile(
        "data Xs: List<Real>; provide Xs = [2];
        enum Mix { Low, High }
        let weights = guess(simplex([1 / 3, 2 / 3]), \"illustrative prior\");
        fn posterior() -> Dist<Real> { let q = Normal(0, 1); update q from Xs using Normal(1) }
        report mu = mean(posterior());
        report mass = probability(assume_prior(Mix, weights, scenario(Mix) == High));",
    );
    let module = &compiled.module;
    assert!(ops(module).any(|op| matches!(op, Op::Update(Law::Normal, _))));
    assert!(ops(module).any(|op| matches!(op, Op::Prior(..))));
    let fixture = module.hooks[0].fixture.unwrap();
    assert!(matches!(&module.constants[fixture.index()], Value::List(items) if items.len() == 1));
}

#[test]
fn compare_actions_is_under_cdt() {
    let program = |call: &str| {
        format!(
            "enum Act {{ Go, Stay }} policy P(v: Unit) -> Act {{ Stay }}
            fn rule(t: Int, v: Unit) -> Act {{ if t == 0 {{ Go }} else {{ Stay }} }}
            fn world() -> Rat {{ if decide @ now P(()) == Go {{ 1 }} else {{ 0 }} }}
            report r = {call}EU, P, world());
            report g = best({call}EU, Grid(P, [0, 1], rule), world()));"
        )
    };
    let short = compile(&program("compare_actions(")).module;
    let long = compile(&program("under(CDT, ")).module;
    assert_eq!(short, long);
}

#[test]
fn credal_sets_lower_with_the_last_axis_fastest() {
    let compiled = compile(
        "enum Mix { Low, High } enum Market { Up, Down, Flat }
        credal C(Mix, Market) because \"records\" { (High, Down) >= 1 / 4, (Low, Flat) == 0 }
        policy P(v: Unit) -> Bool { false }
        fn win() -> Rat {
            if decide @ now P(()) == (scenario(Mix) == High && scenario(Market) == Up) { 1 } else { 0 }
        }
        report r = best(under(CDT, EAdmissible(C), P, win()));",
    );
    let module = &compiled.module;
    let credal = &module.credals[0];
    assert_eq!(credal.id, "m.C");
    assert_eq!(module.sources[credal.source.index()].kind, SourceKind::Guess);
    let axes: Vec<&str> = credal.axes.iter().map(|a| &*module.axes[a.index()].id).collect();
    assert_eq!(axes, ["m.Mix", "m.Market"]);
    let ones = |cell: usize| {
        let mut row = vec![Rational::ZERO; 6];
        row[cell] = Rational::ONE;
        row
    };
    assert_eq!(credal.bounds[0].coefficients, ones(4));
    assert_eq!(credal.bounds[0].constant, Rational::new(-1, 4).unwrap());
    assert_eq!(credal.bounds[1].coefficients, ones(2));
    assert!(credal.bounds[1].equal && !credal.bounds[0].equal);
    assert!(ops(module).any(|op| matches!(op, Op::Rank(Rank::EAdmissible(Some(_))))));
}

/// The inner step is guarded by the outer one, whose sources it must carry.
#[test]
fn a_nested_fold_keeps_the_sources_of_its_guard() {
    let compiled = compile(
        r#"data Holidays: List<Date>;
provide Holidays = [date("2030-01-07")];
let start = date("2030-01-01");
let end = guess(date("2030-02-01"), "horizon");
report r = fold(weekdays(start, end, [Mon, Thu]), 0, |n, day| {
    let open = fold(Holidays, true, |ok, slot| ok && slot != day);
    if open { n + 1 } else { n }
});"#,
    );
    let graph = compiled.xray(&compiled.module.roots[0].id).unwrap();
    graph.validate().unwrap();
}

// ---- the verifier ----------------------------------------------------------

const RESOURCES: &str = "unit Share; linear struct Lot { shares: Share, basis: USD }
fn grant() -> Lot { Lot { shares: 1.Share, basis: 2.USD } }
fn sell(l: Lot) -> USD { let Lot { shares, basis } = l; shares * (2.USD / 1.Share) - basis }
fn use_it(late: Bool) -> USD {
    let l = grant();
    let seen = peek(l).basis;
    if late { sell(l) } else { sell(l) + seen }
}
enum Act { Go, Stay }
policy P(view: Bool) -> Act { Stay }
fn world(x: Rat) -> Rat { if decide @ now P(true) == Go { x } else { 0 } }
report r = use_it(true);
report c = { let x = 2; under(FDT, EU, P, world(x)) };";

fn refused(change: impl Fn(&mut Module), why: &str) {
    let mut module = compile(RESOURCES).module;
    change(&mut module);
    let problems = verify::module(&module).expect_err("the change went unnoticed").join("\n");
    assert!(problems.contains(why), "wanted `{why}`:\n{problems}");
}

fn code<'m>(module: &'m mut Module, name: &str) -> &'m mut omen_mir::Code {
    module.codes.iter_mut().find(|c| c.name == name).unwrap()
}

fn find(code: &omen_mir::Code, test: fn(&Op) -> bool) -> usize {
    code.ops.iter().position(test).unwrap()
}

#[test]
fn the_verifier_tracks_resources() {
    let moves = |op: &Op| matches!(op, Op::Move(_));
    refused(
        |m| {
            let code = code(m, "m.use_it");
            let at = find(code, moves);
            let Op::Move(slot) = code.ops[at] else { unreachable!() };
            code.ops[at] = Op::Copy(slot);
        },
        "copies a resource",
    );
    refused(
        |m| {
            // One branch keeps the lot.
            let code = code(m, "m.use_it");
            let at = find(code, moves);
            code.ops[at] = Op::Const(omen_mir::ConstId(0));
            code.ops[at + 1] = Op::Mark(omen_mir::SourceId(0));
        },
        "holds a resource on one path only",
    );
    refused(
        |m| {
            // Read after the last move.
            let code = code(m, "m.sell");
            let at = find(code, moves);
            code.ops.insert(at + 1, Op::Peek(Slot(0)));
        },
        "the slot is empty",
    );
    refused(
        |m| {
            let code = code(m, "m.grant");
            code.ops.push(Op::Drop);
            code.ops.push(Op::Const(omen_mir::ConstId(0)));
        },
        "discards a resource",
    );
}

#[test]
fn replayed_models_capture_only_plain_values() {
    refused(
        |m| {
            let model = m.comparisons[0].model;
            let block = &mut m.codes[model.index()];
            assert_eq!(block.captures.len(), 1);
            let Capture { inner, .. } = block.captures[0];
            block.slots[inner.index()] = Use::Linear;
        },
        "captures a resource",
    );
}

#[test]
fn the_verifier_checks_structure() {
    let jump = |op: &Op| matches!(op, Op::JumpUnless(_));
    refused(
        |m| {
            let code = code(m, "m.use_it");
            let at = find(code, jump);
            code.ops[at] = Op::JumpUnless(0);
        },
        "jumps to 0",
    );
    refused(
        |m| code(m, "m.sell").ops = vec![Op::Const(omen_mir::ConstId(0))],
        "still holds a resource at the end",
    );
    refused(|m| code(m, "m.grant").ops.insert(0, Op::Now), "extra values");
    refused(|m| code(m, "m.grant").ops.insert(0, Op::Not), "stack is empty");
    refused(|m| code(m, "m.grant").stack += 1, "different stack");
    refused(
        |m| {
            let last = m.codes.len() as u32;
            code(m, "m.grant").ops[0] = Op::Call(omen_mir::CodeId(last - 1));
        },
        "not earlier",
    );
    refused(
        |m| {
            let code = code(m, "m.grant");
            let end = code.ops.len() as u32;
            code.ops.insert(0, Op::Jump(end + 1));
        },
        "unreachable",
    );
    refused(|m| m.comparisons[0].acts.clear(), "wrong policy sites");
    refused(|m| m.policies[0].natural = omen_mir::CodeId(999), "malformed");
    refused(|m| m.sites[1] = m.sites[0].clone(), "two sites");
    refused(|m| m.format += 1, "format");
}

/// A module may come from anywhere, so no input may crash the decoder.
#[test]
fn corrupt_bytes_never_panic() {
    for (name, compiled) in all() {
        let bytes = compiled.module.encode();
        for at in 0..bytes.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut bad = bytes.clone();
                bad[at] ^= flip;
                // Text changes may still verify. Anything accepted must be stable.
                if let Ok(module) = Module::decode(&bad) {
                    assert_eq!(Module::decode(&module.encode()).unwrap(), module, "{name}");
                }
            }
            assert!(Module::decode(&bytes[..at]).is_err(), "{name} cut at {at}");
        }
    }
}

/// One of everything an instruction can index or take apart.
const INDEXED: &str = "type Small = Int where self <= 3;
struct Pair { a: Int, b: Int }
enum Mix { Low, High }
credal C(Mix) because \"records\" { High >= 1 / 4 }
policy P(v: Unit) -> Bool { false }
fn narrow(x: Int) -> Bool { match Small.check(x) { Some(_) => true, None => false } }
fn parts() -> Int { let p = Pair { a: 1, b: 2 }; let (x, y) = (p.a, p.b); x + y }
fn deep() -> Int { match (1, Some(2)) { (x, Some(y)) => x + y, (x, _) => x } }
fn flip() -> Bool { sample(\"k\", Bernoulli(guess(0.5, \"coin\")), latent) }
fn mixed() -> Rat { if decide @ now P(()) && scenario(Mix) == High { 1 } else { 0 } }
let weights = guess(simplex([1 / 3, 2 / 3]), \"illustrative prior\");
report a = narrow(parts() + deep()) && flip();
report b = probability(assume_prior(Mix, weights, scenario(Mix) == High));
report c = best(under(CDT, EAdmissible(C), P, mixed()));";

/// Instruction tables that each break one thing the machine relies on.
#[test]
fn the_verifier_refuses_what_would_break_the_machine() {
    use omen_mir::{AxisId, CodeId, ConstId, Layout, TypeId};
    type Change = fn(&mut Module);
    fn replace(m: &mut Module, name: &str, from: fn(&Op) -> bool, to: fn(&mut Op)) {
        let code = code(m, name);
        let at = find(code, from);
        to(&mut code.ops[at]);
    }
    fn constant(m: &mut Module, value: Value) {
        m.constants[0] = value;
    }
    fn number(n: i64) -> Value {
        Value::Number(Rational::int(n))
    }
    fn later_predicate(m: &mut Module) {
        // A predicate that is the very code that narrows.
        let own = m.codes.iter().position(|c| c.name == "m.narrow").unwrap();
        for ty in &mut m.types {
            if let Layout::Refined { predicate, .. } = &mut ty.layout {
                *predicate = CodeId(own as u32);
            }
        }
    }
    let cases: [(Change, &str); 15] = [
        (
            |m| {
                replace(
                    m,
                    "report:m.b#value/arg0",
                    |op| matches!(op, Op::Prior(..)),
                    |op| {
                        let Op::Prior(axis, ..) = op else { unreachable!() };
                        *axis = AxisId(7);
                    },
                )
            },
            "no such scenario",
        ),
        (
            |m| {
                replace(
                    m,
                    "m.narrow",
                    |op| matches!(op, Op::Narrow(_)),
                    |op| {
                        *op = Op::Narrow(TypeId(999));
                    },
                )
            },
            "no such type",
        ),
        (later_predicate, "predicate that is not earlier"),
        (
            |m| {
                replace(
                    m,
                    "m.parts",
                    |op| matches!(op, Op::Unpack(_)),
                    |op| {
                        *op = Op::Unpack(vec![Use::Free; 3]);
                    },
                )
            },
            "another number of parts",
        ),
        (
            |m| replace(m, "m.parts", |op| matches!(op, Op::Field(_)), |op| *op = Op::Field(2)),
            "no such field",
        ),
        (
            |m| {
                replace(
                    m,
                    "m.deep",
                    |op| matches!(op, Op::Test { .. }),
                    |op| {
                        let Op::Test { path, .. } = op else { unreachable!() };
                        *path = vec![5];
                    },
                )
            },
            "no such part",
        ),
        (|m| constant(m, Value::Law(Law::Beta, vec![number(1)])), "a constant law"),
        (
            |m| constant(m, Value::Law(Law::UniformInt, vec![number(2), number(1)])),
            "a constant law",
        ),
        (
            |m| constant(m, Value::List(vec![Value::Law(Law::Categorical, vec![])])),
            "a constant law",
        ),
        (|m| constant(m, Value::Date(i64::MIN)), "a constant date"),
        (|m| m.keys.push(None), "the key table has the wrong length"),
        (|m| code(m, "m.flip").namespace = "omen/sensor:town".into(), "reserved namespace"),
        (
            |m| {
                m.credals[0].axes = vec![AxisId(7)];
                m.credals[0].bounds.clear();
            },
            "credal set",
        ),
        (
            |m| {
                let code = code(m, "m.parts");
                code.ops = vec![Op::Const(ConstId(0)), Op::Law(Law::Beta, 1)];
            },
            "another number of parameters",
        ),
        (
            |m| {
                // The number of parts follows a value through a local.
                let code = code(m, "m.parts");
                let field = find(code, |op| matches!(op, Op::Field(_)));
                assert!(matches!(code.ops[field - 1], Op::Copy(_)));
                code.ops[field] = Op::Unpack(vec![Use::Free]);
            },
            "another number of parts",
        ),
    ];
    for (change, why) in cases {
        let mut module = compile(INDEXED).module;
        change(&mut module);
        let problems = verify::module(&module).expect_err(why).join("\n");
        assert!(problems.contains(why), "wanted `{why}`:\n{problems}");
    }
}

#[test]
fn a_fold_that_ignores_its_item_keeps_the_items_sources() {
    compile(
        r#"
fn count() -> Int {
    fold([sample("x", Bernoulli(guess(0.5, "w")), now)], 0, |n, _| n + 1)
}
fn gated() -> Int {
    if sample("y", Bernoulli(guess(0.5, "w")), now) { fold([0], 0, |n, _| n) } else { 0 }
}
report a = count();
report b = gated();
"#,
    );
}
