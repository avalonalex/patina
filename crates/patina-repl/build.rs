//! The `patina` binary's link arguments.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // `retire_snapshot`'s section, aligned to a page, so that the capture
    // walk's inner loop sits at one offset in its page whatever is linked
    // before it: where it crossed 4 KiB, the VM's capture probes cost 11
    // to 21% more cycles at equal instructions (#1105). The section is
    // named in `crates/patina-vm/src/runtime/vm_state/gc_roots.rs`.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bin=patina=-Wl,-sectalign,__TEXT,__retire,0x1000");
    }
}
