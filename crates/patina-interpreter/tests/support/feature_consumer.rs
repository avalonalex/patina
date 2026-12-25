//! Compiled as an independent host by scripts/check_embedding_features.sh.
//! Its cfgs are host features, deliberately separate from workspace unification.
#![deny(deprecated)] // but in `owned_aliases`, which calls the deprecated names

use patina_interpreter::{
    Backend, Environment, EvalError, Interpreter, Owned, OwnedEnvironment, SharedHeap, SourceMap,
    TaggedValue, event, new_shared_heap,
};
use std::cell::RefCell;
use std::rc::Rc;

/// `heap()`'s typed replacements (#831), as a host outside the workspace
/// calls them: the counts, a pending signal cleared, and display notation.
fn replacements<B: Backend>(interpreter: &Interpreter<B>) {
    let before = interpreter.gc_stats();
    let held = interpreter.eval_str("\"held\"").unwrap();
    assert_eq!(interpreter.gc_stats().handles, before.handles + 1);
    let mut charge = interpreter.external_bytes();
    charge.increase(4096);
    assert_eq!(
        interpreter.gc_stats().external_bytes,
        before.external_bytes + 4096
    );
    drop(charge);
    assert!(interpreter.interrupt_handle().post(event::SIGNAL));
    assert!(interpreter.take_interrupt());
    assert!(!interpreter.take_interrupt());
    assert_eq!(interpreter.display_notation(&held), "held");
    let probe = interpreter.heap_probe();
    assert!(!probe.is_gone());
}

/// The `_owned` names, deprecated aliases of the plain ones until stage 5g
/// (#1057), as a host that has not moved off them calls them.
#[allow(deprecated)]
fn owned_aliases<B: Backend>(interpreter: &Interpreter<B>)
where
    B::Error: patina_interpreter::HasSourceLocation,
{
    let answers = [
        interpreter.eval_str_owned("1").unwrap(),
        interpreter
            .eval_str_with_source_name_owned("2", "host.scm")
            .0
            .unwrap(),
        interpreter.eval_program_owned("0 3").unwrap(),
        interpreter
            .eval_program_with_source_name_owned("0 4", "host.scm")
            .0
            .unwrap(),
        interpreter
            .eval_program_with_fold_case_owned("0 5", "host.scm", &mut false)
            .0
            .unwrap(),
        interpreter.eval_program_resilient_owned("0 6"),
        interpreter
            .eval_program_resilient_with_source_name_owned("0 7", "host.scm")
            .0,
    ];
    for (answer, expected) in answers.iter().zip(1..) {
        assert_eq!(interpreter.raw_value(answer).as_fixnum(), Some(expected));
    }
}

// A host-supplied backend needs neither of Patina's concrete backends: a
// global environment, and the heap its values live on. It implements only
// the methods the trait requires and takes every default: `define_in`'s,
// `call_owned`'s and `notify_idle`'s (#839, #1057).
struct LiteralBackend(Rc<Environment>, SharedHeap);
impl LiteralBackend {
    fn new() -> Self {
        let heap = new_shared_heap();
        Self(Rc::new(Environment::with_heap(&heap)), heap)
    }
}
impl Backend for LiteralBackend {
    type Error = EvalError;
    fn heap(&self) -> &SharedHeap {
        &self.1
    }
    fn eval_in(
        &self,
        _: &OwnedEnvironment,
        expr: &Owned,
        _: Option<&Rc<RefCell<SourceMap>>>,
    ) -> Result<Owned, EvalError> {
        let heap = self.1.borrow();
        Ok(heap.hold(heap.held(expr)))
    }
    fn global_namespace(&self) -> OwnedEnvironment {
        self.1.borrow().hold_namespace(Rc::clone(&self.0))
    }
}

/// `Backend`'s handle methods (#839), as a host outside the workspace calls
/// them on an identity backend: each answer is the
/// datum or the form the default builds.
fn handle_methods<B: Backend>(interpreter: &Interpreter<B>) {
    let backend = interpreter.backend();
    let before = interpreter.gc_stats().handles;
    let hold = |value| backend.heap().borrow().hold(value);
    let global = backend.global_namespace();
    let value = backend
        .eval_in(&global, &hold(TaggedValue::fixnum(42)), None)
        .unwrap();
    assert_eq!(interpreter.raw_value(&value).as_fixnum(), Some(42));
    backend.define_in(&global, "handle-defined", &hold(TaggedValue::fixnum(43)));
    let defined = interpreter.lookup("handle-defined").expect("bound");
    assert_eq!(interpreter.raw_value(&defined).as_fixnum(), Some(43));
    let form = backend
        .call_owned(
            &hold(TaggedValue::fixnum(5)),
            &[hold(TaggedValue::fixnum(1))],
        )
        .unwrap();
    assert_eq!(interpreter.display_tagged(&form), "('5 '1)");
    drop((global, value, defined, form));
    assert_eq!(interpreter.gc_stats().handles, before);
    assert!(!interpreter.notify_idle(), "the default has nothing to do");
}

/// The handle methods on a Patina backend: a datum read in the
/// interpreter's context, evaluated, defined in a host environment, and a
/// procedure called (#839).
#[cfg(any(
    feature = "vm",
    feature = "tree-walker",
    feature = "legacy-pipeline",
    feature = "defaults"
))]
fn scheme_handle_methods<B: Backend>(interpreter: &mut Interpreter<B>) {
    use patina_interpreter::Parser;
    let read = |interpreter: &mut Interpreter<B>, source: &str| {
        interpreter.with(|cx| {
            let datum = Parser::new(source).unwrap().parse(cx).unwrap();
            cx.hold(datum)
        })
    };
    let sum = read(interpreter, "(+ 40 2)");
    let define = read(interpreter, "(define y 1)");
    let doubler = read(interpreter, "(lambda (x) (* 2 x))");
    let three = read(interpreter, "3");
    let backend = interpreter.backend();
    let global = backend.global_namespace();
    let value = backend.eval_in(&global, &sum, None).unwrap();
    assert_eq!(interpreter.display_tagged(&value), "42");
    let env = interpreter.new_environment();
    backend.eval_in(&env, &define, None).unwrap();
    let y = interpreter.lookup_in(&env, "y").expect("`y` is bound there");
    assert_eq!(interpreter.display_tagged(&y), "1");
    assert!(interpreter.lookup("y").is_none());
    let doubler = backend.eval_in(&global, &doubler, None).unwrap();
    let six = backend.call_owned(&doubler, &[three]).unwrap();
    assert_eq!(interpreter.display_tagged(&six), "6");
}

/// The stack's cap and the heap's limit, as `interpreter`'s programs read
/// them.
#[cfg(any(
    feature = "vm",
    feature = "tree-walker",
    feature = "legacy-pipeline",
    feature = "defaults"
))]
fn limits<B: Backend>(interpreter: &Interpreter<B>) -> String
where
    B::Error: patina_interpreter::HasSourceLocation,
{
    let read = "(import (scheme base) (patina debug))
        (map (lambda (key) (cdr (assq key (gc-stats)))) '(stack-limit heap-limit))";
    interpreter.display_tagged(&interpreter.eval_program(read).unwrap())
}

#[cfg(any(
    feature = "vm",
    feature = "tree-walker",
    feature = "legacy-pipeline",
    feature = "defaults"
))]
fn check<B: Backend>(mut interpreter: Interpreter<B>)
where
    B::Error: patina_interpreter::HasSourceLocation,
{
    use patina_interpreter::{InterpreterError, format_interpreter_error};
    for input in ["42 (+ 1", "42 #(1", "42 #u8(1", "42 '", "42 #;"] {
        assert!(matches!(
            interpreter.eval_str(input),
            Err(InterpreterError::Parse(_))
        ));
        assert!(matches!(
            interpreter.eval_program(input),
            Err(InterpreterError::Parse(_))
        ));
    }
    for input in ["", "; comment\n", "#;(ignored)"] {
        assert_eq!(
            interpreter.raw_value(&interpreter.eval_program(input).unwrap()),
            TaggedValue::UNSPECIFIED
        );
    }
    let library = "(define-library (host example)
        (export answer twice) (import (scheme base))
        (begin (define answer 21)
          (define-syntax twice (syntax-rules () ((_ x) (+ x x))))))
        (import (prefix (host example) h:)) (list (h:twice h:answer))";
    let value = interpreter.eval_program(library).unwrap();
    assert_eq!(interpreter.display_tagged(value), "(42)");
    let value = interpreter.eval_str("(values '(a b) \"hi\")").unwrap();
    assert_eq!(interpreter.display_tagged(value), "(a b)\n\"hi\"");
    let value = interpreter
        .eval_program("(define cycle (cons 1 '())) (set-cdr! cycle cycle) cycle")
        .unwrap();
    assert_eq!(interpreter.display_tagged(value), "#0=(1 . #0#)");
    // A value held across an evaluation, and a global read (#605).
    let held = interpreter
        .eval_program("(define kept (list 'kept 1)) kept")
        .unwrap();
    let kept = interpreter.lookup("kept").expect("`kept` is bound");
    assert_eq!(interpreter.display_tagged(&held), "(kept 1)");
    assert_eq!(interpreter.display_tagged(kept), "(kept 1)");
    assert!(interpreter.raw_value(&held).is_pair());
    for source in [
        "(define x 42)\n(+ x missing)",
        "(define-syntax one (syntax-rules () ((_ x) x)))\n(one 1 2)",
        "(define x 42)\n(+ x",
    ] {
        let (result, map) = interpreter.eval_program_with_source_name(source, "host.scm");
        let rendered = format_interpreter_error(&result.unwrap_err(), &map.borrow());
        assert!(
            rendered.contains("host.scm:2:") && rendered.contains('^'),
            "{rendered}"
        );
    }
    interpreter.set_command_line("host", ["argument".to_owned()]);
    let value = interpreter
        .eval_program("(import (scheme process-context)) (command-line)")
        .unwrap();
    assert_eq!(interpreter.display_tagged(value), "(\"host\" \"argument\")");
    // A host's definition, which code compiled before it calls (#673).
    interpreter
        .eval_program("(define (head p) (car p))")
        .unwrap();
    let replacement = interpreter
        .eval_str("(lambda (p) 'replaced)")
        .unwrap();
    interpreter.define("car", &replacement);
    let head = interpreter.eval_str("(head '(1 2))").unwrap();
    assert_eq!(interpreter.display_tagged(&head), "replaced");
    replacements(&interpreter);
    scheme_handle_methods(&mut interpreter);
    let probe = interpreter.heap_probe();
    drop(interpreter);
    assert!(probe.is_gone());
}

fn main() {
    let host = Interpreter::new(LiteralBackend::new());
    owned_aliases(&host);
    // `Backend::define_in`'s default, which a host-supplied backend takes.
    host.define("answer", TaggedValue::fixnum(42));
    let answer = host.lookup("answer").expect("`answer` is bound");
    assert_eq!(host.raw_value(&answer).as_fixnum(), Some(42));
    replacements(&host);
    handle_methods(&host);
    // The global namespace's handle holds the backend's own global.
    assert!(Rc::ptr_eq(
        &host
            .backend()
            .heap()
            .borrow()
            .held_environment(&host.backend().global_namespace()),
        &host.backend().0
    ));
    // The rest of the interpreter's entries, on the methods the trait
    // requires and the two defaults.
    let mut handles = Interpreter::new(LiteralBackend::new());
    let value = handles.eval_program("40 42").unwrap();
    assert_eq!(handles.raw_value(&value).as_fixnum(), Some(42));
    let value = handles.eval_str("7").unwrap();
    assert_eq!(handles.raw_value(&value).as_fixnum(), Some(7));
    assert!(handles.eval_program("42 (").is_err());
    handles.define("answer", TaggedValue::fixnum(42));
    let answer = handles.lookup("answer").expect("`answer` is bound");
    assert_eq!(handles.raw_value(&answer).as_fixnum(), Some(42));
    let called = handles.call(&answer, &[]).unwrap();
    assert_eq!(handles.display_tagged(&called), "('42)");
    let env = handles.new_environment();
    let value = handles.eval_str_in(&env, "9").unwrap();
    assert_eq!(handles.raw_value(&value).as_fixnum(), Some(9));
    let value = handles.eval_program_in(&env, "8 9").unwrap();
    assert_eq!(handles.raw_value(&value).as_fixnum(), Some(9));
    handles.define_in(&env, "local", &answer);
    assert!(handles.lookup_in(&env, "local").is_some());
    assert!(handles.lookup("local").is_none());
    handle_methods(&handles);
    replacements(&handles);
    #[cfg(any(feature = "vm", feature = "defaults"))]
    check(patina_interpreter::VmInterpreter::new_vm());
    // A configuration built and passed as a host does it (#907, #1057): the
    // VM's stack cap and the heap's limit, set by methods, read when the
    // interpreter is built.
    #[cfg(any(feature = "vm", feature = "defaults"))]
    {
        use patina_interpreter::{HeapConfig, VmInterpreter};
        let mut config = HeapConfig::new();
        config.max_stack(64 << 20).max_heap(256 << 20);
        assert_eq!(
            limits(&VmInterpreter::new_vm_with_config(&config)),
            "(67108864 268435456)"
        );
        check(VmInterpreter::new_vm_with_config(
            HeapConfig::new().max_stack(8 << 20),
        ));
    }
    #[cfg(any(
        feature = "tree-walker",
        feature = "legacy-pipeline",
        feature = "defaults"
    ))]
    check(patina_interpreter::TreeWalkInterpreter::new_tree_walker());
    // The tree-walker takes a configuration too, and keeps no cap (#907);
    // its heap's limit is the configuration's.
    #[cfg(any(
        feature = "tree-walker",
        feature = "legacy-pipeline",
        feature = "defaults"
    ))]
    {
        use patina_interpreter::{HeapConfig, TreeWalkInterpreter};
        let mut config = HeapConfig::new();
        config.max_stack(8 << 20).max_heap(256 << 20);
        let limited = TreeWalkInterpreter::new_tree_walker_with_config(&config);
        assert_eq!(limits(&limited), "(0 268435456)");
        check(limited);
    }
    // The historical names (#1057): both crates and the old module paths
    // expose identical types, and a host's own pipeline converts an
    // interpreter's error.
    #[cfg(feature = "legacy-pipeline")]
    {
        use patina_interpreter::{Pipeline, PipelineError, TreeWalkInterpreter};
        struct HostPipeline(TreeWalkInterpreter);
        impl Pipeline for HostPipeline {
            fn eval(
                &self,
                code: &str,
                env: &Rc<Environment>,
            ) -> patina_pipeline::error::PipelineResult<TaggedValue> {
                self.eval_program(code, env)
            }
            fn eval_program(
                &self,
                code: &str,
                _: &Rc<Environment>,
            ) -> Result<TaggedValue, PipelineError> {
                let value = self.0.eval_program(code)?;
                Ok(self.0.raw_value(&value))
            }
            fn strategy(&self) -> patina_pipeline::pipeline::EvaluationStrategy {
                patina_interpreter::legacy::EvaluationStrategy::CoreExpr
            }
        }
        let host = HostPipeline(TreeWalkInterpreter::new_tree_walker());
        let env = Rc::new(Environment::with_heap(host.0.backend().heap()));
        let host: &dyn patina_pipeline::Pipeline = &host;
        assert_eq!(host.eval("42", &env).unwrap().as_fixnum(), Some(42));
        assert!(matches!(
            host.eval_program("42 (", &env),
            Err(PipelineError::Frontend(_))
        ));
    }
    println!("embedding consumer passed");
}
