use crate::diag::CompileError;
use crate::gpu::c_like::{generate_c_like, CLikeDialect};
use crate::sema::CheckedProgram;

/// Emits native HIP C++ kernel source for AMD ROCm. The source is compiled at
/// runtime by hipRTC for the selected AMD GPU architecture.
pub fn generate_hip(checked: &CheckedProgram) -> Result<String, CompileError> {
    generate_c_like(checked, CLikeDialect::Hip)
}
