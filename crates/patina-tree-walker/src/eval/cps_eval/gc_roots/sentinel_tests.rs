//! Sentinel tests for the tree-walker's root providers (#623).
//!
//! Each builds the record under test by a struct literal, so a new field
//! breaks the test as well as the trace that names it; puts a fresh value in
//! every field that can hold one; roots it through its provider and nothing
//! else; collects; and checks every value survived
//! (`patina_core::heap::sentinels`, which names the field of one that did
//! not). The collector is driven directly, through `collect_for_tests`.

use std::cell::RefCell;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use patina_core::cps_expr::{CpsExpr, CpsExprKind};
use patina_core::heap::gc::collect_for_tests;
use patina_core::heap::sentinels::Sentinels;
use patina_core::{
    CoreModel, CpsContinuation, DynamicWindRecord, Environment, GcController, Heap, RootProvider,
    SharedHeap, TaggedValue,
};
use patina_runtime::{LibraryLoaderRegistry, LibraryRegistry};

use super::super::types::{ContEnv, ContValue, HandlerChain, PromptFrame, SharedCont, StepResult};
use super::StepRoots;
use crate::eval::Evaluator;
use crate::eval::debug::DebugConfig;

fn literal(value: TaggedValue) -> Rc<CpsExpr> {
    Rc::new(CpsExpr::new(CpsExprKind::Literal(value)))
}

fn env_holding(heap: &SharedHeap, value: TaggedValue) -> Rc<Environment> {
    let env = Rc::new(Environment::with_heap(heap));
    env.define(heap, "held", value);
    env
}

/// A continuation environment whose one binding holds `value`.
fn cont_env_holding(value: TaggedValue) -> ContEnv {
    ContEnv::new().insert(
        Rc::from("k"),
        ContValue::ForceCache {
            promise: value,
            original_cont: SharedCont::new(ContValue::Halt),
        },
    )
}

/// The three dynamic stacks every step carries, one value in each record.
struct Stacks {
    prompt_stack: Vec<PromptFrame>,
    dynamic_winds: Vec<DynamicWindRecord>,
    exception_handlers: HandlerChain,
}

/// The chain of `handler` alone, in a link that only what holds it reaches.
fn installed(heap: &Heap, handler: TaggedValue) -> HandlerChain {
    HandlerChain::EMPTY.install(heap, handler)
}

fn stacks(heap: &Heap, s: &mut Sentinels, step: &'static str) -> Stacks {
    let label = |field: &str| format!("{step}.{field}");
    Stacks {
        prompt_stack: vec![PromptFrame {
            id: 0,
            tag: Some(s.object(heap, label("prompt_stack: PromptFrame.tag"))),
            handler: s.pair(heap, label("prompt_stack: PromptFrame.handler")),
            cont: ContValue::CallWithValuesConsumer {
                consumer: s.vector(heap, label("prompt_stack: PromptFrame.cont")),
                original_cont: SharedCont::new(ContValue::Halt),
            },
            wind_depth: 0,
            trampoline: patina_core::Trampoline::new(patina_core::TrampolineKind::Form, None),
            handlers: installed(
                heap,
                s.object(heap, label("prompt_stack: PromptFrame.handlers")),
            ),
        }],
        dynamic_winds: vec![DynamicWindRecord {
            id: 0,
            before: s.string(heap, label("dynamic_winds: WindRecord.before")),
            after: s.object(heap, label("dynamic_winds: WindRecord.after")),
            handlers: installed(
                heap,
                s.pair(heap, label("dynamic_winds: WindRecord.handlers")),
            ),
            prompts: 0,
        }],
        exception_handlers: installed(heap, s.vector(heap, label("exception_handlers"))),
    }
}

/// Every `StepResult` variant, every field, through `StepRoots`, with the
/// entry expression's literals as well.
#[test]
fn every_step_result_field_is_traced() {
    let shared = patina_core::new_shared_heap();
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let h: &Heap = &heap;

    let entry = s.pair(h, "StepRoots.expr");
    let done = s.vector(h, "StepResult::Done");

    let continue_expr = s.string(h, "StepResult::Continue.expr");
    let continue_env = s.object(h, "StepResult::Continue.env");
    let continue_param = s.vector(h, "StepResult::Continue.param");
    let continue_cont_env = s.pair(h, "StepResult::Continue.cont_env");
    let continue_stacks = stacks(h, &mut s, "StepResult::Continue");

    let invoke_cont = s.vector(h, "StepResult::InvokeContinuation.cont");
    let invoke_value = s.string(h, "StepResult::InvokeContinuation.value");
    let invoke_env = s.object(h, "StepResult::InvokeContinuation.env");
    let invoke_cont_env = s.pair(h, "StepResult::InvokeContinuation.cont_env");
    let invoke_stacks = stacks(h, &mut s, "StepResult::InvokeContinuation");

    let apply_proc = s.vector(h, "StepResult::ApplyProc.proc");
    let apply_arg = s.string(h, "StepResult::ApplyProc.args");
    let apply_cont = s.object(h, "StepResult::ApplyProc.cont");
    let apply_env = s.pair(h, "StepResult::ApplyProc.env");
    let apply_cont_env = s.vector(h, "StepResult::ApplyProc.cont_env");
    let apply_stacks = stacks(h, &mut s, "StepResult::ApplyProc");

    let collect_cont = s.vector(h, "StepResult::CollectAtCall.cont");
    let collect_env = s.object(h, "StepResult::CollectAtCall.env");
    let collect_cont_env = s.pair(h, "StepResult::CollectAtCall.cont_env");
    let collect_stacks = stacks(h, &mut s, "StepResult::CollectAtCall");

    let load_name = s.string(h, "StepResult::LoadAtCall.name");
    let load_cont = s.vector(h, "StepResult::LoadAtCall.cont");
    let load_cont_env = s.pair(h, "StepResult::LoadAtCall.cont_env");
    let load_stacks = stacks(h, &mut s, "StepResult::LoadAtCall");
    drop(heap);

    let entry_expr = literal(entry);
    let steps = [
        StepResult::Done(done),
        StepResult::Continue {
            expr: literal(continue_expr),
            env: env_holding(&shared, continue_env),
            param: Some((Rc::from("v_1"), continue_param)),
            cont_env: cont_env_holding(continue_cont_env),
            prompt_stack: continue_stacks.prompt_stack,
            dynamic_winds: continue_stacks.dynamic_winds,
            exception_handlers: continue_stacks.exception_handlers,
        },
        StepResult::InvokeContinuation {
            cont: ContValue::DynamicWindAfterDone {
                result_value: invoke_cont,
                original_cont: SharedCont::new(ContValue::Halt),
            },
            value: invoke_value,
            env: env_holding(&shared, invoke_env),
            cont_env: cont_env_holding(invoke_cont_env),
            prompt_stack: invoke_stacks.prompt_stack,
            dynamic_winds: invoke_stacks.dynamic_winds,
            exception_handlers: invoke_stacks.exception_handlers,
        },
        StepResult::ApplyProc {
            proc: apply_proc,
            args: vec![apply_arg],
            cont: ContValue::DynamicWindAfterDone {
                result_value: apply_cont,
                original_cont: SharedCont::new(ContValue::Halt),
            },
            env: env_holding(&shared, apply_env),
            cont_env: cont_env_holding(apply_cont_env),
            prompt_stack: apply_stacks.prompt_stack,
            dynamic_winds: apply_stacks.dynamic_winds,
            exception_handlers: apply_stacks.exception_handlers,
        },
        StepResult::CollectAtCall {
            at: patina_core::AtCall::Asked(patina_core::CollectKind::Major),
            cont: ContValue::ResumePrimitive {
                index: 0,
                state: collect_cont,
                original_cont: SharedCont::new(ContValue::Halt),
            },
            env: env_holding(&shared, collect_env),
            cont_env: cont_env_holding(collect_cont_env),
            prompt_stack: collect_stacks.prompt_stack,
            dynamic_winds: collect_stacks.dynamic_winds,
            exception_handlers: collect_stacks.exception_handlers,
        },
        StepResult::LoadAtCall {
            name: load_name,
            cont: ContValue::ResumePrimitive {
                index: 0,
                state: load_cont,
                original_cont: SharedCont::new(ContValue::Halt),
            },
            cont_env: cont_env_holding(load_cont_env),
            prompt_stack: load_stacks.prompt_stack,
            dynamic_winds: load_stacks.dynamic_winds,
            exception_handlers: load_stacks.exception_handlers,
        },
    ];
    let roots: Vec<StepRoots<'_>> = steps
        .iter()
        .enumerate()
        .map(|(i, step)| StepRoots {
            step,
            expr: (i == 0).then_some(&*entry_expr),
        })
        .collect();
    let providers: Vec<&dyn RootProvider<CoreModel>> = (roots.iter())
        .map(|r| r as &dyn RootProvider<CoreModel>)
        .collect();

    collect_for_tests(&shared, &providers);
    s.assert_survived(&shared.borrow());
}

/// `Evaluator`, every field: its global environment, the value and
/// continuation parked between `set_pending_escape` and
/// `take_pending_escape`, and the extents an error left open.
#[test]
fn every_evaluator_root_is_traced() {
    let shared = patina_core::new_shared_heap();
    let global_env = Rc::new(Environment::with_heap(&shared));
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let global = s.pair(&heap, "Evaluator.global_env");
    let escaping = s.vector(&heap, "Evaluator.pending_escape: the value");
    let held = s.string(&heap, "Evaluator.pending_escape: the continuation");
    let after = s.pair(&heap, "Evaluator.abandoned_winds");
    let mutator = Pin::clone(heap.mutator());
    let instance = Rc::clone(heap.instance());
    drop(heap);
    global_env.define(&shared, "global", global);

    let library_registry = Rc::new(RefCell::new(LibraryRegistry::new()));
    let library_roots = LibraryRegistry::register_roots(&library_registry, &shared.borrow());
    let evaluator = Evaluator {
        global_env,
        heap: shared.clone(),
        debug: Rc::new(DebugConfig::new()),
        library_registry,
        library_roots,
        pending_escape: RefCell::new(None),
        abandoned_winds: RefCell::new(Some(vec![DynamicWindRecord {
            id: 1,
            before: TaggedValue::NULL,
            after,
            handlers: HandlerChain::EMPTY,
            prompts: 0,
        }])),
        form_abandoned: std::cell::Cell::new(false),
        panic_noted: std::cell::Cell::new(false),
        loader_registry: Rc::new(RefCell::new(LibraryLoaderRegistry::new())),
        primitive_registry: patina_primitives::PrimitiveRegistry::new(),
        fs: Arc::new(patina_core::NativeFs),
        gc: RefCell::new(GcController::from_env()),
        mutator,
        instance,
        bootstrap_error: None,
    };
    evaluator.set_pending_escape(
        escaping,
        Rc::new(CpsContinuation {
            body: literal(TaggedValue::NULL),
            param: Some(Rc::from("v")),
            env: env_holding(&shared, held),
            boundary: None,
            trampoline: patina_core::Trampoline::new(patina_core::TrampolineKind::Form, None),
            crosses_callback: false,
            dynamic_winds: vec![],
            prompt_stack: vec![],
            exception_handlers: HandlerChain::EMPTY,
            captured_cont_env: ContEnv::new(),
            resume: None,
        }),
    );
    collect_for_tests(&shared, &[&evaluator]);
    s.assert_survived(&shared.borrow());
    assert!(evaluator.take_pending_escape().is_some());
}
