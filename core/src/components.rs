//! Componenti opzionali scaricabili per l'upscaling.
//!
//! Due componenti, entrambi facoltativi:
//! - **ArtCNN** ([`Component::ArtCnn`]): shader GLSL per libplacebo, scaricati
//!   interi da GitHub;
//! - **NVIDIA Video Super Resolution** ([`Component::NvidiaVsr`]): librerie
//!   prese dal pacchetto ufficiale su pypi.nvidia.com. Il pacchetto (wheel) è
//!   uno zip da oltre 400 MB, ma ne servono circa 110: di ogni file si scarica
//!   solo il suo tratto compresso (deflate grezzo) con una richiesta HTTP
//!   Range, poi lo si espande qui. Posizioni e impronte sono fisse perché un
//!   pacchetto pubblicato su un indice PyPI non cambia più.
//!
//! L'installazione avviene in una cartella di lavoro «…parziale» accanto a
//! quella finale: ogni file verificato vi resta, così un'installazione
//! interrotta **riprende** dal punto in cui si era fermata. Al termine la
//! cartella parziale viene rinominata in quella definitiva.
//!
//! I download sono affidati a `curl` (per i file interi va bene anche `wget`):
//! così valgono proxy e certificati del sistema.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::runner::{Event, ProcessController};
use crate::storage::Storage;
use crate::i18n::tr;
use crate::trf;

// ============================================================ tipo file ====

/// Un file da scaricare.
#[derive(Debug, Clone, Copy)]
pub struct RemoteFile<'a> {
    /// nome del file installato
    pub name: &'a str,
    pub url: &'a str,
    /// `Some(inizio)` = scarica solo i byte `inizio..inizio+download-1` e li
    /// espande (deflate grezzo); `None` = file intero, così com'è.
    pub offset: Option<u64>,
    /// byte da scaricare
    pub download: u64,
    /// byte del file finale
    pub size: u64,
    /// impronta del file FINALE (minuscola)
    pub sha256: &'a str,
}

// ========================================================== componente =====

/// Componenti opzionali di upscaling gestibili.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    ArtCnn,
    NvidiaVsr,
}

impl Component {
    pub const ALL: [Component; 2] = [Component::ArtCnn, Component::NvidiaVsr];

    /// Identificativo breve (usato anche come nome della cartella).
    pub fn id(self) -> &'static str {
        match self {
            Component::ArtCnn => "artcnn",
            Component::NvidiaVsr => "nvidia-vsr",
        }
    }

    /// File da installare; vuoto se la piattaforma non è supportata.
    pub fn files(self) -> &'static [RemoteFile<'static>] {
        match self {
            Component::ArtCnn => ARTCNN_FILES,
            Component::NvidiaVsr => {
                #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
                {
                    NVIDIA_VSR_FILES_LINUX
                }
                #[cfg(all(target_arch = "x86_64", target_os = "windows"))]
                {
                    NVIDIA_VSR_FILES_WINDOWS
                }
                #[cfg(not(all(
                    target_arch = "x86_64",
                    any(target_os = "linux", target_os = "windows")
                )))]
                {
                    &[]
                }
            }
        }
    }

    /// `true` se il componente può essere installato su questa piattaforma.
    pub fn supported(self) -> bool {
        match self {
            Component::ArtCnn => true,
            // Le librerie NVIDIA VSR sono solo per x86_64 Linux/Windows.
            Component::NvidiaVsr => cfg!(all(
                target_arch = "x86_64",
                any(target_os = "linux", target_os = "windows")
            )),
        }
    }

    /// Cartella di installazione: `Storage::data_dir()/upscale/<id>`.
    pub fn dir(self) -> PathBuf {
        Storage::data_dir().join("upscale").join(self.id())
    }

    /// Totale dei byte da scaricare (tratti compressi inclusi).
    pub fn download_bytes(self) -> u64 {
        self.files().iter().map(|f| f.download).sum()
    }

    /// Occupazione su disco una volta installato (file espansi).
    pub fn installed_bytes(self) -> u64 {
        self.files().iter().map(|f| f.size).sum()
    }

    /// `true` se supportato e tutti i file presenti con la dimensione esatta.
    pub fn is_installed(self) -> bool {
        self.supported() && is_complete(&self.dir(), self.files())
    }
}

// ============================================================= tabelle =====

static ARTCNN_FILES: &[RemoteFile<'static>] = &[
    RemoteFile {
        name: "ArtCNN_C4F16.glsl",
        url: concat!(
            "https://raw.githubusercontent.com/Artoriuz/ArtCNN/0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/",
            "ArtCNN_C4F16.glsl"
        ),
        offset: None,
        download: 212905,
        size: 212905,
        sha256: "03d0b3d31cb82c898a94a46663021a3e8f02c5a21d69c5cfdf0208de4bfd453e",
    },
    RemoteFile {
        name: "ArtCNN_C4F16_DN.glsl",
        url: concat!(
            "https://raw.githubusercontent.com/Artoriuz/ArtCNN/0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/",
            "ArtCNN_C4F16_DN.glsl"
        ),
        offset: None,
        download: 213279,
        size: 213279,
        sha256: "047f33cd43ca3751b00c7c81206e076ac921c1fbc06d49f23010a0b428271acf",
    },
    RemoteFile {
        name: "ArtCNN_C4F16_DS.glsl",
        url: concat!(
            "https://raw.githubusercontent.com/Artoriuz/ArtCNN/0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/",
            "ArtCNN_C4F16_DS.glsl"
        ),
        offset: None,
        download: 213065,
        size: 213065,
        sha256: "57df650fddec3969e17799f5522c9b03dd2d33b1aeace237fef216bf3858125a",
    },
    RemoteFile {
        name: "ArtCNN_C4F32.glsl",
        url: concat!(
            "https://raw.githubusercontent.com/Artoriuz/ArtCNN/0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/",
            "ArtCNN_C4F32.glsl"
        ),
        offset: None,
        download: 761029,
        size: 761029,
        sha256: "f773bce6cf5fe7e5e5d599a695edd40df5cd7a20c3d08c4d164d07591d5bead3",
    },
    RemoteFile {
        name: "ArtCNN_C4F32_DN.glsl",
        url: concat!(
            "https://raw.githubusercontent.com/Artoriuz/ArtCNN/0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/",
            "ArtCNN_C4F32_DN.glsl"
        ),
        offset: None,
        download: 763012,
        size: 763012,
        sha256: "6b51a6f7d75826c9492c3f78b5e60acffa24a71928e2d47c4a329423922a143c",
    },
    RemoteFile {
        name: "ArtCNN_C4F32_DS.glsl",
        url: concat!(
            "https://raw.githubusercontent.com/Artoriuz/ArtCNN/0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/",
            "ArtCNN_C4F32_DS.glsl"
        ),
        offset: None,
        download: 761546,
        size: 761546,
        sha256: "a04c9cba6fbb8e6db9239d61848390208aedf8e348ef116e12174c803d22077e",
    },
];

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
static NVIDIA_VSR_FILES_LINUX: &[RemoteFile<'static>] = &[
    RemoteFile {
        name: "libcudart-256e6409.so.12.9.79",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(121),
        download: 222902,
        size: 2115321,
        sha256: "f7d7885be683ed3cccb2571db2a83af2d9cd8e3e0dcf3841b3a37c489e8ee2df",
    },
    RemoteFile {
        name: "libcudnn.so.9",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(1329725),
        download: 40888,
        size: 125136,
        sha256: "947352ab457779068ab09bb36712cbe61329821171bb3a80f6a6abbc6f4382dc",
    },
    RemoteFile {
        name: "libnppc.so.12",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(1370667),
        download: 522481,
        size: 1656080,
        sha256: "69c1468de02b2951a3c9755a76b8246b83fbf4d8f137fd1e843767a76c344ae7",
    },
    RemoteFile {
        name: "libnppial.so.12",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(1893204),
        download: 12442677,
        size: 22046288,
        sha256: "d37c9d285930dca5da32ccce15594bccdadde6da71fd1c297f79d7b435b50ce6",
    },
    RemoteFile {
        name: "libnppicc.so.12",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(14335937),
        download: 5068827,
        size: 9373288,
        sha256: "bc1f7c1797fda52d0b333f91d65af2add1deeaa0e4cf5b5ae8a58e1d54117fe2",
    },
    RemoteFile {
        name: "libnppidei.so.12",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(19404821),
        download: 6354240,
        size: 13633464,
        sha256: "8397ce991612229cf673dce3b594187c61ada782d5cf61f4a7212cdd84e1e552",
    },
    RemoteFile {
        name: "libnppig.so.12",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(118387433),
        download: 39731129,
        size: 55871152,
        sha256: "f24d72d82ceea1b0833a2429cebd6903f0d9ca961841ee413cf6bdea7d0d1129",
    },
    RemoteFile {
        name: "libNVCVImage.so",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(316406),
        download: 962308,
        size: 5554096,
        sha256: "ee8a1f2b2f6bebb4f199397b9a6eaee54662a4c8768bee20243d2039d418d423",
    },
    RemoteFile {
        name: "libnvngxruntime.so",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(443046787),
        download: 30846,
        size: 79776,
        sha256: "4279a4595247e4bbc0b67cc6bc243c66875bf5797741be4e12b0c6f4d844b3fc",
    },
    RemoteFile {
        name: "libVideoFXLocal.so",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(1297145),
        download: 32526,
        size: 4198913,
        sha256: "67d8a5758bb83779f0d32cd7250a28a1f450cfb48a652f788b19b2ef05dfad97",
    },
    RemoteFile {
        name: "libVideoFX.so",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(1278768),
        download: 18318,
        size: 4198073,
        sha256: "7f713fca0ed82cccbd74a027e9cc1dfb13b2e13cb76678173882c0e73170f845",
    },
    RemoteFile {
        name: "libnvVFXVideoSuperRes.so",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(392165690),
        download: 29549,
        size: 4199409,
        sha256: "2c84ad55d4eefc7bc9ea8060c243a6ad8884ca439544767bc55f42fc73022b8a",
    },
    RemoteFile {
        name: "libnvidia-ngx-vsr.so.1.8.3",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        offset: Some(394214119),
        download: 48832609,
        size: 59110232,
        sha256: "508dce1fd5390f1da3311dd428fd963ba3315406d9902000b7e7ff28b9168d11",
    },
];

#[cfg(all(target_arch = "x86_64", target_os = "windows"))]
static NVIDIA_VSR_FILES_WINDOWS: &[RemoteFile<'static>] = &[
    RemoteFile {
        name: "cudart64_12.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(88177),
        download: 182129,
        size: 584304,
        sha256: "3e9946360ba7b0e7bd730d77e4ca95a5977124a9ddc7cbdf1c57b66a871e91ce",
    },
    RemoteFile {
        name: "nppc64_12.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(270360),
        download: 119396,
        size: 305264,
        sha256: "018100075ada396a63525b0b5a0222b1e8a39f67dda013e2bc7f2a37416265a5",
    },
    RemoteFile {
        name: "nppial64_12.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(389812),
        download: 11947710,
        size: 20513904,
        sha256: "58e0d94effc335fe23e69d126a44eab4f02ac6f08ff769d211e14780b22eebb0",
    },
    RemoteFile {
        name: "nppicc64_12.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(12337578),
        download: 4640410,
        size: 7891568,
        sha256: "b6715563f6897cc500b6c4a8ba1164cbea96498d10246bfcfbd4b85d11512a1a",
    },
    RemoteFile {
        name: "nppidei64_12.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(16978045),
        download: 5913274,
        size: 12253296,
        sha256: "4de879b6ee15b4560ef8a1a5b41e8fcf58d5f7ed1e3e5c511d4548a35ecc2691",
    },
    RemoteFile {
        name: "nppig64_12.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(114862626),
        download: 39026620,
        size: 53790320,
        sha256: "cdf9fb9ee7701d70e6959c457cbd7d32e34cd40c63741d4215c4d95fb19b8a23",
    },
    RemoteFile {
        name: "NVCVImage.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(197938289),
        download: 466628,
        size: 3118192,
        sha256: "b3ec1993e8393970ed19f7e34a9851560dea46659376ee9296a57a7e820337d8",
    },
    RemoteFile {
        name: "nvngxruntime.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(249377590),
        download: 44170,
        size: 83568,
        sha256: "9afea42596924cf2a50b30d186e88441299e977b8a8d4929453bd3bdcdd92119",
    },
    RemoteFile {
        name: "NVVideoEffects.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(435699723),
        download: 52546,
        size: 105072,
        sha256: "c0c6df9719de374df252fa43532f08c7e0d5e29bee30672ee552de0566c1331f",
    },
    RemoteFile {
        name: "nvVFXVideoSuperRes.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(435677123),
        download: 22541,
        size: 42096,
        sha256: "9c9ff3f7811d74921d31b78654f5cd285ce4aa9bcb41c8fa23fb7fed446f12f1",
    },
    RemoteFile {
        name: "nvngx_vsr.dll",
        url: "https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-win_amd64.whl",
        offset: Some(200451863),
        download: 48925670,
        size: 59122288,
        sha256: "882a373e6f655f7e4dbcfd38773cf6e1c0f78345ed5bf87e9fd641c8d99433ab",
    },
];

// ==================================================== controllo install ====

/// Cartella di lavoro accanto a `dir`, stesso nome + ".parziale".
fn partial_dir(dir: &Path) -> PathBuf {
    let mut os = dir.as_os_str().to_os_string();
    os.push(".parziale");
    PathBuf::from(os)
}

/// Tutti i file presenti con la dimensione esatta (solo metadata, niente hash:
/// viene chiamata spesso); `false` se `files` è vuoto.
pub fn is_complete(dir: &Path, files: &[RemoteFile<'_>]) -> bool {
    if files.is_empty() {
        return false;
    }
    files.iter().all(|f| {
        validate_name(f.name).is_ok()
            && fs::metadata(dir.join(f.name))
                .map(|m| m.is_file() && m.len() == f.size)
                .unwrap_or(false)
    })
}

/// Rifiuta nomi vuoti o che potrebbero uscire dalla cartella di destinazione.
fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err(trf!("Nome file non valido: '{}'", "Invalid file name: '{}'", name));
    }
    Ok(())
}

/// SHA-256 di un file, letta a blocchi.
fn sha256_of(path: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// `true` se il file esiste con dimensione E impronta giuste (ripresa).
fn is_verified(path: &Path, file: &RemoteFile<'_>) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != file.size {
        return false;
    }
    sha256_of(path).map(|h| h == file.sha256).unwrap_or(false)
}

// ==================================================== installazione ========

/// Avvia l'installazione in un thread. Gli eventi seguono lo stesso
/// protocollo del runner: `Log`, `Progress`, `Finished`, `Failed`.
pub fn install(
    component: Component,
) -> Result<(ProcessController, Receiver<Event>), String> {
    if !component.supported() {
        return Err(trf!(
            "Il componente '{}' non è supportato su questa piattaforma.",
            "The component '{}' is not supported on this platform.",
            component.id()
        ));
    }
    let ctrl = ProcessController::new_empty();
    let (tx, rx) = channel::<Event>();
    let ctrl_thread = ctrl.clone();
    let tx_thread = tx.clone();
    let files = component.files();
    let dir = component.dir();
    thread::spawn(move || {
        match install_files(files, &dir, &ctrl_thread, &tx_thread) {
            Ok(()) => {
                let _ = tx_thread.send(Event::Finished { exit_code: 0 });
            }
            Err(reason) => {
                if ctrl_thread.is_cancelled() {
                    let _ = tx_thread.send(Event::Failed {
                        reason: tr("Installazione annullata", "Installation cancelled").to_string(),
                    });
                } else {
                    let _ = tx_thread.send(Event::Failed { reason });
                }
            }
        }
    });
    Ok((ctrl, rx))
}

/// Rimuove la cartella di installazione e quella parziale; `Ok` se non
/// esistono.
pub fn uninstall(component: Component) -> std::io::Result<()> {
    let dir = component.dir();
    let partial = partial_dir(&dir);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    if partial.exists() {
        fs::remove_dir_all(&partial)?;
    }
    Ok(())
}

/// Installa i file nella cartella `dir`, passando da quella parziale
/// («…parziale») per consentire la ripresa dopo un'interruzione.
fn install_files(
    files: &[RemoteFile<'_>],
    dir: &Path,
    ctrl: &ProcessController,
    tx: &Sender<Event>,
) -> Result<(), String> {
    if ctrl.is_cancelled() {
        return Err(tr("Installazione annullata", "Installation cancelled").to_string());
    }
    let partial = partial_dir(dir);
    fs::create_dir_all(&partial)
        .map_err(|e| trf!("Impossibile creare la cartella di lavoro: {}", "Cannot create the working folder: {}", e))?;

    let total_download: u64 = files.iter().map(|f| f.download).sum();
    let mut done_download: u64 = 0;
    let mut progress = ProgressState::new();

    for file in files {
        if ctrl.is_cancelled() {
            return Err(tr("Installazione annullata", "Installation cancelled").to_string());
        }
        validate_name(file.name)?;
        let final_path = partial.join(file.name);

        // Ripresa: file già verificato non si riscarica.
        if is_verified(&final_path, file) {
            done_download += file.download;
            send_log(tx, &trf!("{} verificato", "{} verified", file.name));
            maybe_send_progress(tx, &mut progress, done_download, 0, total_download);
            continue;
        }

        send_log(
            tx,
            &trf!("Scarico {} ({})…", "Downloading {} ({})…", file.name, human_size(file.download)),
        );
        download_one(file, &partial, ctrl, tx, &mut progress, done_download, total_download)?;
        done_download += file.download;
        send_log(tx, &trf!("{} verificato", "{} verified", file.name));
        maybe_send_progress(tx, &mut progress, done_download, 0, total_download);
    }

    if !is_complete(&partial, files) {
        return Err(tr("Installazione incompleta: alcuni file non sono presenti.", "Installation incomplete: some files are missing.").to_string());
    }
    // Pubblicazione: la cartella parziale diventa quella definitiva.
    if dir.exists() {
        fs::remove_dir_all(dir)
            .map_err(|e| trf!("Impossibile sostituire la cartella di installazione: {}", "Cannot replace the installation folder: {}", e))?;
    }
    fs::rename(&partial, dir)
        .map_err(|e| trf!("Impossibile pubblicare la cartella definitiva: {}", "Cannot publish the final folder: {}", e))?;
    send_log(
        tx,
        &trf!("Installazione completata: {} file installati.", "Installation completed: {} files installed.", files.len()),
    );
    Ok(())
}

/// Scarica un singolo file nella cartella parziale, lo espande/copia in `.tmp`
/// verificandone dimensione e impronta, poi lo installa con il nome definitivo.
fn download_one(
    file: &RemoteFile<'_>,
    partial: &Path,
    ctrl: &ProcessController,
    tx: &Sender<Event>,
    progress: &mut ProgressState,
    done_download: u64,
    total_download: u64,
) -> Result<(), String> {
    let part_path = partial.join(format!("{}.part", file.name));
    let tmp_path = partial.join(format!("{}.tmp", file.name));
    let final_path = partial.join(file.name);
    // Resti di tentativi precedenti non sono riutilizzabili.
    let _ = fs::remove_file(&part_path);
    let _ = fs::remove_file(&tmp_path);

    if let Err(e) = run_downloader(file, &part_path, ctrl, tx, progress, done_download, total_download)
    {
        let _ = fs::remove_file(&part_path);
        return Err(e);
    }

    // Il server potrebbe aver ignorato la richiesta parziale.
    let part_len = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
    if part_len != file.download {
        let _ = fs::remove_file(&part_path);
        return Err(trf!(
            "Download incompleto per {}: attesi {} byte, ne ho ricevuti {}.",
            "Incomplete download for {}: expected {} bytes, received {}.",
            file.name, file.download, part_len
        ));
    }

    expand_and_verify(file, &part_path, &tmp_path)?;

    fs::rename(&tmp_path, &final_path)
        .map_err(|e| trf!("Impossibile installare {}: {}", "Cannot install {}: {}", file.name, e))?;
    let _ = fs::remove_file(&part_path);
    Ok(())
}

// ===================================================== downloader ==========

/// Esito di un tentativo con un programma di download.
enum DownError {
    /// Programma assente dal PATH: prova l'alternativa.
    NotFound,
    Failed(String),
}

/// Scarica il tratto di `file` in `part_path` usando `curl`; se manca e il file
/// è intero prova `wget`.
fn run_downloader(
    file: &RemoteFile<'_>,
    part_path: &Path,
    ctrl: &ProcessController,
    tx: &Sender<Event>,
    progress: &mut ProgressState,
    done_download: u64,
    total_download: u64,
) -> Result<(), String> {
    if ctrl.is_cancelled() {
        return Err(tr("Installazione annullata", "Installation cancelled").to_string());
    }
    // wget rifiuta le risposte parziali: va bene solo per i file interi.
    let programs: &[&str] = if file.offset.is_some() { &["curl"] } else { &["curl", "wget"] };
    for program in programs {
        match spawn_and_wait(
            program,
            file,
            part_path,
            ctrl,
            tx,
            progress,
            done_download,
            total_download,
        ) {
            Ok(()) => return Ok(()),
            Err(DownError::NotFound) => continue,
            Err(DownError::Failed(msg)) => return Err(msg),
        }
    }
    Err(tr("Per scaricare serve curl: installalo e riprova, oppure segui l'installazione manuale", "To download you need curl: install it and retry, or follow the manual installation").to_string())
}

/// Avvia il programma di download in un gruppo proprio e attende la fine,
/// segnalando il progresso e rispettando l'annullamento.
fn spawn_and_wait(
    program: &str,
    file: &RemoteFile<'_>,
    part_path: &Path,
    ctrl: &ProcessController,
    tx: &Sender<Event>,
    progress: &mut ProgressState,
    done_download: u64,
    total_download: u64,
) -> Result<(), DownError> {
    let range = file.offset.map(|o| (o, o + file.download - 1));
    let mut cmd = Command::new(program);
    match program {
        "curl" => {
            cmd.args([
                "-f",
                "-L",
                "--silent",
                "--show-error",
                "--retry",
                "3",
                "--connect-timeout",
                "20",
                // Rete bloccata: sotto 1 KB/s per un minuto è un errore, non un'attesa infinita.
                "--speed-limit",
                "1000",
                "--speed-time",
                "60",
            ]);
            if let Some((a, b)) = range {
                cmd.arg("-r").arg(format!("{}-{}", a, b));
            }
            cmd.arg("-o").arg(part_path).arg(file.url);
        }
        "wget" => {
            cmd.args(["-q", "--tries=3", "--timeout=20"]);
            cmd.arg("-O").arg(part_path).arg(file.url);
        }
        _ => return Err(DownError::Failed(tr("Programma di download sconosciuto", "Unknown download program").to_string())),
    }
    // Process group dedicato: il cancel può portarsi dietro i subprocess.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    crate::hide_console_window(&mut cmd);
    let child = match cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(DownError::NotFound),
        Err(e) => {
            return Err(DownError::Failed(trf!("Avvio di {} fallito: {}", "Failed to start {}: {}", program, e)))
        }
    };

    // Il child è visibile al ProcessController: cancel() può ucciderlo.
    {
        let mut lock = ctrl
            .child
            .lock()
            .map_err(|_| DownError::Failed(tr("Controller non disponibile", "Controller unavailable").to_string()))?;
        *lock = Some(child);
    }

    // Attesa con try_wait ogni 100 ms, SENZA tenere il lock mentre dorme.
    let status = loop {
        if ctrl.is_cancelled() {
            if let Ok(mut lock) = ctrl.child.lock() {
                if let Some(ref mut c) = *lock {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                *lock = None;
            }
            return Err(DownError::Failed(tr("Installazione annullata", "Installation cancelled").to_string()));
        }
        let mut outcome = None;
        {
            let mut lock = ctrl.child.lock().map_err(|_| {
                DownError::Failed(tr("Controller non disponibile", "Controller unavailable").to_string())
            })?;
            if let Some(ref mut c) = *lock {
                match c.try_wait() {
                    Ok(Some(s)) => outcome = Some(Ok(s)),
                    Ok(None) => {}
                    Err(e) => outcome = Some(Err(e)),
                }
            } else {
                outcome = Some(Err(std::io::Error::other(tr("Handle del processo non trovato", "Process handle not found"))));
            }
        }
        match outcome {
            Some(Ok(s)) => break s,
            Some(Err(e)) => {
                if let Ok(mut lock) = ctrl.child.lock() {
                    if let Some(ref mut c) = *lock {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    *lock = None;
                }
                return Err(DownError::Failed(trf!(
                    "Errore durante l'attesa di {}: {}",
                    "Error while waiting for {}: {}",
                    program, e
                )));
            }
            None => {
                let current = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
                maybe_send_progress(tx, progress, done_download, current, total_download);
                thread::sleep(Duration::from_millis(100));
            }
        }
    };

    // Fine: rimetti None in ctrl.child e leggi stderr (poche righe) per
    // l'eventuale messaggio d'errore.
    let child = {
        let mut lock = ctrl
            .child
            .lock()
            .map_err(|_| DownError::Failed(tr("Controller non disponibile", "Controller unavailable").to_string()))?;
        lock.take()
    };
    let mut stderr_text = String::new();
    if let Some(mut c) = child {
        if let Some(mut err) = c.stderr.take() {
            let _ = err.read_to_string(&mut stderr_text);
        }
    }

    if status.success() {
        Ok(())
    } else {
        let detail = stderr_text.trim();
        if detail.is_empty() {
            Err(DownError::Failed(trf!(
                "{} terminato con stato {}",
                "{} exited with status {}",
                program, status
            )))
        } else {
            Err(DownError::Failed(format!("{}: {}", program, detail)))
        }
    }
}

// ==================================================== espansione ===========

/// Espande (deflate grezzo) o copia il download in `tmp_path`, calcolando la
/// SHA-256 e leggendo al massimo `size+1` byte (protezione da dati malevoli);
/// verifica dimensione e impronta del file finale.
fn expand_and_verify(
    file: &RemoteFile<'_>,
    part_path: &Path,
    tmp_path: &Path,
) -> Result<(), String> {
    let part = fs::File::open(part_path)
        .map_err(|e| trf!("Lettura del download di {}: {}", "Cannot read download of {}: {}", file.name, e))?;
    let tmp = fs::File::create(tmp_path)
        .map_err(|e| trf!("Scrittura di {}: {}", "Cannot write {}: {}", file.name, e))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let limit = file.size + 1;

    let result = match file.offset {
        Some(_) => {
            let decoder = flate2::read::DeflateDecoder::new(part);
            copy_hashed(decoder, tmp, &mut hasher, &mut written, limit)
        }
        None => copy_hashed(part, tmp, &mut hasher, &mut written, limit),
    };
    if let Err(e) = result {
        let _ = fs::remove_file(tmp_path);
        let _ = fs::remove_file(part_path);
        return Err(trf!("Elaborazione di {} fallita: {}", "Failed to process {}: {}", file.name, e));
    }

    let hash = format!("{:x}", hasher.finalize());
    if written != file.size || hash != file.sha256 {
        let _ = fs::remove_file(tmp_path);
        let _ = fs::remove_file(part_path);
        return Err(trf!(
            "Verifica fallita per {}: il file scaricato non corrisponde a quello atteso",
            "Verification failed for {}: the downloaded file does not match the expected one",
            file.name
        ));
    }
    Ok(())
}

/// Copia a blocchi calcolando l'impronta, fermandosi a `limit` byte letti.
fn copy_hashed(
    mut reader: impl Read,
    mut writer: impl Write,
    hasher: &mut Sha256,
    written: &mut u64,
    limit: u64,
) -> std::io::Result<()> {
    let mut buf = [0u8; 64 * 1024];
    while *written < limit {
        let want = ((limit - *written) as usize).min(buf.len());
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
        *written += n as u64;
    }
    Ok(())
}

// ===================================================== eventi ==============

/// Stato per la limitazione degli eventi di progresso.
struct ProgressState {
    last_sent: Instant,
    last_percent: f64,
}

impl ProgressState {
    fn new() -> Self {
        Self {
            last_sent: Instant::now()
                .checked_sub(Duration::from_millis(200))
                .unwrap_or_else(Instant::now),
            last_percent: -1.0,
        }
    }
}

fn send_log(tx: &Sender<Event>, line: &str) {
    let _ = tx.send(Event::Log {
        line: line.to_string(),
        is_stderr: false,
    });
}

/// Progresso = (byte dei file completati + dimensione attuale del `.part`) /
/// totale da scaricare; al massimo ~5 eventi al secondo e solo se la
/// percentuale è cambiata di almeno 0.1.
fn maybe_send_progress(
    tx: &Sender<Event>,
    state: &mut ProgressState,
    done: u64,
    current: u64,
    total: u64,
) {
    if total == 0 {
        return;
    }
    let percent = ((done + current) as f64 / total as f64 * 100.0).clamp(0.0, 100.0);
    if state.last_sent.elapsed() >= Duration::from_millis(200)
        && (percent - state.last_percent).abs() >= 0.1
    {
        let _ = tx.send(Event::Progress {
            time_s: 0.0,
            percent: Some(percent),
            speed: None,
            fps: None,
        });
        state.last_sent = Instant::now();
        state.last_percent = percent;
    }
}

/// Dimensione leggibile (unità decimali: 12442677 byte → "12.4 MB").
fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1000.0 && unit < UNITS.len() - 1 {
        size /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.1} {}", size, UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `true` se curl è eseguibile: senza, i test di download vengono saltati.
    fn curl_available() -> bool {
        Command::new("curl")
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn sha256_hex(data: &[u8]) -> String {
        format!("{:x}", Sha256::digest(data))
    }

    /// Deflate grezzo (raw), come i tratti compressi dei wheel NVIDIA.
    fn deflate_raw(data: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).expect("compressione");
        encoder.finish().expect("compressione")
    }

    fn file_url(path: &Path) -> String {
        format!("file://{}", path.display())
    }

    /// Coerenza delle tabelle statiche: impronte a 64 caratteri esadecimali
    /// minuscoli, dimensioni positive, nomi unici e sicuri.
    #[test]
    fn test_table_consistency() {
        for component in Component::ALL {
            let files = component.files();
            if !component.supported() {
                assert!(
                    files.is_empty(),
                    "{} non supportato ma con file",
                    component.id()
                );
                continue;
            }
            assert!(!files.is_empty(), "{} supportato senza file", component.id());
            let mut names = std::collections::HashSet::new();
            let mut total_download = 0u64;
            let mut total_size = 0u64;
            for f in files {
                assert!(!f.name.is_empty());
                assert!(
                    !f.name.contains('/') && !f.name.contains('\\') && !f.name.contains(".."),
                    "nome pericoloso: '{}'",
                    f.name
                );
                assert!(names.insert(f.name), "nome duplicato: '{}'", f.name);
                assert!(f.url.starts_with("https://"), "URL non HTTPS per {}", f.name);
                assert_eq!(
                    f.sha256.len(),
                    64,
                    "sha256 non di 64 caratteri per {}",
                    f.name
                );
                assert!(
                    f.sha256
                        .chars()
                        .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
                    "sha256 non esadecimale minuscolo per {}",
                    f.name
                );
                assert!(f.size > 0 && f.download > 0, "dimensione nulla per {}", f.name);
                if f.offset.is_none() {
                    assert_eq!(
                        f.download, f.size,
                        "file intero con download != size: {}",
                        f.name
                    );
                }
                total_download += f.download;
                total_size += f.size;
            }
            assert_eq!(component.download_bytes(), total_download);
            assert_eq!(component.installed_bytes(), total_size);
        }
        assert_eq!(Component::ArtCnn.id(), "artcnn");
        assert_eq!(Component::NvidiaVsr.id(), "nvidia-vsr");
        assert!(Component::ArtCnn.supported());
    }

    /// `is_complete` guarda solo i metadati (dimensione esatta).
    #[test]
    fn test_is_complete() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("d");
        fs::create_dir_all(&dir).expect("mkdir");
        let zeros = "0".repeat(64);
        let files = [
            RemoteFile {
                name: "a.bin",
                url: "",
                offset: None,
                download: 3,
                size: 3,
                sha256: &zeros,
            },
            RemoteFile {
                name: "b.bin",
                url: "",
                offset: None,
                download: 5,
                size: 5,
                sha256: &zeros,
            },
        ];
        assert!(!is_complete(&dir, &files));
        fs::write(dir.join("a.bin"), [1u8, 2, 3]).expect("write");
        assert!(!is_complete(&dir, &files), "manca b.bin");
        fs::write(dir.join("b.bin"), [1u8, 2, 3, 4, 5]).expect("write");
        assert!(is_complete(&dir, &files));
        fs::write(dir.join("b.bin"), [1u8, 2]).expect("write");
        assert!(!is_complete(&dir, &files), "dimensione errata non rilevata");
        assert!(!is_complete(&dir, &[]), "lista vuota deve essere false");
    }

    /// Installazione riuscita: un file intero e uno estratto da un tratto
    /// deflate in mezzo a byte estranei (come nel wheel NVIDIA).
    #[test]
    fn test_install_files_success() {
        if !curl_available() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let src = temp.path().join("src");
        fs::create_dir_all(&src).expect("mkdir");

        // File intero.
        let content_a = vec![0xABu8; 10_000];
        let path_a = src.join("shader.glsl");
        fs::write(&path_a, &content_a).expect("write");
        let url_a = file_url(&path_a);
        let sha_a = sha256_hex(&content_a);

        // Tratto deflate grezzo avvolto da byte estranei.
        let content_b: Vec<u8> = (0..30_000u32).map(|i| (i % 251) as u8).collect();
        let compressed = deflate_raw(&content_b);
        let mut wheel = vec![0xCDu8; 123];
        wheel.extend_from_slice(&compressed);
        wheel.extend_from_slice(&[0xEFu8; 77]);
        let path_wheel = src.join("wheel.whl");
        fs::write(&path_wheel, &wheel).expect("write");
        let url_wheel = file_url(&path_wheel);
        let sha_b = sha256_hex(&content_b);

        let file_a = RemoteFile {
            name: "shader.glsl",
            url: &url_a,
            offset: None,
            download: content_a.len() as u64,
            size: content_a.len() as u64,
            sha256: &sha_a,
        };
        let file_b = RemoteFile {
            name: "libreria.so",
            url: &url_wheel,
            offset: Some(123),
            download: compressed.len() as u64,
            size: content_b.len() as u64,
            sha256: &sha_b,
        };
        let files = [file_a, file_b];

        let dir = temp.path().join("install");
        let ctrl = ProcessController::new_empty();
        let (tx, rx) = channel::<Event>();
        install_files(&files, &dir, &ctrl, &tx).expect("installazione");

        assert_eq!(fs::read(dir.join("shader.glsl")).expect("read"), content_a);
        assert_eq!(fs::read(dir.join("libreria.so")).expect("read"), content_b);
        assert!(
            !partial_dir(&dir).exists(),
            "la cartella parziale deve essere rinominata"
        );
        assert!(is_complete(&dir, &files));

        let events: Vec<Event> = rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Log { line, .. } if line.contains("Scarico"))),
            "manca il log di download"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Log { line, .. } if line.contains("verificato"))),
            "manca il log di verifica"
        );
    }

    /// Impronta sbagliata: errore chiaro e cartella finale non creata.
    #[test]
    fn test_install_files_wrong_sha256() {
        if !curl_available() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let content = b"contenuto di prova".to_vec();
        let path = temp.path().join("src.bin");
        fs::write(&path, &content).expect("write");
        let url = file_url(&path);
        let wrong_sha = "0".repeat(64);
        let file = RemoteFile {
            name: "file.bin",
            url: &url,
            offset: None,
            download: content.len() as u64,
            size: content.len() as u64,
            sha256: &wrong_sha,
        };
        let dir = temp.path().join("install");
        let ctrl = ProcessController::new_empty();
        let (tx, _rx) = channel::<Event>();
        let err = install_files(&[file], &dir, &ctrl, &tx).expect_err("deve fallire");
        assert!(err.contains("Verifica fallita"), "errore inatteso: {}", err);
        assert!(!dir.exists(), "la cartella finale non deve essere creata");
    }

    /// Dimensione sbagliata: sia il tratto scaricato sia il file finale
    /// vengono controllati.
    #[test]
    fn test_install_files_wrong_size() {
        if !curl_available() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let content = b"contenuto di prova".to_vec();
        let path = temp.path().join("src.bin");
        fs::write(&path, &content).expect("write");
        let url = file_url(&path);
        let sha = sha256_hex(&content);
        let ctrl = ProcessController::new_empty();
        let (tx, _rx) = channel::<Event>();

        // (a) download maggiore del file reale: il controllo sul `.part` scatta.
        let file = RemoteFile {
            name: "file.bin",
            url: &url,
            offset: None,
            download: content.len() as u64 + 10,
            size: content.len() as u64,
            sha256: &sha,
        };
        let dir = temp.path().join("install_a");
        let err = install_files(&[file], &dir, &ctrl, &tx).expect_err("deve fallire");
        assert!(err.contains("Download incompleto"), "errore inatteso: {}", err);

        // (b) size finale errata: la verifica di espansione scatta.
        let file = RemoteFile {
            name: "file.bin",
            url: &url,
            offset: None,
            download: content.len() as u64,
            size: content.len() as u64 + 100,
            sha256: &sha,
        };
        let dir = temp.path().join("install_b");
        let err = install_files(&[file], &dir, &ctrl, &tx).expect_err("deve fallire");
        assert!(err.contains("Verifica fallita"), "errore inatteso: {}", err);
        assert!(!dir.exists());
    }

    /// Ripresa: i file già verificati nella cartella parziale non si
    /// riscaricano (la sorgente viene eliminata tra un giro e l'altro).
    #[test]
    fn test_install_files_resume() {
        if !curl_available() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let src = temp.path().join("src");
        fs::create_dir_all(&src).expect("mkdir");

        let content_a = vec![0x11u8; 5_000];
        let path_a = src.join("a.bin");
        fs::write(&path_a, &content_a).expect("write");
        let url_a = file_url(&path_a);
        let sha_a = sha256_hex(&content_a);

        let content_b = vec![0x22u8; 5_000];
        let path_b = src.join("b.bin");
        fs::write(&path_b, &content_b).expect("write");
        let url_b = file_url(&path_b);
        let sha_b = sha256_hex(&content_b);
        let wrong_sha = "0".repeat(64);

        let ctrl = ProcessController::new_empty();
        let (tx, _rx) = channel::<Event>();
        let dir = temp.path().join("install");
        let partial = partial_dir(&dir);

        let file_a = RemoteFile {
            name: "a.bin",
            url: &url_a,
            offset: None,
            download: content_a.len() as u64,
            size: content_a.len() as u64,
            sha256: &sha_a,
        };
        let file_b_bad = RemoteFile {
            name: "b.bin",
            url: &url_b,
            offset: None,
            download: content_b.len() as u64,
            size: content_b.len() as u64,
            sha256: &wrong_sha,
        };
        let file_b_good = RemoteFile {
            sha256: &sha_b,
            ..file_b_bad
        };

        // Primo giro: A viene verificato e tenuto in parziale, B fallisce.
        let err =
            install_files(&[file_a, file_b_bad], &dir, &ctrl, &tx).expect_err("deve fallire");
        assert!(err.contains("Verifica fallita"), "errore inatteso: {}", err);
        assert!(
            partial.join("a.bin").exists(),
            "A deve essere conservato nella cartella parziale"
        );
        assert!(!dir.exists());

        // La sorgente di A sparisce: un eventuale nuovo download fallirebbe.
        fs::remove_file(&path_a).expect("remove");

        // Secondo giro: A non si riscarica, B ora è corretto.
        install_files(&[file_a, file_b_good], &dir, &ctrl, &tx).expect("ripresa");
        assert_eq!(fs::read(dir.join("a.bin")).expect("read"), content_a);
        assert_eq!(fs::read(dir.join("b.bin")).expect("read"), content_b);
        assert!(is_complete(&dir, &[file_a, file_b_good]));
    }

    /// Annullamento prima di iniziare: errore immediato, niente download.
    #[test]
    fn test_install_files_cancelled_before_start() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("install");
        let ctrl = ProcessController::new_empty();
        ctrl.cancel();
        let (tx, _rx) = channel::<Event>();
        let zeros = "0".repeat(64);
        let file = RemoteFile {
            name: "file.bin",
            url: "file:///percorso/inesistente",
            offset: None,
            download: 1,
            size: 1,
            sha256: &zeros,
        };
        let err = install_files(&[file], &dir, &ctrl, &tx).expect_err("deve fallire");
        assert!(err.contains("annullata"), "errore inatteso: {}", err);
        assert!(!dir.exists());
    }

    /// I nomi dei file non possono uscire dalla cartella di destinazione.
    #[test]
    fn test_install_files_rejects_dangerous_names() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("install");
        let ctrl = ProcessController::new_empty();
        let (tx, _rx) = channel::<Event>();
        let zeros = "0".repeat(64);
        for name in ["", "a/b", "a\\b", "..", "a..b", "/etc/passwd"] {
            let file = RemoteFile {
                name,
                url: "file:///percorso/inesistente",
                offset: None,
                download: 1,
                size: 1,
                sha256: &zeros,
            };
            let err = install_files(&[file], &dir, &ctrl, &tx).expect_err("deve fallire");
            assert!(err.contains("non valido"), "nome '{}' accettato: {}", name, err);
        }
    }
}
