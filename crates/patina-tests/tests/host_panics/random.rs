//! Random programs around a host's primitives, which both backends have to answer
//! alike (#587).
//!
//! A program is a few forms of one session. They nest extents, handlers, parameters,
//! prompts and continuations in calls that a primitive makes from Rust, and it passes
//! on how such a call ended, or goes on from it. A continuation that one form kept is
//! resumed by a later one.
//!
//! The backends are compared with each other alone, so a fault that both have is not
//! found here. What is found goes into `host_panics.rs` as a row, after
//! [`DEFINITIONS`], or into an issue.

use super::{PANIC, evaluates, session};
use crate::common::{tree_walker_interpreter, vm_interpreter};
use patina_interpreter::{Arity, Backend, HostPrimitives, Interpreter, PrimClass, PrimSpec};
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::{Mutex, Once, mpsc};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant};

#[path = "../hygiene/shrink.rs"]
mod shrink;

/// What the programs use besides the session's own.
const DEFINITIONS: &str = "
    (begin
      (define p0 (make-parameter 'p0))
      (define p1 (make-parameter 'p1))
      (define t0 (make-continuation-prompt-tag))
      (define t1 (make-continuation-prompt-tag))
      (define kept (vector #f #f))
      (define resumed 0)
      (define (resume i n)
        (let ((k (vector-ref kept i)))
          (set! resumed (+ resumed 1))
          (if (and k (< resumed 4)) (k n) 'spent)))
      (define (twice f how) (ends f how f)))";

const OBSERVATION: &str = "(list (noted) (p0) (p1))";

/// A form without its parts, which [`Form::parts`] has in the order given here.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Number(u8),
    Note(u8),
    /// A parameter's value, noted.
    Reads(u8),
    Panics,
    /// A panic that is not the host's, which no random program has.
    Breaks,
    Fails,
    Raises(u8),
    Aborts(u8, u8),
    /// To the `Escape` of that number, which is around it.
    Jumps(u8, u8),
    /// The continuation that the last `Keeps` of that number kept.
    Resumes(u8, u8),
    /// Two parts, whose values are both in the answer.
    Both,
    /// Two parts, the second's value the answer.
    Then,
    /// A body, and what its `after` thunk does.
    Extent(u8),
    /// A handler's body, and the body it is for.
    Handler,
    /// What the clause answers, and the body.
    Guard(Test),
    // A body each from here on.
    Parameterizes(u8, u8),
    Escape(u8),
    Keeps(u8),
    Prompt(u8),
    /// In a procedure that a primitive calls.
    Host(Call),
    Eval,
    /// `eval` from Rust.
    HostEval,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Test {
    Any,
    One,
    Number,
}

/// How a primitive calls, and what it makes of an error or a panic.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    PassesOn,
    /// The machine makes the call, and the primitive panics for its value.
    PanicsAfter,
    Ends,
    EndsInAnError,
    EndsInAPanic,
    EndsTwice,
    EndsTwiceInAnError,
    EndsTwiceInAPanic,
}

const CALLS: [Call; 8] = [
    Call::PassesOn,
    Call::PanicsAfter,
    Call::Ends,
    Call::EndsInAnError,
    Call::EndsInAPanic,
    Call::EndsTwice,
    Call::EndsTwiceInAnError,
    Call::EndsTwiceInAPanic,
];

/// How many kinds of form there are, each of [`Call`] and [`Test`] as one.
const KINDS: usize = 30;

#[derive(Clone, Debug, PartialEq)]
struct Form {
    kind: Kind,
    parts: Vec<Form>,
}

impl fmt::Display for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let part = |i: usize| &self.parts[i];
        match self.kind {
            Kind::Number(n) => write!(f, "{n}"),
            Kind::Note(n) => write!(f, "(note {n})"),
            Kind::Reads(p) => write!(f, "(note (p{p}))"),
            Kind::Panics => write!(f, "(panics)"),
            Kind::Breaks => write!(f, "(breaks)"),
            Kind::Fails => write!(f, "(car 1)"),
            Kind::Raises(n) => write!(f, "(raise-continuable {n})"),
            Kind::Aborts(t, n) => write!(f, "(abort-current-continuation t{t} {n})"),
            Kind::Jumps(k, n) => write!(f, "(k{k} {n})"),
            Kind::Resumes(i, n) => write!(f, "(resume {i} {n})"),
            Kind::Both => write!(f, "(list {} {})", part(0), part(1)),
            Kind::Then => write!(f, "(begin {} {})", part(0), part(1)),
            Kind::Extent(n) => write!(
                f,
                "(dynamic-wind (lambda () (note 'in{n})) (lambda () {}) (lambda () {}))",
                part(0),
                part(1)
            ),
            Kind::Handler => write!(
                f,
                "(with-exception-handler (lambda (x) {}) (lambda () {}))",
                part(0),
                part(1)
            ),
            Kind::Guard(test) => {
                let test = match test {
                    Test::Any => "#t",
                    Test::One => "(eqv? x 1)",
                    Test::Number => "(number? x)",
                };
                write!(f, "(guard (x ({test} (list 'g {}))) {})", part(0), part(1))
            }
            Kind::Parameterizes(p, n) => write!(f, "(parameterize ((p{p} {n})) {})", part(0)),
            Kind::Escape(k) => write!(f, "(call/cc (lambda (k{k}) {}))", part(0)),
            Kind::Keeps(i) => write!(
                f,
                "(call/cc (lambda (k) (vector-set! kept {i} k) {}))",
                part(0)
            ),
            Kind::Prompt(t) => write!(
                f,
                "(call-with-continuation-prompt (lambda () {}) t{t} (lambda (x) (list 'ab x)))",
                part(0)
            ),
            Kind::Host(call) => {
                let (name, rest) = match call {
                    Call::PassesOn => ("passes-on", ""),
                    Call::PanicsAfter => ("panics-after", ""),
                    Call::Ends => ("ends", ""),
                    Call::EndsInAnError => ("ends", " #t"),
                    Call::EndsInAPanic => ("ends", " #f"),
                    Call::EndsTwice => ("twice", " 'and"),
                    Call::EndsTwiceInAnError => ("twice", " #t"),
                    Call::EndsTwiceInAPanic => ("twice", " #f"),
                };
                write!(f, "({name} (lambda () {}){rest})", part(0))
            }
            Kind::Eval => write!(f, "(eval '{} (interaction-environment))", part(0)),
            Kind::HostEval => write!(f, "(evaluates '{} (interaction-environment))", part(0)),
        }
    }
}

impl Form {
    fn leaf(kind: Kind) -> Self {
        let parts = Vec::new();
        Form { kind, parts }
    }

    fn size(&self) -> usize {
        1 + self.parts.iter().map(Form::size).sum::<usize>()
    }

    /// Whether every jump is inside the escape it is to, where `around` are the ones
    /// around this. What `eval` has is in none of them.
    fn is_closed(&self, around: &[u8]) -> bool {
        let with;
        let within: &[u8] = match self.kind {
            Kind::Jumps(k, _) => return around.contains(&k),
            Kind::Eval | Kind::HostEval => &[],
            Kind::Escape(k) => {
                with = [around, &[k]].concat();
                &with
            }
            _ => around,
        };
        self.parts.iter().all(|part| part.is_closed(within))
    }

    /// Smaller forms to try in this one's place, the smallest first: a number, each of
    /// its parts, and this with one part smaller.
    fn reductions(&self) -> Vec<Form> {
        let mut smaller = Vec::new();
        if self.size() > 1 {
            smaller.push(Form::leaf(Kind::Number(0)));
            smaller.extend(self.parts.iter().cloned());
        } else if !matches!(self.kind, Kind::Number(_)) {
            smaller.push(Form::leaf(Kind::Number(0)));
        }
        for (i, part) in self.parts.iter().enumerate() {
            for part in part.reductions() {
                let mut form = self.clone();
                form.parts[i] = part;
                smaller.push(form);
            }
        }
        smaller
    }

    /// Count this form, and note it for the kind of call it is `inside`.
    fn count(&self, inside: Option<Call>, seen: &mut Seen) {
        // The kind and not its numbers.
        let name: String = (format!("{:?}", self.kind).chars())
            .filter(|c| !c.is_ascii_digit())
            .collect();
        *seen.forms.entry(name.clone()).or_default() += 1;
        if let Some(call) = inside {
            seen.in_calls.insert((format!("{call:?}"), name));
        }
        let inside = match self.kind {
            Kind::Host(call) => Some(call),
            _ => inside,
        };
        for part in &self.parts {
            part.count(inside, seen);
        }
    }
}

/// What the programs had, so that a kind that no longer comes up is missed.
#[derive(Default)]
struct Seen {
    forms: BTreeMap<String, usize>,
    /// A kind of call, and a form inside it with no other call between them.
    in_calls: BTreeSet<(String, String)>,
    values: usize,
    errors: usize,
    panics: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Program(Vec<Form>);

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|form| writeln!(f, "  {form}"))
    }
}

impl Program {
    fn size(&self) -> usize {
        self.0.iter().map(Form::size).sum()
    }

    /// Programs with a form less, and with one form smaller, the smallest first.
    fn reductions(&self) -> Vec<Program> {
        let mut smaller = Vec::new();
        for i in 0..self.0.len() {
            let mut without = self.clone();
            without.0.remove(i);
            smaller.push(without);
            for form in self.0[i].reductions() {
                let mut with = self.clone();
                with.0[i] = form;
                smaller.push(with);
            }
        }
        smaller.retain(|program| program.0.iter().all(|form| form.is_closed(&[])));
        smaller.sort_by_key(Program::size);
        smaller
    }
}

/// The same numbers from one seed each time.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = (self.0.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1_442_695_041);
        (self.0 >> 33) as usize % n
    }

    fn digit(&mut self) -> u8 {
        self.below(9) as u8
    }

    fn either(&mut self) -> u8 {
        self.below(2) as u8
    }

    fn program(&mut self) -> Program {
        Program(
            (0..4)
                .map(|_| {
                    let depth = 2 + self.below(5);
                    self.form(depth, 0)
                })
                .collect(),
        )
    }

    /// A form at most `depth` deep, inside that many `escapes`.
    fn form(&mut self, depth: usize, escapes: u8) -> Form {
        if depth == 0 || self.below(12) == 0 {
            return Form::leaf(self.leaf(escapes));
        }
        let kind = match self.below(18) {
            0 => Kind::Both,
            1 => Kind::Then,
            2 | 3 => Kind::Extent(self.digit()),
            4 => Kind::Handler,
            5 => Kind::Guard([Test::Any, Test::One, Test::Number][self.below(3)]),
            6 => Kind::Parameterizes(self.either(), self.digit()),
            7 => Kind::Escape(escapes),
            8 | 9 => Kind::Keeps(self.either()),
            10 => Kind::Prompt(self.either()),
            11..=15 => Kind::Host(CALLS[self.below(CALLS.len())]),
            16 => Kind::Eval,
            _ => Kind::HostEval,
        };
        let inside = match kind {
            Kind::Escape(_) => escapes + 1,
            Kind::Eval | Kind::HostEval => 0,
            _ => escapes,
        };
        let depth = depth - 1;
        let parts = match kind {
            Kind::Both | Kind::Then => vec![self.form(depth, inside), self.form(depth, inside)],
            Kind::Extent(_) => vec![self.form(depth, inside), self.after(depth, inside)],
            Kind::Handler | Kind::Guard(_) => {
                let handler = self.form(depth.saturating_sub(1), inside);
                vec![handler, self.form(depth, inside)]
            }
            _ => vec![self.form(depth, inside)],
        };
        Form { kind, parts }
    }

    fn after(&mut self, depth: usize, escapes: u8) -> Form {
        match self.below(5) {
            0 => Form::leaf(Kind::Panics),
            1 => self.form(depth.saturating_sub(1), escapes),
            // What is left of leaving, for a later form to resume.
            2 => Form {
                kind: Kind::Keeps(self.either()),
                parts: vec![Form::leaf(Kind::Number(0))],
            },
            _ => Form::leaf(Kind::Note(self.digit())),
        }
    }

    fn leaf(&mut self, escapes: u8) -> Kind {
        if escapes > 0 && self.below(3) == 0 {
            return Kind::Jumps(self.below(escapes.into()) as u8, self.digit());
        }
        match self.below(16) {
            0..=3 => Kind::Note(self.digit()),
            4 | 5 => Kind::Panics,
            6 => Kind::Fails,
            7..=9 => Kind::Resumes(self.either(), self.digit()),
            10 => Kind::Reads(self.either()),
            11 | 12 => Kind::Raises(self.digit()),
            13 => Kind::Aborts(self.either(), self.digit()),
            _ => Kind::Number(self.digit()),
        }
    }
}

/// What a backend made of a program: an answer for each form, and then what the
/// session is like.
fn answers<B: Backend + HostPrimitives>(interp: Interpreter<B>, forms: &[String]) -> Vec<String> {
    let mut interp = session(interp);
    let breaks = PrimSpec {
        f: |_, _| panic!("no panic of a host's"),
        arity: Arity::Exact(0),
        class: PrimClass::Leaf,
    };
    (interp.register_primitive(&["breaks"], "breaks", breaks)).unwrap();
    interp.eval_program("(import (breaks))").unwrap();
    let defined = evaluates(&mut interp, DEFINITIONS);
    assert_eq!(defined, "#<unspecified>", "the definitions");
    (forms.iter().map(String::as_str))
        .chain([OBSERVATION])
        .map(|form| told_alike(&evaluates(&mut interp, form)))
        .collect()
}

/// The errors there are besides a number that is raised, by words that both backends'
/// messages have. The VM's first quotes the error that the handler was for, so it
/// comes first.
const CAUSES: [&str; 5] = [
    "handler returned",
    "car expects a pair",
    "no matching prompt tag",
    "returned after the primitive had",
    "the host's",
];

/// An answer without what the backends say in their own ways. Of an error's report
/// that leaves the cause of each error in it, in their order.
fn told_alike(answer: &str) -> String {
    let Some(report) = answer.strip_prefix("error: ") else {
        return answer.into();
    };
    // Indented are the places in the text and the quoted lines, which the VM has.
    let errors = report.lines().filter(|line| !line.starts_with(' '));
    let causes: Vec<_> = errors
        .map(|error| {
            let cause = CAUSES.into_iter().find(|cause| error.contains(cause));
            cause.unwrap_or_else(|| error.rsplit(": ").next().unwrap())
        })
        .collect();
    format!("error: {}", causes.join(", then "))
}

#[derive(Clone, Debug, PartialEq)]
enum Verdict {
    Agree(Vec<String>),
    Differ {
        vm: Vec<String>,
        tree_walker: Vec<String>,
    },
    /// Panics that are not the host's own, whichever backend's, caught or not.
    Crash(Vec<String>),
    DoesNotEnd,
}

impl Verdict {
    /// The same fault, for a smaller program.
    fn is_like(&self, other: &Verdict) -> bool {
        !matches!(self, Verdict::Agree(_))
            && std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// How long a program has. They take milliseconds.
const PATIENCE: Duration = Duration::from_secs(30);

/// A program on both backends, in a thread of its own, which is left behind if the
/// program does not end.
struct Running {
    thread: JoinHandle<()>,
    ended: mpsc::Receiver<[Vec<String>; 2]>,
}

/// The panics that are not the host's, with the thread of each: a primitive that
/// catches one answers as it does for the host's own.
static CRASHES: Mutex<Vec<(ThreadId, String)>> = Mutex::new(Vec::new());

fn start(program: &Program) -> Running {
    static QUIET: Once = Once::new();
    QUIET.call_once(|| {
        // The host's own panics are expected, thousands of them, on threads whose
        // output no test captures.
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            if !is_the_hosts(panic.payload()) {
                let crash = format!("panic: {}", message(panic.payload()));
                let thread = std::thread::current().id();
                CRASHES.lock().unwrap().push((thread, crash));
                report(panic);
            }
        }));
    });
    let forms: Vec<String> = program.0.iter().map(Form::to_string).collect();
    let (done, ended) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let vm = answers(vm_interpreter(), &forms);
        let tree_walker = answers(tree_walker_interpreter(), &forms);
        // Nobody listens where it took too long.
        let _ = done.send([vm, tree_walker]);
    });
    Running { thread, ended }
}

fn verdict(running: Running) -> Verdict {
    let ended = running.ended.recv_timeout(PATIENCE);
    let thread = running.thread.thread().id();
    let crashes: Vec<_> = (CRASHES.lock().unwrap().iter())
        .filter(|(of, _)| *of == thread)
        .map(|(_, crash)| crash.clone())
        .collect();
    match ended {
        _ if !crashes.is_empty() => Verdict::Crash(crashes),
        Ok([vm, tree_walker]) => compare(vm, tree_walker),
        Err(mpsc::RecvTimeoutError::Timeout) => Verdict::DoesNotEnd,
        // A panic of the host's that left every form.
        Err(mpsc::RecvTimeoutError::Disconnected) => Verdict::Crash(vec![PANIC.into()]),
    }
}

fn compare(vm: Vec<String>, tree_walker: Vec<String>) -> Verdict {
    if vm == tree_walker {
        Verdict::Agree(vm)
    } else {
        Verdict::Differ { vm, tree_walker }
    }
}

fn judge(program: &Program) -> Verdict {
    verdict(start(program))
}

fn message(panic: &(dyn Any + Send)) -> &str {
    let owned = || panic.downcast_ref::<String>().map(String::as_str);
    let message = panic.downcast_ref::<&str>().copied().or_else(owned);
    message.unwrap_or("not a text")
}

fn is_the_hosts(panic: &(dyn Any + Send)) -> bool {
    PANIC.strip_prefix("panic: ") == Some(message(panic))
}

/// The smallest program to be had from `program` for which `judge` still finds a fault
/// like the one it `found`, with that.
fn cut_down(
    program: &Program,
    found: Verdict,
    judge: impl Fn(&Program) -> Verdict,
) -> (Program, Verdict) {
    let deadline = Instant::now() + Duration::from_secs(120);
    let (small, verdict, _) = shrink::minimize(
        program.clone(),
        found.clone(),
        20_000,
        deadline,
        Program::reductions,
        |smaller| Some(judge(smaller)).filter(|verdict| verdict.is_like(&found)),
    );
    (small, verdict)
}

/// The first seed, and how many times as many as in a pull request to try:
/// `PATINA_RANDOM=<n>x<times>` asks for others, as in `compiled_tests.rs`.
fn seeds() -> (u64, u64) {
    let Ok(asked) = std::env::var("PATINA_RANDOM") else {
        return (0, 1);
    };
    let parts = asked.split_once('x').expect("PATINA_RANDOM=<n>x<times>");
    let number = |text: &str| text.parse::<u64>().expect("a number in PATINA_RANDOM");
    (number(parts.0) << 24, number(parts.1))
}

const AT_ONCE: usize = 4;

#[test]
fn both_backends_answer_random_programs_alike() {
    let (first, times) = seeds();
    let count = times * if cfg!(debug_assertions) { 600 } else { 3_000 };
    let mut seen = Seen::default();
    let mut programs = (first..first + count).map(|seed| (seed, Random(seed).program()));
    // A few at once, and judged in their order.
    let mut started = VecDeque::new();
    loop {
        let more = programs.by_ref().take(AT_ONCE - started.len());
        started.extend(more.map(|(seed, program)| (seed, start(&program), program)));
        let Some((seed, running, program)) = started.pop_front() else {
            break;
        };
        let answers = match verdict(running) {
            Verdict::Agree(answers) => answers,
            fault => {
                let (small, verdict) = match &fault {
                    // Each that is tried would leave a thread behind.
                    Verdict::DoesNotEnd => (program.clone(), fault.clone()),
                    _ => cut_down(&program, fault.clone(), judge),
                };
                panic!(
                    "seed {seed}: {verdict:#?}\nfor, after DEFINITIONS,\n{small}\n\
                     which was cut down from\n{program}with {fault:#?}"
                );
            }
        };
        program
            .0
            .iter()
            .for_each(|form| form.count(None, &mut seen));
        for answer in answers {
            match answer {
                answer if answer == PANIC => seen.panics += 1,
                answer if answer.starts_with("error: ") => seen.errors += 1,
                _ => seen.values += 1,
            }
        }
    }
    println!(
        "{count} programs from seed {first}: {} values, {} errors, {} panics; {:?}",
        seen.values, seen.errors, seen.panics, seen.forms
    );
    assert_eq!(seen.forms.len(), KINDS, "{:?}", seen.forms);
    for call in CALLS.map(|call| format!("{call:?}")) {
        for form in seen.forms.keys() {
            let pair = (call.clone(), form.clone());
            assert!(seen.in_calls.contains(&pair), "no {form} in {call}");
        }
    }
    assert!(seen.values.min(seen.errors).min(seen.panics) > count as usize / 2);
}

/// A fault made up: a form resumes what an earlier one kept in a call of a primitive's
/// that goes on. What is left of a program that has it is that and nothing else.
#[test]
fn a_program_is_cut_down_to_its_fault() {
    fn has(form: &Form, kind: impl Fn(Kind) -> bool + Copy) -> bool {
        kind(form.kind) || form.parts.iter().any(|part| has(part, kind))
    }
    fn keeps_in_a_call(form: &Form) -> bool {
        let call = matches!(form.kind, Kind::Host(Call::Ends));
        call && has(form, |kind| matches!(kind, Kind::Keeps(0)))
            || form.parts.iter().any(keeps_in_a_call)
    }
    let faulty = |program: &Program| {
        let mut later = program.0.iter().skip_while(|form| !keeps_in_a_call(form));
        later.next();
        match later.any(|form| has(form, |kind| matches!(kind, Kind::Resumes(0, _)))) {
            true => Verdict::Crash(Vec::new()),
            false => Verdict::Agree(Vec::new()),
        }
    };
    let found: Vec<_> = (0..3_000)
        .map(|seed| Random(seed).program())
        .filter(|program| !matches!(faulty(program), Verdict::Agree(_)))
        .collect();
    assert!(found.len() > 10, "{} of 3,000", found.len());
    for program in found {
        assert!(program.0.iter().all(|form| form.is_closed(&[])));
        let (small, _) = cut_down(&program, faulty(&program), faulty);
        // A call, what it keeps, the number for the rest of that; and the resumption.
        assert_eq!(small.size(), 4, "{small}");
    }
}

/// Different errors are no agreement. The same error in each backend's words is one.
#[test]
fn only_the_same_answers_agree() {
    let form = |kind, parts| Form { kind, parts };
    let number = || Form::leaf(Kind::Number(1));
    let verdict = judge(&Program(vec![
        form(Kind::Host(Call::Ends), vec![Form::leaf(Kind::Fails)]),
        Form::leaf(Kind::Panics),
        form(Kind::Both, vec![number(), Form::leaf(Kind::Raises(2))]),
    ]));
    let answers = ["1", PANIC, "error: 2", "(() p0 p1)"];
    assert_eq!(verdict, Verdict::Agree(answers.map(String::from).into()));

    let of =
        |vm: &str, tree_walker: &str| compare(vec![told_alike(vm)], vec![told_alike(tree_walker)]);
    let [tag, returned] = [
        "error: runtime error: no matching prompt tag for abort\n  at <input>:1:1",
        "error: unhandled exception: exception handler returned from non-continuable exception",
    ];
    let same = "error: unhandled exception: abort-current-continuation: no matching prompt tag";
    assert!(matches!(of(tag, same), Verdict::Agree(_)));
    assert!(matches!(of(tag, returned), Verdict::Differ { .. }));
    assert!(matches!(of("error: 1", "error: 2"), Verdict::Differ { .. }));
    assert!(matches!(of("error: 1", "1"), Verdict::Differ { .. }));
    assert!(matches!(of(PANIC, PANIC), Verdict::Agree(_)));
}

/// A panic that is not the host's own is a crash, though a primitive keeps it to itself
/// and the answers agree.
#[test]
fn a_crash_that_is_caught_is_found() {
    let breaks = Form {
        kind: Kind::Host(Call::EndsTwice),
        parts: vec![Form::leaf(Kind::Breaks)],
    };
    let crash = String::from("panic: no panic of a host's");
    // Twice on each backend.
    let crashes = Verdict::Crash(vec![crash; 4]);
    assert_eq!(judge(&Program(vec![breaks])), crashes);
}

/// A jump to an escape that is not around it would be an unbound name on both.
#[test]
fn a_jump_stays_inside_its_escape() {
    let jump = || Form::leaf(Kind::Jumps(0, 1));
    let in_a = |kind, form| Form {
        kind,
        parts: vec![form],
    };
    assert!(!jump().is_closed(&[]));
    assert!(in_a(Kind::Escape(0), jump()).is_closed(&[]));
    assert!(!in_a(Kind::Escape(0), in_a(Kind::Eval, jump())).is_closed(&[]));
}
