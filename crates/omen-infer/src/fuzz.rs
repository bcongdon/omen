//! A way into the engine for a module that did not come from the compiler.

use crate::{engine, snapshot};
use omen_vm::{Inputs, Mode, Program};

/// Runs every root of a verified module for a few worlds, so that fuzzing can
/// reach the machine and the engine from a decoded module. Faults are expected.
pub fn execute(module: omen_mir::Module, worlds: u64) {
    let program = Program::new(module);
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
            for leaf in 0..worlds {
                machine.enter(if mode == Mode::Exact { 0 } else { leaf as i64 });
                if machine.call(root.code, &[]).is_err() {
                    break;
                }
                if mode == Mode::Exact && !machine.tape.advance() {
                    break;
                }
            }
        }
    }
}
