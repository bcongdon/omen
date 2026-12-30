//! A way into the engine for a module that did not come from the compiler.

use crate::{engine, snapshot};
use omen_mir::CodeId;
use omen_vm::plan::{Kernel, Loops, Plan};
use omen_vm::{
    Inputs, Kernels, LANES, Machine, Mode, Num, Program, Run, Val, WorldExecutor, codec, each,
};

/// Lanes that compile whatever they can at once.
struct Eager;

impl WorldExecutor for Eager {
    fn name(&self) -> &'static str {
        "eager"
    }

    fn width(&self) -> usize {
        LANES
    }

    fn compile(&self, plan: &Plan) -> Option<Box<dyn Kernel>> {
        Some(Box::new(Loops(plan.clone())))
    }

    fn patience(&self) -> u32 {
        1
    }
}

/// Runs every root of a verified module for a few worlds, so that fuzzing can
/// reach the machine and the engine from a decoded module. Faults are expected.
pub fn execute(module: omen_mir::Module, worlds: u64) {
    execute_on(module, worlds, &Eager);
}

/// [`execute`] with an executor whose compiled code is to be tried.
pub fn execute_on(module: omen_mir::Module, worlds: u64, executor: &dyn WorldExecutor) {
    let program = Program::new(module);
    let kernels = Kernels::new(&program, executor);
    let module = &program.module;
    let as_of = 21_915;
    let mut inputs =
        Inputs { now: as_of, seed: 0, mode: Mode::Sampled, data: vec![None; module.hooks.len()] };
    let shared = engine::Shared::default();
    let values = {
        let engine = engine::Engine::new(&program, &inputs, 1, &shared);
        for guard in &module.guards {
            if !matches!(engine.machine().call(*guard, &[]), Ok(omen_vm::Val::Bool(true))) {
                return;
            }
        }
        let hooks = module.roots.iter().flat_map(|r| &program.facts[r.code.index()].hooks);
        let hooks: Vec<_> = hooks.map(|h| omen_mir::HookId(*h)).collect();
        let refine = |predicate, value| {
            let result = engine.machine().call(predicate, &[value]);
            result.map(|v| v == omen_vm::Val::Bool(true)).map_err(|fault| fault.message)
        };
        match snapshot::bind(module, &hooks, as_of, &[], false, &refine) {
            Ok(bound) => bound.values,
            Err(_) => return,
        }
    };
    inputs.data = values;
    for mode in [Mode::Exact, Mode::Sampled] {
        inputs.mode = mode;
        let shared = engine::Shared::default();
        let engine = engine::Engine::new(&program, &inputs, worlds, &shared);
        for root in &program.module.roots {
            let mut machine = engine.machine();
            let mut alone = Vec::new();
            for leaf in 0..worlds {
                machine.enter(if mode == Mode::Exact { 0 } else { leaf as i64 });
                let result = machine.call(root.code, &[]);
                let failed = result.is_err();
                alone.push(result.map(|value| (value, machine.weight())));
                if failed {
                    break;
                }
                if mode == Mode::Exact && !machine.tape.advance() {
                    break;
                }
            }
            if mode == Mode::Sampled {
                together(&mut engine.machine(), root.code, &alone);
                let mut compiled = engine.machine();
                compiled.set_kernels(Some(&kernels));
                // The first round makes regions and later ones meet them.
                (0..3).for_each(|_| together(&mut compiled, root.code, &alone));
            }
        }
    }
}

/// Runs the same worlds as one group, which either gives what each gave alone
/// or refuses. It never hides a fault.
fn together(machine: &mut Machine<'_>, code: CodeId, alone: &[Run<(Val, Num)>]) {
    let live = machine.enter_lanes(0, alone.len().min(LANES));
    let Ok(values) = machine.call_lanes(code, &[], live) else { return };
    for lane in each(live) {
        let got = (values.lane(lane), machine.on(lane, |machine| machine.weight()));
        let same = match &alone[lane] {
            Ok((value, weight)) => alike(value, &got.0) && *weight == got.1,
            Err(_) => false,
        };
        assert!(same, "world {lane} gave {got:?} in a group and {:?} alone", alone[lane]);
    }
}

/// Values without a stored form, such as a comparison, have only their text.
fn alike(a: &Val, b: &Val) -> bool {
    codec::same(a, b) || !codec::put(a, &mut Vec::new()) && format!("{a:?}") == format!("{b:?}")
}
