use crate::diag::CompileError;
use crate::sema::CheckedProgram;

pub mod c_like;
pub mod cuda;
pub mod hip;
pub mod spirv;

/// Stable numeric ids shared by the compiler, the runtime dispatcher and the
/// public `gpu.backend()` builtin. Zero means "no backend selected".
pub const BACKEND_ID_METAL: u32 = 1;
pub const BACKEND_ID_CUDA: u32 = 2;
pub const BACKEND_ID_VULKAN: u32 = 3;
pub const BACKEND_ID_ROCM: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuBackend {
    Metal,
    Cuda,
    Vulkan,
    Rocm,
}

impl GpuBackend {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "metal" => Some(Self::Metal),
            "cuda" => Some(Self::Cuda),
            "vulkan" | "spirv" => Some(Self::Vulkan),
            "rocm" | "hip" => Some(Self::Rocm),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Metal => "metal",
            Self::Cuda => "cuda",
            Self::Vulkan => "vulkan",
            Self::Rocm => "rocm",
        }
    }

    pub fn id(self) -> u32 {
        match self {
            Self::Metal => BACKEND_ID_METAL,
            Self::Cuda => BACKEND_ID_CUDA,
            Self::Vulkan => BACKEND_ID_VULKAN,
            Self::Rocm => BACKEND_ID_ROCM,
        }
    }

    /// Default backend when the user does not pass `--gpu-backend` or set
    /// `FLUX_GPU_BACKEND`. Metal stays the default on macOS for compatibility;
    /// other hosts default to the portable Vulkan target.
    pub fn host_default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Metal
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::Vulkan
        }
    }
}

#[derive(Clone, Debug)]
pub enum GpuArtifact {
    /// Backend source text compiled by the runtime (Metal MSL, CUDA C++,
    /// HIP C++).
    Text(String),
    /// Self-contained SPIR-V binary module for Vulkan Compute.
    Spirv(Vec<u8>),
}

impl GpuArtifact {
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            Self::Text(s) => s.as_bytes().to_vec(),
            Self::Spirv(b) => b.clone(),
        }
    }

    pub fn is_binary(&self) -> bool {
        matches!(self, Self::Spirv(_))
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s),
            Self::Spirv(_) => None,
        }
    }
}

/// Backend selection plus the generated artifact for one program. The
/// artifact is present only when the program declares GPU kernels.
#[derive(Clone, Debug)]
pub struct GpuProgram {
    pub backend: GpuBackend,
    pub artifact: Option<GpuArtifact>,
}

/// Generates the selected backend's kernel artifact from the common checked
/// FLUX AST. All backends share semantic checking and kernel parameter layout;
/// each backend module owns its own code generation.
pub fn compile(checked: &CheckedProgram, backend: GpuBackend) -> Result<GpuProgram, CompileError> {
    if checked.kernels.is_empty() {
        return Ok(GpuProgram { backend, artifact: None });
    }
    let artifact = match backend {
        GpuBackend::Metal => GpuArtifact::Text(crate::metal::generate_msl(checked)?.unwrap_or_default()),
        GpuBackend::Cuda => GpuArtifact::Text(cuda::generate_cuda(checked)?),
        GpuBackend::Vulkan => GpuArtifact::Spirv(spirv::generate_spirv(checked)?),
        GpuBackend::Rocm => GpuArtifact::Text(hip::generate_hip(checked)?),
    };
    Ok(GpuProgram { backend, artifact: Some(artifact) })
}
