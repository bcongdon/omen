//! Compiles the numeric plans of a simulation for the processor at hand.
//!
//! [`Jit`] runs groups of worlds like `Soa64`, and gives each
//! [`Plan`](omen_vm::plan::Plan) to Cranelift instead of walking it. One pass
//! over the lanes, two at a time, does all steps of a plan, so a number stays in
//! its register from one step to the next. Every step is the one strict IEEE
//! operation that the plan names. Nothing is reordered or fused, and functions
//! such as `exp` are calls to the ones that the interpreter uses. A plan that
//! does not compile, and all of them on a host without a code generator, runs
//! in the interpreter's loops.
//!
//! Running generated code takes `unsafe`. `docs/invariants.md` lists the few other places.

mod lower;

use cranelift_codegen::ir::AbiParam;
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, default_libcall_names};
use omen_vm::plan::{Column, Frame, Kernel, Loops, Number, PORTS, Plan};
use omen_vm::{LANES, WorldExecutor};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Groups of 64 worlds with compiled numeric code.
pub struct Jit {
    /// `None` where Cranelift has no code for the host.
    target: Option<OwnedTargetIsa>,
    patience: u32,
    compiled: AtomicU64,
    refused: AtomicU64,
    nanos: AtomicU64,
}

/// What compiling took so far.
#[derive(Clone, Copy, Debug)]
pub struct Spent {
    pub compiled: u64,
    /// Plans that run in loops instead.
    pub refused: u64,
    pub time: Duration,
}

impl Default for Jit {
    fn default() -> Self {
        Jit::new()
    }
}

impl Jit {
    pub fn new() -> Jit {
        Jit {
            target: target(),
            patience: 64,
            compiled: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            nanos: AtomicU64::new(0),
        }
    }

    /// Compiles whatever it can at once, for tests.
    pub fn eager() -> Jit {
        Jit { patience: 1, ..Jit::new() }
    }

    /// Whether it has code for this host.
    pub fn works(&self) -> bool {
        self.target.is_some()
    }

    pub fn spent(&self) -> Spent {
        Spent {
            compiled: self.compiled.load(Relaxed),
            refused: self.refused.load(Relaxed),
            time: Duration::from_nanos(self.nanos.load(Relaxed)),
        }
    }
}

impl WorldExecutor for Jit {
    fn name(&self) -> &'static str {
        "jit"
    }

    fn width(&self) -> usize {
        LANES
    }

    fn compile(&self, plan: &Plan) -> Option<Box<dyn Kernel>> {
        let start = Instant::now();
        let machine = self.target.as_ref().and_then(|target| Compiled::new(plan, target));
        self.nanos.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        Some(match machine {
            Some(compiled) => {
                self.compiled.fetch_add(1, Relaxed);
                Box::new(compiled)
            }
            None => {
                self.refused.fetch_add(1, Relaxed);
                Box::new(Loops(plan.clone()))
            }
        })
    }

    fn patience(&self) -> u32 {
        self.patience
    }

    fn note(&self) -> String {
        let Spent { compiled, refused, time } = self.spent();
        let time = time.as_secs_f64() * 1e3;
        format!("{compiled} plans compiled in {time:.1} ms, {refused} left in loops")
    }
}

/// Code generation for this processor, or `None` if there is none.
fn target() -> Option<OwnedTargetIsa> {
    let mut flags = settings::builder();
    let all = [
        ("opt_level", "speed"),
        // Calls and addresses may be anywhere.
        ("use_colocated_libcalls", "false"),
        ("is_pic", "false"),
        ("enable_verifier", "true"),
    ];
    for (name, value) in all {
        flags.set(name, value).ok()?;
    }
    let target = cranelift_native::builder().ok()?.finish(settings::Flags::new(flags)).ok()?;
    (target.pointer_bits() == 64).then_some(target)
}

/// What the code reads and writes, by address. The order of the fields is part
/// of the code, see [`lower`].
#[repr(C)]
struct Raw {
    /// The bits of a number, or the address of a column.
    numbers: *const u64,
    masks: *const u64,
    columns: *mut Column,
    ones: *mut f64,
    bits: *mut u64,
    live: u64,
}

/// Gives zero if every check held.
type Entry = unsafe extern "C" fn(*const Raw) -> u64;

struct Compiled {
    entry: Entry,
    /// Owns the code. Its pages are not writable any more.
    module: ManuallyDrop<JITModule>,
    plan: Plan,
}

// SAFETY: after `new` nothing changes the module, and nothing reads it before
// `drop`. The code is immutable and only touches its argument and its own stack.
unsafe impl Send for Compiled {}
// SAFETY: as above.
unsafe impl Sync for Compiled {}

impl Compiled {
    fn new(plan: &Plan, target: &OwnedTargetIsa) -> Option<Compiled> {
        let builder = JITBuilder::with_isa(target.clone(), default_libcall_names());
        let mut module = JITModule::new(builder);
        let mut context = module.make_context();
        let host = module.target_config();
        context.func.signature.params.push(AbiParam::new(host.pointer_type()));
        context.func.signature.returns.push(AbiParam::new(lower::WORD));
        let mut frontend = FunctionBuilderContext::new();
        let builder = FunctionBuilder::new(&mut context.func, &mut frontend);
        lower::plan(builder, plan, host);
        let mut make = || {
            let signature = &context.func.signature;
            let id = module.declare_function("region", Linkage::Local, signature).ok()?;
            module.define_function(id, &mut context).ok()?;
            module.finalize_definitions().ok()?;
            Some(id)
        };
        let made = make();
        let module = ManuallyDrop::new(module);
        let Some(id) = made else {
            // SAFETY: no pointer into its memory was ever taken.
            unsafe { ManuallyDrop::into_inner(module).free_memory() };
            return None;
        };
        let address = module.get_finalized_function(id);
        // SAFETY: the function has the signature of `Entry`, which `lower::plan`
        // builds, under the convention of the host's C.
        let entry = unsafe { std::mem::transmute::<*const u8, Entry>(address) };
        Some(Compiled { entry, module, plan: plan.clone() })
    }
}

impl Drop for Compiled {
    fn drop(&mut self) {
        // SAFETY: `entry` is private and lives as long as this, so nobody runs
        // the code or can call it later. The module is taken only here.
        unsafe { ManuallyDrop::take(&mut self.module).free_memory() };
    }
}

impl Kernel for Compiled {
    fn run(&self, frame: &mut Frame<'_>) -> bool {
        assert!(frame.fits(&self.plan), "a frame for another plan");
        let mut numbers = [0; PORTS];
        for (out, number) in numbers.iter_mut().zip(frame.numbers) {
            *out = match number {
                Number::One(x) => x.to_bits(),
                Number::All(all) => all.as_ptr() as u64,
            };
        }
        let raw = Raw {
            numbers: numbers.as_ptr(),
            masks: frame.masks.as_ptr(),
            columns: frame.columns.as_mut_ptr(),
            ones: frame.ones.as_mut_ptr(),
            bits: frame.bits.as_mut_ptr(),
            live: frame.live,
        };
        // SAFETY: the frame has as many numbers, masks and results as the plan,
        // each number of the kind it says, and those are all that the code
        // touches. The results are borrowed for writing and overlap nothing.
        unsafe { (self.entry)(&raw) == 0 }
    }
}
