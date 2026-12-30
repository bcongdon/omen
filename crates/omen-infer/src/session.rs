//! Turns a request into a checked program with frozen inputs.

use crate::engine::{Engine, Shared};
use crate::snapshot::{self, Bound, check_options};
use crate::{DEFAULT_AS_OF, DEFAULT_WORLDS, Files, Host, Options};
use omen_diag::{Code, Diagnostic, Op, Phase, SourceMap, Span};
use omen_mir::{Compiled, HookId};
use omen_types::parse_date;
use omen_vm::{Bank, Fault, Inputs, Kernels, Mode, Program, Val};

/// Seed, date and size of a run.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub as_of: i64,
    pub seed: u64,
    pub worlds: u64,
    pub allow_unused_data: bool,
    /// Skip sensitivity trials while retaining the main ranking.
    pub no_sweeps: bool,
}

impl Settings {
    /// # Errors
    /// Returns E-REQUEST for a malformed or misplaced option.
    pub fn read(op: Op, options: &Options, data: bool) -> Result<Settings, Box<Diagnostic>> {
        check_options(op, options, data)?;
        let day = options.as_of.as_deref().unwrap_or(DEFAULT_AS_OF);
        let seed = options.seed.as_deref().unwrap_or("0");
        Ok(Settings {
            as_of: parse_date(day).ok_or_else(|| bad("asOf"))?,
            seed: seed.parse().map_err(|_| bad("seed"))?,
            worlds: options.worlds.unwrap_or(DEFAULT_WORLDS),
            allow_unused_data: options.allow_unused_data,
            no_sweeps: options.no_sweeps,
        })
    }
}

fn bad(option: &str) -> Box<Diagnostic> {
    let message = format!("The option `{option}` is not valid.");
    Box::new(Diagnostic::new(Code::ERequest, message).context("option", option))
}

pub struct Session {
    pub compiled: Compiled,
    pub program: Program,
    pub sources: SourceMap,
    /// For simulation. An exact root swaps the mode.
    pub inputs: Inputs,
    pub bound: Bound,
    pub settings: Settings,
    /// Warnings from checking and from data.
    pub warnings: Vec<Diagnostic>,
}

impl Session {
    /// Checks the program, validates its guards, then freezes the data that the
    /// wanted roots read.
    ///
    /// # Errors
    /// Returns every diagnostic found, warnings included.
    pub fn open(
        entry: &str,
        files: &Files,
        settings: Settings,
        data: &[serde_json::Value],
        host: &Host<'_>,
        wanted: impl Fn(&Compiled) -> Result<Vec<String>, Box<Diagnostic>>,
    ) -> Result<Session, Vec<Diagnostic>> {
        let checked = match host.store {
            Some(store) => crate::keep::check(entry, files, store),
            None => omen_mir::check(entry, files),
        };
        let mut warnings = checked.diagnostics;
        let Some(compiled) = checked.compiled else { return Err(warnings) };
        let wanted = match wanted(&compiled) {
            Ok(wanted) => wanted,
            Err(problem) => {
                warnings.push(*problem);
                return Err(warnings);
            }
        };
        let program = Program::new(compiled.module.clone());
        let module = &program.module;
        let mut inputs = Inputs {
            now: settings.as_of,
            seed: settings.seed,
            mode: Mode::Sampled,
            data: vec![None; module.hooks.len()],
        };
        let mut problems = Vec::new();
        let bound = {
            let shared = Shared::default();
            let engine = Engine::new(&program, &inputs, 1, &shared);
            for (index, guard) in module.guards.iter().enumerate() {
                let require = &compiled.typed.program.requires[index];
                let path = &compiled.typed.program.module(require.module).path;
                let message = match engine.machine().call(*guard, &[]) {
                    Ok(Val::Bool(true)) => continue,
                    Ok(_) => "This program requires a condition that the run date breaks.",
                    Err(fault) => &fault.message.clone(),
                };
                let mut problem = Diagnostic::new(Code::EData, message)
                    .context("asOf", omen_types::show_date(settings.as_of));
                if let Some(file) = checked.sources.get(path) {
                    problem = problem.at(file, require.value.span, "not true on this date");
                }
                problems.push(problem);
            }
            let roots = module.roots.iter().filter(|r| wanted.contains(&r.id));
            let hooks = roots.flat_map(|r| &program.facts[r.code.index()].hooks);
            let hooks: Vec<HookId> = hooks.map(|h| HookId(*h)).collect();
            let refine = |predicate, value: Val| {
                let result = engine.machine().call(predicate, &[value]);
                result.map(|v| v == Val::Bool(true)).map_err(|fault| fault.message)
            };
            let unused = settings.allow_unused_data;
            snapshot::bind(module, &hooks, settings.as_of, data, unused, &refine)
        };
        let bound = match bound {
            Ok(bound) if problems.is_empty() => bound,
            other => {
                warnings.append(&mut problems);
                warnings.extend(other.err().into_iter().flatten());
                return Err(warnings);
            }
        };
        inputs.data = bound.values.clone();
        warnings.extend(bound.warnings.iter().cloned());
        let sources = checked.sources;
        Ok(Session { compiled, program, sources, inputs, bound, settings, warnings })
    }

    /// Rows of repeatable calls for every root of this session.
    pub fn bank<'s>(&'s self, host: &Host<'s>) -> Option<Bank<'s>> {
        host.reuse.then(|| Bank::new(&self.program, &self.inputs, host.store))
    }

    /// Compiled code for groups of worlds, shared by every root.
    pub fn kernels<'s>(&'s self, host: &Host<'s>) -> Kernels<'s> {
        Kernels::new(&self.program, host.executor)
    }

    pub fn as_of(&self) -> String {
        omen_types::show_date(self.settings.as_of)
    }

    /// Locates a fault at its site, or else at the root that met it.
    pub fn diagnostic(&self, fault: &Fault, root: &str, stratum: &[String]) -> Diagnostic {
        let mut d = Diagnostic::in_phase(fault.code, fault.phase, &fault.message);
        d.context.extend(fault.context.clone());
        d.context.insert("root".into(), root.into());
        if !stratum.is_empty() {
            d.context.insert("stratum".into(), stratum.join(", "));
        }
        let place = |site: omen_mir::SiteId| {
            let at = &self.compiled.locations[site.index()];
            Some((self.sources.get(&at.file)?, Span::new(at.start, at.end)))
        };
        if let Some((file, span)) = fault.site.and_then(place) {
            d = d.at(file, span, "here");
            d.context.insert("site".into(), self.site(fault.site));
        } else if let Some((file, span)) = self.root_span(root) {
            d = d.at(file, span, "while running this");
        }
        if let Some((file, span)) = fault.other.and_then(place) {
            d = d.related(file, span, "first used here");
        }
        d
    }

    fn site(&self, site: Option<omen_mir::SiteId>) -> String {
        site.map(|s| self.program.module.sites[s.index()].clone()).unwrap_or_default()
    }

    /// Attaches a root to a diagnostic about its result.
    pub fn about(&self, code: Code, phase: Phase, message: String, root: &str) -> Diagnostic {
        let d = Diagnostic::in_phase(code, phase, message).context("root", root);
        match self.root_span(root) {
            Some((file, span)) => d.at(file, span, "this one"),
            None => d,
        }
    }

    fn root_span(&self, root: &str) -> Option<(&omen_diag::SourceFile, Span)> {
        let program = &self.compiled.typed.program;
        let root = program.roots.iter().find(|r| r.id == root)?;
        Some((self.sources.get(&program.module(root.module).path)?, root.span))
    }
}
