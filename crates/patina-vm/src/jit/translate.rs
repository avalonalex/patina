//! Fragments, made by Cranelift. This file and those of its modules, which
//! translate bytecode, are the only ones that name it, and they have no `unsafe`
//! code: what they make is bytes, which `code_memory` installs.

use super::{Fragment, helpers};
use cranelift_codegen::binemit::Reloc;
use cranelift_codegen::ir::types::I64;
use cranelift_codegen::ir::{
    self, AbiParam, InstBuilder, MemFlagsData, Signature, UserFuncName, Value,
};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::{Context, FinalizedRelocTarget};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use patina_core::{BarrierKind, GcAttrs, PollKind, WatermarkKind};
use std::panic::{AssertUnwindSafe, catch_unwind};

mod body;
mod calls;
mod objects;
mod operations;
pub(super) use body::Body;

/// Whether the tier is for this processor and system (D7 of
/// `PRD/JIT_PRD.md`): arm64, and x86-64 on Linux.
const SUPPORTED: bool = cfg!(any(
    target_arch = "aarch64",
    all(target_arch = "x86_64", target_os = "linux")
));

/// The settings of `PRD/JIT_PRD.md` §6, which gives the reason for each.
fn isa() -> Option<OwnedTargetIsa> {
    if !SUPPORTED {
        return None;
    }
    let yes = |on: bool| if on { "true" } else { "false" };
    let mut flags = settings::builder();
    for (name, value) in [
        ("opt_level", "none"),
        ("enable_verifier", yes(cfg!(debug_assertions))),
        ("regalloc_checker", yes(cfg!(debug_assertions))),
        ("unwind_info", "false"),
        ("enable_probestack", "false"),
        ("is_pic", "false"),
        ("preserve_frame_pointers", yes(cfg!(target_arch = "x86_64"))),
    ] {
        flags.set(name, value).ok()?;
    }
    let mut isa = cranelift_native::builder().ok()?;
    if cfg!(target_arch = "aarch64") {
        // `cranelift_native` turns it on for macOS.
        isa.set("sign_return_address", "false").ok()?;
    }
    isa.finish(settings::Flags::new(flags)).ok()
}

/// Whether code made here is right for a heap of these attributes, which are
/// fixed for its life: it writes without a barrier, returns past no watermark,
/// and polls by the stack's limit.
pub(super) fn suits(heap: &GcAttrs) -> bool {
    matches!(
        heap,
        GcAttrs {
            barrier: BarrierKind::None,
            initializing_stores_need_barrier: false,
            watermark: WatermarkKind::None,
            poll: PollKind::LimitFold { .. },
            ..
        }
    )
}

/// Of a load or a store whose address is known to be good.
fn trusted() -> MemFlagsData {
    MemFlagsData::trusted()
}

/// Why there is no fragment: Cranelift's error, or what it panicked with.
pub(super) type Failure = String;

/// Cranelift, set up for this processor, with the memory it uses again from one
/// function to the next.
pub(super) struct Compiler {
    isa: OwnedTargetIsa,
    context: Context,
    builder: FunctionBuilderContext,
}

impl Compiler {
    /// `None` where the tier does not run.
    pub(super) fn new() -> Option<Compiler> {
        Some(Compiler {
            isa: isa()?,
            context: Context::new(),
            builder: FunctionBuilderContext::new(),
        })
    }

    /// A fragment's signature: `(vm, frame, word) -> (exit, frame)`, in the
    /// convention that lets one jump to another.
    fn signature() -> Signature {
        let mut signature = Signature::new(CallConv::Tail);
        signature.params = vec![AbiParam::new(I64); 3];
        signature.returns = vec![AbiParam::new(I64); 2];
        signature
    }

    /// The function `(code, vm, frame, word) -> (exit, frame)` in the
    /// platform's convention, which calls the fragment at `code`.
    pub(super) fn entry(&mut self) -> Result<Fragment, Failure> {
        let mut signature = Signature::new(self.isa.default_call_conv());
        signature.params = vec![AbiParam::new(I64); 4];
        signature.returns = vec![AbiParam::new(I64); 2];
        self.function(0, signature, |b, params| {
            let fragment = b.import_signature(Self::signature());
            let call = (b.ins()).call_indirect(fragment, params[0], &params[1..]);
            let results = b.inst_results(call).to_vec();
            b.ins().return_(&results);
        })
    }

    fn caller_signature() -> Signature {
        let mut signature = Self::signature();
        signature.params = vec![AbiParam::new(I64); 5];
        signature
    }

    /// The function `(vm, frame, instruction, back, next) -> (exit, frame)` that
    /// a fragment ends in where it cannot make a call itself: it has
    /// [`helpers::call`] make it, and goes on where that says, in the frame at
    /// `next`; or it leaves at the pc that is answered instead.
    pub(super) fn caller(&mut self) -> Result<Fragment, Failure> {
        let mut helper = Signature::new(self.isa.default_call_conv());
        helper.params = vec![AbiParam::new(I64); 4];
        helper.returns = vec![AbiParam::new(I64); 2];
        self.function(1, Self::caller_signature(), |b, params| {
            let helper = b.import_signature(helper);
            let at = helpers::call as *const () as usize;
            let at = b.ins().iconst(I64, at as i64);
            let call = b.ins().call_indirect(helper, at, &params[..4]);
            let &[address, word] = b.inst_results(call) else {
                unreachable!("the two results of its signature")
            };
            let [made, not] = [(); 2].map(|()| b.create_block());
            b.ins().brif(address, made, &[], not, &[]);
            b.switch_to_block(made);
            let fragment = b.import_signature(Self::signature());
            let args = [params[0], params[4], word];
            b.ins().return_call_indirect(fragment, address, &args);
            b.switch_to_block(not);
            b.ins().return_(&[word, params[1]]);
        })
    }

    /// The function that `build` fills in, given its parameters, from the
    /// block it opens with. Its blocks need no sealing.
    ///
    /// Cranelift may panic as well as fail. Neither goes further, and a
    /// function given up halfway leaves nothing behind for the next one.
    fn function(
        &mut self,
        start: usize,
        signature: Signature,
        build: impl FnOnce(&mut FunctionBuilder<'_>, &[Value]),
    ) -> Result<Fragment, Failure> {
        let name = UserFuncName::user(0, start as u32);
        let done = catch_unwind(AssertUnwindSafe(|| {
            self.context.func = ir::Function::with_name_signature(name, signature);
            let mut b = FunctionBuilder::new(&mut self.context.func, &mut self.builder);
            let entry = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.switch_to_block(entry);
            let params = b.block_params(entry).to_vec();
            build(&mut b, &params);
            b.seal_all_blocks();
            b.finalize(self.isa.frontend_config());
            self.compile(start)
        }));
        let done = done.unwrap_or_else(|panic| {
            let text = (panic.downcast_ref::<String>().map(String::as_str))
                .or(panic.downcast_ref::<&str>().copied());
            Err(format!("a panic: {}", text.unwrap_or("of no text")))
        });
        match done {
            Ok(_) => self.context.clear(),
            Err(_) => {
                self.context = Context::new();
                self.builder = FunctionBuilderContext::new();
            }
        }
        done
    }

    /// Machine code for the function in `self.context`.
    fn compile(&mut self, start: usize) -> Result<Fragment, Failure> {
        // Every name was given while the function was built.
        let names = self.context.func.params.user_named_funcs().clone();
        let code = (self.context.compile(&*self.isa, &mut Default::default()))
            .map_err(|error| format!("{:?}", error.inner))?;
        let addresses = (code.buffer.relocs().iter())
            .map(|reloc| match &reloc.target {
                FinalizedRelocTarget::ExternalName(ir::ExternalName::User(name))
                    if reloc.kind == Reloc::Abs8 && reloc.addend == 0 =>
                {
                    Ok((reloc.offset as usize, names[*name].index as usize))
                }
                _ => Err(format!("a place to fill that is no address: {reloc:?}")),
            })
            .collect::<Result<_, _>>()?;
        Ok(Fragment {
            start,
            bytes: code.code_buffer().to_vec(),
            // A return address in a frame reads as a number (D5 of the plan).
            align: (code.buffer.alignment as usize).max(8),
            addresses,
        })
    }

    /// The address of the fragment of the same body that starts at `start`,
    /// which `CodeMemory::add` fills in. `signature` is a fragment's.
    fn address_of(b: &mut FunctionBuilder<'_>, signature: ir::SigRef, start: usize) -> Value {
        let name = b
            .func
            .declare_imported_user_function(ir::UserExternalName::new(0, start as u32));
        let function = b.import_function(ir::ExtFuncData {
            name: ir::ExternalName::user(name),
            signature,
            colocated: false,
            patchable: false,
        });
        b.ins().func_addr(I64, function)
    }
}

#[cfg(test)]
mod tests;
