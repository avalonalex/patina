//! The syntax objects against the model of them, what they cost, and what a
//! collection keeps of them (#1640).

use std::rc::Rc;

use super::*;
use crate::heap::new_shared_heap;
use crate::heap::trace_sentinels::collect_only;
use crate::heap::walks;
use crate::{Environment, GcDriver, Instance, SharedHeap, SourceMap};

/// A heap, and what a test keeps in it from one context to the next: a
/// collection has these for its only roots.
struct Kept {
    heap: SharedHeap,
    homes: Vec<Rc<Environment>>,
    scopes: Vec<Scope>,
    objects: Vec<Option<TaggedValue>>,
}

impl Kept {
    fn new() -> Self {
        Self {
            heap: new_shared_heap(),
            homes: Vec::new(),
            scopes: Vec::new(),
            objects: Vec::new(),
        }
    }

    fn mutate<R>(&self, f: impl for<'gc> FnOnce(&Cx<'gc>) -> R) -> R {
        let mut driver = GcDriver::acquire(&self.heap).expect("the carrier's driver is free");
        driver.mutate(&Instance::default(), |cx| f(cx))
    }

    /// The object numbered `i`.
    fn object<'gc>(&self, cx: &Cx<'gc>, i: usize) -> Value<'gc> {
        cx.brand(self.objects[i].expect("an object that was not dropped"))
    }

    fn syntax<'gc>(&self, cx: &Cx<'gc>, i: usize) -> Syntax<'gc> {
        cx.syntax(self.object(cx, i)).expect("a syntax object")
    }

    fn collect(&self) {
        collect_only(&mut self.heap.borrow_mut(), |visitor| {
            for home in &self.homes {
                walks::env(visitor, home);
            }
            for object in self.objects.iter().flatten() {
                visitor.pinned(object.to_word());
            }
        });
    }

    /// The sets and the binders there are, and what they have charged.
    fn tables(&self) -> (usize, usize, usize) {
        let heap = self.heap.borrow();
        heap.syntax.with(|SyntaxTables { sets, binders }| {
            (
                sets.len(),
                binders.len(),
                sets.charged() + binders.charged(),
            )
        })
    }
}

/// The scopes of an object's two sets.
fn scopes_of(cx: &Cx<'_>, syntax: &Syntax<'_>) -> [Vec<Scope>; 2] {
    (cx.heap().syntax).with(|SyntaxTables { sets, .. }| {
        [syntax.data.scopes, syntax.data.pending].map(|set| sets.scopes(set))
    })
}

// ---- Against the model (`scripts/syntax_case/objects.py`, whose docstring
// says what a line is).

impl Kept {
    fn number(word: &str) -> usize {
        word.parse().unwrap_or_else(|_| panic!("a number: {word}"))
    }

    /// The datum at the front of `text`, and what follows it.
    fn read<'gc, 't>(&self, cx: &Cx<'gc>, text: &'t str) -> (Value<'gc>, &'t str) {
        let text = text.trim_start();
        if let Some(rest) = text.strip_prefix("#(") {
            let (parts, _, rest) = self.read_parts(cx, rest);
            return (cx.alloc_vector(parts), rest);
        }
        if let Some(rest) = text.strip_prefix('(') {
            let (parts, tail, rest) = self.read_parts(cx, rest);
            return (cx.list_from_iter_with_tail(parts, tail), rest);
        }
        let end = text.find([' ', ')', '(']).unwrap_or(text.len());
        let (word, rest) = text.split_at(end);
        let value = match word.as_bytes()[0] {
            b'#' => self.object(cx, Self::number(&word[1..])),
            b'@' => cx.alloc_source_identifier(word[1..].into()),
            b'0'..=b'9' => Value::fixnum(Self::number(word) as i64),
            _ => cx.intern_symbol(word),
        };
        (value, rest)
    }

    fn read_parts<'gc, 't>(
        &self,
        cx: &Cx<'gc>,
        mut text: &'t str,
    ) -> (Vec<Value<'gc>>, Value<'gc>, &'t str) {
        let (mut parts, mut tail) = (Vec::new(), Value::NULL);
        loop {
            text = text.trim_start();
            if let Some(rest) = text.strip_prefix(')') {
                return (parts, tail, rest);
            }
            let dotted = text.strip_prefix(". ");
            let (value, rest) = self.read(cx, dotted.unwrap_or(text));
            match dotted {
                Some(_) => tail = value,
                None => parts.push(value),
            }
            text = rest;
        }
    }

    fn show<'gc>(&self, cx: &Cx<'gc>, value: Value<'gc>) -> String {
        let Some(syntax) = cx.syntax(value) else {
            return match value {
                Value::NULL => "()".to_owned(),
                number => number.as_fixnum().expect("a number").to_string(),
            };
        };
        let datum = syntax.datum();
        let what = if datum.is_pair() {
            "pair".to_owned()
        } else if datum.is_vector() {
            format!("vector {}", cx.vector_elements(datum).len())
        } else {
            cx.get_symbol_name(datum).expect("a symbol").to_owned()
        };
        let sets = scopes_of(cx, &syntax).map(|scopes| {
            let number = |scope| self.scopes.iter().position(|s| *s == scope).unwrap();
            let numbers: Vec<_> = scopes.into_iter().map(|s| number(s).to_string()).collect();
            numbers.join(" ")
        });
        let home = match syntax.home() {
            Home::Nowhere => "-".to_owned(),
            Home::Bare => "bare".to_owned(),
            Home::Namespace(specifier) => {
                let (env, _) = cx.get_environment_specifier(specifier).unwrap();
                let home = self.homes.iter().position(|home| Rc::ptr_eq(home, &env));
                home.unwrap().to_string()
            }
        };
        format!("{what} {{{}}} {{{}}} {home}", sets[0], sets[1])
    }

    /// Keep what `make` makes, and show it.
    fn made(&mut self, make: impl for<'gc> FnOnce(&Self, &Cx<'gc>) -> Value<'gc>) -> String {
        let (word, shown) = self.mutate(|cx| {
            let value = make(self, cx);
            (value.tagged(), self.show(cx, value))
        });
        self.objects.push(Some(word));
        shown
    }

    fn define_home<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let env = Rc::new(Environment::with_heap(&self.heap));
        for word in names {
            match word.split_once('=') {
                None => env.define(&self.heap, word, TaggedValue::fixnum(0)),
                Some((name, other)) => {
                    let (home, other) = other.split_once('.').unwrap();
                    let cell = self.homes[Self::number(home)].cell_of(&self.heap, other);
                    env.import_cell(&self.heap, name, cell.unwrap());
                }
            }
        }
        self.homes.push(env);
    }

    fn means(&self, cx: &Cx<'_>, i: usize) -> String {
        match cx.resolve_syntax(&self.syntax(cx, i)) {
            None => "nothing".to_owned(),
            // The number and the object it was filed with, both still there.
            Some(Meaning::Binder(binding)) => {
                let (number, held) = cx.get_pair(binding);
                if held != Value::NULL {
                    self.show(cx, held);
                }
                format!("binder {}", number.as_fixnum().unwrap())
            }
            Some(Meaning::Home(location)) => {
                // The home that defined it, which is the first that has it.
                let found = self.homes.iter().enumerate().find_map(|(i, home)| {
                    let mut names = ["a", "b", "c"].into_iter();
                    let name = names.find(|name| {
                        home.binding_location(&self.heap, name).as_ref() == Some(&location)
                    })?;
                    Some(format!("home {i}.{name}"))
                });
                found.expect("a binding of a home")
            }
        }
    }

    fn answer(&mut self, request: &str) -> String {
        let mut words = request.split(' ');
        let (verb, rest) = (words.next().unwrap(), words.clone());
        let mut word = || {
            words
                .next()
                .unwrap_or_else(|| panic!("more words: {request}"))
        };
        let yes_or_no = |yes| if yes { "yes" } else { "no" }.to_owned();
        match verb {
            "home" => self.define_home(rest),
            "scope" => {
                let scope = match (word(), rest.clone().nth(1)) {
                    ("rib", None) => Scope::rib(),
                    ("splice", None) => Scope::splicing_rib(),
                    ("start", None) => Scope::start(),
                    ("lone", None) => Scope::lone_end(),
                    ("end", Some(start)) => Scope::end_of(self.scopes[Self::number(start)]),
                    other => panic!("a scope: {other:?}"),
                };
                self.scopes.push(scope);
            }
            "wrap" => {
                let (_, rest) = request.split_once(' ').unwrap();
                let (home, text) = rest.split_once(' ').unwrap();
                return self.made(|kept, cx| {
                    let home = match home {
                        "-" => Home::Nowhere,
                        "bare" => Home::Bare,
                        i => Home::Namespace(cx.mutable_specifier(&kept.homes[Self::number(i)])),
                    };
                    let (datum, rest) = kept.read(cx, text);
                    assert_eq!(rest, "", "{request}");
                    cx.alloc_syntax(&cx.wrap_syntax(datum, home))
                });
            }
            "as" => {
                let (_, rest) = request.split_once(' ').unwrap();
                let (like, text) = rest.split_once(' ').unwrap();
                return self.made(|kept, cx| {
                    let like = kept.syntax(cx, Self::number(like));
                    let (datum, rest) = kept.read(cx, text);
                    assert_eq!(rest, "", "{request}");
                    cx.alloc_syntax(&cx.wrap_syntax_as(datum, &like))
                });
            }
            "put" => {
                let (i, scope) = (Self::number(word()), self.scopes[Self::number(word())]);
                return self.made(|kept, cx| {
                    let object = kept.object(cx, i);
                    match cx.syntax(object) {
                        Some(syntax) => cx.alloc_syntax(&cx.with_scope(&syntax, scope)),
                        None => object,
                    }
                });
            }
            "part" => {
                let (i, at) = (Self::number(word()), Self::number(word()));
                return self.made(|kept, cx| {
                    let syntax = kept.syntax(cx, i);
                    let datum = syntax.datum();
                    let part = match (datum.is_pair(), at) {
                        (true, 0) => cx.car(datum),
                        (true, _) => cx.cdr(datum),
                        (false, _) => cx.vector_ref(datum, at),
                    };
                    cx.alloc_syntax(&cx.syntax_part(&syntax, part))
                });
            }
            "file" => {
                let (i, definition) = (Self::number(word()), word() == "definition");
                let number = Self::number(word()) as i64;
                let held = rest.clone().nth(3).map(Self::number);
                return self.mutate(|cx| {
                    let held = held.map_or(Value::NULL, |i| self.object(cx, i));
                    let binding = cx.alloc_pair(Value::fixnum(number), held);
                    match cx.file_binder(&self.syntax(cx, i), definition, binding) {
                        Filed::New => "new".to_owned(),
                        Filed::Over(old) => format!("over {}", cx.car(old).as_fixnum().unwrap()),
                        Filed::Namespace => "namespace".to_owned(),
                    }
                });
            }
            "means" => return self.mutate(|cx| self.means(cx, Self::number(word()))),
            "bound" | "free" => {
                let (a, b) = (Self::number(word()), Self::number(word()));
                return self.mutate(|cx| {
                    let (a, b) = (self.syntax(cx, a), self.syntax(cx, b));
                    yes_or_no(match verb {
                        "bound" => cx.bound_identifiers_equal(&a, &b),
                        _ => cx.free_identifiers_equal(&a, &b),
                    })
                });
            }
            "drop" => self.objects[Self::number(word())] = None,
            "collect" => {
                self.collect();
                return self.tables().1.to_string();
            }
            other => panic!("a request: {other}"),
        }
        String::new()
    }
}

/// The model's answers to random sequences of what an expander does, with
/// collections among them (`scripts/syntax_case/objects.py` says how to make
/// more, and `PATINA_SYNTAX_SEQUENCES` names a file of them). At the end of
/// each, nothing is left.
#[test]
fn syntax_sequences_get_the_models_answers() {
    let text = match std::env::var_os("PATINA_SYNTAX_SEQUENCES") {
        Some(file) => std::fs::read_to_string(&file).expect("the file of sequences"),
        None => include_str!("sequences.txt").to_owned(),
    };
    let (mut kept, mut sequences) = (Kept::new(), 0);
    let end = |kept: &mut Kept, at: usize| {
        kept.objects.clear();
        kept.collect();
        assert_eq!(kept.tables(), (0, 0, 0), "before line {at}");
    };
    for (at, line) in (1..).zip(text.lines()) {
        if line == "sequence" {
            end(&mut kept, at);
            (kept, sequences) = (Kept::new(), sequences + 1);
            if cfg!(miri) && sequences > 3 {
                return;
            }
            continue;
        }
        let (request, expected) = line.split_once(" => ").unwrap_or((line, ""));
        assert_eq!(kept.answer(request), expected, "line {at}: {request}");
    }
    end(&mut kept, text.lines().count());
    assert!(sequences > 0, "no sequence");
}

// ---- What a step costs (#667).

/// A name of a library's, as a template has it.
fn of_library<'gc>(cx: &Cx<'gc>, library: Value<'gc>, name: &str) -> Value<'gc> {
    cx.alloc_syntax(&cx.wrap_syntax(cx.intern_symbol(name), Home::Namespace(library)))
}

/// The car and the cdr of a use, as the matcher of a pattern reads them.
fn open<'gc>(cx: &Cx<'gc>, syntax: &Syntax<'gc>) -> (Syntax<'gc>, Syntax<'gc>) {
    let (car, cdr) = cx.get_pair(syntax.datum());
    (cx.syntax_part(syntax, car), cx.syntax_part(syntax, cdr))
}

/// The start of a step on `form`, `template` of it, and the end on what that
/// makes, which is the result of the step.
fn step<'gc>(
    cx: &Cx<'gc>,
    form: &Syntax<'gc>,
    template: impl FnOnce(&Syntax<'gc>) -> Value<'gc>,
) -> Syntax<'gc> {
    let start = Scope::start();
    let made = template(&cx.with_scope(form, start));
    cx.with_scope(&cx.wrap_syntax(made, Home::Bare), Scope::end_of(start))
}

/// The entries of the table of sets that were read, those that were made, and
/// the heap's objects that were made.
fn spent(cx: &Cx<'_>) -> [usize; 3] {
    let heap = cx.heap();
    let (read, made) =
        (heap.syntax).with(|SyntaxTables { sets, .. }| (sets.read.get(), sets.len()));
    [read, made, heap.allocs_since_gc.get()]
}

/// What each of `levels` rounds spends on the form that the round before left.
fn rounds<'gc>(
    cx: &Cx<'gc>,
    levels: usize,
    mut form: Syntax<'gc>,
    mut round: impl FnMut(&Syntax<'gc>) -> Syntax<'gc>,
) -> Vec<[usize; 3]> {
    let started = std::time::Instant::now();
    let each = (0..levels).map(|_| {
        let before = spent(cx);
        form = round(&form);
        let after = spent(cx);
        [0, 1, 2].map(|i| after[i] - before[i])
    });
    let each = each.collect();
    let time = started.elapsed() / levels as u32;
    println!("{levels} levels: {time:?} each");
    each
}

/// Every round but the first few costs the same, however deep it is in the
/// form, and however much of the form is left below.
fn cost_the_same(each: &[[usize; 3]]) {
    let (first, rest) = each[3..].split_first().unwrap();
    println!("entries read, entries made, objects made: {first:?}");
    let other = rest.iter().position(|cost| cost != first);
    assert_eq!(
        other,
        None,
        "{first:?}, and then {:?}",
        rest[other.unwrap_or(0)]
    );
}

const DEEP: usize = if cfg!(miri) { 20 } else { 3_000 };

/// A `let` in a `let`, and so on, each a use of a macro that writes a
/// `lambda`: a step, the two parts of the result, a rib for the formals and the
/// body, a binder for the variable, and a reference to the one further out. No
/// level costs more than another, so the code costs what its size is: a step
/// makes its change on the outside, and never goes down the form (#667).
#[test]
fn a_step_over_a_deep_form_costs_what_one_over_a_flat_form_does() {
    let kept = Kept::new();
    let env = Rc::new(Environment::with_heap(&kept.heap));
    kept.mutate(|cx| {
        let library = cx.mutable_specifier(&env);
        let [let_, x] = ["let", "x"].map(|name| cx.intern_symbol(name));
        // (let (x x) (let (x x) … x))
        let form = (0..DEEP).fold(x, |body, _| {
            let binding = cx.list_from_iter_with_tail([x], x);
            cx.list_from_iter([let_, binding, body])
        });
        let form = cx.wrap_syntax(form, Home::Namespace(library));
        let mut level = 0;
        let each = rounds(cx, DEEP, form, |form| {
            // ((lambda x body) value)
            let result = step(cx, form, |form| {
                let (keyword, rest) = open(cx, form);
                assert_eq!(cx.resolve_syntax(&keyword), None);
                let (binding, rest) = open(cx, &rest);
                let (name, value) = open(cx, &binding);
                let (body, _) = open(cx, &rest);
                let [name, value, body] = [name, value, body].map(|part| cx.alloc_syntax(&part));
                let lambda = [of_library(cx, library, "lambda"), name, body];
                cx.list_from_iter([cx.list_from_iter(lambda), value])
            });
            let (operator, operands) = open(cx, &result);
            let (_, rest) = open(cx, &operator);
            let (value, _) = open(cx, &operands);
            let outer = (level > 0).then(|| Meaning::Binder(Value::fixnum(level - 1)));
            assert_eq!(cx.resolve_syntax(&value), outer);
            let rib = Scope::rib();
            let (name, rest) = open(cx, &cx.with_scope(&rest, rib));
            assert_eq!(
                cx.file_binder(&name, false, Value::fixnum(level)),
                Filed::New
            );
            level += 1;
            open(cx, &rest).0
        });
        cost_the_same(&each);
    });
}

/// A `cond` of many clauses, each step of which takes the first and hands on
/// the others: as one thing, and then clause by clause, where a step does cost
/// more the more clauses there are, but the sets do not grow.
#[test]
fn a_step_over_a_long_form_costs_what_one_over_a_short_form_does() {
    let kept = Kept::new();
    let env = Rc::new(Environment::with_heap(&kept.heap));
    for (length, apart) in [(DEEP, false), (DEEP / 4, true)] {
        kept.mutate(|cx| {
            let library = cx.mutable_specifier(&env);
            let [cond, test] = ["cond", "test"].map(|name| cx.intern_symbol(name));
            let clause = cx.list_from_iter([test, test]);
            let clauses = cx.list_from_iter((0..length + 1).map(|_| clause));
            let form = cx.wrap_syntax(cx.alloc_pair(cond, clauses), Home::Namespace(library));
            let each = rounds(cx, length, form, |form| {
                // (if test test (cond clause …))
                let result = step(cx, form, |form| {
                    let (_, clauses) = open(cx, form);
                    let (clause, mut rest) = open(cx, &clauses);
                    let mut others = Vec::new();
                    while apart && rest.datum() != Value::NULL {
                        let (clause, more) = open(cx, &rest);
                        others.push(cx.alloc_syntax(&clause));
                        rest = more;
                    }
                    let rest = cx.list_from_iter_with_tail(others, cx.alloc_syntax(&rest));
                    let again = cx.alloc_pair(of_library(cx, library, "cond"), rest);
                    let (test, rest) = open(cx, &clause);
                    let [test, rest] = [test, open(cx, &rest).0].map(|part| cx.alloc_syntax(&part));
                    cx.list_from_iter([of_library(cx, library, "if"), test, rest, again])
                });
                let (_, rest) = open(cx, &result);
                let (_, rest) = open(cx, &rest);
                let (_, rest) = open(cx, &rest);
                open(cx, &rest).0
            });
            if apart {
                let made: usize = each.iter().map(|[_, made, _]| made).sum();
                assert!(made <= 8 * length, "{made} sets");
            } else {
                cost_the_same(&each);
            }
        });
    }
}

/// A name that is bound far out is looked for at each scope on the way, and
/// one that no binder has at none. A collection follows as many scopes, with a
/// loop.
#[test]
fn a_set_of_many_scopes_is_walked_in_a_loop() {
    let depth = if cfg!(miri) { 300 } else { 200_000 };
    let mut kept = Kept::new();
    let words = kept.mutate(|cx| {
        let wrap = |name| cx.wrap_syntax(cx.intern_symbol(name), Home::Nowhere);
        let outermost = cx.with_scope(&wrap("x"), Scope::rib());
        assert_eq!(cx.file_binder(&outermost, false, Value::TRUE), Filed::New);
        let deep = (0..depth).fold(outermost, |x, _| cx.with_scope(&x, Scope::rib()));
        [
            cx.alloc_syntax(&deep).tagged(),
            cx.alloc_syntax(&wrap("y")).tagged(),
        ]
    });
    kept.objects.extend(words.map(Some));
    kept.collect();
    assert_eq!((kept.tables().0, kept.tables().1), (depth + 1, 1));
    kept.mutate(|cx| {
        let started = std::time::Instant::now();
        let meaning = cx.resolve_syntax(&kept.syntax(cx, 0));
        println!("a lookup through {depth} scopes: {:?}", started.elapsed());
        assert_eq!(meaning, Some(Meaning::Binder(Value::TRUE)));
        let before = spent(cx);
        assert_eq!(cx.resolve_syntax(&kept.syntax(cx, 1)), None);
        assert_eq!(spent(cx), before);
    });
    kept.objects.clear();
    kept.collect();
    assert_eq!(kept.tables(), (0, 0, 0));
}

// ---- Places in the source.

/// A name has the place where it was read, wherever it is moved to and
/// whatever is put on it, and a list the span that its head was read with
/// (#792), if the head is wrapped too.
#[test]
fn a_name_keeps_its_place_and_a_list_has_its_heads() {
    let kept = Kept::new();
    let mut map = SourceMap::new();
    map.set_source_text("(f x)".into());
    let [form_at, f_at, x_at] =
        [(1, 6), (2, 3), (4, 5)].map(|(from, to)| map.location("s.scm", 1, from, 1, to));
    kept.mutate(|cx| {
        let [f, x] = ["f", "x"].map(|name| cx.alloc_source_identifier(name.into()));
        cx.record_head_source(f, &f_at, &form_at);
        cx.record_source(x, x_at.clone());
        let form = cx.wrap_syntax(cx.list_from_iter([f, x]), Home::Nowhere);
        assert_eq!(cx.syntax_source(&form), Some(form_at.clone()));
        let form = cx.with_scope(&form, Scope::start());
        let (head, rest) = open(cx, &form);
        let (x, _) = open(cx, &rest);
        assert_eq!(cx.syntax_source(&head), Some(f_at));
        assert_eq!(cx.syntax_source(&x), Some(x_at.clone()));
        // (_ rest): a list of another head has no place of its own.
        assert_eq!(cx.syntax_source(&rest), None);
        // In a template: `(<x> <f>)`, then `(<f>)`.
        let [head, x] = [head, x].map(|part| cx.alloc_syntax(&cx.with_scope(&part, Scope::rib())));
        let moved = cx.wrap_syntax(cx.list_from_iter([x, head]), Home::Bare);
        assert_eq!(cx.syntax_source(&moved), None);
        let (x, rest) = open(cx, &moved);
        assert_eq!(cx.syntax_source(&x), Some(x_at));
        assert_eq!(cx.syntax_source(&rest), Some(form_at));
        let plain = cx.wrap_syntax(cx.intern_symbol("f"), Home::Nowhere);
        assert_eq!(cx.syntax_source(&plain), None);
    });
}

// ---- What the expander asks of an object.

/// A name's marks are the ends of the steps that made it, the newest of which
/// is the last step. A rib is no mark, and neither is left of a step that a
/// name only went through.
#[test]
fn the_marks_of_a_name_are_the_steps_that_made_it() {
    let mut kept = Kept::new();
    let (word, first, second) = kept.mutate(|cx| {
        let used = cx.wrap_syntax(cx.intern_symbol("x"), Home::Nowhere);
        assert_eq!(cx.identifier_in(&used), Some("x"));
        assert_eq!(
            (cx.marks_of(&used), cx.made_by(&used)),
            (ScopeSet::new(), None)
        );
        let bare = cx.wrap_syntax(cx.intern_symbol("x"), Home::Bare);
        assert_eq!(cx.identifier_in(&bare), None);
        assert_eq!(cx.identifier_in(&bare.at_home(Home::Nowhere)), Some("x"));

        let (one, two) = (Scope::start(), Scope::start());
        let (first, second) = (Scope::end_of(one), Scope::end_of(two));
        let through = cx.with_scope(&cx.with_scope(&used, one), first);
        assert_eq!(through, used);
        let made = cx.with_scope(&cx.with_scope(&used, first), Scope::rib());
        assert_eq!(cx.marks_of(&made), ScopeSet::singleton(first.id()));
        let made = cx.with_scope(&made, second);
        let marks = ScopeSet::from_iter([first.id(), second.id()]);
        assert_eq!(
            (cx.marks_of(&made), cx.made_by(&made)),
            (marks, Some(second.id()))
        );
        (cx.alloc_syntax(&made).tagged(), first.id(), second.id())
    });
    // What an object carries is known to who asks for a scope (#789).
    kept.objects.push(Some(word));
    let carried = |kept: &Kept| {
        let heap = kept.heap.borrow();
        [first, second].map(|scope| heap.scope_is_carried(scope))
    };
    kept.collect();
    assert_eq!(carried(&kept), [true; 2]);
    kept.objects.clear();
    kept.collect();
    assert_eq!(carried(&kept), [false; 2]);
}

/// A binder answers before the home does, whatever it was filed for.
#[test]
fn a_binder_is_found_without_the_home() {
    let kept = Kept::new();
    kept.mutate(|cx| {
        let free = cx.wrap_syntax(cx.intern_symbol("x"), Home::Nowhere);
        assert_eq!(cx.binder_of(&free), None);
        let bound = cx.with_scope(&free, Scope::rib());
        cx.file_binder(&bound, false, Value::TRUE);
        assert_eq!(cx.binder_of(&bound), Some(Value::TRUE));
        assert_eq!(
            cx.binder_of(&cx.with_scope(&bound, Scope::rib())),
            Some(Value::TRUE)
        );
        assert_eq!(cx.binder_of(&free), None);
    });
}

/// A handle keeps the scopes of what it holds, also of what nothing wraps, and
/// so the binder that is filed under them, through a collection.
#[test]
fn a_handle_keeps_the_scopes_of_any_syntax() {
    let kept = Kept::new();
    let rib = Scope::rib();
    fn binder<'gc>(cx: &Cx<'gc>, like: &Syntax<'gc>) -> Option<TaggedValue> {
        let x = cx.wrap_syntax_as(cx.intern_symbol("x"), like);
        cx.binder_of(&x).map(|found| found.tagged())
    }
    let handles = kept.mutate(|cx| {
        let list = cx.alloc_pair(Value::TRUE, Value::NULL);
        [Value::NULL, Value::TRUE, list].map(|datum| {
            let syntax = cx.with_scope(&cx.wrap_syntax(datum, Home::Nowhere), rib);
            cx.hold_syntax(&syntax)
        })
    });
    kept.mutate(|cx| {
        let x = cx.wrap_syntax(cx.intern_symbol("x"), Home::Nowhere);
        cx.file_binder(&cx.with_scope(&x, rib), false, Value::FALSE);
    });
    kept.collect();
    kept.mutate(|cx| {
        for handle in &handles {
            let syntax = cx.held_syntax(handle);
            assert_eq!(binder(cx, &syntax), Some(TaggedValue::FALSE));
        }
        let list = cx.held_syntax(&handles[2]);
        assert_eq!(
            cx.syntax_spine(&list).map(|(parts, _)| parts.len()),
            Some(1)
        );
    });
    // Without one the binder is gone, which is what the handles kept.
    drop(handles);
    kept.collect();
    assert_eq!(kept.tables().1, 0);
}

/// The elements of a list have the change that waited at its outside, and
/// what is no list is its own end. A circular one is found out, however long.
#[test]
fn a_list_is_taken_apart_with_the_change_that_waited() {
    let kept = Kept::new();
    kept.mutate(|cx| {
        let [a, b] = ["a", "b"].map(|name| cx.intern_symbol(name));
        let end = Scope::end_of(Scope::start());
        let apart = |datum| {
            let list = cx.with_scope(&cx.wrap_syntax(datum, Home::Nowhere), end);
            let (elements, tail) = cx.syntax_spine(&list)?;
            for x in &elements {
                assert_eq!(cx.made_by(x), Some(end.id()));
            }
            let data = elements.iter().map(|x| x.datum()).collect::<Vec<_>>();
            Some((data, tail.datum()))
        };
        assert_eq!(
            apart(cx.list_from_iter([a, b])),
            Some((vec![a, b], Value::NULL))
        );
        assert_eq!(apart(cx.alloc_pair(a, b)), Some((vec![a], b)));
        assert_eq!(apart(a), Some((Vec::new(), a)));
        assert_eq!(apart(Value::NULL), Some((Vec::new(), Value::NULL)));
        for length in [1, 2, 63, 64, 65, 200] {
            let last = cx.alloc_pair(a, Value::NULL);
            let list = (1..length).fold(last, |rest, _| cx.alloc_pair(b, rest));
            assert_eq!(apart(list).map(|(data, _)| data.len()), Some(length));
            cx.set_cdr(last, list);
            assert_eq!(apart(list), None, "a circle of {length}");
            assert_eq!(apart(cx.alloc_pair(a, list)), None);
        }
    });
}

/// `syntax->datum`: what holds no syntax stays the object it was, shared and
/// circular parts stay so, and one datum has one copy for who keeps them.
#[test]
fn data_is_what_is_left_without_the_wrapping() {
    let kept = Kept::new();
    kept.mutate(|cx| {
        let x = cx.intern_symbol("x");
        let wrapped = cx.alloc_syntax(&cx.wrap_syntax(x, Home::Nowhere));
        let stripped = &mut HashMap::new();
        assert_eq!(cx.strip_syntax(wrapped, stripped), x);
        assert_eq!(cx.strip_syntax(Value::TRUE, stripped), Value::TRUE);

        let plain = cx.list_from_iter([x, Value::TRUE]);
        assert_eq!(cx.strip_syntax(plain, stripped), plain);

        // #(plain shared shared), where shared is (<x> . <x>).
        let shared = cx.alloc_pair(wrapped, wrapped);
        let vector = cx.alloc_vector(vec![plain, shared, shared]);
        let data = cx.strip_syntax(vector, stripped);
        assert_eq!(cx.vector_ref(data, 0), plain);
        let copy = cx.vector_ref(data, 1);
        assert_eq!(cx.get_pair(copy), (x, x));
        assert_eq!(cx.vector_ref(data, 2), copy);
        // The same again, and within another.
        assert_eq!(cx.strip_syntax(vector, stripped), data);
        let around = cx.strip_syntax(cx.alloc_pair(shared, Value::NULL), stripped);
        assert_eq!(cx.get_pair(around), (copy, Value::NULL));
        assert_ne!(cx.strip_syntax(shared, &mut HashMap::new()), copy);

        // (<x> . itself), behind a syntax object.
        let circle = cx.alloc_pair(wrapped, Value::NULL);
        cx.set_cdr(circle, circle);
        let outside = cx.alloc_syntax(&cx.wrap_syntax(circle, Home::Nowhere));
        let data = cx.strip_syntax(outside, stripped);
        assert_eq!(cx.get_pair(data), (x, data));
    });
}
