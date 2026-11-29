//! Lettore dell'anello di shared memory prodotto dal layer Vulkan VBridge
//! e conversione dei frame (scRGB fp16 → P010 per l'HDR).
//!
//! Layout condiviso con `veyra-bridge/layer/vbridge_layer.c` (non modificarne
//! uno senza l'altro): header di 4096 byte, poi `slots` metadati da 64 byte
//! (u64 `seq` all'offset 0), poi le aree dati.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub const VB_MAGIC: u32 = 0x4752_4256; // 'VBRG' little endian
const VB_HEADER_SIZE: usize = 4096;
const VB_SLOT_META: usize = 64;

/// Errore distintivo: il layer ha ricreato la shm (resize) e va riaperta.
pub const SHM_RECREATED: &str = "shm ricreata (geometria cambiata)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeFormat {
    Bgra8,
    Rgba8,
    Rgba16f,
    A2R10G10B10,
}

impl BridgeFormat {
    /// Formato pixel per ffmpeg (rawvideo), dopo la conversione.
    pub fn pix_fmt(self) -> &'static str {
        match self {
            BridgeFormat::Bgra8 => "bgra",
            BridgeFormat::Rgba8 => "rgba",
            BridgeFormat::Rgba16f => "p010le",
            BridgeFormat::A2R10G10B10 => "x2rgb10le",
        }
    }

    /// true se il formato è 10-bit HDR (servono i tag colore PQ/BT.2020).
    pub fn is_hdr(self) -> bool {
        matches!(self, BridgeFormat::Rgba16f | BridgeFormat::A2R10G10B10)
    }

    fn from_fourcc(v: u32) -> Option<Self> {
        match v {
            1 => Some(BridgeFormat::Bgra8),
            2 => Some(BridgeFormat::Rgba8),
            3 => Some(BridgeFormat::Rgba16f),
            4 => Some(BridgeFormat::A2R10G10B10),
            _ => None,
        }
    }

    pub fn bytes_pp(self) -> usize {
        match self {
            BridgeFormat::Bgra8 | BridgeFormat::Rgba8 | BridgeFormat::A2R10G10B10 => 4,
            BridgeFormat::Rgba16f => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeInfo {
    pub width: u32,
    pub height: u32,
    pub format: BridgeFormat,
    pub slots: u32,
}

#[repr(C)]
struct VbHeader {
    magic: u32,
    version: u32,
    width: u32,
    height: u32,
    fourcc: u32,
    stride: u32,
    frame_size: u64,
    slots: u32,
    reserved: u32,
    write_seq: AtomicU64,
    dropped: AtomicU64,
}

// Contratto layout con il layer C (struct VbHeader, layout naturale):
// verificato a compile-time contro gli offset letti manualmente dal parser.
const _: () = {
    assert!(std::mem::size_of::<VbHeader>() == 56);
    assert!(std::mem::offset_of!(VbHeader, frame_size) == 24);
    assert!(std::mem::offset_of!(VbHeader, slots) == 32);
    assert!(std::mem::offset_of!(VbHeader, write_seq) == 40);
    assert!(std::mem::offset_of!(VbHeader, dropped) == 48);
};

pub struct BridgeReader {
    mmap: ShmMmap,
    shm_path: String,
    info: BridgeInfo,
    frame_size: usize,
    data_base: usize,
    next_seq: u64,
    /// Ultimo controllo del path shm: campo persistente (a differenza di una
    /// variabile locale alla chiamata) così il rilevamento del resize funziona
    /// anche quando il pacing chiama `next_frame_timeout` con attese brevi,
    /// che non restano mai vive per i 500 ms del check.
    last_shm_check: std::time::Instant,
}

/// mmap di sola lettura via libc (evita dipendenze extra).
struct ShmMmap {
    ptr: *mut u8,
    len: usize,
    dev: u64,
    ino: u64,
}

unsafe impl Send for ShmMmap {}
unsafe impl Sync for ShmMmap {}

impl ShmMmap {
    fn from_file(file: &std::fs::File) -> Result<Self, String> {
        use std::os::unix::io::AsRawFd;
        let len = file.metadata().map_err(|e| e.to_string())?.len() as usize;
        if len < VB_HEADER_SIZE + 2 * VB_SLOT_META {
            return Err("shm troppo piccola".into());
        }
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt;
            let m = file.metadata().map_err(|e| e.to_string())?;
            (m.dev(), m.ino())
        };
        let ptr = unsafe {
            libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, file.as_raw_fd(), 0)
        };
        if ptr == libc::MAP_FAILED {
            return Err("mmap fallita".into());
        }
        Ok(Self { ptr: ptr as *mut u8, len, dev, ino })
    }

    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn read_u64(&self, offset: usize) -> u64 {
        let p = unsafe { self.ptr.add(offset) as *const AtomicU64 };
        unsafe { (*p).load(Ordering::Acquire) }
    }
}

impl Drop for ShmMmap {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}

impl BridgeReader {
    /// Apre (e attende) la shared memory del layer. `shm_name` con lo slash
    /// iniziale, senza il prefisso `/dev/shm/` (es. `/veyra-bridge-123`).
    pub fn open(shm_name: &str, timeout: Duration, cancel: &std::sync::atomic::AtomicBool) -> Result<Self, String> {
        let path = format!("/dev/shm{}", shm_name);
        let deadline = std::time::Instant::now() + timeout;
        let file = loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("annullato".into());
            }
            match std::fs::File::open(&path) {
                Ok(f) => break f,
                Err(_) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(e) => return Err(format!("shm {} non trovata: {}", path, e)),
            }
        };
        let mmap = ShmMmap::from_file(&file)?;

        // Attende che il layer scriva l'header valido (primo present).
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("annullato".into());
            }
            let s = mmap.as_slice();
            let magic = u32::from_le_bytes(s[0..4].try_into().unwrap());
            if magic == VB_MAGIC {
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Err("header shm non ricevuto (nessun frame presentato?)".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }

        let s = mmap.as_slice();
        let version = u32::from_le_bytes(s[4..8].try_into().unwrap());
        if version != 1 {
            return Err(format!("versione shm {} non supportata", version));
        }
        let width = u32::from_le_bytes(s[8..12].try_into().unwrap());
        let height = u32::from_le_bytes(s[12..16].try_into().unwrap());
        let fourcc = u32::from_le_bytes(s[16..20].try_into().unwrap());
        let frame_size = u64::from_le_bytes(s[24..32].try_into().unwrap()) as usize;
        let slots = u32::from_le_bytes(s[32..36].try_into().unwrap());
        let format = BridgeFormat::from_fourcc(fourcc).ok_or_else(|| format!("fourcc {} non gestito", fourcc))?;
        if width == 0 || height == 0 || frame_size == 0 || slots < 2 || slots > 64 {
            return Err("header con valori non validi".into());
        }
        if frame_size != width as usize * height as usize * format.bytes_pp() {
            return Err("frame_size incoerente con la geometria dichiarata".into());
        }
        let mut reader = Self {
            mmap,
            shm_path: path,
            info: BridgeInfo { width, height, format, slots },
            frame_size,
            data_base: VB_HEADER_SIZE + slots as usize * VB_SLOT_META,
            next_seq: 0,
            last_shm_check: std::time::Instant::now(),
        };
        // Alla (ri)apertura ripartiamo dal frame presente, non dall'inizio
        // dell'anello: evita di leggere i primi `slots` frame in ordine di
        // rotazione (fuori cronologia) quando il reader si riattacca dopo un resize.
        reader.next_seq = reader.write_seq();
        Ok(reader)
    }

    /// true se il file su /dev/shm è stato ricreato dal layer (resize della
    /// finestra di Veyra): la nostra mmap punta ancora alla vecchia.
    fn shm_recreated(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        match std::fs::metadata(&self.shm_path) {
            Ok(m) => m.ino() != self.mmap.ino || m.dev() != self.mmap.dev,
            Err(_) => false,
        }
    }

    pub fn info(&self) -> BridgeInfo {
        self.info
    }

    pub fn write_seq(&self) -> u64 {
        self.mmap.read_u64(40)
    }

    pub fn dropped(&self) -> u64 {
        self.mmap.read_u64(48)
    }

    fn slot_seq(&self, slot: u32) -> u64 {
        self.mmap.read_u64(VB_HEADER_SIZE + slot as usize * VB_SLOT_META)
    }

    /// Attende e restituisce il frame successivo (parte dal primo disponibile).
    /// I byte in `out` sono già pronti per ffmpeg: passthrough per i formati
    /// 8/10-bit, P010 per scRGB fp16. Restituisce il numero di sequenza.
    pub fn next_frame(&mut self, out: &mut Vec<u8>, cancel: &std::sync::atomic::AtomicBool) -> Result<u64, String> {
        // Attesa illimitata: ritenta fino a quando non arriva un frame.
        loop {
            if let Some(seq) = self.next_frame_timeout(out, cancel, Duration::from_secs(3600))? {
                return Ok(seq);
            }
        }
    }

    /// Come [`Self::next_frame`] ma con un limite di attesa: restituisce
    /// `Ok(None)` se il tempo scade senza che sia arrivato un frame nuovo
    /// (né in coda né come "latest" dopo un overflow dell'anello).
    pub fn next_frame_timeout(
        &mut self,
        out: &mut Vec<u8>,
        cancel: &std::sync::atomic::AtomicBool,
        max_wait: Duration,
    ) -> Result<Option<u64>, String> {
        let deadline = std::time::Instant::now() + max_wait;
        let mut seq = self.next_seq + 1;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("annullato".into());
            }
            let latest = self.write_seq();
            if self.slot_seq((seq % self.info.slots as u64) as u32) >= seq {
                break;
            }
            if latest > 0 && latest + self.info.slots as u64 <= seq {
                self.next_seq = latest - 1;
                seq = latest;
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Ok(None);
            }
            // Check persistente tra le chiamate: con attese brevi (pacing) la
            // deadline scatta prima dei 500 ms, ma last_shm_check continua a
            // crescere e prima o poi il check parte comunque.
            if self.last_shm_check.elapsed() >= Duration::from_millis(500) {
                self.last_shm_check = std::time::Instant::now();
                if self.shm_recreated() {
                    return Err(SHM_RECREATED.into());
                }
            }
            std::thread::sleep(Duration::from_micros(500));
        }
        self.next_seq = seq;
        let slot = (seq % self.info.slots as u64) as usize;
        let base = self.data_base + slot * self.frame_size;
        let src = &self.mmap.as_slice()[base..base + self.frame_size];
        match self.info.format {
            BridgeFormat::Bgra8 | BridgeFormat::Rgba8 | BridgeFormat::A2R10G10B10 => out.extend_from_slice(src),
            BridgeFormat::Rgba16f => {
                convert_scrgb_to_p010(src, self.info.width, self.info.height, out).map_err(|e| e.to_string())?
            }
        }
        // La copia da mmap non è atomica rispetto al layer: se lo slot è stato
        // riscritto mentre copiavamo, il frame per ffmpeg può essere strappato
        // e sarebbe "nel futuro" rispetto a `seq` (ordine sbagliato). Scarto il
        // tick e risincronizzo al presente: il pacing duplicherà il frame
        // precedente, nessuna perdita temporale.
        if self.slot_seq(slot as u32) >= seq + 1 {
            out.clear();
            self.next_seq = self.write_seq().saturating_sub(1);
            return Ok(None);
        }
        Ok(Some(seq))
    }
}

// ------------------------------------------------------------- scRGB → P010

/// LUT PQ: ingresso lineare normalizzato [0..1] (1.0 = 10000 nit), uscita
/// codice 10-bit SMPTE ST 2084.
struct PqLut {
    table: Vec<u16>,
}

impl PqLut {
    const BITS: usize = 12;
    const SIZE: usize = 1 << Self::BITS;

    fn new() -> Self {
        let mut table = vec![0u16; Self::SIZE + 1];
        for (i, code) in table.iter_mut().enumerate() {
            let linear = i as f64 / Self::SIZE as f64;
            *code = (pq_oetf(linear) * 1023.0 + 0.5).min(1023.0) as u16;
        }
        Self { table }
    }

    #[inline]
    fn encode(&self, linear: f64) -> u16 {
        if linear < 0.0 {
            return 0;
        }
        if linear > 1.0 {
            return self.table[Self::SIZE];
        }
        let idx = (linear * Self::SIZE as f64 + 0.5) as usize;
        self.table[idx.min(Self::SIZE)]
    }
}

/// OETF inversa SMPTE ST 2084 (ingresso normalizzato 1.0 = 10000 nit).
fn pq_oetf(x: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 4096.0 * 128.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 4096.0 * 32.0;
    const C3: f64 = 2392.0 / 4096.0 * 32.0;
    if x <= 0.0 {
        return 0.0;
    }
    let xp = x.powf(M1);
    ((C1 + C2 * xp) / (1.0 + C3 * xp)).powf(M2)
}

/// IEEE 754 half → f32.
#[inline]
pub fn half_to_float(h: u16) -> f32 {
    let sign = ((h & 0x8000) as u32) << 16;
    let exp = ((h >> 10) & 0x1f) as u32;
    let man = (h & 0x3ff) as u32;
    let bits = match exp {
        0 => {
            if man == 0 {
                sign
            } else {
                let mut m = man;
                let mut e = -1i32;
                while m & 0x400 == 0 {
                    m <<= 1;
                    e -= 1;
                }
                m &= 0x3ff;
                sign | ((127u32.wrapping_sub(15).wrapping_add(e as u32)) << 23) | (m << 13)
            }
        }
        31 => sign | 0x7f80_0000 | (man << 13),
        e => sign | ((e + 127 - 15) << 23) | (man << 13),
    };
    f32::from_bits(bits)
}

/// scRGB lineare (1.0 = 80 nit) → lineare normalizzato 10000 nit, negativi a 0.
#[inline]
fn scr_to_linear(v: f64) -> f64 {
    if v > 0.0 {
        v * (80.0 / 10000.0)
    } else {
        0.0
    }
}

/// Converte un frame RGBA fp16 scRGB (righe strette) in P010 (BT.2020, PQ,
/// range limitato, matrice non-constant-luminance sui canali PQ, croma mediata
/// 2×2 nel dominio PQ), accodando i byte in `out`.
pub fn convert_scrgb_to_p010(src: &[u8], width: u32, height: u32, out: &mut Vec<u8>) -> Result<(), String> {
    let need = width as usize * height as usize * 8;
    if src.len() < need {
        return Err(format!("frame scRGB troppo corto: {} < {}", src.len(), need));
    }
    let lut = PqLut::new();
    let y_size = width as usize * height as usize * 2;
    let c_size = (width as usize / 2) * (height as usize / 2) * 2;
    let start = out.len();
    out.resize(start + y_size + 2 * c_size, 0);

    let pixels: &[u16] = unsafe { std::slice::from_raw_parts(src.as_ptr() as *const u16, need / 2) };
    let (y_plane, rest) = out[start..].split_at_mut(y_size);
    let (cb_plane, cr_plane) = rest.split_at_mut(c_size);

    let w = width as usize;
    let h = height as usize;
    for y in 0..h {
        let row = &pixels[y * w * 4..(y + 1) * w * 4];
        let row2 = if y + 1 < h { &pixels[(y + 1) * w * 4..(y + 2) * w * 4] } else { row };
        let yrow = &mut y_plane[y * w * 2..(y + 1) * w * 2];
        let chroma_row = y % 2 == 0;
        let crow_base = (y / 2) * (w / 2) * 2;
        for x in 0..w {
            let r = lut.encode(scr_to_linear(half_to_float(row[x * 4]) as f64));
            let g = lut.encode(scr_to_linear(half_to_float(row[x * 4 + 1]) as f64));
            let b = lut.encode(scr_to_linear(half_to_float(row[x * 4 + 2]) as f64));
            let yl = 0.2627 * r as f64 + 0.6780 * g as f64 + 0.0593 * b as f64;
            let yv = (64.0 + yl * 876.0 / 1023.0 + 0.5) as i32;
            yrow[x * 2..x * 2 + 2].copy_from_slice(&((yv.clamp(64, 940) as u16) << 6).to_le_bytes());
            if chroma_row && x % 2 == 0 {
                let x1 = if x + 1 < w { x + 1 } else { x };
                let px = |row: &[u16], i: usize| -> (u16, u16, u16) {
                    (
                        lut.encode(scr_to_linear(half_to_float(row[i * 4]) as f64)),
                        lut.encode(scr_to_linear(half_to_float(row[i * 4 + 1]) as f64)),
                        lut.encode(scr_to_linear(half_to_float(row[i * 4 + 2]) as f64)),
                    )
                };
                let p2 = px(row, x1);
                let p3 = px(row2, x);
                let p4 = px(row2, x1);
                let mut cb_sum = 0.0f64;
                let mut cr_sum = 0.0f64;
                for (rr, gg, bb) in [(r, g, b), p2, p3, p4] {
                    let yy = 0.2627 * rr as f64 + 0.6780 * gg as f64 + 0.0593 * bb as f64;
                    cb_sum += (bb as f64 - yy) / 1.8814;
                    cr_sum += (rr as f64 - yy) / 1.4746;
                }
                let cbi = (512.0 + cb_sum / 4.0 * 896.0 + 0.5) as i32;
                let cri = (512.0 + cr_sum / 4.0 * 896.0 + 0.5) as i32;
                let cx = x / 2;
                cb_plane[crow_base + cx * 2..crow_base + cx * 2 + 2]
                    .copy_from_slice(&((cbi.clamp(64, 960) as u16) << 6).to_le_bytes());
                cr_plane[crow_base + cx * 2..crow_base + cx * 2 + 2]
                    .copy_from_slice(&((cri.clamp(64, 960) as u16) << 6).to_le_bytes());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_float_conversion() {
        assert_eq!(half_to_float(0x3c00), 1.0);
        assert_eq!(half_to_float(0x0000), 0.0);
        assert_eq!(half_to_float(0xbc00), -1.0);
        assert_eq!(half_to_float(0x4000), 2.0);
        assert_eq!(half_to_float(0x3555), 0.333251953125);
        assert_eq!(half_to_float(0x3d55), 1.3330078125);
    }

    #[test]
    fn pq_reference_values() {
        // 80 nit (bianco scRGB 1.0) → lineare 0.008 → Y limit-range ≈ 490
        let linear = 80.0 / 10000.0;
        let yl = pq_oetf(linear) * 1023.0;
        let y = 64.0 + yl * 876.0 / 1023.0;
        assert!((y - 490.0).abs() < 2.0, "Y = {}", y);
    }

    #[test]
    fn scrgb_to_p010_white() {
        let w = 8u32;
        let h = 8u32;
        let one = 0x3c00u16.to_le_bytes(); // half 1.0
        let mut frame = Vec::new();
        for _ in 0..(w * h) {
            frame.extend_from_slice(&one);
            frame.extend_from_slice(&one);
            frame.extend_from_slice(&one);
            frame.extend_from_slice(&one); // alpha
        }
        let mut out = Vec::new();
        convert_scrgb_to_p010(&frame, w, h, &mut out).unwrap();
        let y_size = w as usize * h as usize * 2;
        let c_size = (w as usize / 2) * (h as usize / 2) * 2;
        let y = u16::from_le_bytes([out[0], out[1]]) >> 6;
        let cb = u16::from_le_bytes([out[y_size], out[y_size + 1]]) >> 6;
        let cr = u16::from_le_bytes([out[y_size + c_size], out[y_size + c_size + 1]]) >> 6;
        assert_eq!(y, 490);
        assert!((cb as i32 - 512).abs() <= 1, "cb = {}", cb);
        assert!((cr as i32 - 512).abs() <= 1, "cr = {}", cr);
    }
}
