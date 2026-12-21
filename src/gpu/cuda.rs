use crate::diag::CompileError;
use crate::gpu::c_like::{generate_c_like, CLikeDialect};
use crate::sema::CheckedProgram;

/// Emits native CUDA C++ kernel source. The source is compiled at runtime with
/// NVRTC for the selected device's compute capability.
pub fn generate_cuda(checked: &CheckedProgram) -> Result<String, CompileError> {
    generate_c_like(checked, CLikeDialect::Cuda)
}
