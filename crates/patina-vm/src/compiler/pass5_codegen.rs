//! Pass 5 — Code Generation
//!
//! Walks `RegExpr` and emits `Instruction`s into `CodeObject`s. Nested lambdas
//! are compiled recursively; each is named by its own `CodeObjectId::label`,
//! which a `MakeClosure` instruction in the parent refers to it by until
//! `VmState::load_unit` gives it an id.
//!
//! Label patching: forward jumps (`JumpIf`, `JumpUnless`, `Jump`) are emitted
//! with target `0` and patched after the target instruction is known.
//!
//! Two-pass top-level define: `Begin([Define, ...])` pre-scans all `Define`
//! names so forward references within the same compilation unit work.
//! (In A2 this is a no-op because globals are resolved at runtime.)
//!
//! Link indices (#836): an instruction that names a global carries an index
//! into the unit's link table in place of the name. One interner serves the
//! whole unit, passed down into each lambda's `Codegen` and back, so a
//! spelling has one index across the unit, given in the order its first
//! operand is emitted; every member holds the one table it becomes. An
//! operand the desugarer linked (#837) is keyed by its record instead
//! (`OperandKey`), so it has an index of its own beside an unlinked operand
//! of the same spelling, and its entry is pinned to the record
//! (`LinkTable::with_links`).
//!
//! See VM_COMPILER.md §Pass 5.

use super::liveness::{Liveness, is_suspension_point, registers_named};
use super::pass4_registers::{CaptureSource, RegBindings, RegExpr, RegExprKind, RegLambda};
use super::primitive_calls::{InlineOp, PrimitiveCallMap, ResolvedPrimitive};
use super::{LinkedOperand, OperandKey};
use crate::error::CompileError;
use crate::types::code_object::{
    Arity, CodeBody, CodeObject, CodeObjectId, ConstIdx, RegisterMaps,
};
use crate::types::instruction::{ClosureCode, ControlForm, Instruction, PrimitiveEntry, TestOp};
use patina_core::core_expr::Symbol;
use patina_core::error::SourceLocation;
use patina_core::tagged_value::TaggedValue;
use patina_core::{BindingLink, GC_CHECK, LinkIdx, LinkTable};
use rustc_hash::FxHashMap;
use std::rc::Rc;
use std::sync::Arc;

// ─────────────────────────────────────────────────────────────────────────────
// Codegen context (per CodeObject being built)
// ─────────────────────────────────────────────────────────────────────────────

struct Codegen<'e> {
    name: Option<Symbol>,
    instructions: Vec<Instruction>,
    constants: Vec<TaggedValue>,
    /// All nested members emitted during this compilation unit, which
    /// become the `CodeObject`s returned alongside the top-level one.
    nested: Vec<Member>,
    /// Source location map: (pc, source_location), where an entry of no
    /// location stops a call from taking the location before it (#792).
    source_map: Vec<(usize, Option<SourceLocation>)>,
    /// The locations of the expressions being generated in this procedure
    /// that have one, outermost first: what a call with none of its own is
    /// located at (#792).
    enclosing: Vec<&'e SourceLocation>,
    /// Global callee names that resolved to registry primitives at compile
    /// time; `App`s on these emit `CallPrimitive` instead of `LoadGlobal` +
    /// `Call`. Empty when compiling without an environment.
    prim_calls: Rc<PrimitiveCallMap>,
    /// The unit's global operands so far, one interner for the whole unit:
    /// `gen_lambda` moves it into each child `Codegen` and back.
    links: UnitLinks,
}

/// The unit's global operands as pass 5 emits them (#836): each distinct
/// spelling's or linked record's [`LinkIdx`] (#837), given in the order the
/// first operand naming it is emitted, so the same unit always gets the
/// same indices. An early-bound and a relinked operand over one record are
/// two keys ([`OperandKey`]) and two entries, pinned to the same record.
/// Becomes the unit's one [`LinkTable`] once every member is compiled.
#[derive(Default)]
struct UnitLinks {
    index: FxHashMap<OperandKey, LinkIdx>,
    /// The written spelling, per entry: two may share one.
    names: Vec<Symbol>,
    /// The record a linked entry is pinned to, per entry.
    links: Vec<Option<BindingLink>>,
}

/// A member of the unit being compiled, all of its `CodeObject` but the
/// link table and the register maps, which exist only once the whole unit
/// is compiled: `Pass5Codegen::run` makes every member's `CodeObject` with
/// the unit's one table and its one block of maps, so no member is ever
/// given another.
struct Member {
    id: CodeObjectId,
    name: Option<Symbol>,
    instructions: Vec<Instruction>,
    constants: Vec<TaggedValue>,
    num_regs: u16,
    arity: Arity,
    /// The free variables a closure of it captures (5c.4, #1055).
    num_free: u16,
    source_map: Vec<(usize, Option<SourceLocation>)>,
    /// The registers live at each pc, which the unit's maps index
    /// (`UnitMaps`).
    liveness: Liveness,
}

impl Member {
    fn into_code(self, links: &Rc<LinkTable>, register_roots: RegisterMaps) -> CodeObject {
        CodeObject {
            body: CodeBody {
                id: self.id,
                // An `Arc` for the body (C11, #946): one copy of the
                // spelling a named procedure, made as it is compiled.
                name: self.name.as_deref().map(Arc::from),
                escaped: Default::default(),
                instructions: self.instructions,
                num_regs: self.num_regs,
                arity: self.arity,
                num_free: self.num_free,
                source_map: self.source_map,
                register_roots: Some(register_roots),
            },
            links: Rc::clone(links),
            constants: self.constants,
        }
    }
}

/// The unit's distinct register maps as pass 5 interns them (#905): each
/// member's map at each pc, padded with zero words to the unit's width,
/// takes an id in the order the maps are first met, and the table becomes
/// the one block every member's [`RegisterMaps`] holds. Padding keeps every
/// answer: a register past a member's own words was dead, and a zero word
/// says so too.
struct UnitMaps {
    /// Words per map: the most any member's maps have, at least one.
    width: usize,
    ids: FxHashMap<Box<[u64]>, u16>,
    /// Each id's map, `width` words, in id order.
    words: Vec<u64>,
    /// The id of the all-ones map that stands for every map met once the
    /// table holds [`Self::DISTINCT`]: past that a map has no id of its own,
    /// and keeping every register is the one answer that is never wrong.
    overflow: Option<u16>,
}

impl UnitMaps {
    /// The most distinct maps a unit's table holds: every id but
    /// `RegisterMaps::NEVER` and the overflow map's.
    const DISTINCT: usize = RegisterMaps::NEVER as usize - 1;

    /// The table of the unit whose members' liveness is `members`.
    fn new<'a>(members: impl IntoIterator<Item = &'a Liveness>) -> Self {
        let width = members.into_iter().map(Liveness::width).max().unwrap_or(1);
        UnitMaps {
            width,
            ids: FxHashMap::default(),
            words: Vec::new(),
            overflow: None,
        }
    }

    /// The id of `roots`, given now if the table does not hold it yet.
    fn id(&mut self, roots: &[u64]) -> u16 {
        debug_assert!(roots.len() <= self.width);
        let padded: std::borrow::Cow<'_, [u64]> = if roots.len() == self.width {
            roots.into()
        } else {
            let mut padded = roots.to_vec();
            padded.resize(self.width, 0);
            padded.into()
        };
        if let Some(&id) = self.ids.get(&*padded) {
            return id;
        }
        if self.ids.len() < Self::DISTINCT {
            let id = self.ids.len() as u16;
            self.words.extend_from_slice(&padded);
            self.ids.insert(padded.into_owned().into_boxed_slice(), id);
            return id;
        }
        let (words, width) = (&mut self.words, self.width);
        *self.overflow.get_or_insert_with(|| {
            let id = (words.len() / width) as u16;
            words.resize(words.len() + width, u64::MAX);
            id
        })
    }

    /// A member's index: the id of its map at each pc a frame of it can be
    /// suspended at, `RegisterMaps::NEVER` at every other
    /// ([`is_suspension_point`]).
    fn index(&mut self, member: &Member) -> Box<[u16]> {
        self.index_where(&member.liveness, |pc| {
            is_suspension_point(&member.instructions, pc)
        })
    }

    /// The index of a member whose map at each pc is `liveness`' row, with a
    /// map only at each pc `mapped` says.
    fn index_where(&mut self, liveness: &Liveness, mapped: impl Fn(usize) -> bool) -> Box<[u16]> {
        (liveness.rows().enumerate())
            .map(|(pc, roots)| {
                if mapped(pc) {
                    self.id(roots)
                } else {
                    RegisterMaps::NEVER
                }
            })
            .collect()
    }

    /// The block every member's maps share, and its width.
    fn into_block(self) -> (Arc<[u64]>, usize) {
        (Arc::from(self.words), self.width)
    }
}

impl<'e> Codegen<'e> {
    fn new(name: Option<Symbol>, prim_calls: Rc<PrimitiveCallMap>, links: UnitLinks) -> Self {
        Self {
            name,
            instructions: Vec::new(),
            constants: Vec::new(),
            nested: Vec::new(),
            source_map: Vec::new(),
            enclosing: Vec::new(),
            prim_calls,
            links,
        }
    }

    /// The link index of the global `name`, linked as `link` says where
    /// the desugarer linked it (#837), given now if no operand of the unit
    /// has named it (or linked its record the same way) yet.
    fn link(
        &mut self,
        name: &Symbol,
        link: Option<LinkedOperand>,
    ) -> Result<LinkIdx, CompileError> {
        let links = &mut self.links;
        let key = OperandKey::of(name, link);
        if let Some(&k) = links.index.get(&key) {
            return Ok(k);
        }
        let k = LinkIdx::try_from(links.names.len()).map_err(|_| {
            CompileError::Internal(format!(
                "a unit names more than {} globals, past what a link index holds",
                u64::from(LinkIdx::MAX) + 1
            ))
        })?;
        links.index.insert(key, k);
        links.names.push(Rc::clone(name));
        links.links.push(link.map(|operand| operand.link));
        Ok(k)
    }

    fn emit(&mut self, instr: Instruction) -> usize {
        let idx = self.instructions.len();
        self.instructions.push(instr);
        idx
    }

    /// Emit a placeholder jump and return its index for later patching.
    fn emit_jump_placeholder(&mut self) -> usize {
        self.emit(Instruction::Jump { target: 0 })
    }

    /// Emit a conditional jump placeholder.
    fn emit_jump_unless_placeholder(&mut self, cond: u16) -> usize {
        self.emit(Instruction::JumpUnless { cond, target: 0 })
    }

    /// Patch a previously emitted jump at `idx` to point to `target`.
    fn patch_jump(&mut self, idx: usize, target: usize) {
        match &mut self.instructions[idx] {
            Instruction::Jump { target: t } => *t = target,
            Instruction::JumpUnless { target: t, .. } => *t = target,
            Instruction::JumpIf { target: t, .. } => *t = target,
            Instruction::TestJumpUnless { target: t, .. } => *t = target,
            Instruction::JumpUnlessShadowed { target: t, .. } => *t = target,
            _ => panic!("patch_jump called on non-jump instruction at {}", idx),
        }
    }

    fn current_pc(&self) -> usize {
        self.instructions.len()
    }

    /// The index of `val` among the constants, one for each value.
    fn add_constant(&mut self, val: TaggedValue) -> ConstIdx {
        let found = self.constants.iter().position(|c| *c == val);
        let index = found.unwrap_or_else(|| {
            self.constants.push(val);
            self.constants.len() - 1
        });
        ConstIdx::try_from(index).expect("more constants than a ConstIdx")
    }

    /// Record a source location for the instruction about to be emitted.
    fn record_source(&mut self, source: &Option<SourceLocation>) {
        if let Some(loc) = source {
            self.record_entry(Some(loc.clone()));
        }
    }

    /// Record where the instruction about to be emitted, which can fail and
    /// follows the code of its operands, is (#792): at the expression's own
    /// location, or else at the nearest enclosing expression's in this
    /// procedure. With neither, and an entry in the map already, at none:
    /// an entry of no location, so that the instruction takes no location
    /// from an expression before it ("lost, never misattributed"). A
    /// procedure with no entry keeps its map empty, which the error's
    /// report skips to the caller.
    fn record_call_source(&mut self, source: &Option<SourceLocation>) {
        match source.as_ref().or_else(|| self.enclosing.last().copied()) {
            Some(loc) => self.record_entry(Some(loc.clone())),
            None if self.source_map.last().is_some_and(|(_, loc)| loc.is_some()) => {
                self.record_entry(None)
            }
            None => {}
        }
    }

    fn record_entry(&mut self, source: Option<SourceLocation>) {
        let pc = self.current_pc();
        // Parent and child can start at the same instruction. The child is
        // the expression that instruction actually evaluates.
        if let Some((last_pc, last_source)) = self.source_map.last_mut()
            && *last_pc == pc
        {
            *last_source = source;
        } else {
            self.source_map.push((pc, source));
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Pass entry
// ─────────────────────────────────────────────────────────────────────────────

pub struct Pass5Codegen;

impl Pass5Codegen {
    /// Compile the top-level expression into a `CodeObject`.
    ///
    /// Returns the primary `CodeObject` plus any nested ones (from lambdas).
    /// The caller should load them together with `VmState::load_unit`.
    ///
    /// Every one of them holds the unit's one link table, through one `Rc`.
    pub fn run(
        expr: &RegExpr,
        prim_calls: PrimitiveCallMap,
    ) -> Result<(CodeObject, Vec<CodeObject>), CompileError> {
        let id = CodeObjectId::label();
        let mut cg = Codegen::new(None, Rc::new(prim_calls), UnitLinks::default());
        gen_expr(expr, &mut cg)?;
        // Top-level: emit a Return of the expression's result.
        cg.emit(Instruction::Return { val: expr.dst });
        thread_returns(&mut cg.instructions);
        let (num_regs, liveness) = registers(&cg.instructions, 0);
        let UnitLinks { names, links, .. } = cg.links;
        let links = Rc::new(if links.iter().any(Option::is_some) {
            LinkTable::with_links(names.into_boxed_slice(), &links)
        } else {
            LinkTable::new(names.into_boxed_slice())
        });
        let top = Member {
            id,
            name: cg.name,
            instructions: cg.instructions,
            constants: cg.constants,
            num_regs,
            arity: Arity::Fixed(0),
            // No closure is made of a unit's top-level code.
            num_free: 0,
            source_map: cg.source_map,
            liveness,
        };
        // The unit's maps, interned across its members, top first.
        let mut maps = UnitMaps::new(
            std::iter::once(&top)
                .chain(&cg.nested)
                .map(|member| &member.liveness),
        );
        let top_index = maps.index(&top);
        let nested_indexes: Vec<_> = cg.nested.iter().map(|member| maps.index(member)).collect();
        let (block, width) = maps.into_block();
        let register_maps = |index| RegisterMaps::from_parts(index, Arc::clone(&block), width);
        let code = top.into_code(&links, register_maps(top_index));
        let nested = cg
            .nested
            .into_iter()
            .zip(nested_indexes)
            .map(|(member, index)| member.into_code(&links, register_maps(index)))
            .collect();
        Ok((code, nested))
    }
}

/// Thread branch tails straight to their `Return` (Track P P5). Two
/// in-place rewrites, run to fixpoint after all jump patching:
///
/// - `Jump L` where `L` holds `Return v`        ⇒ `Return v`
/// - `Move d ← s; Jump L` where `L` holds `Return d` ⇒ `Return s`
///   (the following `Jump` becomes unreachable via fallthrough but keeps
///   its slot, so no pc shifts anywhere)
///
/// Both rewrites preserve the behavior of every path *into* the rewritten
/// pc, so jump targets need no adjustment; instructions are only replaced,
/// never added or removed. This turns the `Move`-to-join-then-`Return`
/// shape every `if` at function tail produces into a single dispatch, and
/// extends proper tail behavior to sites the P8.2 deopt's `Return`-shape
/// check can now recognize.
///
/// Invariant this pass (and any future in-place rewrite) must not break:
/// a `TestJumpUnless` at pc `i` requires the `JumpUnless` at `i + 1` to
/// survive untouched — it is the fused site's deopt landing (and the pc+2
/// skip target). Neither rewrite here touches conditional jumps.
fn thread_returns(instructions: &mut [Instruction]) {
    loop {
        let mut changed = false;
        for i in 0..instructions.len() {
            if let Instruction::Jump { target } = instructions[i]
                && let Instruction::Return { val } = instructions[target]
            {
                instructions[i] = Instruction::Return { val };
                changed = true;
                continue;
            }
            if i + 1 < instructions.len()
                && let Instruction::Move { dst, src } = instructions[i]
                && let Instruction::Jump { target } = instructions[i + 1]
                && let Instruction::Return { val } = instructions[target]
                && val == dst
            {
                instructions[i] = Instruction::Return { val: src };
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// How many registers a body's final code needs, and their liveness, checked
/// in a check build ([`Liveness::assert_written`]) on every body it compiles.
///
/// Counted here and not where pass 4 gives registers out: an operand that is
/// read where it is ([`primitive_operands`]) leaves the one it was given
/// unused, and those are often the last (#1410).
fn registers(instructions: &[Instruction], num_params: u16) -> (u16, Liveness) {
    let num_regs = registers_named(instructions).max(num_params).max(1);
    let liveness = Liveness::of(instructions, num_regs);
    if GC_CHECK {
        liveness.assert_written(instructions, num_params);
    }
    (num_regs, liveness)
}

/// Fold a just-emitted predicate opcode into a fused test+branch
/// (Track P P5 wave 2), when the last instruction is a fusable test writing
/// the register the branch is about to read. Returns the fused
/// instruction's index for jump patching, or `None` when no fusion applies
/// (any other test shape simply keeps the unfused opcode + `JumpUnless`).
///
/// The caller must still emit the plain `JumpUnless` immediately after:
/// the fused instruction's slow and deopt paths fall through to it.
fn fuse_test_into_branch(cond: u16, cg: &mut Codegen<'_>) -> Option<usize> {
    // Which opcodes are fusable, and their operands. Or-patterns bind the
    // same names across each shape, so adding a predicate is one alternative
    // in the matching group; anything else (arithmetic, `car`, vector ops)
    // never produces a branch condition and stays unfused.
    let (test, a, b, dst, func_id) = match cg.instructions.last()? {
        Instruction::Not {
            src, dst, func_id, ..
        } => (TestOp::Not, *src, 0, *dst, *func_id),
        Instruction::NullP {
            src, dst, func_id, ..
        } => (TestOp::NullP, *src, 0, *dst, *func_id),
        Instruction::PairP {
            src, dst, func_id, ..
        } => (TestOp::PairP, *src, 0, *dst, *func_id),
        Instruction::VectorP {
            src, dst, func_id, ..
        } => (TestOp::VectorP, *src, 0, *dst, *func_id),
        Instruction::Eq {
            a, b, dst, func_id, ..
        } => (TestOp::Eq, *a, *b, *dst, *func_id),
        Instruction::Lt {
            a, b, dst, func_id, ..
        } => (TestOp::Lt, *a, *b, *dst, *func_id),
        Instruction::NumEq {
            a, b, dst, func_id, ..
        } => (TestOp::NumEq, *a, *b, *dst, *func_id),
        _ => return None,
    };
    if dst != cond {
        return None;
    }
    // The predicate's global operand carries over to the fused instruction.
    let link = cg
        .instructions
        .pop()
        .and_then(|test| test.link())
        .expect("a fusable test names its primitive's global");
    Some(cg.emit(Instruction::TestJumpUnless {
        test,
        a,
        b,
        dst,
        target: 0,
        func_id,
        link,
    }))
}

/// Emit whatever code the arguments of a resolved-primitive call need and
/// decide how they reach the instruction (Track P P5): the operand
/// registers, plus at most one absorbed literal — always the *right*
/// operand of one of the `InlineOp::has_imm_form` ops.
///
/// When every argument is an atom (`writes_only_dst` — no argument's
/// evaluation can clobber another's source), `LocalRef`s are read in place
/// (no staging `Move`; both `CallPrimitive` and the inline opcodes accept
/// arbitrary registers). Any non-atomic argument (a nested call, `set!`,
/// `begin`, …) falls the whole call back to fully staged temps, preserving
/// left-to-right evaluation and its side-effect ordering.
///
/// Why only the right operand, even for commutative ops: the shadow-bit
/// deopt passes `[a, imm]` to whatever the name is bound to at that point,
/// and a user rebind need not be commutative — operand order must survive
/// exactly. Why only fixnum literals: instructions must never embed
/// heap-referencing `TaggedValue`s (the constant pool is what roots those —
/// see the `is_immediate` split in the `Literal` arm); `is_immediate` would
/// be the widest safe bound, and fixnums are the profitable subset.
fn primitive_operands<'e>(
    args: &'e [RegExpr],
    arg_tmps: &[u16],
    inline: Option<InlineOp>,
    cg: &mut Codegen<'e>,
) -> Result<(Vec<u16>, Option<TaggedValue>), CompileError> {
    if !args.iter().all(|a| writes_only_dst(&a.kind)) {
        for arg in args {
            gen_expr(arg, cg)?;
        }
        return Ok((arg_tmps.to_vec(), None));
    }
    let absorbed = match (inline, args.last()) {
        (Some(op), Some(last)) if op.has_imm_form() => match &last.kind {
            RegExprKind::Literal(v) if v.is_fixnum() => Some(*v),
            _ => None,
        },
        _ => None,
    };
    let reg_args = match absorbed {
        Some(_) => &args[..args.len() - 1],
        None => args,
    };
    let regs = reg_args
        .iter()
        .enumerate()
        .map(|(i, arg)| {
            if let RegExprKind::LocalRef { src } = &arg.kind {
                return Ok(*src);
            }
            gen_expr(arg, cg)?;
            Ok(arg_tmps[i])
        })
        .collect::<Result<Vec<u16>, CompileError>>()?;
    Ok((regs, absorbed))
}

/// Build the instruction for a call to a compile-time-resolved primitive:
/// the specialized inline opcode when the primitive has one and the call
/// site has exactly the fixed arity (Track P P3) — in its imm form when
/// `primitive_operands` absorbed a literal (Track P P5) — and
/// `CallPrimitive` otherwise. `inline` must be the same arity-filtered
/// value handed to `primitive_operands`.
fn primitive_call_instruction(
    inline: Option<InlineOp>,
    resolved: ResolvedPrimitive,
    link: LinkIdx,
    regs: &[u16],
    imm: Option<TaggedValue>,
    dst: u16,
) -> Instruction {
    let func_id = resolved.id;
    if let Some(imm) = imm {
        let a = regs[0];
        // `primitive_operands` absorbs a literal only for the
        // `has_imm_form` ops, so this match covers exactly that set.
        return match inline.expect("absorbed literal implies an inline op") {
            InlineOp::Add => Instruction::AddImm {
                a,
                imm,
                dst,
                func_id,
                link,
            },
            InlineOp::Sub => Instruction::SubImm {
                a,
                imm,
                dst,
                func_id,
                link,
            },
            InlineOp::Lt => Instruction::LtImm {
                a,
                imm,
                dst,
                func_id,
                link,
            },
            InlineOp::NumEq => Instruction::NumEqImm {
                a,
                imm,
                dst,
                func_id,
                link,
            },
            op => unreachable!("no imm form for {:?}", op),
        };
    }
    let Some(op) = inline else {
        return Instruction::CallPrimitive {
            func_id,
            link,
            args: regs.into(),
            dst,
            entry: PrimitiveEntry::default(),
        };
    };
    match op {
        InlineOp::Add => Instruction::Add {
            a: regs[0],
            b: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::Sub => Instruction::Sub {
            a: regs[0],
            b: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::Mul => Instruction::Mul {
            a: regs[0],
            b: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::Lt => Instruction::Lt {
            a: regs[0],
            b: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::NumEq => Instruction::NumEq {
            a: regs[0],
            b: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::Eq => Instruction::Eq {
            a: regs[0],
            b: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::Cons => Instruction::Cons {
            a: regs[0],
            b: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::Car => Instruction::Car {
            src: regs[0],
            dst,
            func_id,
            link,
        },
        InlineOp::Cdr => Instruction::Cdr {
            src: regs[0],
            dst,
            func_id,
            link,
        },
        InlineOp::Not => Instruction::Not {
            src: regs[0],
            dst,
            func_id,
            link,
        },
        InlineOp::NullP => Instruction::NullP {
            src: regs[0],
            dst,
            func_id,
            link,
        },
        InlineOp::PairP => Instruction::PairP {
            src: regs[0],
            dst,
            func_id,
            link,
        },
        InlineOp::VectorP => Instruction::VectorP {
            src: regs[0],
            dst,
            func_id,
            link,
        },
        InlineOp::VectorRef => Instruction::VectorRef {
            v: regs[0],
            i: regs[1],
            dst,
            func_id,
            link,
        },
        InlineOp::VectorSet => Instruction::VectorSet {
            v: regs[0],
            i: regs[1],
            val: regs[2],
            dst,
            func_id,
            link,
        },
    }
}

/// True when `gen_expr` for this kind emits code that writes *only* the
/// expression's own `dst` register — no other local can be clobbered.
/// This is the atomicity gate for in-place operands: `primitive_operands`
/// may read a `LocalRef`'s home register at op-execution time only if no
/// sibling argument's code can have written it in between.
///
/// Every kind listed here is a claim about the corresponding `gen_expr`
/// arm below; an arm that grows a scratch write to any register other than
/// `expr.dst` must be removed from this list (`ReadClosureCell` writes
/// `expr.dst` twice — its own dst as scratch — which is exactly the limit
/// of what remains safe).
fn writes_only_dst(kind: &RegExprKind) -> bool {
    matches!(
        kind,
        RegExprKind::Literal(_)
            | RegExprKind::Quote(_)
            | RegExprKind::LocalRef { .. }
            | RegExprKind::ClosureRef { .. }
            | RegExprKind::SelfRef
            | RegExprKind::GlobalRef { .. }
            | RegExprKind::ReadLocalCell { .. }
            | RegExprKind::ReadClosureCell { .. }
    )
}

/// Generate instructions for `expr` into `cg`.
fn gen_expr<'e>(expr: &'e RegExpr, cg: &mut Codegen<'e>) -> Result<(), CompileError> {
    // Grown with the depth of the code (#617).
    patina_core::walk::ensure_sufficient_stack(|| {
        // A located expression encloses what it evaluates (#792).
        let Some(location) = &expr.source else {
            return gen_expr_inner(expr, cg);
        };
        cg.enclosing.push(location);
        let generated = gen_expr_inner(expr, cg);
        cg.enclosing.pop();
        generated
    })
}

fn gen_expr_inner<'e>(expr: &'e RegExpr, cg: &mut Codegen<'e>) -> Result<(), CompileError> {
    // Record source location before emitting instructions for this expression,
    // but not where they cannot raise: no report needs it there, and a
    // procedure all of whose failing code has no location is to have an empty
    // map, which hands the report to its caller (`record_call_source`). A
    // macro's reference to its own `let` variable, located in the library
    // that defines the macro, would otherwise leave an entry (#1410).
    if !matches!(
        expr.kind,
        RegExprKind::Literal(_)
            | RegExprKind::Quote(_)
            | RegExprKind::LocalRef { .. }
            | RegExprKind::ClosureRef { .. }
            | RegExprKind::SelfRef
            | RegExprKind::ReadLocalCell { .. }
            | RegExprKind::ReadClosureCell { .. }
    ) {
        cg.record_source(&expr.source);
    }

    match &expr.kind {
        RegExprKind::Literal(v) => {
            // Immediates inline; heap values go via constant pool.
            if v.is_immediate() {
                cg.emit(Instruction::LoadImmediate {
                    dst: expr.dst,
                    val: *v,
                });
            } else {
                let idx = cg.add_constant(*v);
                cg.emit(Instruction::LoadConst { dst: expr.dst, idx });
            }
        }

        RegExprKind::Quote(v) => {
            let idx = cg.add_constant(*v);
            cg.emit(Instruction::LoadConst { dst: expr.dst, idx });
        }

        RegExprKind::Quasiquote => {
            // Quasiquotes must be expanded before codegen; callers should use
            // `compile_with_qq_resolving` rather than the lower-level `compile`.
            return Err(CompileError::Internal(
                "Quasiquote reached codegen unexpanded; use compile_with_qq_resolving".into(),
            ));
        }

        RegExprKind::LocalRef { src } => {
            cg.emit(Instruction::Move {
                dst: expr.dst,
                src: *src,
            });
        }

        RegExprKind::ClosureRef { slot } => {
            cg.emit(Instruction::LoadClosure {
                dst: expr.dst,
                slot: *slot,
            });
        }

        RegExprKind::SelfRef => {
            cg.emit(Instruction::LoadSelf { dst: expr.dst });
        }

        RegExprKind::GlobalRef { name, link } => {
            let link = cg.link(name, *link)?;
            cg.emit(Instruction::LoadGlobal {
                dst: expr.dst,
                link,
            });
        }

        RegExprKind::Lambda(lam) => {
            gen_lambda(lam, expr.dst, cg)?;
        }

        RegExprKind::If { test, then, else_ } => {
            // Evaluate test.
            gen_expr(test, cg)?;
            // A predicate feeding the branch fuses into `TestJumpUnless`,
            // which branches directly on the fast path (Track P P5). The
            // plain `JumpUnless` is still emitted right after it: the fused
            // fast path skips it, while the deopt and slow paths fall
            // through to it (see the instruction's doc). Jumps into the
            // fused pc are safe — it writes `dst` and branches exactly like
            // the pair it replaced.
            let fused = fuse_test_into_branch(test.dst, cg);
            // Jump to else if false.
            let jump_else = cg.emit_jump_unless_placeholder(test.dst);
            // Then branch.
            gen_expr(then, cg)?;
            // Jump over else.
            let jump_end = cg.emit_jump_placeholder();
            // Else branch.
            let else_start = cg.current_pc();
            cg.patch_jump(jump_else, else_start);
            if let Some(idx) = fused {
                cg.patch_jump(idx, else_start);
            }
            gen_expr(else_, cg)?;
            let end = cg.current_pc();
            cg.patch_jump(jump_end, end);
        }

        RegExprKind::ReadLocalCell { src } => {
            cg.emit(Instruction::ReadCell {
                dst: expr.dst,
                cell: *src,
            });
        }

        RegExprKind::ReadClosureCell { slot } => {
            // Load the cell from the closure slot into dst, then read through it.
            // We use dst as scratch for the cell pointer itself, then overwrite with content.
            cg.emit(Instruction::LoadClosure {
                dst: expr.dst,
                slot: *slot,
            });
            cg.emit(Instruction::ReadCell {
                dst: expr.dst,
                cell: expr.dst,
            });
        }

        RegExprKind::SetLocal { value } => {
            gen_expr(value, cg)?;
            cg.emit(Instruction::LoadImmediate {
                dst: expr.dst,
                val: TaggedValue::UNSPECIFIED,
            });
        }

        RegExprKind::WriteLocalCell { value, var_reg } => {
            gen_expr(value, cg)?;
            cg.emit(Instruction::WriteCell {
                cell: *var_reg,
                src: value.dst,
            });
            cg.emit(Instruction::LoadImmediate {
                dst: expr.dst,
                val: TaggedValue::UNSPECIFIED,
            });
        }

        RegExprKind::WriteClosureCell { slot, value } => {
            gen_expr(value, cg)?;
            // Load cell pointer from closure slot into a scratch reg (expr.dst).
            cg.emit(Instruction::LoadClosure {
                dst: expr.dst,
                slot: *slot,
            });
            cg.emit(Instruction::WriteCell {
                cell: expr.dst,
                src: value.dst,
            });
            cg.emit(Instruction::LoadImmediate {
                dst: expr.dst,
                val: TaggedValue::UNSPECIFIED,
            });
        }

        RegExprKind::SetGlobal { name, value, link } => {
            gen_expr(value, cg)?;
            cg.record_call_source(&expr.source);
            let link = cg.link(name, *link)?;
            cg.emit(Instruction::StoreGlobal {
                link,
                src: value.dst,
            });
            cg.emit(Instruction::LoadImmediate {
                dst: expr.dst,
                val: TaggedValue::UNSPECIFIED,
            });
        }

        RegExprKind::Begin(exprs) => {
            for e in exprs {
                gen_expr(e, cg)?;
            }
        }

        RegExprKind::Let(form) => {
            for init in &form.inits {
                gen_expr(init, cg)?;
            }
            gen_bindings(&form.bindings, cg);
            for e in &form.body {
                gen_expr(e, cg)?;
            }
        }

        RegExprKind::Define { name, value } => {
            gen_expr(value, cg)?;
            // A definition is by name in the unit's namespace, never linked.
            let link = cg.link(name, None)?;
            cg.emit(Instruction::Define {
                link,
                src: value.dst,
            });
            cg.emit(Instruction::LoadImmediate {
                dst: expr.dst,
                val: TaggedValue::UNSPECIFIED,
            });
        }

        RegExprKind::App {
            func,
            args,
            arg_tmps,
            is_tail,
        } => {
            // `call-with-values` and `dynamic-wind`, where the operator is
            // bound to them: see `gen_inline_control`.
            if let RegExprKind::GlobalRef { name, link } = &func.kind
                && let Some(&form) = cg.prim_calls.control.get(&OperandKey::of(name, *link))
                && form.arity() == args.len()
            {
                return gen_inline_control(form, func, args, arg_tmps, *is_tail, expr.dst, cg);
            }

            // Statically-known primitive: skip the callee LoadGlobal and the
            // frame push entirely. In tail position a primitive cannot capture
            // the continuation (control primitives are excluded from the map),
            // so the emitted call + Return is equivalent to TailCall. The
            // shadow-bit deopt path relies on this exact `<op> dst; Return
            // dst` pair to recognize tail sites and keep them proper tail
            // calls when the rebound callee is a closure (PRD P8.2, see
            // `exec_call_primitive`).
            // A primitive the code names as a value (see
            // `Instruction::CallPrimitiveDirect`): the same skip, with
            // nothing to deoptimize to.
            if let RegExprKind::Literal(v) = &func.kind
                && let Some(&func_id) = cg.prim_calls.by_value.get(&v.raw_bits())
            {
                let (regs, _) = primitive_operands(args, arg_tmps, None, cg)?;
                cg.record_call_source(&expr.source);
                cg.emit(Instruction::CallPrimitiveDirect {
                    func_id,
                    args: regs.into_boxed_slice(),
                    dst: expr.dst,
                    entry: PrimitiveEntry::default(),
                });
                if *is_tail {
                    cg.emit(Instruction::Return { val: expr.dst });
                }
                return Ok(());
            }

            if let RegExprKind::GlobalRef { name, link } = &func.kind
                && let Some(&resolved) = cg.prim_calls.by_name.get(&OperandKey::of(name, *link))
            {
                let inline = resolved.inline.filter(|op| op.arity() == args.len());
                let (regs, imm) = primitive_operands(args, arg_tmps, inline, cg)?;
                cg.record_call_source(&expr.source);
                let link = cg.link(name, *link)?;
                cg.emit(primitive_call_instruction(
                    inline, resolved, link, &regs, imm, expr.dst,
                ));
                if *is_tail {
                    cg.emit(Instruction::Return { val: expr.dst });
                }
                return Ok(());
            }

            // General case: evaluate function and arguments, emit Call/TailCall.
            gen_expr(func, cg)?;
            for arg in args {
                gen_expr(arg, cg)?;
            }
            cg.record_call_source(&expr.source);
            let arg_regs: Vec<u16> = arg_tmps.clone();
            if *is_tail {
                cg.emit(Instruction::TailCall {
                    func: func.dst,
                    args: arg_regs,
                });
            } else {
                cg.emit(Instruction::Call {
                    func: func.dst,
                    args: arg_regs,
                    dst: expr.dst,
                });
            }
        }

        RegExprKind::Apply {
            func,
            args,
            arg_tmps,
            is_tail,
        } => {
            gen_expr(func, cg)?;
            for arg in args {
                gen_expr(arg, cg)?;
            }
            cg.record_call_source(&expr.source);
            let arg_regs: Vec<u16> = arg_tmps.clone();
            if *is_tail {
                cg.emit(Instruction::TailApply {
                    func: func.dst,
                    args: arg_regs,
                });
            } else {
                cg.emit(Instruction::Apply {
                    func: func.dst,
                    args: arg_regs,
                    dst: expr.dst,
                });
            }
        }
    }
    Ok(())
}

/// A call whose operator was bound to `call-with-values` or `dynamic-wind`
/// when it was compiled: the form's own instruction sequence, which calls
/// the thunks as frames of this procedure rather than through the value
/// form's stub, behind a guard that the operator still is that (#442).
///
/// ```text
///     …operands…
///     JumpUnlessShadowed form → SEQ
///     LoadGlobal   f ← name          ; an ordinary call, once the form's
///     Call / TailCall f(operands)    ; procedure has been rebound anywhere
///     Jump         → END             ; (not in tail position, which returns)
/// SEQ:
///     …the form's sequence…
/// END:
/// ```
///
/// The guard is what lets the sequence follow the binding and not the
/// spelling. Until #442 the sequence was emitted for any global *spelled*
/// `call-with-values`: a program's own definition was never called, and the
/// procedure reached under another name went the slower value path. Now a
/// renamed import, or a library template's reference early binding linked
/// (#438, #837), judged by its record, gets the sequence, and a program that defines or
/// `set!`s the name after the site was compiled gets its own procedure
/// called.
///
/// Why a shadow mark and not the operator's value. Measured on loops that do
/// nothing but the form, against the sequence with no guard at all: calling
/// every one through the value form's stub instead was 16–38% slower (19% on
/// SRFI 1's multi-list `fold`); loading the operator and comparing it with
/// the procedure the name was bound to, 4–6%; this, which reads one bit and
/// loads the operator only when it has to call it, at most about 3%.
///
/// **The value form runs the same instructions** from a stub the runtime
/// builds — `value_wind_stub` and `value_cwv_stub` in `runtime/control.rs` —
/// which is what makes the two forms agree, and it is kept in step by hand.
/// Changing a sequence here means changing it there. See those functions for
/// the deliberate differences (a dedicated discard slot, and the stub's
/// always being in tail position).
fn gen_inline_control<'e>(
    form: ControlForm,
    func: &'e RegExpr,
    args: &'e [RegExpr],
    arg_tmps: &[u16],
    is_tail: bool,
    dst: u16,
    cg: &mut Codegen<'e>,
) -> Result<(), CompileError> {
    for arg in args {
        gen_expr(arg, cg)?;
    }
    let to_sequence = cg.emit(Instruction::JumpUnlessShadowed { form, target: 0 });
    // The operator is loaded after the operands, and only here: `func.dst` is
    // live across the operands in the general case, so it is none of theirs.
    // Every other call loads it first, and so does the tree-walker; an
    // operand that rebinds the operator can tell the difference, which R7RS
    // leaves unspecified (§4.1.3), and loading it only on this branch is the
    // cost the sequence saves.
    gen_expr(func, cg)?;
    let arg_regs = arg_tmps.to_vec();
    let to_end = if is_tail {
        cg.emit(Instruction::TailCall {
            func: func.dst,
            args: arg_regs,
        });
        None
    } else {
        cg.emit(Instruction::Call {
            func: func.dst,
            args: arg_regs,
            dst,
        });
        Some(cg.emit_jump_placeholder())
    };
    let sequence = cg.current_pc();
    cg.patch_jump(to_sequence, sequence);
    match form {
        ControlForm::CallWithValues => {
            let producer_reg = arg_tmps[0];
            let consumer_reg = arg_tmps[1];
            // Call producer (0 args), result in dst.
            cg.emit(Instruction::Call {
                func: producer_reg,
                args: vec![],
                dst,
            });
            // Call consumer with the values the producer returned.
            if is_tail {
                cg.emit(Instruction::TailCallWithValues {
                    consumer: consumer_reg,
                    producer_result: dst,
                });
            } else {
                cg.emit(Instruction::CallWithValues {
                    dst,
                    consumer: consumer_reg,
                    producer_result: dst,
                });
            }
        }
        ControlForm::DynamicWind => {
            let before_reg = arg_tmps[0];
            let body_reg = arg_tmps[1];
            let after_reg = arg_tmps[2];
            // Call before-thunk (result discarded).
            cg.emit(Instruction::Call {
                func: before_reg,
                args: vec![],
                dst,
            });
            // Push wind record.
            cg.emit(Instruction::PushWind {
                before: before_reg,
                after: after_reg,
            });
            // Call body-thunk, result in dst.
            cg.emit(Instruction::Call {
                func: body_reg,
                args: vec![],
                dst,
            });
            // Pop wind record (does not call after-thunk).
            cg.emit(Instruction::PopWind);
            // Call after-thunk (result discarded, goes into before_reg).
            cg.emit(Instruction::Call {
                func: after_reg,
                args: vec![],
                dst: before_reg,
            });
            // dst still holds body result.
            if is_tail {
                cg.emit(Instruction::Return { val: dst });
            }
        }
    }
    if let Some(to_end) = to_end {
        let end = cg.current_pc();
        cg.patch_jump(to_end, end);
    }
    Ok(())
}

/// Finish the variables of a scope, whose registers hold what its arguments
/// or initialisers gave them, before its body runs.
///
/// The boxes are made here, after the last initialiser, and not as each
/// variable gets its value: a continuation captured in a later initialiser
/// and re-entered would come back to a box the first activation has assigned.
fn gen_bindings(bindings: &RegBindings, cg: &mut Codegen<'_>) {
    for &reg in &bindings.defines {
        cg.emit(Instruction::LoadImmediate {
            dst: reg,
            val: TaggedValue::UNSPECIFIED,
        });
    }
    for &reg in &bindings.boxed {
        cg.emit(Instruction::AllocCell { dst: reg, src: reg });
    }
}

/// Compile a nested lambda, emit `MakeClosure` into `cg`, result in `dst`.
fn gen_lambda<'e>(lam: &'e RegLambda, dst: u16, cg: &mut Codegen<'e>) -> Result<(), CompileError> {
    let child_id = CodeObjectId::label();
    // The unit's interner goes down into the child and comes back before the
    // captures below, which the parent emits.
    let mut child_cg = Codegen::new(
        None,
        Rc::clone(&cg.prim_calls),
        std::mem::take(&mut cg.links),
    );

    gen_bindings(&lam.bindings, &mut child_cg);

    // Generate body instructions for the child, and return the last result.
    for e in &lam.body {
        gen_expr(e, &mut child_cg)?;
    }
    if let Some(last) = lam.body.last() {
        child_cg.emit(Instruction::Return { val: last.dst });
    }
    cg.links = std::mem::take(&mut child_cg.links);

    let arity = if lam.rest_param {
        Arity::Variadic(lam.num_params.saturating_sub(1))
    } else {
        Arity::Fixed(lam.num_params)
    };

    thread_returns(&mut child_cg.instructions);
    let (num_regs, liveness) = registers(&child_cg.instructions, lam.num_params);
    // The heap sizes a closure by the count its descriptor holds: the
    // captures `MakeClosure` below takes, a register of the maker's each, so
    // fewer than its registers' 2¹⁶.
    let num_free = u16::try_from(lam.captures.len()).map_err(|_| {
        CompileError::Internal(format!(
            "a closure of {} free variables",
            lam.captures.len()
        ))
    })?;
    // Kept while a closure of it lives, so at its own size, without the
    // slack its growth left (#1354). The unit's top-level code, which its
    // form's end lets go, is not worth the copy.
    child_cg.instructions.shrink_to_fit();
    child_cg.source_map.shrink_to_fit();
    let child_code = Member {
        id: child_id,
        name: None,
        instructions: child_cg.instructions,
        constants: child_cg.constants,
        num_regs,
        arity,
        num_free,
        source_map: child_cg.source_map,
        liveness,
    };

    // Collect nested from child.
    cg.nested.push(child_code);
    cg.nested.extend(child_cg.nested);

    // Load the captured variables that are in no register of the *parent*
    // frame, then make the closure from the registers.
    let mut capture_regs: Vec<u16> = Vec::with_capacity(lam.captures.len());
    for source in &lam.captures {
        capture_regs.push(match source {
            CaptureSource::ParentReg(reg) => *reg,
            CaptureSource::ParentClosureSlot { slot, scratch } => {
                cg.emit(Instruction::LoadClosure {
                    dst: *scratch,
                    slot: *slot,
                });
                *scratch
            }
            CaptureSource::ParentItself { scratch } => {
                cg.emit(Instruction::LoadSelf { dst: *scratch });
                *scratch
            }
            // A capture list holds pass 1's free variables, among which no
            // linked reference is, so a global capture is by name.
            CaptureSource::Global { name, scratch } => {
                let link = cg.link(name, None)?;
                cg.emit(Instruction::LoadGlobal {
                    dst: *scratch,
                    link,
                });
                *scratch
            }
        });
    }

    cg.emit(Instruction::MakeClosure {
        dst,
        code: ClosureCode::label(child_id),
        free_vars: capture_regs,
    });
    Ok(())
}

/// The unit's link indices (#836): one interner for the whole unit, so one
/// table, shared by every member, in first-emission order, and the spelling
/// the disassembler prints for each.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::compile_with_qq_resolving;
    use crate::runtime::VmState;
    use crate::types::code_object::RegisterMapCensus;
    use patina_core::core_expr::{CoreExpr, CoreExprKind, Formals, ScopedParam};
    use patina_core::{Lit, LiteralPool};

    fn var(name: &str) -> CoreExpr {
        CoreExpr::new(CoreExprKind::var(Rc::from(name), Default::default()))
    }

    fn lit(n: i64) -> CoreExpr {
        CoreExpr::new(CoreExprKind::Literal(Lit::immediate(TaggedValue::fixnum(
            n,
        ))))
    }

    fn app(func: CoreExpr, args: Vec<CoreExpr>) -> CoreExpr {
        CoreExpr::new(CoreExprKind::App {
            func: Rc::new(func),
            args,
        })
    }

    fn call(name: &str, args: Vec<CoreExpr>) -> CoreExpr {
        app(var(name), args)
    }

    fn lambda(params: &[&str], body: Vec<CoreExpr>) -> CoreExpr {
        CoreExpr::new(CoreExprKind::Lambda {
            params: Formals::Fixed(
                params
                    .iter()
                    .map(|p| ScopedParam::simple(Rc::from(*p)))
                    .collect(),
            ),
            body,
            binding_scopes: Rc::new(patina_core::ScopeSet::new()),
        })
    }

    fn begin(forms: Vec<CoreExpr>) -> CoreExpr {
        CoreExpr::new(CoreExprKind::Begin(forms))
    }

    fn define(name: &str, value: CoreExpr) -> CoreExpr {
        CoreExpr::new(CoreExprKind::Define {
            name: Rc::from(name),
            scopes: Default::default(),
            value: Rc::new(value),
        })
    }

    fn set(name: &str, value: CoreExpr) -> CoreExpr {
        CoreExpr::new(CoreExprKind::set(
            Rc::from(name),
            Default::default(),
            Rc::new(value),
        ))
    }

    fn if_(test: CoreExpr, then: CoreExpr, else_: CoreExpr) -> CoreExpr {
        CoreExpr::new(CoreExprKind::If {
            test: Rc::new(test),
            then: Rc::new(then),
            else_: Rc::new(else_),
        })
    }

    /// Compile `expr` against a fresh VM's globals, primitives installed, so
    /// that primitive calls compile to `CallPrimitive` and the inline
    /// opcodes.
    fn compile(expr: &CoreExpr) -> (CodeObject, Vec<CodeObject>) {
        let mut state = VmState::on_a_fresh_heap();
        state.install_primitives();
        let heap = state.heap().clone();
        let env = state.global_env().clone();
        let literals = LiteralPool::new(&heap.borrow());
        compile_with_qq_resolving(expr, &literals, &heap, &env, state.primitive_registry())
            .expect("compiles")
    }

    /// The spelling each global operand of `code` names, in pc order.
    fn operand_names(code: &CodeObject) -> Vec<&str> {
        code.instructions
            .iter()
            .filter_map(Instruction::link)
            .map(|k| &**code.links.name(k))
            .collect()
    }

    fn table(code: &CodeObject) -> Vec<&str> {
        code.links.names().iter().map(|name| &**name).collect()
    }

    /// A program whose operands are of every kind pass 5 gives a link:
    /// `Define`, `StoreGlobal`, `LoadGlobal`, `CallPrimitive`, inline
    /// opcodes, their immediate forms and a fused test, in the top-level code
    /// and in a lambda nested two deep.
    fn every_kind_of_operand() -> CoreExpr {
        begin(vec![
            define("x", lit(1)),
            set("x", call("+", vec![var("x"), lit(1), lit(2)])),
            define(
                "f",
                lambda(
                    &["a", "b"],
                    vec![if_(
                        call("<", vec![var("a"), var("b")]),
                        call("+", vec![var("a"), lit(1)]),
                        lambda(
                            &["v"],
                            vec![call(
                                "car",
                                vec![call(
                                    "cons",
                                    vec![call("*", vec![var("a"), var("x")]), var("v")],
                                )],
                            )],
                        ),
                    )],
                ),
            ),
            call("f", vec![lit(1), lit(2)]),
        ])
    }

    /// `(let ((name init) …) body …)`, as the macro writes it.
    fn let_(vars: Vec<(&str, CoreExpr)>, body: Vec<CoreExpr>) -> CoreExpr {
        let (names, inits): (Vec<_>, Vec<_>) = vars.into_iter().unzip();
        app(lambda(&names, body), inits)
    }

    /// The code of `(lambda (params …) body …)`, and of what it nests.
    fn compile_lambda(params: &[&str], body: Vec<CoreExpr>) -> Vec<CodeObject> {
        compile(&lambda(params, body)).1
    }

    fn positions(code: &CodeObject, is: impl Fn(&Instruction) -> bool) -> Vec<usize> {
        let found = |(pc, i)| is(i).then_some(pc);
        code.instructions
            .iter()
            .enumerate()
            .filter_map(found)
            .collect()
    }

    /// A `let` makes no closure and calls none (#1410): its variables are
    /// registers of the procedure around it, and a second one takes the
    /// registers of the first.
    #[test]
    fn a_let_is_compiled_in_place() {
        let one = || {
            let_(
                vec![("x", call("car", vec![var("p")]))],
                vec![call("cdr", vec![var("x")])],
            )
        };
        let once = compile_lambda(&["p"], vec![one()]);
        assert_eq!(once.len(), 1, "the lambda, and no code beside it");
        assert!(
            positions(&once[0], |i| matches!(
                i,
                Instruction::MakeClosure { .. }
                    | Instruction::Call { .. }
                    | Instruction::TailCall { .. }
            ))
            .is_empty(),
            "{:?}",
            once[0].instructions
        );
        let thrice = compile_lambda(&["p"], vec![one(), one(), one()]);
        // One more for the results nothing reads.
        assert_eq!(thrice[0].num_regs, once[0].num_regs + 1);
    }

    /// An operator that is a `lambda` of another shape than a `let`'s stays
    /// a call, which reports the wrong number of arguments, or makes the
    /// list of the rest.
    #[test]
    fn a_lambda_applied_to_other_than_its_arguments_is_called() {
        for args in [vec![], vec![lit(1), lit(2)]] {
            let given = args.len();
            let form = app(lambda(&["x"], vec![var("x")]), args);
            let code = compile_lambda(&[], vec![form]);
            assert_eq!(code.len(), 2, "given {given}");
            assert_eq!(
                positions(&code[0], |i| matches!(i, Instruction::TailCall { .. })).len(),
                1,
                "given {given}"
            );
        }
    }

    /// The last call of a `let`'s body is a tail call where the `let` is in
    /// tail position, and only there: a loop goes round through one, and a
    /// program that lost it would run, in a frame more a turn.
    #[test]
    fn a_lets_body_is_in_tail_position_where_the_let_is() {
        let calls = |body| {
            let code = &compile_lambda(&["f"], vec![body])[0];
            let count = |is: fn(&Instruction) -> bool| positions(code, is).len();
            (
                count(|i| matches!(i, Instruction::TailCall { .. })),
                count(|i| matches!(i, Instruction::Call { .. })),
            )
        };
        let form = || let_(vec![("x", lit(1))], vec![call("f", vec![var("x")])]);
        assert_eq!(calls(form()), (1, 0));
        assert_eq!(calls(let_(vec![("y", lit(2))], vec![form()])), (1, 0));
        assert_eq!(calls(call("car", vec![form()])), (0, 1));
    }

    /// The boxes of a `let`'s assigned variables are made after its last
    /// initialiser, and not as each has its value: a continuation captured
    /// in the second initialiser, re-entered, is to find the first
    /// variable's value and make it a box of its own, not come back to the
    /// box the first time through assigned.
    #[test]
    fn a_lets_boxes_are_made_after_its_last_initialiser() {
        let code = compile_lambda(
            &["f"],
            vec![let_(
                vec![("a", lit(0)), ("b", call("f", vec![]))],
                vec![set("a", var("b")), set("b", var("a")), var("a")],
            )],
        );
        let boxes = positions(&code[0], |i| matches!(i, Instruction::AllocCell { .. }));
        let calls = positions(&code[0], |i| matches!(i, Instruction::Call { .. }));
        assert_eq!((boxes.len(), calls.len()), (2, 1));
        assert!(calls[0] < boxes[0], "{:?}", code[0].instructions);
    }

    /// A closure takes a `let`'s variable from its register, with no copy.
    #[test]
    fn a_closure_takes_a_lets_variable_from_its_register() {
        let code = compile_lambda(
            &["p"],
            vec![let_(
                vec![("x", call("car", vec![var("p")]))],
                vec![lambda(&[], vec![call("cons", vec![var("x"), var("p")])])],
            )],
        );
        assert!(positions(&code[0], |i| matches!(i, Instruction::Move { .. })).is_empty());
        let x = code[0].instructions.iter().find_map(|i| match i {
            Instruction::Car { dst, .. } => Some(*dst),
            _ => None,
        });
        let captured = code[0].instructions.iter().find_map(|i| match i {
            Instruction::MakeClosure { free_vars, .. } => Some(free_vars.to_vec()),
            _ => None,
        });
        let mut captured = captured.expect("a closure");
        captured.sort_unstable();
        assert_eq!(captured, vec![0, x.expect("a `car`")]);
    }

    /// `(letrec ((name (lambda …))) body …)`, as the macro writes it.
    fn letrec(name: &str, value: CoreExpr, body: Vec<CoreExpr>) -> CoreExpr {
        let mut statements = vec![set(name, value)];
        statements.extend(body);
        let no = CoreExprKind::Literal(Lit::immediate(TaggedValue::FALSE));
        let_(vec![(name, CoreExpr::new(no))], statements)
    }

    fn boxes(code: &[CodeObject]) -> usize {
        let of = |code| positions(code, |i| matches!(i, Instruction::AllocCell { .. })).len();
        code.iter().map(of).sum()
    }

    /// A loop has no box (#1410): its procedure is made in its variable's
    /// register, captures nothing for itself, and finds itself as the closure
    /// it runs.
    #[test]
    fn a_procedure_bound_once_has_no_box() {
        let again = call("loop", vec![call("cdr", vec![var("l")])]);
        let loop_ = letrec(
            "loop",
            lambda(&["l"], vec![again]),
            vec![call("loop", vec![var("p")])],
        );
        let code = compile_lambda(&["p"], vec![loop_]);
        assert_eq!((code.len(), boxes(&code)), (2, 0));
        // No placeholder either, which nothing would read.
        assert!(matches!(
            code[0].instructions[0],
            Instruction::MakeClosure { ref free_vars, .. } if free_vars.is_empty()
        ));
        let itself = |i: &Instruction| matches!(i, Instruction::LoadSelf { .. });
        assert_eq!(positions(&code[0], itself).len(), 0);
        assert_eq!(positions(&code[1], itself).len(), 1);
    }

    /// A closure made in a procedure's own code captures the procedure from
    /// the closure the frame runs.
    #[test]
    fn a_closure_captures_the_procedure_that_makes_it() {
        let loop_ = letrec(
            "loop",
            lambda(&[], vec![lambda(&[], vec![call("loop", vec![])])]),
            vec![call("loop", vec![])],
        );
        let code = compile_lambda(&[], vec![loop_]);
        assert_eq!((code.len(), boxes(&code)), (3, 0));
        let [
            Instruction::LoadSelf { dst },
            Instruction::MakeClosure { free_vars, .. },
            ..,
        ] = &code[1].instructions[..]
        else {
            panic!("{:?}", code[1].instructions);
        };
        assert_eq!(free_vars[..], [*dst]);
    }

    /// A variable that something could see before it is its procedure, or as
    /// another one, keeps its box.
    #[test]
    fn a_procedure_that_can_be_seen_otherwise_has_a_box() {
        let procedure = || lambda(&[], vec![lit(1)]);
        let boxes_of = |body: Vec<CoreExpr>| boxes(&compile_lambda(&["f", "g"], body));
        let once = set("f", procedure());
        assert_eq!(boxes_of(vec![once.clone(), var("f")]), 0);
        for body in [
            // Assigned twice.
            vec![once.clone(), set("f", procedure())],
            vec![once.clone(), lambda(&[], vec![set("f", procedure())])],
            vec![
                once.clone(),
                if_(var("g"), define("f", procedure()), lit(1)),
            ],
            // Referred to before, in a closure too.
            vec![var("f"), once.clone()],
            vec![lambda(&[], vec![var("f")]), once.clone()],
            vec![call("car", vec![var("f")]), once.clone()],
            // Not a statement of the body.
            vec![if_(var("g"), once.clone(), lit(1)), var("f")],
            vec![lambda(&[], vec![once.clone()]), var("f")],
            vec![call("car", vec![once.clone()]), var("f")],
            // Not a `lambda`.
            vec![set("f", var("g"))],
        ] {
            assert_eq!(boxes_of(body.clone()), 1, "{body:?}");
        }
    }

    /// Of two procedures that call each other, the one the other refers to
    /// before it is made keeps its box.
    #[test]
    fn of_procedures_that_call_each_other_the_later_has_a_box() {
        let calls = |name| lambda(&[], vec![call(name, vec![])]);
        let code = compile_lambda(
            &[],
            vec![
                define("even", calls("odd")),
                define("odd", calls("even")),
                call("even", vec![]),
            ],
        );
        assert_eq!(boxes(&code), 1);
    }

    /// One source gives one code, the boxes of a procedure's variables in
    /// one order (#1398).
    #[test]
    fn boxes_are_made_in_the_order_of_the_variables() {
        let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let assign = |n: &&str| set(n, lit(1));
        let code = compile_lambda(&names, names.iter().map(assign).collect());
        let boxed: Vec<u16> = code[0].instructions[..names.len()]
            .iter()
            .map(|i| match i {
                Instruction::AllocCell { dst, src } if dst == src => *dst,
                other => panic!("{other:?} among the boxes"),
            })
            .collect();
        assert_eq!(boxed, (0..names.len() as u16).collect::<Vec<_>>());
    }

    /// A frame has the registers its code names, and none for an operand
    /// that is read where it is (#1410).
    #[test]
    fn a_frame_has_the_registers_its_code_names() {
        // Two arguments, the sum and a call of one operand; pass 4 gave the
        // operands of `+` two of their own.
        let sum = call("+", vec![var("a"), var("b")]);
        let code = compile_lambda(&["a", "b"], vec![sum.clone()]);
        assert_eq!(code[0].num_regs, 3, "{:?}", code[0].instructions);
        // An argument nothing reads has its register too.
        assert_eq!(compile_lambda(&["a", "b"], vec![lit(1)])[0].num_regs, 3);
        assert_eq!(compile_lambda(&["a", "b"], vec![var("a")])[0].num_regs, 3);
    }

    /// Code that needs more registers than a frame can have is refused, and
    /// not given a register twice (#1412): 65,535 fit, and no more.
    #[test]
    fn code_of_too_many_registers_is_refused() {
        // Beside the operands: the procedure's result, and the operator.
        let operands = usize::from(u16::MAX) - 2;
        let of = |n: usize| {
            let mut state = VmState::on_a_fresh_heap();
            state.install_primitives();
            let heap = state.heap().clone();
            let env = state.global_env().clone();
            let literals = LiteralPool::new(&heap.borrow());
            let expr = lambda(&[], vec![call("f", vec![lit(1); n])]);
            compile_with_qq_resolving(&expr, &literals, &heap, &env, state.primitive_registry())
        };
        let (_, nested) = of(operands).expect("fits");
        assert_eq!(nested[0].num_regs, u16::MAX);
        assert!(matches!(
            of(operands + 1),
            Err(CompileError::TooManyRegisters)
        ));
    }

    /// A lambda's code has no room to spare (#1354): it is kept while a
    /// closure of it lives. Each here grew its vectors past their length.
    #[test]
    fn a_lambdas_code_is_kept_at_its_size() {
        let call_at = |line| {
            let mut call = call("g", vec![var("y")]);
            call.source = Some(SourceLocation::new("t", line, 1));
            call
        };
        let calls = |n| (1..=n).map(call_at).collect();
        for n in [3, 5, 9, 17] {
            let (_, nested) = compile(&lambda(&["y"], calls(n)));
            let code = &nested[0];
            assert!(code.instructions.len().min(code.source_map.len()) >= n as usize);
            assert_eq!(code.instructions.capacity(), code.instructions.len());
            assert_eq!(code.source_map.capacity(), code.source_map.len());
        }
    }

    #[test]
    fn a_lambda_and_the_code_around_it_name_one_global_by_one_index() {
        // (begin (g 1) (lambda (y) (h) (g y)) (k) (g 2)): the lambda names
        // `h` before its `g`, and the code around it names `k` after the
        // lambda and before its second `g`, so a lambda compiled with an
        // interner of its own, or one that did not give the unit's back,
        // gives some `g` a second index or leaves `h` or `k` out of the
        // table.
        let (top, nested) = compile(&begin(vec![
            call("g", vec![lit(1)]),
            lambda(&["y"], vec![call("h", vec![]), call("g", vec![var("y")])]),
            call("k", vec![]),
            call("g", vec![lit(2)]),
        ]));
        let links = |code: &CodeObject| -> Vec<LinkIdx> {
            code.instructions
                .iter()
                .filter_map(Instruction::link)
                .collect()
        };
        assert_eq!(nested.len(), 1);
        let (outer, inner) = (links(&top), links(&nested[0]));
        assert_eq!((outer.len(), inner.len()), (3, 2), "{top:?} {nested:?}");
        // The operands naming `g`: the first and third around the lambda,
        // and the lambda's second.
        assert_eq!(
            [outer[0], outer[2], inner[1]],
            [0; 3],
            "`g` has more than one index: {outer:?} {inner:?}"
        );
        assert_eq!(table(&top), ["g", "h", "k"]);
        assert_eq!(operand_names(&top), ["g", "k", "g"]);
        assert_eq!(operand_names(&nested[0]), ["h", "g"]);
    }

    /// A global a lambda captures is loaded by the code around the lambda,
    /// after the lambda's body is emitted, so it is given its index after
    /// every global the body names, by the interner the body gave back.
    /// Pass 4 gives no lambda such a capture today (pass 2 keeps globals out
    /// of capture lists), so the unit is pass 4's output, built by hand.
    #[test]
    fn a_global_a_lambda_captures_is_given_its_index_after_the_lambdas_body() {
        use crate::compiler::pass1_analysis::NodeId;
        let expr = |kind, dst| RegExpr {
            kind,
            dst,
            source: None,
        };
        // (lambda () h), capturing the global `g` into its slot 0.
        let lambda = RegLambda {
            node_id: NodeId(0),
            num_params: 0,
            rest_param: false,
            body: vec![expr(
                RegExprKind::GlobalRef {
                    name: Rc::from("h"),
                    link: None,
                },
                0,
            )],
            captures: vec![CaptureSource::Global {
                name: Rc::from("g"),
                scratch: 1,
            }],
            bindings: Default::default(),
        };
        let unit = expr(RegExprKind::Lambda(Box::new(lambda)), 0);
        let (top, nested) =
            Pass5Codegen::run(&unit, PrimitiveCallMap::default()).expect("compiles");
        assert_eq!(table(&top), ["h", "g"]);
        assert_eq!(operand_names(&nested[0]), ["h"]);
        assert_eq!(operand_names(&top), ["g"]);
        assert!(Rc::ptr_eq(&nested[0].links, &top.links));
    }

    #[test]
    fn every_operand_names_an_entry_and_every_entry_is_named_once() {
        let (top, nested) = compile(&every_kind_of_operand());
        let names = top.links.names().len();
        let mut named = vec![false; names];
        for code in std::iter::once(&top).chain(&nested) {
            for instr in &code.instructions {
                if let Some(k) = instr.link() {
                    assert!((k as usize) < names, "{instr:?} is past a table of {names}");
                    named[k as usize] = true;
                }
            }
        }
        assert!(
            named.iter().all(|&n| n),
            "an entry no operand names: {:?}",
            table(&top)
        );
        let mut distinct = table(&top);
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), names, "a spelling twice: {:?}", table(&top));
        // Every kind of operand is there, so each was given its index.
        let kinds = std::iter::once(&top)
            .chain(&nested)
            .flat_map(|code| &code.instructions)
            .filter(|instr| instr.link().is_some())
            .map(|instr| {
                format!("{instr:?}")
                    .split([' ', '{'])
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect::<std::collections::BTreeSet<_>>();
        for kind in [
            "Define",
            "StoreGlobal",
            "LoadGlobal",
            "CallPrimitive",
            "AddImm",
            "TestJumpUnless",
            "Mul",
            "Cons",
            "Car",
        ] {
            assert!(kinds.contains(kind), "no {kind} among {kinds:?}");
        }
    }

    /// The disassembler prints each global operand as the spelling its
    /// unit's table holds at its index, where `--dump` and `--trace` printed
    /// the name the instruction carried before the operand was an index.
    #[test]
    fn the_disassembler_prints_the_spelling_each_operand_names() {
        let (top, nested) = compile(&every_kind_of_operand());
        let names = top.links.names();
        let mut shown_at_another_index = 0;
        for code in std::iter::once(&top).chain(&nested) {
            for instr in &code.instructions {
                let Some(k) = instr.link() else { continue };
                let line = crate::disasm::format_instruction(instr, &top.links, &mut Vec::new());
                let name = &names[k as usize];
                let shown = match instr {
                    Instruction::LoadGlobal { .. } => format!("← globals[{name}]"),
                    Instruction::StoreGlobal { .. } | Instruction::Define { .. } => {
                        format!("globals[{name}] ←")
                    }
                    Instruction::CallPrimitive { .. } => format!("← {name}#"),
                    _ => format!("← {name}("),
                };
                assert!(line.contains(&shown), "{line:?} does not show {shown:?}");
                shown_at_another_index += usize::from(k != 0);
            }
        }
        assert!(
            shown_at_another_index > 0,
            "every operand is at index 0: {:?}",
            table(&top)
        );
    }

    /// Every member holds the unit's one block of register maps (#905), as
    /// it holds the unit's one link table.
    #[test]
    fn every_member_shares_the_units_register_maps() {
        let (top, nested) = compile(&every_kind_of_operand());
        let maps = |code: &CodeObject| Arc::clone(code.register_roots.as_ref().unwrap().table());
        for member in &nested {
            assert!(
                Arc::ptr_eq(&maps(member), &maps(&top)),
                "{:?} has maps of its own",
                member.id
            );
        }
    }

    /// The unit's maps are interned across its members, each padded to the
    /// widest member's words, and each pc's entry answers the pc's map with
    /// the padding (#905).
    #[test]
    fn a_units_maps_are_interned_across_members_and_padded() {
        let narrow = Liveness::from_rows(1, vec![0b01, 0b11, 0b01]);
        let wide = Liveness::from_rows(2, vec![0b01, 0, 0b11, 1, 0, 0]);
        let mut maps = UnitMaps::new([&narrow, &wide]);
        let narrow_index = maps.index_where(&narrow, |_| true);
        let wide_index = maps.index_where(&wide, |_| true);
        assert_eq!(&*narrow_index, &[0, 1, 0]);
        // Its pc 0 is narrow's pc 0, padded; pc 1 is a map of its own.
        assert_eq!(&*wide_index, &[0, 2, 3]);
        let (block, width) = maps.into_block();
        assert_eq!(width, 2);
        assert_eq!(&*block, &[0b01, 0, 0b11, 0, 0b11, 1, 0, 0]);
        let narrow_maps = RegisterMaps::from_parts(narrow_index, Arc::clone(&block), width);
        let wide_maps = RegisterMaps::from_parts(wide_index, block, width);
        for (pc, roots) in narrow.rows().enumerate() {
            let mut padded = roots.to_vec();
            padded.resize(2, 0);
            assert_eq!(narrow_maps.at(pc), Some(&padded[..]), "narrow, pc {pc}");
        }
        for (pc, roots) in wide.rows().enumerate() {
            assert_eq!(wide_maps.at(pc), Some(roots), "wide, pc {pc}");
        }
        assert_eq!(wide_maps.at(3), None, "past the index");
    }

    /// A member has a map at its pc 0 and after each instruction a frame can
    /// be suspended after, and none at any other pc (#905).
    #[test]
    fn only_suspension_points_have_maps() {
        let (top, nested) = compile(&every_kind_of_operand());
        let mut unmapped = 0;
        for code in std::iter::once(&top).chain(&nested) {
            let maps = code.register_roots.as_ref().unwrap();
            assert!(
                maps.at(0).is_some(),
                "{:?} has no map at its entry",
                code.id
            );
            for (pc, instruction) in code.instructions.iter().enumerate() {
                let mapped = maps.at(pc + 1).is_some();
                assert_eq!(
                    mapped,
                    crate::compiler::liveness::suspends_after(instruction),
                    "{:?}, after {instruction:?} at {pc}",
                    code.id
                );
                unmapped += usize::from(!mapped);
            }
            assert_eq!(maps.at(code.instructions.len() + 1), None);
        }
        assert!(unmapped > 0, "every pc has a map");
    }

    /// The census of a machine's maps (#905) counts each code object's index
    /// and its unit's table once, and nothing for an empty slot of the code
    /// store.
    #[test]
    fn the_census_counts_each_index_and_each_units_table_once() {
        let mut state = VmState::on_a_fresh_heap();
        state.install_primitives();
        let heap = state.heap().clone();
        let env = state.global_env().clone();
        let literals = LiteralPool::new(&heap.borrow());
        let (top, nested) = compile_with_qq_resolving(
            &every_kind_of_operand(),
            &literals,
            &heap,
            &env,
            state.primitive_registry(),
        )
        .expect("compiles");
        let members = std::iter::once(&top).chain(&nested);
        let pcs: usize = members
            .clone()
            .map(|code| code.instructions.len() + 1)
            .sum();
        let unmapped: usize = members
            .clone()
            .map(|code| {
                let maps = code.register_roots.as_ref().unwrap();
                (0..=code.instructions.len())
                    .filter(|&pc| maps.at(pc).is_none())
                    .count()
            })
            .sum();
        let table = Arc::clone(top.register_roots.as_ref().unwrap().table());
        let width = top.register_roots.as_ref().unwrap().width();
        let expected = RegisterMapCensus {
            code_objects: 1 + nested.len(),
            pcs,
            unmapped_pcs: unmapped,
            index_bytes: 2 * pcs,
            units: 1,
            maps: table.len() / width,
            map_bytes: 8 * table.len(),
        };
        assert_eq!(state.register_map_census(), RegisterMapCensus::default());
        let unit = state.load_unit(top, nested, &env, literals);
        assert_eq!(state.register_map_census(), expected);
        drop(unit);
    }

    /// Past the last id, a map has none of its own: it shares one that keeps
    /// every register, the one answer that is never wrong, and the unit
    /// still compiles.
    #[test]
    fn maps_past_the_last_id_keep_every_register() {
        let distinct = UnitMaps::DISTINCT as u64;
        let rows = Liveness::from_rows(2, (0..distinct + 3).flat_map(|n| [n, 0]).collect());
        let mut maps = UnitMaps::new([&rows]);
        let index = maps.index_where(&rows, |_| true);
        let (block, width) = maps.into_block();
        let maps = RegisterMaps::from_parts(index, block, width);
        let last = distinct as usize - 1;
        assert_eq!(maps.at(last), Some(&[last as u64, 0][..]));
        for pc in last + 1..rows.rows().count() {
            assert_eq!(maps.at(pc), Some(&[u64::MAX, u64::MAX][..]), "pc {pc}");
        }
    }

    #[test]
    fn every_member_shares_the_tops_table() {
        let (top, nested) = compile(&every_kind_of_operand());
        assert_eq!(nested.len(), 2, "a lambda and one nested in it");
        for member in &nested {
            assert!(
                Rc::ptr_eq(&member.links, &top.links),
                "{:?} has a table of its own",
                member.id
            );
        }
    }

    #[test]
    fn indices_are_given_in_the_order_operands_are_first_emitted() {
        // (begin (b) (a) (lambda () (c) (a)) (d)
        //        (define x (car (e))) (set! y (f))):
        // the lambda's body is emitted where the lambda is, between the code
        // around it, and a primitive site, a `define` and a `set!` are
        // emitted after their operands and values, so their globals are
        // given indices after the globals those name.
        let expr = begin(vec![
            call("b", vec![]),
            call("a", vec![]),
            lambda(&[], vec![call("c", vec![]), call("a", vec![])]),
            call("d", vec![]),
            define("x", call("car", vec![call("e", vec![])])),
            set("y", call("f", vec![])),
        ]);
        let (top, nested) = compile(&expr);
        assert_eq!(table(&top), ["b", "a", "c", "d", "e", "car", "x", "f", "y"]);
        assert_eq!(
            operand_names(&top),
            ["b", "a", "d", "e", "car", "x", "f", "y"]
        );
        assert_eq!(operand_names(&nested[0]), ["c", "a"]);
        // The same unit gets the same indices.
        let (again, _) = compile(&expr);
        assert_eq!(table(&again), table(&top));
        let links = |code: &CodeObject| -> Vec<Option<LinkIdx>> {
            code.instructions.iter().map(Instruction::link).collect()
        };
        assert_eq!(links(&again), links(&top));
    }

    /// A fresh VM with its primitives, a library namespace on its heap
    /// binding `f` to 1 and `g` to 2, and a pool on that heap (#837).
    fn with_library() -> (
        VmState,
        Rc<patina_core::environment::Environment>,
        LiteralPool,
    ) {
        let mut state = VmState::on_a_fresh_heap();
        state.install_primitives();
        let heap = state.heap().clone();
        let library = Rc::new(patina_core::environment::Environment::with_heap(&heap));
        library.define(&heap, "f", TaggedValue::fixnum(1));
        library.define(&heap, "g", TaggedValue::fixnum(2));
        let literals = LiteralPool::new(&heap.borrow());
        (state, library, literals)
    }

    /// A reference to `name` linked to `link`, at an expansion's scope.
    fn linked(name: &str, link: patina_core::Link) -> CoreExpr {
        let scopes = patina_core::ScopeSet::from_iter([patina_core::ScopeId(400)]);
        CoreExpr::new(CoreExprKind::linked_var(Rc::from(name), scopes, Some(link)))
    }

    /// Compile `expr`, whose links are `literals`' entries, in `state`'s
    /// globals.
    fn compile_in(
        state: &VmState,
        literals: &LiteralPool,
        expr: &CoreExpr,
    ) -> (CodeObject, Vec<CodeObject>) {
        compile_with_qq_resolving(
            expr,
            literals,
            state.heap(),
            state.global_env(),
            state.primitive_registry(),
        )
        .expect("compiles")
    }

    /// A linked `f` and the unit's own `f` get two entries (#837's
    /// `OperandKey`), both spelled `f`; the linked one is pinned to the
    /// library's record, which the unlinked table already answers through,
    /// before any link.
    #[test]
    fn a_linked_and_an_own_operand_of_one_spelling_get_two_entries() {
        let (state, library, literals) = with_library();
        let link = crate::compiler::link_to(state.heap(), &library, "f", &literals);
        let (top, _) = compile_in(&state, &literals, &begin(vec![linked("f", link), var("f")]));
        assert_eq!(table(&top), ["f", "f"]);
        assert_eq!(top.links.pinned(), &[0]);
        assert_eq!(operand_names(&top), ["f", "f"]);
        let loads: Vec<LinkIdx> = top
            .instructions
            .iter()
            .filter_map(Instruction::link)
            .collect();
        assert_eq!(
            loads,
            [0, 1],
            "the linked load reads entry 0, the own one entry 1"
        );
        assert_eq!(
            top.links.get(&state.heap().borrow(), 0),
            Some(TaggedValue::fixnum(1)),
            "the pinned record, preset"
        );
        let shown =
            crate::disasm::format_instruction(&top.instructions[0], &top.links, &mut Vec::new());
        assert!(shown.contains("globals[f@linked]"), "{shown}");
        let own =
            crate::disasm::format_instruction(&top.instructions[1], &top.links, &mut Vec::new());
        assert!(own.contains("globals[f]"), "{own}");
    }

    /// Two pool entries over one record — the shape a form makes when the
    /// desugarer's memo is cleared mid-form (`declare_top_level_variable`)
    /// — intern one entry, keyed by the record and not by the pool's index;
    /// a second record gets its own. Indices stay in first-emission order,
    /// the pinned ones ascending among the rest.
    #[test]
    fn two_pool_entries_over_one_record_get_one_entry() {
        let (state, library, literals) = with_library();
        let heap = state.heap();
        let first = crate::compiler::link_to(heap, &library, "f", &literals);
        let again = crate::compiler::link_to(heap, &library, "f", &literals);
        let other = crate::compiler::link_to(heap, &library, "g", &literals);
        assert_ne!(first, again, "two pool entries");
        let expr = begin(vec![
            linked("f", first),
            var("x"),
            linked("g", other),
            linked("f", again),
            var("y"),
        ]);
        let (top, _) = compile_in(&state, &literals, &expr);
        assert_eq!(table(&top), ["f", "x", "g", "y"]);
        assert_eq!(top.links.pinned(), &[0, 2]);
        assert_eq!(operand_names(&top), ["f", "x", "g", "f", "y"]);
        let loads: Vec<LinkIdx> = top
            .instructions
            .iter()
            .filter_map(Instruction::link)
            .collect();
        assert_eq!(loads, [0, 1, 2, 0, 3]);
        let h = heap.borrow();
        assert_eq!(top.links.get(&h, 2), Some(TaggedValue::fixnum(2)));
    }

    /// C1, end to end (#837): a linked `f` beside a top-level definition of
    /// `f` at the same scopes gets the pinned entry, spelled `f`, not the
    /// definition's renamed global; an unlinked reference at those scopes
    /// gets the renamed global.
    #[test]
    fn a_linked_reference_beside_a_definition_of_its_spelling_is_pinned() {
        let (state, library, literals) = with_library();
        let link = crate::compiler::link_to(state.heap(), &library, "f", &literals);
        let scopes = patina_core::ScopeSet::from_iter([patina_core::ScopeId(400)]);
        let expr = begin(vec![
            CoreExpr::new(CoreExprKind::Define {
                name: Rc::from("f"),
                scopes: scopes.clone(),
                value: Rc::new(lit(5)),
            }),
            linked("f", link),
            CoreExpr::new(CoreExprKind::var(Rc::from("f"), scopes)),
        ]);
        let (top, _) = compile_in(&state, &literals, &expr);
        let names = table(&top);
        let pinned = top.links.pinned();
        assert_eq!(pinned.len(), 1);
        assert_eq!(names[pinned[0] as usize], "f");
        let renamed: Vec<&str> = names
            .iter()
            .enumerate()
            .filter(|(k, _)| !top.links.is_pinned(*k as LinkIdx))
            .map(|(_, name)| *name)
            .collect();
        assert_eq!(renamed.len(), 1, "{names:?}");
        assert_ne!(
            renamed[0], "f",
            "the definition's renamed global: {names:?}"
        );
        assert_eq!(
            top.links.get(&state.heap().borrow(), pinned[0]),
            Some(TaggedValue::fixnum(1))
        );
    }
}
