//! Reads `patina --dump` listings back into bytecode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Test {
    Lt,
    NumEq,
    Eq,
    Null,
    Not,
    Pair,
    Vector,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Op {
    Imm(u16, u64),
    Const(u16, usize),
    Move(u16, u16),
    LoadClosure(u16, usize),
    LoadGlobal(u16, String),
    ReadCell(u16, u16),
    WriteCell(u16, u16),
    AllocCell(u16, u16),
    MakeClosure(u16, Vec<u16>),
    Jump(usize),
    JumpIf(u16, usize),
    JumpUnless(u16, usize),
    JumpUnlessShadowed(usize),
    Call(u16, u16, Vec<u16>),
    TailCall(u16, Vec<u16>),
    Return(u16),
    Prim(u16, Vec<u16>),
    Add(u16, u16, u16),
    Sub(u16, u16, u16),
    Mul(u16, u16, u16),
    Test(Test, u16, u16, u16),
    TestJump(Test, u16, u16, u16, usize),
    AddImm(u16, u16, i64),
    SubImm(u16, u16, i64),
    LtImm(u16, u16, i64),
    NumEqImm(u16, u16, i64),
    Cons(u16, u16, u16),
    Car(u16, u16),
    Cdr(u16, u16),
    VectorRef(u16, u16, u16),
    VectorSet(u16, u16, u16, u16),
    /// An opcode the tier always leaves to the interpreter.
    Exit(String),
}
#[derive(Clone, Debug)]
pub struct Body {
    pub id: u32,
    pub args: usize,
    pub variadic: bool,
    pub regs: usize,
    pub ops: Vec<Op>,
    pub consts: Vec<Option<f64>>,
}

fn regs(s: &str) -> Vec<u16> {
    let b = s.as_bytes();
    let mut v = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'r' && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1
            }
            if j > i + 1 && (j == b.len() || !b[j].is_ascii_alphanumeric()) {
                v.push(s[i + 1..j].parse().unwrap())
            }
            i = j.max(i + 1);
        } else {
            i += 1
        }
    }
    v
}
fn immediate(s: &str) -> u64 {
    if let Some(p) = s.find("fixnum(") {
        let t = &s[p + 7..];
        return (t[..t.find(')').unwrap()].parse::<i64>().unwrap() << 3) as u64;
    }
    for (n, w) in [("FALSE", 1), ("TRUE", 9), ("NULL", 0x11), ("EOF", 0x19)] {
        if s.contains(n) {
            return w;
        }
    }
    0x21
}
fn test(s: &str) -> Test {
    match s {
        "<" => Test::Lt,
        "=" => Test::NumEq,
        "eq?" => Test::Eq,
        "null?" => Test::Null,
        "not" => Test::Not,
        "pair?" => Test::Pair,
        "vector?" => Test::Vector,
        _ => panic!("test {s}"),
    }
}
fn op(name: &str, rest: &str) -> Op {
    let target = || rest.rsplit("→ ").next().unwrap().trim().parse::<usize>().unwrap();
    let (l, r) = rest.split_once('←').unwrap_or(("", rest));
    let d = regs(l).first().copied().unwrap_or(0);
    let r = r.trim();
    let a = regs(&r[r.rfind('(').unwrap_or(0)..]);
    let num = || immediate(r) as i64;
    let index = || {
        let p = r.rfind('[').unwrap();
        r[p + 1..r.len() - 1].parse::<usize>().unwrap()
    };
    let head = r.split('(').next().unwrap();
    match name {
        "LoadImm" => Op::Imm(d, immediate(r)),
        "LoadConst" => Op::Const(d, index()),
        "Move" => Op::Move(d, a[0]),
        "LoadClosure" => Op::LoadClosure(d, index()),
        "LoadGlobal" => Op::LoadGlobal(d, r.to_string()),
        "ReadCell" => Op::ReadCell(d, regs(r)[0]),
        "WriteCell" => Op::WriteCell(d, a[0]),
        "AllocCell" => Op::AllocCell(d, a[0]),
        "MakeClosure" => Op::MakeClosure(d, a),
        "Jump" => Op::Jump(target()),
        "JumpIf" => Op::JumpIf(regs(rest)[0], target()),
        "JumpUnless" => Op::JumpUnless(regs(rest)[0], target()),
        "JumpUnlessShadowed" => Op::JumpUnlessShadowed(target()),
        "Call" => Op::Call(d, regs(head)[0], a),
        "TailCall" => Op::TailCall(regs(head)[0], a),
        "Return" => Op::Return(a[0]),
        "CallPrim" | "CallPrimDir" => Op::Prim(d, a),
        "Add" => Op::Add(d, a[0], a[1]),
        "Sub" => Op::Sub(d, a[0], a[1]),
        "Mul" => Op::Mul(d, a[0], a[1]),
        "Lt" => Op::Test(Test::Lt, d, a[0], a[1]),
        "NumEq" => Op::Test(Test::NumEq, d, a[0], a[1]),
        "Eq" => Op::Test(Test::Eq, d, a[0], a[1]),
        "Not" => Op::Test(Test::Not, d, a[0], 0),
        "NullP" => Op::Test(Test::Null, d, a[0], 0),
        "PairP" => Op::Test(Test::Pair, d, a[0], 0),
        "VectorP" => Op::Test(Test::Vector, d, a[0], 0),
        "TestJumpU" => Op::TestJump(test(head.trim()), d, a[0], a.get(1).copied().unwrap_or(0), target()),
        "AddImm" => Op::AddImm(d, a0(r), num()),
        "SubImm" => Op::SubImm(d, a0(r), num()),
        "LtImm" => Op::LtImm(d, a0(r), num()),
        "NumEqImm" => Op::NumEqImm(d, a0(r), num()),
        "Cons" => Op::Cons(d, a[0], a[1]),
        "Car" => Op::Car(d, a[0]),
        "Cdr" => Op::Cdr(d, a[0]),
        "VectorRef" => Op::VectorRef(d, a[0], a[1]),
        "VectorSet" => Op::VectorSet(d, a[0], a[1], a[2]),
        _ => Op::Exit(name.to_string()),
    }
}
fn a0(r: &str) -> u16 {
    regs(r)[0]
}
pub fn listing(text: &str) -> Vec<Body> {
    let mut out: Vec<Body> = vec![];
    for line in text.lines() {
        let t = line.trim_start_matches([' ', '│']);
        if let Some(p) = t.find("CodeObject #") {
            let t = &t[p + 12..];
            let id = t[..t.find(' ').unwrap()].parse().unwrap();
            let t = &t[t.rfind("\" (").unwrap() + 3..];
            let variadic = t.starts_with('≥');
            let mut n =
                t.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).map(|x| x.parse::<usize>().unwrap());
            out.push(Body {
                id,
                args: n.next().unwrap(),
                variadic,
                regs: n.next().unwrap(),
                ops: vec![],
                consts: vec![],
            });
        } else if t.starts_with(|c: char| c.is_ascii_digit()) {
            let (pc, t) = t.split_once(' ').unwrap();
            let b = out.last_mut().unwrap();
            assert_eq!(pc.parse::<usize>().unwrap(), b.ops.len(), "{line}");
            let t = t.trim();
            let (name, rest) = t.split_once(' ').unwrap_or((t, ""));
            b.ops.push(op(name, rest.trim()));
        }
    }
    out
}
