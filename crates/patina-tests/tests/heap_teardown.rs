//! Dropping an interpreter tears its heap down (#604).
//!
//! The heap's objects hold environments, and the environments hold the heap,
//! so a dropped interpreter's heap stayed alive with everything in it: up to
//! 318 heaps alive at once in one test process, and a file port still
//! reachable from a global never dropped, so what it had buffered was lost.
//! Each backend now frees every slot when it is dropped
//! (`patina_core::heap::teardown`), as a sweep that found nothing live would,
//! and then writes out and closes the file ports, with no heap borrow (#785).
//!
//! An interpreter that is not dropped has its file ports written out when the
//! process ends through `exit` (`end_process`): every heap's `PortTable` on
//! the thread is in a registry, which forgets a dropped heap's (#786).

#![expect(
    clippy::disallowed_macros,
    reason = "`HOST`: the interpreter a host keeps in a thread-local, which the test drops at \
              its thread's exit, after exit's registry is destroyed (#786)"
)]

mod common;
use common::{tree_walker_interpreter, vm_interpreter};
use patina_interpreter::{Arity, Backend, HostPrimitives, Interpreter, PrimClass, PrimSpec};
use std::path::Path;
use std::rc::Rc;

/// A program that leaves a value of every kind that holds an environment or
/// the heap: closures, a macro, an inline library and the procedure it
/// exports, an environment specifier, a continuation, a parameter, a promise,
/// a record, and a string port.
const HOLDERS: &str = "
    (import (scheme base) (scheme eval) (scheme lazy))
    (define (adder n) (lambda (x) (+ x n)))
    (define add1 (adder 1))
    (define-syntax swap!
      (syntax-rules () ((_ a b) (let ((t a)) (set! a b) (set! b t)))))
    (define-library (teardown kept)
      (export kept)
      (import (scheme base))
      (begin (define (kept) 'kept)))
    (import (teardown kept))
    (define specifier (environment '(scheme base)))
    (define k (call/cc (lambda (k) k)))
    (define p (make-parameter 1))
    (define promise (delay (add1 1)))
    (define-record-type point (make-point x y) point? (x point-x) (y point-y))
    (define pt (make-point 1 2))
    (define port (open-output-string))
    (write-string \"held\" port)
    (list (add1 1) (kept) (force promise) (point-x pt))";

/// Whether `interp`'s heap is gone once `interp` is dropped, after
/// running [`HOLDERS`].
fn freed_on_drop<B: Backend>(interp: Interpreter<B>) -> bool {
    let value = interp
        .eval_program_owned(HOLDERS)
        .expect("the program runs");
    assert_eq!(interp.display_tagged(value), "(2 kept 2 1)");
    let heap = interp.heap_probe();
    assert!(
        !heap.is_gone(),
        "the heap is alive while its interpreter is"
    );
    drop(interp);
    heap.is_gone()
}

#[test]
fn a_dropped_interpreter_frees_its_heap() {
    assert!(freed_on_drop(vm_interpreter()), "the VM's heap outlived it");
    assert!(
        freed_on_drop(tree_walker_interpreter()),
        "the tree-walker's heap outlived it"
    );
}

/// Set when this test binary runs itself as the embedder that drops its
/// interpreters, naming the directory to write into.
const EMBEDDER: &str = "PATINA_TEARDOWN_EMBEDDER";

/// A host that writes through a file port a global keeps, drops its
/// interpreter and returns from `main` finds the output in the file. The host
/// is this test binary run again in a child process, so that nothing but the
/// drop can write the port out: when a process ends, a buffer that was never
/// dropped is never written. The CLI flushes every open port at exit
/// (`end_process`), and a host that returns from `main` does not go through
/// it.
#[test]
fn a_dropped_interpreter_writes_out_the_file_ports_it_left_open() {
    let program = |path: &Path| {
        format!(
            "(import (scheme base) (scheme file))
             (define port (open-output-file {path:?}))
             (write-string \"hello\" port)"
        )
    };
    if let Some(dir) = std::env::var_os(EMBEDDER) {
        let dir = Path::new(&dir);
        vm_interpreter()
            .eval_program_owned(&program(&dir.join("vm")))
            .expect("the VM's program runs");
        tree_walker_interpreter()
            .eval_program_owned(&program(&dir.join("tree-walker")))
            .expect("the tree-walker's program runs");
        return;
    }
    let dir = tempfile::tempdir().expect("a scratch directory");
    let embedder = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .env(EMBEDDER, dir.path())
        .args([
            "--exact",
            "a_dropped_interpreter_writes_out_the_file_ports_it_left_open",
            "--test-threads=1",
        ])
        .output()
        .expect("run the embedder");
    assert!(
        embedder.status.success(),
        "the embedder failed: {}\n{}{}",
        embedder.status,
        String::from_utf8_lossy(&embedder.stdout),
        String::from_utf8_lossy(&embedder.stderr)
    );
    for backend in ["vm", "tree-walker"] {
        let written = std::fs::read_to_string(dir.path().join(backend)).unwrap_or_default();
        assert_eq!(written, "hello", "the {backend}'s port was not written out");
    }
}

/// Set when this test binary runs itself as the embedder whose interpreter
/// calls `exit`, naming the directory to write into; [`EXIT_CASE`] names the
/// case.
const EXIT_EMBEDDER: &str = "PATINA_EXIT_EMBEDDER";
const EXIT_CASE: &str = "PATINA_EXIT_CASE";

/// Each case of [`exit_flushes_every_interpreter`]: A's backend, B's, and how
/// A's program ends.
const EXIT_CASES: [(&str, &str, &str); 6] = [
    ("vm", "vm", "(exit 0)"),
    ("tree-walker", "tree-walker", "(exit 0)"),
    ("vm", "tree-walker", "(exit 0)"),
    ("vm", "vm", "(emergency-exit)"),
    ("tree-walker", "tree-walker", "(emergency-exit)"),
    ("vm", "tree-walker", "(emergency-exit)"),
];

/// Two interpreters on one thread, A and B, each leave an unclosed file
/// output port with output in it. B stays alive, and A's program ends the
/// process with `exit` or `emergency-exit`: both files hold their output
/// (`PRD/GC_PRD.md` §9.6 F1, #786). The host is this test binary run again
/// in a child process, as for [`a_dropped_interpreter_writes_out_the_file_ports_it_left_open`],
/// and neither interpreter is dropped, so nothing but exit can write the
/// ports out. A and B share a thread: exit reaches the exiting thread's heaps
/// alone (decision 3 on #782).
#[test]
fn exit_flushes_every_interpreter() {
    fn leave_open<B: Backend>(interp: &Interpreter<B>, path: &Path, ending: &str) {
        let program = format!(
            "(import (scheme base) (scheme file) (scheme process-context))
             (define port (open-output-file {path:?}))
             (write-string \"written\" port)
             {ending}"
        );
        interp
            .eval_program_owned(&program)
            .expect("the program runs");
    }
    fn embed<A: Backend, B: Backend>(
        a: fn() -> Interpreter<A>,
        b: fn() -> Interpreter<B>,
        dir: &Path,
        ending: &str,
    ) {
        let b = b();
        leave_open(&b, &dir.join("b"), "");
        leave_open(&a(), &dir.join("a"), ending);
        drop(b);
        panic!("A's {ending} returned");
    }
    if let (Some(dir), Ok(case)) = (std::env::var_os(EXIT_EMBEDDER), std::env::var(EXIT_CASE)) {
        let dir = Path::new(&dir);
        let (a, b, ending) = EXIT_CASES[case.parse::<usize>().expect("a case's index")];
        match (a, b) {
            ("vm", "vm") => embed(vm_interpreter, vm_interpreter, dir, ending),
            ("tree-walker", "tree-walker") => embed(
                tree_walker_interpreter,
                tree_walker_interpreter,
                dir,
                ending,
            ),
            ("vm", "tree-walker") => embed(vm_interpreter, tree_walker_interpreter, dir, ending),
            _ => unreachable!("a case's backends"),
        }
        return;
    }
    for (case, (a, b, ending)) in EXIT_CASES.iter().enumerate() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let embedder =
            std::process::Command::new(std::env::current_exe().expect("this test binary"))
                .env(EXIT_EMBEDDER, dir.path())
                .env(EXIT_CASE, case.to_string())
                .args([
                    "--exact",
                    "exit_flushes_every_interpreter",
                    "--test-threads=1",
                ])
                .output()
                .expect("run the embedder");
        let what = format!("A on the {a}, B on the {b}, A ending with {ending}");
        assert!(
            embedder.status.success(),
            "{what}: the embedder failed: {}\n{}{}",
            embedder.status,
            String::from_utf8_lossy(&embedder.stdout),
            String::from_utf8_lossy(&embedder.stderr)
        );
        for port in ["a", "b"] {
            let written = std::fs::read_to_string(dir.path().join(port)).unwrap_or_default();
            assert_eq!(
                written, "written",
                "{what}: {port}'s port was not written out"
            );
        }
    }
}

/// A host's primitive that panics, as a host's bug would.
fn host_panics<'gc>(
    _: &mut patina_core::Cx<'gc>,
    _: &[patina_core::Value<'gc>],
) -> Result<patina_core::Value<'gc>, patina_interpreter::EvalError> {
    panic!("the host's primitive panics")
}

/// An interpreter whose evaluation a panic unwound, which the host caught, is
/// torn down like any other (#1057): its file port is written out at the drop
/// though the host still holds the heap, which would otherwise be freed, and
/// the port with it, only with the host's handle. The VM's state still has
/// the driver of the run the panic abandoned, and a teardown declines while
/// the driver is out.
#[test]
fn an_interpreter_dropped_after_a_caught_panic_is_torn_down() {
    fn written_at_the_drop<B: Backend + HostPrimitives>(mut interp: Interpreter<B>, path: &Path) {
        interp
            .register_primitive(
                &["host", "bug"],
                "host-panics",
                PrimSpec {
                    f: host_panics,
                    arity: Arity::Exact(0),
                    class: PrimClass::Leaf,
                },
            )
            .expect("register");
        let program = format!(
            "(import (scheme base) (scheme file) (host bug))
             (define port (open-output-file {path:?}))
             (write-string \"hello\" port)
             (host-panics)"
        );
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = interp.eval_program_owned(&program);
        }))
        .expect_err("the primitive panics");
        let heap = interp.backend().heap().clone();
        drop(interp);
        let written = std::fs::read_to_string(path).unwrap();
        assert_eq!(written, "hello", "{path:?}");
        drop(heap);
    }
    let dir = tempfile::tempdir().expect("a scratch directory");
    written_at_the_drop(tree_walker_interpreter(), &dir.path().join("tree-walker"));
    written_at_the_drop(vm_interpreter(), &dir.path().join("vm"));
}

/// The registry of the thread's `PortTable`s follows the live interpreters
/// (#786): 300 interpreters on each backend, each made, given an open file
/// output port by its program and dropped, with at most two alive at a time,
/// never leave it more than the prune slack, 16 entries. On a thread of its
/// own, whose registry starts empty.
#[test]
fn the_registry_of_port_tables_prunes_dropped_interpreters() {
    fn cycles<B: Backend>(make: fn() -> Interpreter<B>, backend: &str, dir: &Path) {
        let mut previous = None;
        for cycle in 0..300 {
            let interp = make();
            let path = dir.join(format!("{backend}-{cycle}"));
            interp
                .eval_program_owned(&format!(
                    "(import (scheme base) (scheme file))
                     (define port (open-output-file {path:?}))
                     (write-string \"written\" port)"
                ))
                .expect("the program runs");
            let entries = patina_core::heap::registered_port_tables();
            assert!(
                entries <= 16,
                "the {backend}'s cycle {cycle}: {entries} entries for at most two live heaps"
            );
            previous = Some(interp);
        }
        drop(previous);
    }
    let dir = tempfile::tempdir().expect("a scratch directory");
    let path = dir.path().to_owned();
    std::thread::spawn(move || {
        cycles(vm_interpreter, "vm", &path);
        cycles(tree_walker_interpreter, "tree-walker", &path);
    })
    .join()
    .expect("the cycles run");
    let written = std::fs::read_to_string(dir.path().join("tree-walker-299")).unwrap();
    assert_eq!(
        written, "written",
        "the last interpreter's port, written out at its drop"
    );
}

/// An interpreter a host keeps in a thread-local, set after the thread's first
/// use of it, is dropped at the thread's exit after exit's registry of
/// `PortTable`s is destroyed: thread-locals are destroyed in the reverse of
/// the order they were first used, and the interpreter's heap made the
/// registry's first use. Its teardown, which notes for exit a file port the
/// host still holds (#786), must not touch the destroyed registry, since a
/// panic in a thread-local's destructor aborts the process. The port is
/// written out when the host's `Rc`, its last owner, drops after it.
#[test]
fn an_interpreter_kept_in_a_thread_local_is_torn_down_at_the_thread_s_exit() {
    use patina_core::port::Port;
    use std::cell::RefCell;

    type Kept = (
        Interpreter<patina_vm::VmBackend>,
        patina_core::Owned,
        Rc<Port>,
    );
    thread_local! {
        static HOST: RefCell<Option<Kept>> = const { RefCell::new(None) };
    }
    let dir = tempfile::tempdir().expect("a scratch directory");
    let path = dir.path().join("kept");
    let opened = path.clone();
    std::thread::spawn(move || {
        HOST.with(|host| {
            let mut interp = vm_interpreter();
            let port = Port::open_output_file(opened.to_str().unwrap(), &patina_core::NativeFs)
                .expect("the file opens");
            port.write_string("kept").expect("the port writes");
            let object = interp.with(|cx| {
                let object = cx.alloc_port(Rc::clone(&port));
                cx.hold(object)
            });
            *host.borrow_mut() = Some((interp, object, port));
        });
    })
    .join()
    .expect("the thread exits");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
}

/// The contract teardown leaves: values do not outlive their interpreter. One
/// kept past it is refused where it names a Rust value, which teardown drops:
/// a tree-walker closure's host payload, whose id a later payload would
/// otherwise come to answer to. Any other value is an object of the
/// collector's blocks, all of them since 5d.6 (#1056), which holds no `Rc`:
/// teardown leaves its granules, which go with the reservation when the heap
/// drops.
#[test]
fn a_closure_kept_past_its_interpreter_is_refused() {
    if !patina_core::heap::GC_CHECK {
        return;
    }
    let interp = tree_walker_interpreter();
    let held = interp.eval_str_owned("(lambda (x) x)").expect("a closure");
    let value = interp.raw_value(&held);
    let heap = interp.backend().heap().clone();
    drop(interp);
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        heap.borrow().closure_parts(value).is_some()
    }));
    let message = read
        .expect_err("a value read after its interpreter was dropped")
        .downcast::<String>()
        .map(|message| *message)
        .unwrap_or_default();
    assert!(message.contains("host payload"), "{message}");
}

/// Teardown is safe under posting (#701): a thread posts in a tight loop to
/// the interrupt handle of each interpreter this one makes, runs a form on
/// and drops, on both backends. A post begun after the drop has returned
/// answers `false`, so the drop tore the carrier down with the heap; one
/// begun before it holds the teardown until it is done. The core's own test
/// (`heap::interrupt`) also checks that no post writes the freed memory.
#[test]
fn interpreters_are_torn_down_safely_while_a_thread_posts_to_them() {
    use patina_core::{InterruptHandle, event};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};

    type Posted = (InterruptHandle, Arc<AtomicBool>);

    fn round<B: Backend>(interp: Interpreter<B>, send: &mpsc::Sender<Posted>) {
        let value = interp.eval_str_owned("(+ 1 2)").expect("the form runs");
        assert_eq!(interp.display_tagged(value), "3");
        let dropped = Arc::new(AtomicBool::new(false));
        let handle = interp.interrupt_handle();
        send.send((handle, Arc::clone(&dropped))).unwrap();
        drop(interp);
        dropped.store(true, Ordering::SeqCst);
    }

    let (send, receive) = mpsc::channel::<Posted>();
    let done = Arc::new(AtomicBool::new(false));
    let poster = {
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let mut handles = Vec::new();
            let (mut reached, mut late) = (0usize, 0usize);
            while !done.load(Ordering::SeqCst) {
                while let Ok(next) = receive.try_recv() {
                    handles.push(next);
                }
                for (handle, dropped) in &handles {
                    let after_drop = dropped.load(Ordering::SeqCst);
                    let posted = handle.post(event::SIGNAL);
                    assert!(
                        !(after_drop && posted),
                        "a post begun after the interpreter's drop reached its carrier"
                    );
                    reached += usize::from(posted);
                    late += usize::from(after_drop);
                }
                if handles.len() > 4 {
                    handles.drain(..handles.len() - 4);
                }
            }
            (reached, late)
        })
    };
    for _ in 0..16 {
        round(vm_interpreter(), &send);
        round(tree_walker_interpreter(), &send);
    }
    done.store(true, Ordering::SeqCst);
    let (reached, late) = poster.join().unwrap();
    assert!(
        reached > 0 && late > 0,
        "the poster reached {reached} carriers and posted {late} times after a drop"
    );
}
