//! Sessione di upscaling: lancia Veyra sotto Proton con il layer VBridge,
//! collega il lettore dell'anello a un encoder ffmpeg NVENC e riporta
//! gli eventi alla GUI.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::hide_console_window;
use crate::veyra::bridge::{BridgeInfo, BridgeReader, SHM_RECREATED};

#[derive(Debug, Clone)]
pub struct StartParams {
    /// Cartella che contiene Veyra.exe.
    pub veyra_dir: PathBuf,
    /// Cartella con libvbridge.so e VkLayer_vbridge.json.
    pub layer_dir: PathBuf,
    /// Override del percorso di Proton; se None si cercano i candidati noti.
    pub proton_dir: Option<PathBuf>,
    /// Percorso dell'eseguibile ffmpeg.
    pub ffmpeg: String,
    pub fps: u32,
    pub cq: i32,
    /// contenitore di uscita: "mkv" o "mp4"
    pub container: String,
    pub output: PathBuf,
    /// File video da aprire in Veyra (argomento opzionale).
    pub input: Option<PathBuf>,
    /// Registra l'audio con pw-record (loopback del sink predefinito).
    pub enable_audio: bool,
}

#[derive(Debug, Clone)]
pub enum VeyraEvent {
    Log { line: String },
    BridgeReady { info: BridgeInfo },
    Progress { frames: u64, dropped: u64 },
    Finished { exit_code: i32 },
    Failed { reason: String },
}

pub struct SessionHandle {
    cancel_all: Arc<AtomicBool>,
    stop_encoding: Arc<AtomicBool>,
    children: Arc<Mutex<Vec<Child>>>,
    /// L'encoder ffmpeg corrente: registrato qui per poterlo uccidere anche
    /// quando il thread di sessione è bloccato in write_all su una pipe morta
    /// (kill → pipe rotta → il write fallisce e il loop si sblocca).
    encoder: Arc<Mutex<Option<Child>>>,
}

impl SessionHandle {
    /// Ferma solo cattura+codifica, lasciando Veyra aperto.
    pub fn stop_encoding(&self) {
        self.stop_encoding.store(true, Ordering::SeqCst);
    }

    /// Chiude tutto: codifica e Veyra.
    pub fn cancel(&self) {
        self.cancel_all.store(true, Ordering::SeqCst);
        self.stop_encoding();
        if let Ok(mut enc) = self.encoder.lock() {
            if let Some(ref mut c) = *enc {
                let _ = c.kill();
            }
        }
        if let Ok(mut kids) = self.children.lock() {
            for c in kids.iter_mut() {
                let _ = c.kill();
            }
            kids.clear();
        }
    }
}

const PROTON_CANDIDATES: &[&str] = &[
    "/usr/share/steam/compatibilitytools.d/proton-cachyos-slr",
    "~/.local/share/Steam/compatibilitytools.d/Proton-CachyOS Latest",
    "~/.local/share/Steam/compatibilitytools.d/GE-Proton11-7-x86_64",
];

pub fn find_proton(override_dir: Option<&PathBuf>) -> Result<PathBuf, String> {
    if let Some(dir) = override_dir {
        let p = dir.join("proton");
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!("proton non trovato in {}", dir.display()));
    }
    for cand in PROTON_CANDIDATES {
        let expanded = shellexpand_home(cand);
        let p = PathBuf::from(&expanded).join("proton");
        if p.is_file() {
            return Ok(p);
        }
    }
    Err("nessuna installazione di Proton trovata".into())
}

fn shellexpand_home(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest).to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

/// Avvia la sessione in un thread dedicato; gli eventi arrivano sul canale.
pub fn start(params: StartParams, sender: Sender<VeyraEvent>) -> Result<SessionHandle, String> {
    let veyra_exe = params.veyra_dir.join("Veyra.exe");
    if !veyra_exe.is_file() {
        return Err(format!("Veyra.exe non trovato in {}", params.veyra_dir.display()));
    }
    let layer_so = params.layer_dir.join("libvbridge.so");
    let layer_json = params.layer_dir.join("VkLayer_vbridge.json");
    if !layer_so.is_file() || !layer_json.is_file() {
        return Err(format!(
            "layer VBridge non trovato in {}: servono libvbridge.so e VkLayer_vbridge.json (make nella cartella veyra-bridge)",
            params.layer_dir.display()
        ));
    }
    let proton = find_proton(params.proton_dir.as_ref())?;

    let shm_name = format!("/veyra-dpc-{}", std::process::id());
    let cancel_all = Arc::new(AtomicBool::new(false));
    let stop_encoding = Arc::new(AtomicBool::new(false));
    let children = Arc::new(Mutex::new(Vec::<Child>::new()));
    let encoder: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

    let handle = SessionHandle {
        cancel_all: cancel_all.clone(),
        stop_encoding: stop_encoding.clone(),
        children: children.clone(),
        encoder: encoder.clone(),
    };

    let tx = sender;
    let layer_dir_for_thread = params.layer_dir.clone();
    let thread_params = params;
    std::thread::Builder::new()
        .name("veyra-session".into())
        .spawn(move || {
            run_session(thread_params, proton, veyra_exe, layer_dir_for_thread, shm_name, tx, cancel_all, stop_encoding, children, encoder);
        })
        .map_err(|e| format!("impossibile avviare il thread di sessione: {}", e))?;

    Ok(handle)
}

#[allow(clippy::too_many_arguments)]
fn run_session(
    params: StartParams,
    proton: PathBuf,
    veyra_exe: PathBuf,
    layer_dir: PathBuf,
    shm_name: String,
    tx: Sender<VeyraEvent>,
    cancel_all: Arc<AtomicBool>,
    stop_encoding: Arc<AtomicBool>,
    children: Arc<Mutex<Vec<Child>>>,
    encoder: Arc<Mutex<Option<Child>>>,
) {
    let log = |line: String| {
        let _ = tx.send(VeyraEvent::Log { line });
    };

    // ---- ambiente Proton (da Veyra.sh verificato) + iniezione layer ---------
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
    let compat_data = data_home.join("veyra-prefix");
    let _ = std::fs::create_dir_all(&compat_data);

    let mut cmd = Command::new(&proton);
    cmd.arg("run")
        .arg(&veyra_exe)
        // iter() su Option, NON flatten(): iterare un Path lo spezza nei
        // componenti ("/", "tmp", ...) e Veyra riceve il file a pezzi.
        .args(params.input.iter())
        .env("STEAM_COMPAT_DATA_PATH", &compat_data)
        .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share/Steam"))
        .env("PROTON_ENABLE_NVAPI", "1")
        .env("WINEDLLOVERRIDES", "dxgi=n;d3d12=n;d3d12core=n;d3d11=n;nvapi64=n;nvofapi64=n;nvcuda=n,b;nvencodeapi64=n")
        .env("VBRIDGE_ENABLE", "1")
        .env("VBRIDGE_SHM", &shm_name)
        .env("VBRIDGE_VERBOSE", "1")
        .env("VK_LAYER_PATH", &layer_dir)
        .env("VK_INSTANCE_LAYERS", "VK_LAYER_VBridge_present");
    if params.proton_dir.as_deref().map(|p| p.to_string_lossy().contains("cachyos")).unwrap_or(proton.to_string_lossy().contains("cachyos")) {
        cmd.env("PROTON_NVIDIA_LIBS", "1").env("PROTON_NVIDIA_LIBS_NO_32BIT", "1");
    }
    // stdout/stderr di Veyra (dove il layer VBridge logga "[vbridge] ...") su un
    // file accanto all'output: senza questa cattura un layer che non si attacca
    // è indistinguibile da un bridge muto.
    let veyra_log_path = params.output.with_extension("veyra.log");
    match std::fs::File::create(&veyra_log_path) {
        Ok(f) => {
            match f.try_clone() {
                Ok(out) => {
                    cmd.stdout(Stdio::from(out));
                }
                Err(_) => {
                    cmd.stdout(Stdio::null());
                }
            }
            cmd.stderr(Stdio::from(f));
            log(format!("log Veyra+layer: {}", veyra_log_path.display()));
        }
        Err(e) => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
            log(format!("impossibile creare {} ({e}); stderr di Veyra non catturato", veyra_log_path.display()));
        }
    }
    hide_console_window(&mut cmd);

    log(format!("avvio: {} run {}", proton.display(), veyra_exe.display()));
    let veyra_child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(VeyraEvent::Failed { reason: format!("spawn Proton: {}", e) });
            return;
        }
    };
    {
        let mut kids = children.lock().unwrap();
        kids.push(veyra_child);
    }

    // ---- audio opzionale -----------------------------------------------------
    if params.enable_audio {
        let sink_mon = Command::new("pactl").arg("get-default-sink").output().ok().and_then(|o| {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if s.is_empty() { None } else { Some(format!("{}.monitor", s)) }
        });
        if let Some(target) = sink_mon {
            let audio_out = params.output.with_extension("audio.wav");
            let mut a = Command::new("pw-record")
                .arg("--target")
                .arg(&target)
                .arg(&audio_out)
                .spawn()
                .ok();
            if let Some(ref mut child) = a {
                let _ = child.stdin.take();
            }
            if let Some(child) = a {
                let mut kids = children.lock().unwrap();
                kids.push(child);
            }
            log(format!("audio: pw-record su {}", target));
        } else {
            log("audio: sink PipeWire non rilevato, proseguo senza".into());
        }
    }

    // ---- attesa shm + ffmpeg -------------------------------------------------
    // Veyra a freddo (ProtonFixes, NGX, shader cache) può metterci più di due
    // minuti prima del primo present: timeout largo e feedback periodico.
    let wait_cancel = Arc::new(AtomicBool::new(false));
    let wait_started = std::time::Instant::now();
    let wait_log = std::thread::spawn({
        let tx = tx.clone();
        let wait_cancel = wait_cancel.clone();
        move || {
            while !wait_cancel.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(30));
                if wait_cancel.load(Ordering::SeqCst) {
                    break;
                }
                let _ = tx.send(VeyraEvent::Log {
                    line: format!(
                        "attendo il bridge da {}s (Veyra deve arrivare al primo frame presentato)...",
                        wait_started.elapsed().as_secs()
                    ),
                });
            }
        }
    });
    let mut reader = match BridgeReader::open(&shm_name, Duration::from_secs(300), &cancel_all) {
        Ok(r) => r,
        Err(e) => {
            wait_cancel.store(true, Ordering::SeqCst);
            let _ = wait_log.join();
            let _ = tx.send(VeyraEvent::Failed {
                reason: format!("bridge non pronto (layer attaccato a Veyra?): {}", e),
            });
            return;
        }
    };
    wait_cancel.store(true, Ordering::SeqCst);
    let _ = wait_log.join();

    // ---- cattura + encoding, con riavvio se Veyra ridimensiona la finestra ---
    let mut part: u32 = 0;
    let mut frames: u64 = 0;
    let mut dropped_total: u64 = 0;
    let mut failure: Option<String> = None;
    let mut exit_code: i32 = 0;
    // (percorso, frame codificati, geometria) di ogni parte: serve per scartare
    // a fine sessione le "parti inutili" (poche decine di frame) lasciate da un
    // resize e per decidere se le parti valide si possono concatenare.
    let mut part_records: Vec<(PathBuf, u64, (u32, u32))> = Vec::new();

    'parts: loop {
        let info = reader.info();
        let _ = tx.send(VeyraEvent::BridgeReady { info });
        log(format!(
            "bridge pronto: {}x{} fourcc={:?} slots={}",
            info.width, info.height, info.format, info.slots
        ));
        // La cattura usa la swapchain di presentazione, quindi la dimensione
        // della finestra di Veyra: per la risoluzione piena va allargata/fullscreen.
        if info.width < 1280 || info.height < 720 {
            log(format!(
                "attenzione: cattura a {}x{} (dimensione della finestra di Veyra); allarga o fullscreen la finestra per la risoluzione piena",
                info.width, info.height
            ));
        }

        let out_path = if part == 0 {
            params.output.clone()
        } else {
            part_path(&params.output, part)
        };

        let hdr_args: Vec<&str> = if info.format.is_hdr() {
            vec![
                "-profile:v", "main10",
                "-color_primaries", "bt2020",
                "-color_trc", "smpte2084",
                "-colorspace", "bt2020nc",
                "-color_range", "tv",
            ]
        } else {
            vec![]
        };
        let vcodec = "hevc_nvenc";
        let size_arg = format!("{}x{}", info.width, info.height);
        let fps_arg = params.fps.to_string();
        let cq_arg = params.cq.to_string();
        let mut enc = match Command::new(&params.ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "warning",
                "-y",
                "-f",
                "rawvideo",
                "-pixel_format",
                info.format.pix_fmt(),
                "-video_size",
                &size_arg,
                "-framerate",
                &fps_arg,
                "-i",
                "pipe:0",
                "-c:v",
                vcodec,
                "-preset",
                "p5",
                "-rc",
                "vbr",
                "-cq",
                &cq_arg,
                "-pix_fmt",
                if info.format.is_hdr() { "p010le" } else { "yuv420p" },
            ])
            .args(&hdr_args)
            .arg(&out_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(VeyraEvent::Failed { reason: format!("spawn ffmpeg: {}", e) });
                return;
            }
        };

        // stderr di ffmpeg in un thread di log
        if let Some(err) = enc.stderr.take() {
            let tx2 = tx.clone();
            let stop2 = stop_encoding.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                let reader = std::io::BufReader::new(err);
                for line in reader.lines().flatten() {
                    if stop2.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = tx2.send(VeyraEvent::Log { line });
                }
            });
        }

        let mut stdin = enc.stdin.take().expect("stdin ffmpeg");
        // Registra l'encoder nel campo killabile dal `cancel()`: se il thread
        // resta bloccato in write_all su una pipe morta, il kill rompe la pipe
        // e il write fallisce subito invece di bloccare la sessione per sempre.
        *encoder.lock().expect("encoder mutex") = Some(enc);

        // ---- loop di cattura della parte corrente -----------------------------
        // Il bridge consegna un frame ogni volta che Veyra ne presenta uno nuovo,
        // a un ritmo NON costante (anche 2000+ fps quando tutto si muove, 0 fps
        // quando la scena è ferma). Scrivere i frame "appena arrivano" a ffmpeg
        // con -framerate fisso accorcia il video (i tick senza frame si perdono).
        // Qui facciamo pacing: un tick per frame target (1/fps), in cui si
        // scrive l'ultimo frame catturato; se in un tick non ne arriva nessuno
        // si duplica il precedente. Il risultato ha durata reale e framerate
        // costante, senza buchi né accelerazioni.
        let mut frame_buf = Vec::with_capacity(info.width as usize * info.height as usize * 8);
        let mut last_report = std::time::Instant::now();
        let mut restart = false;
        let mut part_frames: u64 = 0;

        let fps_f = params.fps.max(1) as f64;
        let tick = Duration::from_secs_f64(1.0 / fps_f);
        // Istante di ancoraggio: parte dal primo frame del bridge.
        let mut tick_anchor: Option<std::time::Instant> = None;
        // Ultimo frame catturato (già convertito nel formato per ffmpeg).
        let mut latest_frame: Vec<u8> = Vec::with_capacity(frame_buf.capacity());

        // Gestione uniforme degli errori del bridge: SHM_RECREATED → riavvio
        // della parte con nuova geometria (in QUALSIASI fase, anche durante
        // l'attesa del primo frame); "annullato" → silenzioso; altro → failure.
        let bridge_err = |e: String, restart: &mut bool, failure: &mut Option<String>| -> bool {
            if e == SHM_RECREATED && !cancel_all.load(Ordering::SeqCst) && !stop_encoding.load(Ordering::SeqCst) {
                // Veyra ha ridimensionato la finestra: il layer ha ricreato
                // la shm. Chiudiamo la parte corrente e ripartiamo.
                log("la finestra di Veyra è cambiata: riavvio la cattura con la nuova geometria".into());
                *restart = true;
                return false; // non fatale
            }
            if e != "annullato" {
                *failure = Some(format!("lettura bridge: {}", e));
            }
            true // fatale (o richiesta di stop): esce dal loop
        };

        loop {
            if cancel_all.load(Ordering::SeqCst) {
                break;
            }
            if stop_encoding.load(Ordering::SeqCst) {
                log("codifica interrotta dall'utente".into());
                break;
            }

            // Target del prossimo tick: se non ancora ancorati, attendi il
            // primo frame senza scrivere nulla (non duplicare frame vuoti).
            let target = match tick_anchor {
                None => {
                    frame_buf.clear();
                    match reader.next_frame_timeout(&mut frame_buf, &stop_encoding, Duration::from_millis(200)) {
                        Ok(Some(_)) => {
                            latest_frame.clear();
                            std::mem::swap(&mut latest_frame, &mut frame_buf);
                            tick_anchor = Some(std::time::Instant::now());
                            log(format!("primo frame ricevuto: pacing a {} fps", fps_f));
                        }
                        Ok(None) => {}
                        Err(e) => {
                            // SHM_RECREATED → restart=true e si esce: il codice
                            // dopo il loop riapre il bridge e riparte.
                            bridge_err(e, &mut restart, &mut failure);
                            break;
                        }
                    }
                    continue;
                }
                Some(anchor) => anchor + tick * ((part_frames + 1) as u32),
            };

            // Drena tutti i frame disponibili fino al target del tick,
            // conservando il più recente.
            let mut read_err: Option<String> = None;
            loop {
                let now = std::time::Instant::now();
                if now >= target {
                    break;
                }
                frame_buf.clear();
                match reader.next_frame_timeout(&mut frame_buf, &stop_encoding, target - now) {
                    Ok(Some(_)) => {
                        std::mem::swap(&mut latest_frame, &mut frame_buf);
                        frame_buf.clear();
                    }
                    Ok(None) => break,
                    Err(e) => {
                        read_err = Some(e);
                        break;
                    }
                }
            }
            if let Some(e) = read_err {
                bridge_err(e, &mut restart, &mut failure);
                break;
            }

            // Scrivi il frame più recente del tick (duplicato se fermo).
            if latest_frame.is_empty() {
                continue;
            }
            if stdin.write_all(&latest_frame).is_err() {
                failure = Some("ffmpeg ha chiuso lo stdin (encoder morto?)".into());
                break;
            }
            part_frames += 1;
            frames += 1;

            // Recupero del drift: se l'encoder è andato lento (write bloccanti,
            // conversione CPU pesante) e siamo indietro rispetto ai tick attesi,
            // riempiamo i tick mancanti con duplicati: la durata resta quella
            // reale invece di accelerare. Se il ritardo è enorme (> 5 s), è
            // meglio ri-ancorare che generare minuti di freeze consecutivi.
            if let Some(anchor) = tick_anchor {
                let expected = ((anchor.elapsed().as_secs_f64()) * fps_f).floor() as u64;
                if expected > part_frames + 1 {
                    let gap = expected - (part_frames + 1);
                    let max_gap = (fps_f as u64) * 5;
                    if gap <= max_gap {
                        if gap >= 2 {
                            log(format!("encoder in ritardo di {} tick: recupero con frame duplicati", gap));
                        }
                        for _ in 0..gap {
                            if stdin.write_all(&latest_frame).is_err() {
                                failure = Some("ffmpeg ha chiuso lo stdin (encoder morto?)".into());
                                break;
                            }
                            part_frames += 1;
                            frames += 1;
                        }
                    } else {
                        log(format!(
                            "encoder indietro di {:.1} s: ri-ancoro il pacing (il video risultrà accorciato di tale lasso)",
                            (gap as f64) / fps_f
                        ));
                        tick_anchor = Some(std::time::Instant::now() - tick * (part_frames as u32));
                    }
                }
            }

            if last_report.elapsed() >= Duration::from_millis(500) {
                let _ = tx.send(VeyraEvent::Progress { frames, dropped: dropped_total + reader.dropped() });
                last_report = std::time::Instant::now();
            }
        }
        drop(stdin);

        let mut enc = encoder.lock().expect("encoder mutex").take().expect("encoder non registrato");
        exit_code = match enc.wait() {
            Ok(status) => status.code().unwrap_or(-1),
            Err(e) => {
                let _ = tx.send(VeyraEvent::Failed { reason: format!("wait ffmpeg: {}", e) });
                return;
            }
        };
        if exit_code != 0 && failure.is_none() && !cancel_all.load(Ordering::SeqCst) && !stop_encoding.load(Ordering::SeqCst) {
            // ffmpeg è morto da solo a metà parte (write sempre riusciti): non
            // è uno stop volontario, va segnalato come fallimento.
            failure = Some(format!("encoder ffmpeg terminato con codice {} (parte {})", exit_code, part + 1));
        }
        let _ = tx.send(VeyraEvent::Progress { frames, dropped: dropped_total + reader.dropped() });
        part_records.push((out_path.clone(), part_frames, (info.width, info.height)));
        log(format!("parte {} completata: {} frame codificati", part + 1, part_frames));
        if restart {
            // I drop del reader chiuso vanno sommati al totale della sessione
            // (i progress della prossima parte mostrerebbero solo i propri).
            dropped_total += reader.dropped();
            reader = match BridgeReader::open(&shm_name, Duration::from_secs(300), &cancel_all) {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(VeyraEvent::Failed {
                        reason: format!("bridge non tornato dopo il resize: {}", e),
                    });
                    return;
                }
            };
            part += 1;
            continue 'parts;
        }
        break;
    }

    // ---- pulizia delle parti inutili e ricomposizione -----------------------
    // Una parte con pochissimi frame è un artefatto di cattura (tipicamente un
    // resize di finestra avvenuto subito dopo l'avvio): va eliminata, altrimenti
    // resta sul disco un video di pochi frame che sembra "perso". Le parti
    // valide vengono poi ricomposte: se hanno la STESSA geometria si concatenano
    // con il demuxer concat di ffmpeg (-c copy, senza ricodifica); se le
    // geometrie differiscono restano file separati (un concat richiederebbe
    // il rescale, che qui non è desiderato) con un log che lo spiega.
    const MIN_VALID_FRAMES: u64 = 5;
    let main_frames = part_records.first().map(|(_, f, _)| *f).unwrap_or(0);
    let mut valid_parts: Vec<(PathBuf, u64, (u32, u32))> = Vec::new();
    for (path, f, geo) in &part_records {
        if *f < MIN_VALID_FRAMES {
            if std::fs::remove_file(path).is_ok() {
                log(format!("eliminata parte inutile {} ({} frame)", path.display(), f));
            } else {
                log(format!("ATTENZIONE: impossibile eliminare la parte inutile {}", path.display()));
            }
        } else {
            valid_parts.push((path.clone(), *f, *geo));
        }
    }

    let same_geometry = valid_parts.iter().all(|(_, _, g)| *g == valid_parts.first().map(|(_, _, g)| *g).unwrap_or_default());
    if valid_parts.len() >= 2 && !same_geometry {
        log(
            "le parti valide hanno geometrie diverse (resize): restano file separati, unirle richiederebbe una ricodifica".into(),
        );
    }

    let mut removed_parts: Vec<PathBuf> = Vec::new();

    if valid_parts.len() >= 2 && same_geometry {
        let parts: Vec<PathBuf> = valid_parts.iter().map(|(p, _, _)| p.clone()).collect();
        match concat_parts(&params.ffmpeg, &parts, &params.output) {
            Ok(()) => {
                log(format!("ricomposte {} parti valide in {}", parts.len(), params.output.display()));
                removed_parts = parts;
            }
            Err(e) => {
                log(format!("concat delle parti fallito ({}): le parti restano file separati", e));
            }
        }
    }

    if main_frames < MIN_VALID_FRAMES && !removed_parts.contains(&params.output) {
        if let Some((first_path, f, _)) = valid_parts.first() {
            if std::fs::rename(first_path, &params.output).is_ok() {
                log(format!(
                    "l'output principale ha {} frame: promuovo la parte valida {} ({} frame)",
                    main_frames,
                    first_path.display(),
                    f
                ));
                removed_parts.push(first_path.clone());
            } else {
                log(format!("ATTENZIONE: impossibile promuovere la parte {}", first_path.display()));
            }
        } else {
            log("nessun frame utile catturato: nessun file di output".into());
        }
    }

    // Rimuovi le parti consumate dalla concat (mai il file di output stesso).
    for p in removed_parts {
        if p != params.output {
            let _ = std::fs::remove_file(&p);
        }
    }

    if let Some(reason) = failure {
        let _ = tx.send(VeyraEvent::Failed { reason });
    } else {
        let _ = tx.send(VeyraEvent::Finished { exit_code });
    }
}

/// Nome del file per le parti successive al primo resize.
fn part_path(out: &std::path::Path, part: u32) -> PathBuf {
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match out.extension() {
        Some(e) => format!("{}-parte{}.{}", stem, part + 1, e.to_string_lossy()),
        None => format!("{}-parte{}", stem, part + 1),
    };
    out.with_file_name(name)
}

/// Concatena le parti valide con il demuxer concat di ffmpeg (`-c copy`, senza
/// ricodifica): le parti sono coerenti tra loro per costruzione (stesso encoder
/// e, precondizione del chiamante, stessa geometria). Scrive su un file
/// temporaneo e promuove a `output` solo se la concat è riuscita, così un
/// errore non distrugge mai l'output principale.
fn concat_parts(ffmpeg: &str, parts: &[PathBuf], output: &std::path::Path) -> Result<(), String> {
    let list_path = output.with_extension("concat-list.txt");
    let mut list = String::new();
    for p in parts {
        // escaping alla sintassi delle direttive ffmpeg: apostrofo raddoppiato
        let quoted = format!("'{}'", p.display().to_string().replace('\'', "'\\''"));
        list.push_str(&format!("file {}\n", quoted));
    }
    std::fs::write(&list_path, &list).map_err(|e| format!("lista concat: {}", e))?;

    let ext = output
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mkv".into());
    let tmp = output.with_file_name(format!(
        "{}-concat-tmp.{}",
        output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        ext
    ));

    let status = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list_path)
        .arg("-c")
        .arg("copy")
        .arg(&tmp)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let _ = std::fs::remove_file(&list_path);

    match status {
        Ok(s) if s.success() => {
            std::fs::rename(&tmp, output).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("promozione output: {}", e)
            })?;
            Ok(())
        }
        Ok(s) => {
            let _ = std::fs::remove_file(&tmp);
            Err(format!("ffmpeg concat exit {}", s.code().unwrap_or(-1)))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e.to_string())
        }
    }
}
