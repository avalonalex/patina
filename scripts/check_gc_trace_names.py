#!/usr/bin/env python3
"""Check that the collector's trace code names every field (#623).

Every trace function and root provider takes its struct apart by name, so a
field added later is error E0027 until someone decides how it is traced. A
rest pattern would undo that silently, and so would a catch-all match arm for
a new enum variant. A field or payload that is deliberately not traced is
written `field: _` or `Variant(_)`, and its reason belongs beside it.

A structure that derives `Trace` (`patina_core::Trace`, #686) is not listed:
the derive takes it apart the same way, and a field it leaves out carries its
reason in `#[trace(skip, reason = "…")]`. What is listed is still written by
hand: the heap kinds' traces until `declare_layouts!` (stage 5a), the
marker's walks (a VM continuation's words among them since 4e.5, #945,
whose weak tables had a trace here until then), the host payload edge
(`trace_host`), core's walks of the structures shared off the heap
(`heap/walks.rs`, D1 (b) on #1053), the running code, `RunningCode`, a slot since #942, the VM's walk
of its frames, which reports the
registers each frame's map keeps and clears the rest (#906: `trace_frames`
and the `scan_frames` and `scan_window` it shares with a capture) — and
each root provider's `trace_roots`, a call to its derived trace.

For each function in TRACE_FUNCTIONS this fails on:
- a rest pattern, `..` closing a struct, tuple or slice pattern
  (`{ .. }`, `{ a, .. }`, `Some(..)`, `[a, ..]`). A range has an operand on
  one side and does not match, nor does indexing by the full range
  (`xs[..]`). A call with the full range, `f(..)`, reads as a tuple pattern
  and does match: pass a named range or the slice itself;
- a catch-all arm: `_` or a lone binding before `=>`, with or without a guard
  (`_ =>`, `other =>`, `_ if done =>`);
- an ignored field (`field: _`, `field: _name`) or positional payload
  (`Variant(_)`, `(_, x)`, `(_name, x)`) with no `//` comment on its line or
  on the line above it;
- a listed function that is not found, so a rename cannot drop it from the
  check unnoticed.

A function named here is checked wherever it is defined in its file, every
`impl` included. A new trace function or root provider is added here, and its
struct gets a sentinel test (`docs/GC_DESIGN.md` §5.4, AGENTS.md "New heap
object type"). So that a root provider cannot be left out, the check also
fails on an `impl` of `RootProvider`, generic or not (`unsafe impl
RootProvider<CoreModel> for X` since 5a.3, #1053), its header on one line or
wrapped across several, under crates/*/src, outside `#[cfg(test)]` code,
whose file is not listed here with `trace_roots`.

    check_gc_trace_names.py [REPO_ROOT]

Run by the Clippy job in .github/workflows/ci.yml; tested offline by
scripts/tests/test_check_gc_trace_names.py.
"""

import re
import sys
from pathlib import Path

# File (relative to the repository root) -> the trace functions in it.
TRACE_FUNCTIONS = {
    # The heap kinds' traces, until `declare_layouts!` (stage 5a), and the
    # marker's walks.
    "crates/patina-core/src/heap/gc.rs": [
        "drain",
        "trace_children",
        "trace_object_children",
        # Every host payload kind, by name (`host(id)`'s edge).
        "trace_host",
        "visit_link_table",
        "run_mark_phase",
        # The heap's own roots, which both markings trace.
        "trace_heap_roots",
    ],
    # Core's arenas as `MarkRegion`'s foreign space (5a.12c's groundwork):
    # the provider of the heap's own roots, the space's mark and trace, and
    # the edges of one object.
    "crates/patina-core/src/heap/arena_space.rs": [
        "trace_roots",
        "mark",
        "trace",
        "link_table",
        "mark_with_region",
    ],
    # A code descriptor's trace for the reference marker and the verifier
    # (5c.3, #1055); a major traces it by the layout table and the code
    # store entry (`CorePayloads::trace`, in arena_space.rs).
    "crates/patina-core/src/heap/block_code.rs": ["trace_vm_code"],
    # A VM closure's trace for the same walks (5c.4, #1055); a major traces
    # it by the layout table, its length read from its descriptor.
    "crates/patina-core/src/heap/block_closures.rs": ["trace_vm_closure"],
    # The small headered block kinds' (5c.5, #1055), for the same walks; a
    # major traces each by the layout table.
    "crates/patina-core/src/heap/block_objects.rs": ["trace_block_object"],
    # Core's walks of the structures shared off the heap through `Rc` (D1
    # (b), #1053): the walk state's queues and the drain, environments with
    # the frame account.
    "crates/patina-core/src/heap/walks.rs": [
        "env",
        "continuation",
        "cont_env",
        "expr_literals",
        "drain",
        "visit_env",
        "visit_env_chain",
    ],
    # The definitions macros introduced at top level, which a namespace holds
    # weakly (5c.9, #1055): the VM's renamed globals, and the tree-walker's
    # scoped entries (`ScopedBinding`).
    "crates/patina-core/src/introduced.rs": ["trace"],
    "crates/patina-core/src/environment.rs": ["trace"],
    # The walk of the VM's frames, the register stack's trace (#906, #908).
    # Its units' link tables were traced here by code id until #943, which
    # has the descriptors trace them, and its weak continuation tables until
    # 4e.5 (#945), which made each continuation a heap object of words.
    "crates/patina-vm/src/runtime/vm_state/gc_roots.rs": [
        "trace_roots",
        "trace_frames",
        "scan_frames",
        "scan_window",
    ],
    # The running code's descriptor, a slot (`RunningCode`, #942).
    "crates/patina-vm/src/runtime/execution_state.rs": ["trace"],
    # The root providers, each a call to its derived trace.
    "crates/patina-tree-walker/src/eval/cps_eval/gc_roots.rs": ["trace_roots"],
    # Core's adapter for a registrant that holds no unsafe code (Q3 (a) on
    # #1053): the library registry, whose crate forbids it, registers its
    # derived trace through it.
    "crates/patina-core/src/heap/weak_roots.rs": ["trace_roots"],
    # A compilation's literal pool, its entries reported as slots (#705).
    "crates/patina-core/src/literal_pool.rs": ["trace_roots"],
}

# `..` closing a pattern: after `{`, `(`, `[` or `,`, and before `}`, `)`,
# `]` or `,`, across line breaks. A range (`a..b`, `xs[i..]`) has an operand
# on one side and does not match. Neither does `xs[..]`, set apart by what
# precedes its `[` (INDEXED).
REST_PATTERN = re.compile(r"[{(\[,]\s*\.\.\s*[})\],]")
INDEXED = re.compile(r"[\w)\]]")
# An arm whose pattern is `_` or a lone binding, which matches every variant,
# a new one included. `true` and `false` are literals, not bindings.
CATCH_ALL_ARM = re.compile(
    r"(?:^|[{,|])\s*(?:ref\s+)?(?:mut\s+)?([a-z_][A-Za-z0-9_]*)\s*(?:\bif\b.*?)?=>"
)
LITERALS = {"true", "false"}
# A field matched by `_` or by a binding it then ignores (`_name`).
IGNORED_FIELD = re.compile(r"\b[A-Za-z_][A-Za-z0-9_]*\s*:\s*_\w*\s*[,})]")
# A positional payload matched by `_` or `_name`: `Variant(_)`, `(_, x)`.
IGNORED_PAYLOAD = re.compile(r"[(\[,]\s*_\w*\s*[)\],]")
STRING = re.compile(r'"(?:\\.|[^"\\])*"')


def code_of(line):
    """The line without its string literals and its `//` comment."""
    return STRING.sub('""', line).split("//", 1)[0]


def has_comment(line):
    return "//" in STRING.sub('""', line)


def block_end(lines, i):
    """The 0-based line on which the block that opens on or after line `i`
    closes, or None when a `;` ends the item first (a declaration without a
    body)."""
    depth = 0
    opened = False
    for j in range(i, len(lines)):
        code = code_of(lines[j])
        for ch in code:
            if ch == "{":
                depth += 1
                opened = True
            elif ch == "}":
                depth -= 1
        if opened and depth == 0:
            return j
        if not opened and code.rstrip().endswith(";"):
            return None
    return len(lines) - 1 if opened else None


def function_bodies(lines, name):
    """(first, last) 0-based line ranges of each `fn name` body in `lines`."""
    start = re.compile(r"\bfn\s+" + re.escape(name) + r"\b\s*[<(]")
    bodies = []
    i = 0
    while i < len(lines):
        if not start.search(code_of(lines[i])):
            i += 1
            continue
        last = block_end(lines, i)
        if last is None:
            # A trait's declaration: skip to its `;`.
            while i < len(lines) and not code_of(lines[i]).rstrip().endswith(";"):
                i += 1
            i += 1
            continue
        bodies.append((i, last))
        i = last + 1
    return bodies


def without_reason(lines, index):
    """Whether line `index` has no `//` comment and follows no comment line."""
    above = lines[index - 1].strip() if index > 0 else ""
    return not has_comment(lines[index]) and not above.startswith("//")


def check_source(path, text, names):
    """Every problem in the listed functions of one file, as messages."""
    lines = text.split("\n")
    problems = []
    for name in names:
        bodies = function_bodies(lines, name)
        if not bodies:
            problems.append(f"{path}: fn {name} not found; update TRACE_FUNCTIONS")
            continue
        for first, last in bodies:
            code = [code_of(line) for line in lines[first : last + 1]]
            joined = "\n".join(code)
            for match in REST_PATTERN.finditer(joined):
                at = match.start()
                if joined[at] == "[" and at > 0 and INDEXED.match(joined[at - 1]):
                    continue
                line = first + joined.count("\n", 0, at) + 1
                problems.append(
                    f"{path}:{line}: `..` in fn {name}: name every field, "
                    "and write a deliberate non-trace `field: _` with its reason"
                )
            for offset, line_code in enumerate(code):
                number = first + offset + 1
                for arm in CATCH_ALL_ARM.finditer(line_code):
                    if arm.group(1) not in LITERALS:
                        problems.append(
                            f"{path}:{number}: catch-all arm `{arm.group(1)}` in fn {name}: "
                            "match every variant"
                        )
                if IGNORED_FIELD.search(line_code) and without_reason(lines, first + offset):
                    problems.append(
                        f"{path}:{number}: `field: _` in fn {name} without a reason: "
                        "say in a comment on its line or the line above what it holds "
                        "instead of a value, or which test pins it"
                    )
                if IGNORED_PAYLOAD.search(line_code) and without_reason(lines, first + offset):
                    problems.append(
                        f"{path}:{number}: `_` payload in fn {name} without a reason: "
                        "say in a comment on its line or the line above what it holds "
                        "instead of a value"
                    )
    return problems


# An `impl` of `RootProvider`, generic or not, up to its `for`: `impl
# RootProvider for X`, `unsafe impl<T: Trace> RootProvider<CoreModel> for
# W<T>`, with or without a path, and across the line break rustfmt puts
# before a long header's `for`. Matched over a file's code with its lines
# joined, never past a `{`, `}` or `;`, so it cannot run from one item into
# the next; `-> impl RootProvider<M>` meets its body's `{` first.
ROOT_PROVIDER_IMPL = re.compile(
    r"\bimpl\b[^{};]*?\bRootProvider\b\s*(?:<[^{};]*?>)?\s+for\b"
)
CFG_TEST = re.compile(r"^\s*#\[cfg\(test\)\]\s*$")
MODULE = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*([;{])")


def test_modules(lines):
    """The `#[cfg(test)]` modules of one file: the (first, last) line ranges
    of those written inline, and the names of those declared `mod name;`."""
    inline = []
    declared = []
    for i, line in enumerate(lines):
        if not CFG_TEST.match(line):
            continue
        j = i + 1
        while j < len(lines) and (
            not lines[j].strip() or lines[j].strip().startswith(("#[", "//"))
        ):
            j += 1
        module = MODULE.match(code_of(lines[j])) if j < len(lines) else None
        if module is None:
            continue
        if module.group(2) == ";":
            declared.append(module.group(1))
        else:
            last = block_end(lines, j)
            inline.append((j, last if last is not None else j))
    return inline, declared


def module_paths(path, name):
    """The files `mod name;` in `path` may name, and the directory of its
    submodules."""
    if path.name in ("mod.rs", "lib.rs", "main.rs"):
        base = path.parent
    else:
        base = path.parent / path.stem
    return {base / f"{name}.rs", base / name / "mod.rs"}, base / name


def unchecked_root_providers(root, trace_functions):
    """Every `impl` of `RootProvider` under crates/*/src, outside test code,
    whose file TRACE_FUNCTIONS does not list with `trace_roots`, as messages."""
    sources = sorted(root.glob("crates/*/src/**/*.rs"))
    texts = {path: path.read_text().split("\n") for path in sources}
    test_files = set()
    test_dirs = []
    for path, lines in texts.items():
        for name in test_modules(lines)[1]:
            files, directory = module_paths(path, name)
            test_files |= files
            test_dirs.append(directory)
    problems = []
    for path, lines in texts.items():
        if path in test_files or any(d in path.parents for d in test_dirs):
            continue
        relative = path.relative_to(root).as_posix()
        if "trace_roots" in trace_functions.get(relative, ()):
            continue
        inline = test_modules(lines)[0]
        joined = "\n".join(code_of(line) for line in lines)
        for match in ROOT_PROVIDER_IMPL.finditer(joined):
            i = joined.count("\n", 0, match.start())
            if not any(first <= i <= last for first, last in inline):
                problems.append(
                    f"{relative}:{i + 1}: a root provider the check does not read: "
                    "add its file to TRACE_FUNCTIONS with trace_roots"
                )
    return problems


def main(argv):
    root = Path(argv[1]) if len(argv) > 1 else Path(__file__).resolve().parents[1]
    problems = []
    for relative, names in TRACE_FUNCTIONS.items():
        path = root / relative
        if not path.is_file():
            problems.append(f"{relative}: file not found; update TRACE_FUNCTIONS")
            continue
        problems.extend(check_source(relative, path.read_text(), names))
    problems.extend(unchecked_root_providers(root, TRACE_FUNCTIONS))
    for problem in problems:
        print(problem)
    if problems:
        print(f"check_gc_trace_names: {len(problems)} problem(s) in the trace code (#623)")
        return 1
    count = sum(len(names) for names in TRACE_FUNCTIONS.values())
    print(f"check_gc_trace_names: {count} trace functions name every field")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
