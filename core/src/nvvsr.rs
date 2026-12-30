//! Motore **NVIDIA Video Super Resolution** (opzionale).
//!
//! Le librerie NVIDIA (vedi [`crate::components`]) vengono caricate a richiesta
//! con la loro interfaccia C ufficiale: niente Python né PyTorch. Il lavoro gira
//! in un **processo separato** (lo stesso eseguibile con [`WORKER_ARG`]), così un
//! errore delle librerie o del driver non può chiudere il programma.
//!
//! ```text
//! ffmpeg (decodifica) ─► memoria bloccata ─► GPU: NV12→RGBA → modello → RGBA→NV12 ─► ffmpeg (codifica)
//! ```
//!
//! Lettura, GPU e scrittura lavorano in parallelo su un piccolo numero di
//! fotogrammi riciclati. I colori a 8 bit si convertono sulla GPU; per le
//! sorgenti a 10 bit le librerie non sanno leggere il P010, quindi la
//! conversione da/verso RGB a 10 bit la fa ffmpeg.
//!
//! L'interfaccia (nomi, struttura `NvCVImage`, costanti) è quella degli header
//! pubblicati da NVIDIA con licenza MIT in `NVIDIA-Maxine/Maxine-VFX-SDK`.

use std::ffi::{c_char, c_void, CStr, CString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::trf;

/// Argomento che trasforma l'eseguibile nel processo di elaborazione.
pub const WORKER_ARG: &str = "--nvidia-vsr-worker";

/// Matrice colore dei fotogrammi YUV.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// Un passaggio del modello sulla scheda.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VsrPass {
    /// Modello da usare (valori di `QualityLevel`).
    pub quality: u32,
    /// Forza da 0 a 1 (`Strength`).
    pub strength: f32,
}

/// Tutto quello che serve al processo di elaborazione (passato come JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VsrJob {
    /// Cartella con le librerie NVIDIA.
    pub lib_dir: PathBuf,
    /// Programma e argomenti che scrivono i fotogrammi grezzi su stdout.
    pub decoder: Vec<String>,
    /// Programma e argomenti che leggono i fotogrammi ingranditi da stdin.
    pub encoder: Vec<String>,
    pub in_width: u32,
    pub in_height: u32,
    pub out_width: u32,
    pub out_height: u32,
    /// `false`: fotogrammi NV12. `true`: RGB a 10 bit impacchettato (`x2bgr10le`).
    pub ten_bit: bool,
    pub matrix: Matrix,
    /// Il sorgente usa i livelli pieni 0–255 (l'uscita è sempre limitata).
    pub full_range: bool,
    /// Passaggi in ordine: il primo porta alla misura di uscita, gli altri la mantengono.
    pub passes: Vec<VsrPass>,
    pub fps: f64,
}

impl VsrJob {
    fn frame_bytes(&self, width: u32, height: u32) -> usize {
        let px = width as usize * height as usize;
        if self.ten_bit {
            px * 4
        } else {
            px * 3 / 2
        }
    }
}

/// `true` se il driver NVIDIA è presente (controllo veloce, senza caricarlo).
pub fn driver_present() -> bool {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        Path::new(&root).join("System32").join("nvcuda.dll").is_file()
    }
    #[cfg(not(windows))]
    {
        Path::new("/proc/driver/nvidia/version").exists() || Path::new("/dev/nvidiactl").exists()
    }
}

// ================================================= interfaccia NVIDIA ====

/// Descrittore d'immagine (`NvCVImage` in nvCVImage.h).
#[repr(C)]
struct NvImage {
    width: u32,
    height: u32,
    pitch: i32,
    pixel_format: i32,
    component_type: i32,
    pixel_bytes: u8,
    component_bytes: u8,
    num_components: u8,
    planar: u8,
    gpu_mem: u8,
    colorspace: u8,
    reserved: [u8; 2],
    pixels: *mut c_void,
    delete_ptr: *mut c_void,
    delete_proc: Option<unsafe extern "C" fn(*mut c_void)>,
    buffer_bytes: u64,
}

impl NvImage {
    fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            pitch: 0,
            pixel_format: 0,
            component_type: 0,
            pixel_bytes: 0,
            component_bytes: 0,
            num_components: 0,
            planar: 0,
            gpu_mem: 0,
            colorspace: 0,
            reserved: [0; 2],
            pixels: std::ptr::null_mut(),
            delete_ptr: std::ptr::null_mut(),
            delete_proc: None,
            buffer_bytes: 0,
        }
    }
}

const FORMAT_RGBA: i32 = 6;
const FORMAT_YUV420: i32 = 10;
/// RGB a 10 bit in 4 byte (R nei bit bassi): stesso schema di `x2bgr10le`.
const FORMAT_RGB10A2: i32 = 13;
const TYPE_U8: i32 = 1;
const TYPE_PACKED32: i32 = 11;
const LAYOUT_CHUNKY: u32 = 0;
const LAYOUT_NV12: u32 = 7;
const MEM_GPU: u32 = 1;
const MEM_CPU_PINNED: u32 = 2;
const CS_601: u8 = 0x00;
const CS_709: u8 = 0x01;
const CS_2020: u8 = 0x02;
const CS_FULL_RANGE: u8 = 0x04;

type Handle = *mut c_void;
type Stream = *mut c_void;
type Status = i32;

type FnCreate = unsafe extern "C" fn(*const c_char, *mut Handle) -> Status;
type FnDestroy = unsafe extern "C" fn(Handle);
type FnSetU32 = unsafe extern "C" fn(Handle, *const c_char, u32) -> Status;
type FnSetF32 = unsafe extern "C" fn(Handle, *const c_char, f32) -> Status;
type FnSetImage = unsafe extern "C" fn(Handle, *const c_char, *mut NvImage) -> Status;
type FnSetStream = unsafe extern "C" fn(Handle, *const c_char, Stream) -> Status;
type FnLoad = unsafe extern "C" fn(Handle) -> Status;
type FnRun = unsafe extern "C" fn(Handle, i32) -> Status;
type FnStreamCreate = unsafe extern "C" fn(*mut Stream) -> Status;
type FnStreamSync = unsafe extern "C" fn(Stream) -> Status;
type FnAlloc = unsafe extern "C" fn(*mut NvImage, u32, u32, i32, i32, u32, u32, u32) -> Status;
type FnTransfer =
    unsafe extern "C" fn(*const NvImage, *mut NvImage, f32, Stream, *mut NvImage) -> Status;
type FnErrorString = unsafe extern "C" fn(Status) -> *const c_char;

/// Funzioni usate, risolte dalle librerie caricate.
struct Api {
    create: FnCreate,
    destroy: FnDestroy,
    set_u32: FnSetU32,
    set_f32: FnSetF32,
    set_image: FnSetImage,
    set_stream: FnSetStream,
    load: FnLoad,
    run: FnRun,
    stream_create: FnStreamCreate,
    stream_sync: FnStreamSync,
    alloc: FnAlloc,
    transfer: FnTransfer,
    error_string: FnErrorString,
    /// Le librerie devono restare caricate finché si usano le funzioni.
    _libs: Vec<libloading::Library>,
}

/// Librerie da caricare in ordine di dipendenza. Caricandole tutte prima con il
/// percorso completo, i riferimenti incrociati per nome trovano quelle giuste
/// senza toccare LD_LIBRARY_PATH o PATH (che erediterebbe anche ffmpeg).
#[cfg(not(windows))]
const LOAD_ORDER: &[&str] = &[
    "libcudart-256e6409.so.12.9.79",
    "libnppc.so.12",
    "libnppial.so.12",
    "libnppicc.so.12",
    "libnppidei.so.12",
    "libnppig.so.12",
    "libcudnn.so.9",
    "libNVCVImage.so",
    "libnvngxruntime.so",
    "libVideoFXLocal.so",
    "libVideoFX.so",
    "libnvVFXVideoSuperRes.so",
    "libnvidia-ngx-vsr.so.1.8.3",
];
#[cfg(windows)]
const LOAD_ORDER: &[&str] = &[
    "cudart64_12.dll",
    "nppc64_12.dll",
    "nppial64_12.dll",
    "nppicc64_12.dll",
    "nppidei64_12.dll",
    "nppig64_12.dll",
    "NVCVImage.dll",
    "nvngxruntime.dll",
    "NVVideoEffects.dll",
    "nvVFXVideoSuperRes.dll",
    "nvngx_vsr.dll",
];
#[cfg(not(windows))]
const IMAGE_LIB: &str = "libNVCVImage.so";
#[cfg(windows)]
const IMAGE_LIB: &str = "NVCVImage.dll";
#[cfg(not(windows))]
const EFFECTS_LIB: &str = "libVideoFX.so";
#[cfg(windows)]
const EFFECTS_LIB: &str = "NVVideoEffects.dll";

fn open_library(path: &Path) -> Result<libloading::Library, String> {
    let err = |e: libloading::Error| {
        trf!(
            "impossibile caricare {}: {}",
            "cannot load {}: {}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            e
        )
    };
    #[cfg(unix)]
    // SAFETY: librerie NVIDIA verificate con sha256 all'installazione; i loro
    // inizializzatori non hanno requisiti particolari.
    unsafe {
        use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_NOW};
        Library::open(Some(path), RTLD_NOW | RTLD_GLOBAL).map(Into::into).map_err(err)
    }
    #[cfg(windows)]
    // SAFETY: come sopra; il flag fa cercare le dipendenze nella stessa cartella.
    unsafe {
        use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
        Library::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH).map(Into::into).map_err(err)
    }
}

impl Api {
    fn load(dir: &Path) -> Result<Self, String> {
        let mut libs = Vec::new();
        let (mut image, mut effects) = (None, None);
        for name in LOAD_ORDER {
            let lib = open_library(&dir.join(name))?;
            if *name == IMAGE_LIB {
                image = Some(libs.len());
            } else if *name == EFFECTS_LIB {
                effects = Some(libs.len());
            }
            libs.push(lib);
        }
        let (Some(image), Some(effects)) = (image, effects) else {
            return Err(tr("librerie NVIDIA incomplete", "incomplete NVIDIA libraries").into());
        };
        /// SAFETY: `T` deve essere il tipo della funzione dichiarato negli header.
        unsafe fn sym<T: Copy>(lib: &libloading::Library, name: &str) -> Result<T, String> {
            lib.get::<T>(name.as_bytes())
                .map(|s| *s)
                .map_err(|e| trf!("funzione {} non trovata: {}", "function {} not found: {}", name, e))
        }
        // SAFETY: firme prese dagli header pubblici della stessa versione dell'SDK.
        unsafe {
            Ok(Self {
                create: sym(&libs[effects], "NvVFX_CreateEffect")?,
                destroy: sym(&libs[effects], "NvVFX_DestroyEffect")?,
                set_u32: sym(&libs[effects], "NvVFX_SetU32")?,
                set_f32: sym(&libs[effects], "NvVFX_SetF32")?,
                set_image: sym(&libs[effects], "NvVFX_SetImage")?,
                set_stream: sym(&libs[effects], "NvVFX_SetCudaStream")?,
                load: sym(&libs[effects], "NvVFX_Load")?,
                run: sym(&libs[effects], "NvVFX_Run")?,
                stream_create: sym(&libs[effects], "NvVFX_CudaStreamCreate")?,
                stream_sync: sym(&libs[effects], "NvVFX_CudaStreamSynchronize")?,
                alloc: sym(&libs[image], "NvCVImage_Alloc")?,
                transfer: sym(&libs[image], "NvCVImage_Transfer")?,
                error_string: sym(&libs[image], "NvCV_GetErrorStringFromCode")?,
                _libs: libs,
            })
        }
    }

    /// Esito di una chiamata, con spiegazione comprensibile per i casi comuni.
    fn check(&self, what: &str, status: Status) -> Result<(), String> {
        if status == 0 {
            return Ok(());
        }
        if let Some(text) = explain(status) {
            return Err(text.to_string());
        }
        // SAFETY: restituisce una stringa statica terminata da zero (o NULL).
        let raw = unsafe {
            let p = (self.error_string)(status);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        Err(trf!("{}: {} (codice {})", "{}: {} (code {})", what, raw, status))
    }
}

/// Spiegazione degli errori che dipendono dal computer dell'utente.
fn explain(status: Status) -> Option<&'static str> {
    Some(match status {
        -16 => tr("risoluzione non ammessa dal modello NVIDIA: prova un ingrandimento diverso", "resolution not allowed by the NVIDIA model: try a different upscale"),
        -17 | -309 => tr("scheda video non supportata: serve una NVIDIA RTX (serie 20 o successiva)", "unsupported GPU: an NVIDIA RTX (20 series or newer) is required"),
        -19 | -135 => tr("driver NVIDIA troppo vecchio: aggiornalo (Linux 570.190 o successivo, Windows 570.65 o successivo)", "NVIDIA driver too old: update it (Linux 570.190 or newer, Windows 570.65 or newer)"),
        -3 | -102 => tr("memoria video insufficiente: chiudi altri programmi o scegli un ingrandimento minore", "not enough video memory: close other programs or choose a smaller upscale"),
        -127 => tr("CUDA non disponibile: controlla che il driver NVIDIA sia installato e funzionante", "CUDA not available: check that the NVIDIA driver is installed and working"),
        _ => return None,
    })
}

// ======================================================== modello ====

/// Fotogramma in memoria di sistema bloccata (trasferimenti veloci con la GPU).
struct HostFrame {
    image: NvImage,
    len: usize,
}

// SAFETY: il fotogramma è posseduto da un solo thread per volta (passa tra i
// thread per spostamento, attraverso i canali) e la memoria resta allocata fino
// alla fine del processo.
unsafe impl Send for HostFrame {}

/// Effetto NVIDIA pronto all'uso con i suoi fotogrammi sulla GPU.
struct Model {
    api: Api,
    /// Un effetto per passaggio, già collegati uno all'altro.
    effects: Vec<Handle>,
    stream: Stream,
    ten_bit: bool,
    /// Copia sulla GPU del fotogramma NV12 in ingresso/uscita (solo 8 bit).
    yuv_in: Box<NvImage>,
    yuv_out: Box<NvImage>,
    /// Ingresso, eventuali risultati intermedi e uscita: uno in più degli effetti.
    #[allow(clippy::vec_box)] // la libreria tiene i puntatori: indirizzi fissi
    rgb: Vec<Box<NvImage>>,
    /// Memoria d'appoggio che la libreria ridimensiona da sola.
    scratch: Box<NvImage>,
}

impl Model {
    fn new(job: &VsrJob) -> Result<Self, String> {
        let api = Api::load(&job.lib_dir)?;
        if job.passes.is_empty() {
            return Err(tr("nessun passaggio da eseguire", "no pass to run").into());
        }
        let mut stream: Stream = std::ptr::null_mut();
        let name = |s: &str| CString::new(s).map_err(|e| e.to_string());
        // SAFETY: puntatori validi per tutta la chiamata, come da header.
        unsafe {
            api.check(tr("apertura della scheda video", "opening the GPU"), (api.stream_create)(&mut stream))?;
        }
        let matrix = match job.matrix {
            Matrix::Bt601 => CS_601,
            Matrix::Bt709 => CS_709,
            Matrix::Bt2020 => CS_2020,
        };
        let gpu_image = |w: u32, h: u32, yuv: bool, colorspace: u8| -> Result<Box<NvImage>, String> {
            let mut im = Box::new(NvImage::empty());
            let (format, kind, layout) = if yuv {
                (FORMAT_YUV420, TYPE_U8, LAYOUT_NV12)
            } else if job.ten_bit {
                (FORMAT_RGB10A2, TYPE_PACKED32, LAYOUT_CHUNKY)
            } else {
                (FORMAT_RGBA, TYPE_U8, LAYOUT_CHUNKY)
            };
            // SAFETY: `im` è vuota, come richiede NvCVImage_Alloc.
            let st = unsafe { (api.alloc)(&mut *im, w, h, format, kind, layout, MEM_GPU, 0) };
            api.check(tr("memoria sulla scheda video", "GPU memory"), st)?;
            im.colorspace = colorspace;
            Ok(im)
        };
        let (iw, ih, ow, oh) = (job.in_width, job.in_height, job.out_width, job.out_height);
        let (yuv_in, yuv_out) = if job.ten_bit {
            (Box::new(NvImage::empty()), Box::new(NvImage::empty()))
        } else {
            let range = if job.full_range { CS_FULL_RANGE } else { 0 };
            (gpu_image(iw, ih, true, matrix | range)?, gpu_image(ow, oh, true, matrix)?)
        };
        let mut rgb = vec![gpu_image(iw, ih, false, 0)?];
        for _ in &job.passes {
            rgb.push(gpu_image(ow, oh, false, 0)?);
        }
        let mut model = Self {
            yuv_in,
            yuv_out,
            rgb,
            scratch: Box::new(NvImage::empty()),
            api,
            effects: Vec::new(),
            stream,
            ten_bit: job.ten_bit,
        };
        for (i, pass) in job.passes.iter().enumerate() {
            let api = &model.api;
            // SAFETY: le immagini sono in Box, quindi il loro indirizzo resta valido
            // finché vive il modello.
            unsafe {
                let mut e: Handle = std::ptr::null_mut();
                api.check(tr("creazione del modello", "creating the model"), (api.create)(name("VideoSuperRes")?.as_ptr(), &mut e))?;
                model.effects.push(e);
                api.check(tr("formato dei colori", "color format"), (api.set_u32)(e, name("ImageEncodingMode")?.as_ptr(), job.ten_bit as u32))?;
                api.check(tr("immagine in ingresso", "input image"), (api.set_image)(e, name("SrcImage0")?.as_ptr(), &mut *model.rgb[i]))?;
                api.check(tr("immagine in uscita", "output image"), (api.set_image)(e, name("DstImage0")?.as_ptr(), &mut *model.rgb[i + 1]))?;
                api.check(tr("flusso CUDA", "CUDA stream"), (api.set_stream)(e, name("CudaStream")?.as_ptr(), model.stream))?;
                api.check(tr("livello di qualità", "quality level"), (api.set_u32)(e, name("QualityLevel")?.as_ptr(), pass.quality))?;
                api.check(tr("intensità", "strength"), (api.set_f32)(e, name("Strength")?.as_ptr(), pass.strength.clamp(0.0, 1.0)))?;
                api.check(tr("caricamento del modello", "loading the model"), (api.load)(e))?;
            }
        }
        Ok(model)
    }

    /// Fotogramma in memoria bloccata, righe senza spazi (pronto per la pipe).
    fn host_frame(&self, width: u32, height: u32, len: usize) -> Result<HostFrame, String> {
        let mut image = NvImage::empty();
        let (format, kind, layout) = if self.ten_bit {
            (FORMAT_RGB10A2, TYPE_PACKED32, LAYOUT_CHUNKY)
        } else {
            (FORMAT_YUV420, TYPE_U8, LAYOUT_NV12)
        };
        // SAFETY: `image` è vuota; allineamento 1 = nessuno spazio tra le righe.
        let st = unsafe { (self.api.alloc)(&mut image, width, height, format, kind, layout, MEM_CPU_PINNED, 1) };
        self.api.check(tr("memoria di sistema", "system memory"), st)?;
        if image.pixels.is_null() || (image.buffer_bytes as usize) < len {
            return Err(tr("la libreria NVIDIA ha allocato un fotogramma di dimensione inattesa", "the NVIDIA library allocated a frame of unexpected size").into());
        }
        Ok(HostFrame { image, len })
    }

    /// Ingrandisce un fotogramma (bloccante).
    fn process(&mut self, input: &mut HostFrame, output: &mut HostFrame) -> Result<(), String> {
        let api = &self.api;
        let st = self.stream;
        let last = self.rgb.len() - 1;
        // Lo spazio colore dei fotogrammi in memoria deve coincidere con quello
        // della copia sulla GPU, altrimenti la libreria rifiuta la copia.
        input.image.colorspace = self.yuv_in.colorspace;
        output.image.colorspace = self.yuv_out.colorspace;
        // SAFETY: tutte le immagini sono allocate con dimensioni coerenti e i
        // fotogrammi restano in nostro possesso fino alla sincronizzazione.
        unsafe {
            if self.ten_bit {
                api.check(tr("invio alla scheda", "sending to the GPU"), (api.transfer)(&input.image, &mut *self.rgb[0], 1.0, st, &mut *self.scratch))?;
                for e in &self.effects {
                    api.check(tr("elaborazione", "processing"), (api.run)(*e, 0))?;
                }
                api.check(tr("lettura dalla scheda", "reading from the GPU"), (api.transfer)(&*self.rgb[last], &mut output.image, 1.0, st, &mut *self.scratch))?;
            } else {
                api.check(tr("invio alla scheda", "sending to the GPU"), (api.transfer)(&input.image, &mut *self.yuv_in, 1.0, st, std::ptr::null_mut()))?;
                api.check(tr("conversione colori", "color conversion"), (api.transfer)(&*self.yuv_in, &mut *self.rgb[0], 1.0, st, &mut *self.scratch))?;
                for e in &self.effects {
                    api.check(tr("elaborazione", "processing"), (api.run)(*e, 0))?;
                }
                api.check(tr("conversione colori", "color conversion"), (api.transfer)(&*self.rgb[last], &mut *self.yuv_out, 1.0, st, &mut *self.scratch))?;
                api.check(tr("lettura dalla scheda", "reading from the GPU"), (api.transfer)(&*self.yuv_out, &mut output.image, 1.0, st, std::ptr::null_mut()))?;
            }
            api.check(tr("sincronizzazione", "synchronization"), (api.stream_sync)(st))
        }
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        // SAFETY: handle creati da NvVFX_CreateEffect e non ancora distrutti.
        // La memoria dei fotogrammi la libera la fine del processo.
        // Dopo un errore possono esserci operazioni ancora in corso: prima si aspettano.
        unsafe { (self.api.stream_sync)(self.stream) };
        for e in &self.effects {
            unsafe { (self.api.destroy)(*e) };
        }
    }
}

// =============================================== processo di lavoro ====

/// Riempie `buf` leggendo un fotogramma. `Ok(false)` = fine del video.
fn read_frame(src: &mut impl Read, buf: &mut [u8]) -> std::io::Result<bool> {
    let mut done = 0;
    while done < buf.len() {
        match src.read(&mut buf[done..]) {
            Ok(0) => return Ok(false), // un eventuale fotogramma a metà si scarta
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// Pipe più grande (1 MiB invece di 64 KiB): meno cambi di contesto con i
/// fotogrammi 4K. Se il sistema rifiuta si resta con quella normale.
#[cfg(target_os = "linux")]
fn enlarge_pipe(fd: &impl std::os::fd::AsRawFd) {
    // SAFETY: fcntl su un descrittore valido; l'errore è innocuo.
    unsafe {
        libc::fcntl(fd.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20);
    }
}

fn spawn(cmdline: &[String], stdin: Stdio, stdout: Stdio) -> Result<Child, String> {
    let (program, args) = cmdline.split_first().ok_or(tr("comando vuoto", "empty command"))?;
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(stdin).stdout(stdout).stderr(Stdio::inherit());
    crate::hide_console_window(&mut cmd);
    cmd.spawn().map_err(|e| trf!("avvio di {}: {}", "failed to start {}: {}", program, e))
}

/// Punto d'ingresso del processo di elaborazione: se gli argomenti lo chiedono
/// esegue il lavoro e restituisce il codice d'uscita, altrimenti `None`.
pub fn run_worker_if_requested() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.to_str() != Some(WORKER_ARG) {
        return None;
    }
    let result = args
        .next()
        .and_then(|a| a.into_string().ok())
        .ok_or_else(|| tr("manca la descrizione del lavoro", "missing job description").to_string())
        .and_then(|j| serde_json::from_str::<VsrJob>(&j).map_err(|e| trf!("lavoro non valido: {}", "invalid job: {}", e)))
        .and_then(|job| run_job(&job));
    Some(match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ERRORE: {}", e);
            1
        }
    })
}

/// Fotogrammi in circolo per lato: uno in lettura/scrittura, uno sulla GPU, due pronti.
const POOL: usize = 4;

/// Buffer di un fotogramma che passa da un thread all'altro.
trait Frame: Send + 'static {
    fn bytes(&self) -> &[u8];
    fn bytes_mut(&mut self) -> &mut [u8];
}

impl Frame for HostFrame {
    fn bytes(&self) -> &[u8] {
        // SAFETY: `len` è stato confrontato con `buffer_bytes` all'allocazione.
        unsafe { std::slice::from_raw_parts(self.image.pixels as *const u8, self.len) }
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: come sopra; `&mut self` garantisce l'accesso esclusivo.
        unsafe { std::slice::from_raw_parts_mut(self.image.pixels as *mut u8, self.len) }
    }
}

fn run_job(job: &VsrJob) -> Result<(), String> {
    let mut model = Model::new(job)?;
    let in_len = job.frame_bytes(job.in_width, job.in_height);
    let out_len = job.frame_bytes(job.out_width, job.out_height);
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for _ in 0..POOL {
        inputs.push(model.host_frame(job.in_width, job.in_height, in_len)?);
        outputs.push(model.host_frame(job.out_width, job.out_height, out_len)?);
    }

    // Annullamento: il programma scrive "q" (o chiude la pipe se termina).
    let cancelled = Arc::new(AtomicBool::new(false));
    let decoder = Arc::new(Mutex::new(None::<Child>));
    {
        let (cancelled, decoder) = (Arc::clone(&cancelled), Arc::clone(&decoder));
        std::thread::spawn(move || {
            let mut buf = [0u8; 16];
            loop {
                match std::io::stdin().read(&mut buf) {
                    Ok(n) if n > 0 && !buf[..n].contains(&b'q') => continue,
                    _ => break,
                }
            }
            cancelled.store(true, Ordering::SeqCst);
            // Basta fermare la decodifica: la catena si svuota e il file
            // parziale si chiude bene.
            kill(&decoder);
        });
    }

    let start = Instant::now();
    let mut last_report = Instant::now();
    let done = pump(job, inputs, outputs, &decoder, &cancelled, |input, output, done| {
        model.process(input, output)?;
        if last_report.elapsed() >= Duration::from_millis(250) {
            last_report = Instant::now();
            report(done, job.fps, start.elapsed().as_secs_f64(), false);
        }
        Ok(())
    })?;
    let secs = start.elapsed().as_secs_f64();
    report(done, job.fps, secs, true);
    eprintln!(
        "{}",
        trf!("{} fotogrammi in {:.1} s ({:.0} al secondo)", "{} frames in {:.1} s ({:.0} per second)", done, secs, done as f64 / secs.max(0.001))
    );
    Ok(())
}

fn kill(child: &Mutex<Option<Child>>) {
    if let Ok(mut lock) = child.lock() {
        if let Some(c) = lock.as_mut() {
            let _ = c.kill();
        }
    }
}

/// Fa scorrere i fotogrammi dal decodificatore al codificatore passando per
/// `process(ingresso, uscita, numero)`. Lettura, elaborazione e scrittura
/// lavorano in parallelo e si scambiano sempre gli stessi buffer.
/// Restituisce quanti fotogrammi sono stati consegnati al codificatore.
fn pump<F: Frame>(
    job: &VsrJob,
    inputs: Vec<F>,
    outputs: Vec<F>,
    decoder: &Mutex<Option<Child>>,
    cancelled: &AtomicBool,
    mut process: impl FnMut(&mut F, &mut F, u64) -> Result<(), String>,
) -> Result<u64, String> {
    let mut dec = spawn(&job.decoder, Stdio::null(), Stdio::piped())?;
    let mut encoder = match spawn(&job.encoder, Stdio::piped(), Stdio::null()) {
        Ok(c) => c,
        Err(e) => {
            let _ = dec.kill();
            let _ = dec.wait();
            return Err(e);
        }
    };
    let mut frames_in = dec.stdout.take().ok_or(tr("uscita del decodificatore non disponibile", "decoder output unavailable"))?;
    let mut frames_out = encoder.stdin.take().ok_or(tr("ingresso del codificatore non disponibile", "encoder input unavailable"))?;
    if let Ok(mut lock) = decoder.lock() {
        *lock = Some(dec);
    }
    #[cfg(target_os = "linux")]
    {
        enlarge_pipe(&frames_in);
        enlarge_pipe(&frames_out);
    }

    let (ready_in_tx, ready_in_rx) = sync_channel::<F>(inputs.len());
    let (ready_out_tx, ready_out_rx) = sync_channel::<F>(outputs.len());
    let (free_in_tx, free_in_rx) = channel::<F>();
    let (free_out_tx, free_out_rx) = channel::<F>();
    for f in inputs {
        let _ = free_in_tx.send(f);
    }
    for f in outputs {
        let _ = free_out_tx.send(f);
    }
    let reader = std::thread::spawn(move || -> std::io::Result<()> {
        while let Ok(mut frame) = free_in_rx.recv() {
            if !read_frame(&mut frames_in, frame.bytes_mut())? || ready_in_tx.send(frame).is_err() {
                break;
            }
        }
        Ok(())
    });
    let writer = std::thread::spawn(move || -> std::io::Result<u64> {
        let mut written = 0;
        while let Ok(frame) = ready_out_rx.recv() {
            frames_out.write_all(frame.bytes())?;
            written += 1;
            // A fine video nessuno aspetta più i buffer liberi, ma in coda ci
            // sono ancora fotogrammi da scrivere: l'errore qui si ignora.
            let _ = free_out_tx.send(frame);
        }
        Ok(written)
    });

    let mut done: u64 = 0;
    let mut failure = None;
    while let Ok(mut input) = ready_in_rx.recv() {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        // Se il codificatore è morto la scrittura è finita: esci dal ciclo.
        let Ok(mut output) = free_out_rx.recv() else { break };
        if let Err(e) = process(&mut input, &mut output, done + 1) {
            failure = Some(e);
            break;
        }
        let _ = free_in_tx.send(input);
        if ready_out_tx.send(output).is_err() {
            break;
        }
        done += 1;
    }

    // Chiusura ordinata: la scrittura svuota la coda, poi si aspettano i processi.
    drop(ready_out_tx);
    drop(ready_in_rx);
    drop(free_in_tx);
    if failure.is_some() || cancelled.load(Ordering::SeqCst) {
        kill(decoder);
    }
    let write_result = writer.join().unwrap_or(Ok(0));
    let encoder_status = encoder.wait().map_err(|e| e.to_string())?;
    if !encoder_status.success() {
        kill(decoder);
    }
    let read_result = reader.join().unwrap_or(Ok(()));
    let decoder_status = decoder
        .lock()
        .map_err(|_| tr("stato del decodificatore non disponibile", "decoder state unavailable").to_string())?
        .take()
        .ok_or(tr("stato del decodificatore non disponibile", "decoder state unavailable"))?
        .wait()
        .map_err(|e| e.to_string())?;

    if let Some(e) = failure {
        return Err(e);
    }
    if cancelled.load(Ordering::SeqCst) {
        return Err(tr("elaborazione annullata", "processing cancelled").into());
    }
    if !encoder_status.success() {
        return Err(tr("la codifica del video non è riuscita: controlla i messaggi di ffmpeg qui sopra", "video encoding failed: check the ffmpeg messages above").into());
    }
    let written = write_result.map_err(|e| trf!("scrittura verso ffmpeg: {}", "write to ffmpeg: {}", e))?;
    read_result.map_err(|e| trf!("lettura da ffmpeg: {}", "read from ffmpeg: {}", e))?;
    if done == 0 {
        return Err(tr("ffmpeg non ha prodotto nessun fotogramma dal video sorgente", "ffmpeg produced no frames from the source video").into());
    }
    if written != done {
        return Err(trf!("scritti solo {} fotogrammi su {}: il risultato è incompleto", "only {} frames written out of {}: the result is incomplete", written, done));
    }
    if !decoder_status.success() {
        return Err(tr("la lettura del video sorgente si è interrotta prima della fine: il risultato è incompleto", "reading the source video stopped before the end: the result is incomplete").into());
    }
    Ok(written)
}

/// Progresso nel formato di `ffmpeg -progress`, già capito dal runner.
fn report(frames: u64, fps: f64, elapsed: f64, end: bool) {
    let time = frames as f64 / fps.max(0.001);
    let elapsed = elapsed.max(0.001);
    let mut out = std::io::stdout().lock();
    let _ = write!(
        out,
        "frame={}\nfps={:.1}\nout_time_us={:.0}\nspeed={:.2}x\nprogress={}\n",
        frames,
        frames as f64 / elapsed,
        time * 1e6,
        time / elapsed,
        if end { "end" } else { "continue" }
    );
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La struttura deve avere la stessa forma di quella C (nvCVImage.h).
    #[test]
    fn test_image_layout_matches_header() {
        assert_eq!(std::mem::size_of::<NvImage>(), 64);
        assert_eq!(std::mem::offset_of!(NvImage, pixel_bytes), 20);
        assert_eq!(std::mem::offset_of!(NvImage, colorspace), 25);
        assert_eq!(std::mem::offset_of!(NvImage, pixels), 32);
        assert_eq!(std::mem::offset_of!(NvImage, buffer_bytes), 56);
    }

    #[test]
    fn test_read_frame_discards_partial_tail() {
        let data = [1u8, 2, 3, 4, 5];
        let mut src = &data[..];
        let mut buf = [0u8; 2];
        assert!(read_frame(&mut src, &mut buf).unwrap());
        assert!(read_frame(&mut src, &mut buf).unwrap());
        assert_eq!(buf, [3, 4]);
        assert!(!read_frame(&mut src, &mut buf).unwrap());
    }

    #[test]
    fn test_job_roundtrip_and_frame_size() {
        let job = VsrJob {
            lib_dir: "/tmp/libs".into(),
            decoder: vec!["ffmpeg".into(), "-i".into(), "un \"nome\" strano.mkv".into()],
            encoder: vec!["ffmpeg".into()],
            in_width: 1920,
            in_height: 1080,
            out_width: 3840,
            out_height: 2160,
            ten_bit: false,
            matrix: Matrix::Bt709,
            full_range: false,
            passes: vec![VsrPass { quality: 3, strength: 1.0 }],
            fps: 23.976,
        };
        let json = serde_json::to_string(&job).unwrap();
        assert_eq!(serde_json::from_str::<VsrJob>(&json).unwrap(), job);
        assert_eq!(job.frame_bytes(1920, 1080), 3_110_400);
        assert_eq!(VsrJob { ten_bit: true, ..job }.frame_bytes(1920, 1080), 8_294_400);
    }

    impl Frame for Vec<u8> {
        fn bytes(&self) -> &[u8] {
            self
        }
        fn bytes_mut(&mut self) -> &mut [u8] {
            self
        }
    }

    #[cfg(unix)]
    const IN: usize = 1_000;
    /// Più fotogrammi in uscita non devono stare tutti nel buffer della pipe
    /// (1 MiB), altrimenti il codificatore lento non farebbe mai da freno.
    #[cfg(unix)]
    const OUT: usize = 400_000;

    /// Esegue la catena con comandi di shell al posto di ffmpeg.
    #[cfg(unix)]
    fn pump_with(decoder: &str, encoder: &str, cancelled: bool) -> Result<u64, String> {
        let sh = |c: &str| vec!["sh".to_string(), "-c".into(), c.into()];
        let job = VsrJob {
            lib_dir: PathBuf::new(),
            decoder: sh(decoder),
            encoder: sh(encoder),
            in_width: 0,
            in_height: 0,
            out_width: 0,
            out_height: 0,
            ten_bit: false,
            matrix: Matrix::Bt709,
            full_range: false,
            passes: Vec::new(),
            fps: 25.0,
        };
        let child = Mutex::new(None);
        let flag = AtomicBool::new(cancelled);
        pump(&job, vec![vec![0u8; IN]; POOL], vec![vec![0u8; OUT]; POOL], &child, &flag, |i, o, n| {
            o[..IN].copy_from_slice(i);
            o[IN..].fill(n as u8);
            Ok(())
        })
    }

    /// Con un codificatore lento gli ultimi fotogrammi in coda devono arrivare
    /// comunque (una versione precedente ne perdeva fino a tre).
    #[test]
    #[cfg(unix)]
    fn test_pump_delivers_every_frame_to_a_slow_encoder() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("uscita.raw");
        let slow = format!(
            "exec > '{}'; i=0; while [ $i -lt 40 ]; do dd bs={} count=1 iflag=fullblock 2>/dev/null; sleep 0.01; i=$((i+1)); done",
            out.display(),
            OUT
        );
        assert_eq!(pump_with(&format!("head -c {} /dev/zero", 40 * IN), &slow, false).unwrap(), 40);
        let data = std::fs::read(&out).unwrap();
        assert_eq!(data.len(), 40 * OUT);
        // ordine conservato dal primo all'ultimo
        assert!((0..40).all(|n| data[n * OUT + IN] == n as u8 + 1 && data[(n + 1) * OUT - 1] == n as u8 + 1));
    }

    #[test]
    #[cfg(unix)]
    fn test_pump_reports_failures() {
        assert!(pump_with("head -c 50000 /dev/zero", "exit 3", false).unwrap_err().contains("codifica"));
        assert!(pump_with("true", "cat > /dev/null", false).unwrap_err().contains("nessun fotogramma"));
        assert!(pump_with("head -c 50000 /dev/zero; exit 1", "cat > /dev/null", false).unwrap_err().contains("incompleto"));
        assert!(pump_with("head -c 50000 /dev/zero", "cat > /dev/null", true).unwrap_err().contains("annullata"));
    }

    /// I nomi caricati devono essere quelli che l'installazione mette sul disco.
    #[test]
    fn test_load_order_covers_main_libraries() {
        assert!(LOAD_ORDER.contains(&IMAGE_LIB));
        assert!(LOAD_ORDER.contains(&EFFECTS_LIB));
    }
}
