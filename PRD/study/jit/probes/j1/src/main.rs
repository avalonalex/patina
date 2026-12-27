//! GC stage 6 as the JIT plan's probe J1 (https://github.com/avalonalex/patina/issues/1397). Throwaway.
mod clif;
mod cost;
mod facts;
mod kernels;
mod mem;
mod parse;
mod translate;
use kernels::*;
use translate::*;
#[global_allocator]
static A: cost::Counting = cost::Counting;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(|s| s.as_str()).collect();
    match a.as_slice() {
        ["check"] => {
            let mut c = Compiler::new(isa(true, false, false));
            let mut n = 0;
            for k in all() {
                let floats = matches!(k.want, Want::Flo(_));
                let forms: Vec<String> = if floats {
                    ["box", "boxc", "self", "track"]
                        .iter()
                        .flat_map(|f| {
                            [
                                format!("{f}"),
                                format!("{f}+known"),
                                format!("{f}+fill"),
                                format!("{f}+lean+known"),
                                format!("{f}+oneload"),
                            ]
                        })
                        .collect()
                } else {
                    [
                        "design",
                        "nofloat",
                        "fill",
                        "lean",
                        "callee",
                        "oneload",
                        "nat",
                        "nat+lean",
                        "nat+callee",
                        "nat+oneload",
                        "nathost",
                        "nathost+lean",
                        "known",
                        "track",
                        "cold",
                    ]
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
                };
                for f in forms {
                    let fm = form(&f);
                    if fm.join == Join::NativeHost && k.name != "fib" {
                        continue;
                    }
                    if fm.known && matches!(k.name, "fib" | "tak") {
                        continue;
                    }
                    let mut w = World::new(32768);
                    let b = build(&mut c, &k, fm, &w);
                    let at = install(&b.entry, &b.frags, 0);
                    w.load(&k, &b, &at);
                    let r = w.run(&k, &b, &at);
                    w.check(&k, &b, r).unwrap_or_else(|e| panic!("{} {f}: {e}", k.name));
                    if fm.extras && !fm.known {
                        assert!(
                            w.count() == k.units + floats as u64 || w.count() == k.units + (k.name == "loop") as u64,
                            "{} {f}: {} entries",
                            k.name,
                            w.count()
                        )
                    }
                    if fm.extras && fm.join == Join::Fragments {
                        // a redefined primitive, a posted event: each leaves at once, with nothing changed
                        w.vm.shadow = 4;
                        let r = w.run(&k, &b, &at);
                        assert_eq!(r[0], 1 << 32, "{} {f}: a redefinition went unseen", k.name);
                        w.vm.shadow = 0;
                        let l = std::mem::replace(&mut w.vm.reg_limit, 0);
                        let r = w.run(&k, &b, &at);
                        let pc = (r[0] & 0xffff) as usize;
                        assert!(
                            r[0] >> 32 == 1
                                && (fm.entry != Entry::TwoLoads && pc == 0
                                    || matches!(k.body.ops[pc], parse::Op::Call(..) | parse::Op::TailCall(..))),
                            "{} {f}: an event left at {pc}",
                            k.name
                        );
                        w.vm.reg_limit = l
                    }
                    n += 1
                }
            }
            println!("Cranelift {}: {n} kernels and forms gave their known answers", clif::NAME)
        }
        ["asm", k, f] => {
            let mut c = Compiler::new(isa(true, false, false));
            c.text = true;
            let k = all().into_iter().find(|x| x.name == *k).unwrap();
            let w = World::new(32768);
            for f in build(&mut c, &k, form(f), &w).frags {
                println!("; fragment at {}, {} bytes\n{}", f.start, f.bytes.len(), f.text.unwrap())
            }
        }
        ["clif", k, f] => {
            let mut c = Compiler::new(isa(true, false, false));
            c.clif = true;
            let k = all().into_iter().find(|x| x.name == *k).unwrap();
            let w = World::new(32768);
            build(&mut c, &k, form(f), &w);
        }
        ["time", ks, fs, rounds, kib, ms] => {
            let mut c = Compiler::new(isa(false, false, false));
            let fs: Vec<&str> = fs.split(',').collect();
            for k in all().into_iter().filter(|k| ks.split(',').any(|n| n == k.name)) {
                let r = measure(
                    &mut c,
                    &k,
                    &fs,
                    rounds.parse().unwrap(),
                    kib.parse::<usize>().unwrap() << 10,
                    ms.parse().unwrap(),
                );
                for (f, v) in fs.iter().zip(r) {
                    println!(
                        "{{\"cranelift\":\"{}\",\"kernel\":\"{}\",\"form\":\"{f}\",\"kib\":{kib},\"rounds\":{v:?}}}",
                        clif::NAME,
                        k.name
                    )
                }
            }
        }
        ["sites", fs, places, rounds, ms] => {
            let mut c = Compiler::new(isa(false, false, false));
            let fs: Vec<&str> = fs.split(',').collect();
            let r = sites(&mut c, &fs, places.parse().unwrap(), rounds.parse().unwrap(), ms.parse().unwrap());
            for (f, v) in fs.iter().zip(r) {
                println!(
                    "{{\"cranelift\":\"{}\",\"kernel\":\"sites{places}\",\"form\":\"{f}\",\"kib\":0,\"rounds\":{v:?}}}",
                    clif::NAME
                )
            }
        }
        ["facts"] => facts::run(),
        ["cost", dir, hot, passes] => cost::run(dir, hot, passes.parse().unwrap()),
        _ => {
            eprintln!(
                "usage: probe6 check | cost DUMPS HOT PASSES | asm KERNEL FORM | clif KERNEL FORM | time KERNELS FORMS ROUNDS KIB MS"
            );
            std::process::exit(2)
        }
    }
}
