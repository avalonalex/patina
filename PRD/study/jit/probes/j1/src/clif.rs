//! The one place that knows which Cranelift this build is over.
#[cfg(feature = "c135")]
pub use {cf135 as frontend, cg135 as codegen, cn135 as native};
#[cfg(feature = "c138")]
pub use {cf138 as frontend, cg138 as codegen, cn138 as native};
pub const NAME: &str = if cfg!(feature = "c135") { "0.135.12" } else { "0.138.2" };
#[cfg(feature = "c135")]
pub use codegen::FinalizedRelocTarget as RelocTarget;
#[cfg(feature = "c138")]
pub use codegen::RelocTarget;
pub fn alignment(c: &codegen::CompiledCode) -> u32 {
    #[cfg(feature = "c135")]
    {
        c.buffer.alignment
    }
    #[cfg(feature = "c138")]
    {
        c.buffer.min_alignment
    }
}
