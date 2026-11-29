//! Integrazione Veyra/Proton per l'upscaling video con le tecnologie NVIDIA
//! (SR/NR, RTX Video HDR) che non esistono nativamente su Linux.
//!
//! Il flusso: Veyra.exe gira sotto Proton con il layer Vulkan `VK_LAYER_VBridge_present`
//! (sorgenti in `veyra-bridge/`), che copia ogni frame presentato in un anello di
//! shared memory POSIX. Questo modulo legge l'anello, converte (scRGB fp16 → P010
//! per l'HDR) e alimenta un encoder ffmpeg (NVENC) tramite stdin.

pub mod bridge;
pub mod session;

pub use bridge::{BridgeFormat, BridgeInfo};
pub use session::{SessionHandle, StartParams, VeyraEvent, start};
