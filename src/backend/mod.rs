pub mod llvm;
pub mod x86;

pub trait CodegenBackend {
    fn lower(kirie: crate::ir::kirie::Kirie) -> anyhow::Result<String>;
}
