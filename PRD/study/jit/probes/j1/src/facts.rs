//! The facts about Cranelift that `PRD/GC_PRD.md` §19 row 6 asks to have confirmed on the version it pins.
use crate::{
    clif::{self, codegen, frontend, native},
    translate::trusted,
};
use codegen::{
    Context,
    ir::{self, AbiParam, InstBuilder, Signature, types::I64},
    isa::{CallConv, OwnedTargetIsa},
    settings::{self, Configurable},
};
fn isa(more: &[(&str, &str)], arch: &[(&str, &str)]) -> OwnedTargetIsa {
    let mut f = settings::builder();
    for (k, v) in [
        ("opt_level", "none"),
        ("unwind_info", "false"),
        ("preserve_frame_pointers", if cfg!(target_arch = "x86_64") { "true" } else { "false" }),
    ]
    .iter()
    .chain(more)
    {
        f.set(k, v).unwrap()
    }
    let mut b = native::builder().unwrap();
    if cfg!(target_arch = "aarch64") {
        b.set("sign_return_address", "false").unwrap()
    }
    for (k, v) in arch {
        b.set(k, v).unwrap()
    }
    b.finish(settings::Flags::new(f)).unwrap()
}
fn text(
    isa: &OwnedTargetIsa,
    params: usize,
    results: usize,
    cc: CallConv,
    f: impl FnOnce(&mut frontend::FunctionBuilder, &[ir::Value]),
) -> String {
    let mut s = Signature::new(cc);
    for _ in 0..params {
        s.params.push(AbiParam::new(I64))
    }
    for _ in 0..results {
        s.returns.push(AbiParam::new(I64))
    }
    let mut ctx = Context::for_function(ir::Function::with_name_signature(ir::UserFuncName::user(0, 0), s));
    let mut fb = frontend::FunctionBuilderContext::new();
    let mut b = frontend::FunctionBuilder::new(&mut ctx.func, &mut fb);
    let e = b.create_block();
    b.append_block_params_for_function_params(e);
    b.switch_to_block(e);
    let p = b.block_params(e).to_vec();
    f(&mut b, &p);
    b.seal_all_blocks();
    b.finalize(isa.frontend_config());
    ctx.set_disasm(true);
    ctx.compile(&**isa, &mut Default::default()).unwrap().vcode.clone().unwrap()
}
pub fn run() {
    println!("Cranelift {} on {}", clif::NAME, std::env::consts::ARCH);
    let i = isa(&[("enable_pinned_reg", "true")], &[]);
    println!(
        "-- the pinned register written, a call made, the pinned register read: is it saved?\n{}",
        text(&i, 1, 1, CallConv::Tail, |b, p| {
            b.ins().set_pinned_reg(p[0]);
            let mut s = Signature::new(CallConv::Tail);
            s.returns.push(AbiParam::new(I64));
            let s = b.import_signature(s);
            let f = b.ins().load(I64, trusted(), p[0], 0);
            b.ins().call_indirect(s, f, &[]);
            let v = b.ins().get_pinned_reg(I64);
            b.ins().return_(&[v]);
        })
    );
    println!(
        "-- two results in the `Tail` convention: where?\n{}",
        text(&isa(&[], &[]), 1, 2, CallConv::Tail, |b, _| {
            let x = b.ins().iconst(I64, 7);
            let y = b.ins().iconst(I64, 9);
            b.ins().return_(&[x, y]);
        })
    );
    for (what, neg) in [("set", false), ("clear", true)] {
        println!(
            "-- a branch if one bit is {what}\n{}",
            text(&isa(&[], &[]), 1, 1, CallConv::Tail, |b, p| {
                let t = b.ins().band_imm_s(p[0], 4);
                let (y, n) = (b.create_block(), b.create_block());
                if neg {
                    b.ins().brif(t, n, &[], y, &[]);
                } else {
                    b.ins().brif(t, y, &[], n, &[]);
                }
                for (k, v) in [(n, 1), (y, 2)] {
                    b.switch_to_block(k);
                    let v = b.ins().iconst(I64, v);
                    b.ins().return_(&[v]);
                }
            })
        );
    }
    if cfg!(target_arch = "aarch64") {
        println!(
            "-- with landing pads asked for\n{}",
            text(&isa(&[], &[("use_bti", "true")]), 1, 1, CallConv::Tail, |b, p| {
                b.ins().return_(&[p[0]]);
            })
        );
        println!(
            "-- with landing pads asked for, a jump to another fragment: through which register?\n{}",
            text(&isa(&[], &[("use_bti", "true")]), 2, 1, CallConv::Tail, |b, p| {
                let mut s = Signature::new(CallConv::Tail);
                for _ in 0..2 {
                    s.params.push(AbiParam::new(I64))
                }
                s.returns.push(AbiParam::new(I64));
                let s = b.import_signature(s);
                b.ins().return_call_indirect(s, p[0], &[p[1], p[0]]);
            })
        )
    }
}
