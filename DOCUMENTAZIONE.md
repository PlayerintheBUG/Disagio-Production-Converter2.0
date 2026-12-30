# 📘 DOCUMENTAZIONE COMPLETA — DPC 2.0 / ffgui

> Guida dettagliata al funzionamento del progetto, alla logica dietro ogni componente e alla documentazione del codice.
> Si riferisce al workspace `core` (ffgui-core) + `gui` (ffgui).

---

## Indice

1. [Cos'è e perché](#1-cosè-e-perché)
2. [Architettura generale](#2-architettura-generale)
3. [Compilazione e avvio](#3-compilazione-e-avvio)
4. [Il catalogo codec: dati al posto del codice](#4-il-catalogo-codec-dati-al-posto-del-codice)
5. [La pipeline del core (ffgui-core)](#5-la-pipeline-del-core-ffgui-core)
   - [5.1 probe.rs — osservare il sorgente](#51-probers---osservare-il-sorgente)
   - [5.2 model.rs — il modello di conversione](#52-modelrs---il-modello-di-conversione)
   - [5.3 validate.rs — la validazione pre-volo](#53-validaters---la-validazione-pre-volo)
   - [5.4 builder.rs — dal modello agli argv ffmpeg](#54-builderrs---dal-modello-agli-argv-ffmpeg)
   - [5.5 runner.rs — esecuzione processi e progresso](#55-runners---esecuzione-processi-e-progresso)
   - [5.6 queue.rs — coda con dipendenze](#56-queuers---coda-con-dipendenze)
   - [5.7 batch.rs — motore batch e qualità adattiva](#57-batchrs---motore-batch-e-qualità-adattiva)
   - [5.8 cmdview.rs — la vista umana del comando](#58-cmdviewrs---la-vista-umana-del-comando)
   - [5.9 containers.rs e size_estimator.rs](#59-containersrs-e-size_estimatorrs)
   - [5.10 storage.rs — impostazioni e percorsi](#510-storagers---impostazioni-e-percorsi)
   - [5.11 backends/ — GPU, Whisper, helper ffmpeg](#511-backends---gpu-whisper-helper-ffmpeg)
   - [5.12 Elaborazione: trasparenza, animazioni, HDR, sottotitoli, audio, metadati](#512-elaborazione-trasparenza-animazioni-hdr-sottotitoli-audio-metadati)
   - [5.13 verify.rs, batch_log.rs, calibration.rs — affidabilità del batch](#513-verifyrs-batch_logrs-calibrationrs--affidabilità-del-batch)
   - [5.14 preview.rs e tools.rs — stima a campioni, confronto, strumenti rapidi](#514-previewrs-e-toolsrs--stima-a-campioni-confronto-strumenti-rapidi)
6. [La GUI (ffgui)](#6-la-gui-ffgui)
   - [6.1 Ciclo di vita e modello di concorrenza](#61-ciclo-di-vita-e-modello-di-concorrenza)
   - [6.2 Lo stato centrale FfGuiApp](#62-lo-stato-centrale-ffguiapp)
   - [6.3 I pannelli](#63-i-pannelli)
   - [6.4 Temi e multi-lingua](#64-temi-e-multi-lingua)
7. [Upscaling (motori opzionali)](#7-upscaling-motori-opzionali)
   - [7.1 ArtCNN e NVIDIA (engines.rs)](#71-artcnn-e-nvidia-enginesrs)
   - [7.2 Il processo NVIDIA (nvvsr.rs)](#72-il-processo-nvidia-nvvsrrs)
   - [7.3 Componenti scaricabili (components.rs)](#73-componenti-scaricabili-componentsrs)
   - [7.4 Video2X (upscaler.rs)](#74-video2x-upscalerrs)
   - [7.5 La pagina (upscale_panel.rs, upscale_engines.rs)](#75-la-pagina-upscale_panelrs-upscale_enginesrs)
   - [7.6 Installazione e problemi comuni](#76-installazione-e-problemi-comuni)
8. [Impostazioni utente e percorsi sul disco](#8-impostazioni-utente-e-percorsi-sul-disco)
9. [Test](#9-test)
10. [Limiti noti e punti di attenzione](#10-limiti-noti-e-punti-di-attenzione)

---

## 1. Cos'è e perché

**ffgui / DPC 2.0** è una GUI in Rust per **FFmpeg** costruita su due principi:

1. **FFmpeg resta il motore.** La GUI non reimplementa nulla: genera la riga di comando esatta, la mostra sempre all'utente, la valida e lancia ffmpeg come processo figlio con pipe standard.
2. **Trasparenza totale.** Il comando è visibile in tempo reale (vista compatta ed esatta), i log di ffmpeg scorrono in un terminale virtualizzato, ogni scelta dell'utente si riflette immediatamente negli argv.

Il progetto è nato come convertitore audio/video e si è esteso su tre direttrici:

- **Conversione file singolo** — controllo completo di codec, parametri, filtri, trim, sottotitoli (Whisper), accelerazione GPU;
- **Conversione batch intelligente** — sezioni Video / Solo audio / Immagini / Tutto, regole per tipo, modalità Auto "stessa qualità del sorgente" per video, audio e immagini, piano live con stima per file, esecuzione concorrente con fallback CPU;
- **Upscaling AI con Video2X** (opzionale) — Real-ESRGAN, Real-CUGAN, Anime4K e interpolazione RIFE, nativo su Linux e Windows, con profili pronti e validazione delle opzioni.

**A chi serve questa architettura:** chi vuole la potenza di ffmpeg senza scrivere righe di comando, ma senza perdere il controllo di cosa viene eseguito.

---

## 2. Architettura generale

```
┌────────────────────────────────────────────────────────────────────┐
│  gui/ (ffgui)                    immediate-mode UI, egui/eframe    │
│  ┌──────────────┐  ┌─────────────────────────────────────────────┐ │
│  │ main.rs      │  │ app.rs: FfGuiApp = TUTTO lo stato           │ │
│  │ shell+header │  │ + thread::spawn + mpsc per ogni op. blocc.  │ │
│  └──────────────┘  └─────────────────────────────────────────────┘ │
│   ui/stream_panel  ui/controls_panel  ui/queue_panel               │
│   ui/preview_panel ui/log_panel       ui/batch_dialog              │
│   ui/upscale_panel ui/settings_dialog ui/theme  ui/i18n            │
└───────────────┬────────────────────────────────────────────────────┘
                │ solo chiamate a funzioni pure (nessun lock condiviso)
┌───────────────▼────────────────────────────────────────────────────┐
│  core/ (ffgui-core)              libreria autonoma, testabile      │
│                                                                                  │
│  catalog.rs ─► model.rs ─► validate.rs ─► builder.rs ─► runner.rs │
│  (codec TOML)  (Job)      (pre-volo)      (argv)        (processi)  │
│                                                                                  │
│  probe.rs (ffprobe)   queue.rs (dipendenze)   batch.rs (piano+CQ)   │
│  containers.rs  size_estimator.rs  cmdview.rs  storage.rs (XDG)     │
│  backends/: gpu.rs (rileva encoder)  whisper.rs (venv Python)       │
│             ffmpeg.rs (estr. audio, mux/burn sottotitoli)           │
│  engines.rs (ArtCNN, NVIDIA)  nvvsr.rs (processo NVIDIA)             │
│  components.rs (download verificati)  upscaler.rs (Video2X)          │
└───────────────┬────────────────────────────────────────────────────┘
                │ processi figli / pipe
┌───────────────▼────────────────────────────────────────────────────┐
│  ffmpeg · ffprobe · python (faster-whisper) · video2x (opzionale)  │
└────────────────────────────────────────────────────────────────────┘
```

**Flusso dati di una conversione (file singolo):**

```
utente sceglie file
  → probe.rs (ffprobe, JSON) → MediaStream[] → StreamControlState[] in GUI
  → utente modifica parametri (data-driven dai TOML)
  → build_job_with_quality(): StreamControlState[] → model::Job
  → apply_quality_to_job(): risolve CQ/bitrate (Manuale/Preset/Auto)
  → build_job_args(): Job → Vec<String> argv + -hwaccel
  → validate_job(): regole pre-volo (blocca l'avvio se Error)
  → Runner::start_ffmpeg: spawn + 3 thread + channel<Event>
  → poll_runner_events(): log, progress, rinomina .part → file finale
```

---

## 3. Compilazione e avvio

```bash
# Dev (rapido)
cargo run --bin ffgui

# Release
cargo build --release      # → target/release/ffgui

# Solo libreria + test
cargo test -p ffgui-core --lib

# Verifica che compili anche per Windows (da Linux)
rustup target add x86_64-pc-windows-gnu
cargo check --workspace --all-targets --target x86_64-pc-windows-gnu
```

- **Workspace**: `Cargo.toml` con `members = ["core", "gui"]`, resolver 2.
- **Dipendenze GUI**: `eframe 0.31`, `rfd 0.15` (dialog nativi), `ffgui-core` (path).
- **Requisiti runtime**: ffmpeg + ffprobe nel PATH (o percorsi custom nelle impostazioni); Python opzionale (Whisper); Video2X opzionale (GPU Vulkan).

---

## 4. Il catalogo codec: dati al posto del codice

Tutti i codec vivono in **file TOML** (cartella `codecs/`, 53 file), **embedded nel binario** via `include_str!` in `builtin_codecs.rs` e ridefinibili in cascata. Aggiungere un codec non richiede ricompilazione.

**Ordine di caricamento** (`Catalog::load_default(query_ffmpeg)`, `core/src/catalog.rs`):

1. codec **embedded** (builtin_codecs.rs);
2. cartella `./codecs` della repo;
3. `~/.config/ffgui/codecs` (utente — override per `id`);
4. se `query_ffmpeg`: parsing di `ffmpeg -hide_banner -encoders` (`query_available_ffmpeg_encoders`, `catalog.rs`, parsing posizionale `line.get(7..)`) → i codec non presenti in quella build di ffmpeg vengono **eliminati** dal catalogo.

**Schema TOML** (`CodecDef`, `catalog.rs`):

```toml
id = "hevc_nvenc"          # = identificatore dell'encoder ffmpeg (salvo `encoder`)
kind = "video"             # video | audio | image | subtitle
# encoder = "libaom-av1"   # encoder ffmpeg se diverso dall'id (es. id "avif" immagine)
label = "H.265 / HEVC NVENC"
containers = ["mkv", "mp4", "mov"]
hw = "nvenc"               # marcatura hardware (opzionale)
# input_args = [...]       # argomenti PRIMA di -i, placeholder {vaapi_device}
# filter_suffix = "format=nv12,hwupload"   # filtro obbligatorio encoder hw

[[param]]
id = "cq"                  # chiave nei params del job
label = "Qualità (CQ)"
flag = "-cq"               # flag ffmpeg; flag = "" → parametro-meta (solo logica)
type = "int"               # int | float | choice | bool | string
min = 0; max = 51; default = 24
only_if = { param = "rc", in = ["vbr"] }   # visibilità condizionale
# no_spec = true           # opzione del muxer (-loop, -plays): niente specificatore :v:0

[[preset]]
id = "media"; label = "Media"
values = { cq = 24, preset = "p5" }        # override parziali

[[rule]]
when   = { param = "profile", in = ["4444"] }
unless = { param = "pix_fmt", in = ["yuv444p10le"] }
then   = { warn = "Il profilo 4444 richiede un formato 4:4:4..." }
```

**Meccanismo chiave — `only_if`:** `ParamDef::is_active(params, all_params)` (`catalog.rs`) valuta la condizione contro i parametri correnti (con fallback al default del parametro referenziato). È ciò che rende dinamica la UI: `cq` appare solo con `rc=vbr`, `b_v` solo con `rc=cbr`. `values_equal` (`catalog.rs`) confronta numeri con tolleranza `1e-9` per evitare falsi negativi sui float JSON.

**Codec presenti** (dicembre 2026): video x264, x265, SVT-AV1, **libaom-AV1, VP9 (libvpx), MPEG-2, MPEG-4, Xvid**, ProRes (ks/aw), DNxHD/HR; GPU NVENC/QSV/AMF/VAAPI per H.264/HEVC/AV1, **VP9 VAAPI/QSV**, **Vulkan H.264/HEVC/AV1**; audio AAC, Opus, MP3, FLAC, PCM, **Vorbis, AC-3, E-AC-3, ALAC, MP2**; immagini WebP, JPEG, PNG, **AVIF, JPEG XL, GIF, APNG, TIFF, BMP**; sottotitoli **SRT, ASS, WebVTT, mov_text**. Esclusi per scelta: rav1e, FFV1/HuffYUV/UT Video, HEIC in uscita. DSD in uscita non esiste in ffmpeg (nessun muxer, e la conversione da PCM non è supportata).

**Codec che il ffmpeg installato non ha**: `ffmpeg_status::check` legge i codificatori all'avvio e `Catalog::set_available_encoders` segna i mancanti. Restano nel catalogo (nomi, preset salvati) ma `by_kind` e `is_available` li escludono dagli elenchi, e `validate_job` blocca un lavoro che ne usa uno.

**Codec per altre schede video**: finito il rilevamento, `FfGuiApp::update_codec_lists` passa a `Catalog::hide` gli encoder che non partono. Spariscono dagli elenchi ma restano validi: un preset salvato altrove si carica e ripiega sulla CPU. `AppSettings.show_all_gpu_codecs` li mostra tutti.

**Esempio emblematico** — `hevc_nvenc.toml` implementa il rate control a tre modalità: `rc ∈ {vbr, cbr, constqp}` con `cq` / `b_v` / `qp` ciascuno attivo solo nella propria modalità. Il builder sfrutta questo schema (§5.4).

---

## 5. La pipeline del core (ffgui-core)

Il core è una **pipeline a modelli puri**: nessuna GUI, tutto testabile headless.

```
probe ──► model (Job) ──► validate ──► builder (argv) ──► runner (processi)
                ▲                                          │
            catalog (TOML)                        Event su mpsc channel
```

### 5.1 probe.rs — osservare il sorgente

`probe_file_with_program(ffprobe_bin, path)` (`core/src/probe.rs:117`) esegue:

```
ffprobe -v error -print_format json -show_format -show_streams -i <file>
```

e parsa il JSON in `ProbeResult { file, duration_s, format_name, bit_rate, streams: Vec<MediaStream> }`.

Dettagli non ovvi:
- **Classificazione**: `disposition.attached_pic == 1` → `StreamKind::CoverArt` (ffprobe vede le copertine come "video"); `codec_type` sconosciuto → `Data`.
- `parse_frame_rate` (`probe.rs:117`) gestisce le frazioni `num/den` con fallback su `r_frame_rate` quando `avg_frame_rate` è `0/0`.
- Il tag lingua accetta sia `language` sia `lang` (alias MKV), case-insensitive.
- **Foto a riquadri** (HEIC degli iPhone, AVIF grandi): ffprobe mostra un flusso per riquadro (48 da 512×512 in una foto da 12 MP), con `disposition.dependent`. In quel caso una seconda chiamata con `-show_stream_groups` legge il gruppo «Tile Grid» principale e `merge_tiles` lo riduce a un'unica traccia grande come la foto, con `MediaStream.tiles = Some(TileGrid)`: posizione dei riquadri, ritaglio e filtri di orientamento, ricavati dalla matrice di visualizzazione con le stesse regole di ffmpeg (specchiature comprese). `apply_image_options` copia la griglia in `OutStream.tiles` e il builder la trasforma in `-filter_complex "[0:0][0:1]…xstack=…,crop=…,transpose=…[ffgui_foto0]" -map "[ffgui_foto0]"`. Senza informazioni sui gruppi (ffmpeg vecchi) l'apertura fallisce con una spiegazione: meglio di un angolo di foto dato per riuscito.
- `ProbeError::message()` è il testo per l'utente; `Display` resta quello tecnico.

### 5.2 model.rs — il modello di conversione

Il modello intermedio serializzabile fra UI e ffmpeg:

- **`Job { input, output }`**, con `Input { path, start_time, duration }` (trim `-ss/-t`) e `Output { path, format, streams }`.
- **`CodecConfig`**: `Copy` oppure `Encode { id, params: HashMap<String, serde_json::Value> }` — i valori sono JSON tipizzati (int/float/bool/string).
- **`OutStream { kind, source_index, codec, filters }`** — `source_index` è l'indice **assoluto** dello stream nel file (per `-map 0:N`).

**`JobTemplate::instantiate(input, output, streams)`** (`model.rs:217`) è il cuore della conversione "intelligente": da una regola dichiarativa genera il `Job` concreto:
- solo il **primo** stream video viene codificato, gli altri scompaiono;
- `scale_preset` → filtro `scale=-2:'min(1080,ih)'` (**mai upscale**, larghezza proporzionale e divisibile per 2); "Personalizzato" → `scale=W:H` con dimensioni **forzate pari** (compatibilità yuv420p);
- i sottotitoli in `CopyCompatible` vengono copiati solo se il contenitore li supporta (`containers.rs`) e non sono bitmap (PGS/DVB verso MP4 fallirebbero);
- CoverArt/Attachment copiati solo se le caps lo permettono; Data ignorati.

### 5.3 validate.rs — la validazione pre-volo

`validate_job(&Job, &Catalog) → Vec<ValidationIssue>` (`core/src/validate.rs:86`) con messaggi **in italiano pronti per la GUI** e severity `Error` (blocca l'avvio) / `Warning`. Regole:

1. **Output ≠ Input** — `paths_refer_to_same_file` (`validate.rs`): canonicalize, fallback parent+filename, confronto **case-insensitive** su filesystem case-insensitive (Windows/macOS);
2. input esistente e leggibile (inesistente → solo warning);
3. trim valido (`start_time ≥ 0`, `duration > 0`, no NaN);
4. **spazio su disco** < 50 MB → warning (`batch::get_available_space_bytes`);
5. almeno uno stream in output;
6. **capacità del contenitore** (`containers::container_caps`): doppio audio su mp3 → errore, allegati su mp4 → errore, ecc.;
7. foto RAW (`batch::RAW_EXTS`) → errore: ffmpeg le apre ma senza bilanciamento del bianco né profilo colore, e il risultato è scuro e con i colori sbagliati (misurato su DNG veri);
8. per stream: `Copy` con filtri → errore; codec nel catalogo; contenitore compatibile; **parametri dentro min/max/choices** (solo se attivi secondo `only_if`); **regole custom del TOML** (`when/unless/then`) — es. ProRes profilo 4444 senza pix_fmt 4:4:4 → warning.

### 5.4 builder.rs — dal modello agli argv ffmpeg

`CommandBuilder::build_with_options(job, catalog, vaapi_device, hwaccel_decode)` (`core/src/builder.rs:17`) — **punto unico di verità**: anche `cmdview` parte da qui.

Ordine di generazione (posizione = correttezza):
1. `-y`;
2. **`input_args` hardware** del primo codec encode che li dichiara (es. VAAPI: `-vaapi_device {vaapi_device} -hwaccel vaapi` prima di `-i`);
3. `-hwaccel <mode>` (se ≠ disabled);
4. `-ss`, `-t`, `-i input`, poi `-map 0:<source_index>` per ogni stream;
5. per stream, con contatori indipendenti per tipo (`v:0`, `a:1`, `s:0`…):
   - `Copy` → `-c:<spec> copy`;
   - `Encode` → `-c:<spec> <id>` + parametri **in ordine dichiarativo del TOML** (determinismo garantito da test);
6. `-frames:v 1` se c'è uno stream `Image`; 7. output per ultimo.

**Tre trucchi importanti:**
- **Stringa vuota = soppressione del default**: un parametro impostato a `""`/`Null` **non emette il flag** — è il meccanismo con cui la modalità bitrate "cancella" il CRF del TOML;
- **Patch NVENC VBR**: se il codec è `*_nvenc`, `rc=vbr` e non c'è `-b:…`, il builder inietta `-b:v:0 0` — senza, ffmpeg userebbe un target 2M che confligge con `-cq`;
- **`filter_suffix`** hardware (`format=nv12,hwupload` per VAAPI) aggiunto **solo** allo stream che codifica davvero con quel codec (uno stream copy nella stessa lista non riceve filtri).

`to_preview_string` (`builder.rs:261`) produce l'anteprima con quoting POSIX-safe.

### 5.5 runner.rs — esecuzione processi e progresso

`Runner::start_process` (`core/src/runner.rs:151`) esegue il processo e riporta tutto su un `mpsc::channel<Event>`:

- `Event::Log { line, is_stderr }` · `Progress { time_s, percent, speed, fps }` · `Finished { exit_code }` · `Failed { reason }`.

**Decorazione** (`decorate_args`, `runner.rs:115`): inietta `-progress pipe:1 -stats -loglevel info` in testa (solo se assenti) — `-progress` dà il canale macchina-leggibile per la barra, `-stats` garantisce le statistiche su stderr.

**Tre thread**:
1. *stdout reader* — dispatcher sul `ProgressParser` (`Ffmpeg` / `WhisperJson` / nessuno);
2. *stderr reader* — `parse_stderr_lines` legge **a byte** e spezza su `\n` **e `\r`** (le statistiche di ffmpeg usano carriage return senza newline);
3. *wait thread* — poll `try_wait()` ogni 25 ms (evita il deadlock del `wait()` bloccante su pipe) e, fondamentale, **join dei reader prima di emettere `Finished`** — così gli ultimi log di errore non si perdono.

**`parse_ffmpeg_stdout`** (`runner.rs:269`): accumula le righe `key=value` di `-progress`; calcola `percent = time/durata` (clamp 0-100), `speed` ("2.5x"→2.5), `fps`. Quirk noto e gestito: **ffmpeg esprime `out_time_ms` in microsecondi** nonostante il nome.

**`ProcessController::cancel()`** (`runner.rs:70`) — cancellazione a due stadi: scrive **`q\n` su stdin** (quit gentile di ffmpeg: chiude il trailer del file), poi un thread dopo **2500 ms** fa `kill()` se il processo vive ancora. `attach_from` (`runner.rs:61`) propaga la cancellazione a un controller figlio (usato dalla coda batch).

### 5.6 queue.rs — coda con dipendenze

`JobQueue` gestisce `QueueItem` con `StepKind`:
- `Ffmpeg(Job)`, `Transcribe(TranscribeJob)`, `FfmpegArgs { args, duration_s }` (l'effettivamente usato), `BurnSubtitles { job, srt, pipeline_id }`, `FfmpegTemplate { input, output, template }` (il batch).

**Dipendenze**: `depends_on: Option<usize>` (es. pipeline sottotitoli: estrai audio → trascrivi → mux/burn). `is_dependency_satisfied` (solo `Finished`), `is_dependency_broken` (Failed/Cancelled/rimossa) e soprattutto **`cascade_cancel_dependencies`** (`queue.rs:187`): loop a punto fisso che annulla transitivamente tutti i pending con dipendenza rotta (A→B→C), prevenendo deadlock della coda.

`pending_outputs()` elenca i file che i lavori in attesa o in corso devono ancora scrivere (serve a `naming`, §5.15); `StepKind::discard_used_files()` cancella i file di lavoro che un passaggio riuscito non usa più.

### 5.7 batch.rs — motore batch e qualità adattiva

Il modulo più corposo (1975 righe). Quattro aree:

**Classificazione**: `MediaKind::Video/Audio/Image/Other` per estensione (`detect_media_kind`, `batch.rs`). Le foto RAW non sono immagini da convertire: finiscono in `BatchPlan.raw_count`, che la pagina mostra con un avviso.

**`QualityMode`**: `Manual` | `Preset(High/Medium/Low)` | `Fixed { param_id, value }` | `Auto { size_cap, use_bpp_probe }` con `SizeCap::Megabytes | PercentReduction`.

**Modello qualità condiviso** (`core/src/quality.rs`, usato da Auto, stime e piano): efficienza dei codec relativa ad H.264 (= 1.0; HEVC 1.6, AV1 2.0, VP9 1.5, MPEG-4 0.7, MPEG-2 0.5, ProRes/DNx 0.12; encoder GPU ×0.85) e all'MP3 per l'audio (Opus 1.6, AAC/Vorbis 1.3, AC3 0.75); bitrate reale del sorgente (`bit_rate` del flusso o tag `BPS`, altrimenti contenitore o dimensione/durata meno l'audio); modello CRF↔bitrate `bpp = bpp_ref · 2^((crf_ref − crf)/6) · (pixel/1080p)^−0.15` con riferimenti x264 (23; 0.09), x265 (28; 0.05), SVT-AV1 (35; 0.04). Sono regole pratiche da tarare, non misure.

**`resolve_quality`** — il valore va nel parametro giusto per famiglia (`rate_control_param`: nvenc→`cq` con `rc=vbr`, vaapi→`qp`, qsv→`global_quality`, amf→`qp_i`+`qp_p` con `rc=cqp`, altro→`crf`):

- **Fixed**: clamp a `[0, crf_max]` (63 per SVT-AV1, 51 altrove);
- **Preset**: **tabella unica** `quality::base_quality` (Media: x264 21, x265 24, SVT-AV1 30, GPU H.264 23, GPU HEVC 25, GPU AV1 30; Alta −4, Bassa +4);
- **Auto = stessa qualità del sorgente**:
  1. parte dal livello "trasparente" (Media − 2: x264 19, x265 22, AV1 28…);
  2. corregge per risoluzione di uscita (≥2160 +2, 1440 +1, 1080 0, 720 −1, ≤576 −2) e fps (>50 +1); la profondità non conta;
  3. con l'analisi del sorgente attiva: qualità del sorgente in "bpp H.264" (<0.03 +4, <0.06 +2, <0.12 +1, <0.30 0, oltre −1). Somma dei correttivi limitata a [−4, +6];
  4. **mai più bit dell'equivalente del sorgente** nel nuovo codec (`sorgente · eff_src/eff_dst`, ridotto se si scala): il CRF sale fino a +8;
  5. **limite di dimensione = massimo, sempre rispettato** (`SizeContext::budget`): al video restano `limite·0.98/(durata + 0,5 s) − audio − 10 kbit/s`. La durata è quella del pezzo tagliato (`Job::clip_seconds`), l'audio è la somma di tutte le tracce, il mezzo secondo compensa il buffer iniziale di NVENC, che sui video brevi faceva superare il limite dell'1-3%. Se il bitrate atteso sta sotto il 90% di quel valore resta il CRF (+`maxrate`/`bufsize` per x264/x265/VP9 e per H.264/H.265 NVENC), altrimenti si passa al bitrate (`b_v`; `rc=cbr` per nvenc/amf, `maxrate` 1,5× per x264/x265/VP9). Sotto i bpp minimi (x264 0.03, HEVC 0.02, AV1 0.015) il limite si rispetta lo stesso, ma `ResolvedQuality.warning` dice quanti MB servirebbero e a quale risoluzione scendere. Misurato da 5 a 60 s con sei encoder: fra l'85% e il 99% del limite. Fa eccezione solo ciò che è impossibile (audio più grande del limite, ProRes/DNxHR): avviso esplicito.
- **Profondità di colore** (`model::keep_bit_depth`): un sorgente oltre gli 8 bit passa a 10 bit se l'encoder li ha (`hdr_pix_fmt`). In Auto vale sempre; negli altri modi solo se `pix_fmt` non è stato scelto a mano. Con H.264 si scende a 8 bit, con una riga nel log, e un sorgente H.264 a 10 bit o 4:2:2 non viene copiato ma ricodificato: chi sceglie H.264 vuole un file che si apra ovunque.
- **Tetto NVENC** (`lift_nvenc_ceiling` → `quality::nvenc_max_rate_kbps`), in **tutte** le modalità a qualità costante, Manuale compresa. Con `rc=vbr` e `-cq`, se non si dichiara un `-maxrate` la scheda sceglie il livello più basso adatto alla risoluzione e si ferma al suo bitrate massimo, qualunque qualità si chieda: in H.265 11 Mbit/s in 1080p30 e 22 in 2160p30, in H.264 20 in 1080p30 (misurati). In 4K «Alta» e «Media» davano lo stesso file. Si dichiara il massimo del livello che i dispositivi di quella classe sanno leggere:

  | Uscita | H.265 | H.264 |
  |---|---|---|
  | fino a 1080p30 | 50 Mbit/s (4.1 fascia alta) | 62,5 Mbit/s (4.1) |
  | 1080p60 | 50 Mbit/s (4.1 fascia alta) | nessuno: il livello naturale basta |
  | fino a 2160p60 | 160 Mbit/s (5.1 fascia alta, come i Blu-ray 4K) | nessuno |
  | oltre | 240, 480 o 800 Mbit/s (5.2, 6.1, 6.2) | nessuno |

  È un massimo, non un obiettivo: i file crescono solo dove la qualità chiesta lo richiede. Restano com'erano QP fisso, bitrate fisso e senza perdita, che non hanno il problema, e AV1, che si ferma solo intorno ai 130 Mbit/s in 4K. I valori scritti a mano in «Bitrate massimo» e «Buffer» (parametri `maxrate` e `bufsize` dei TOML) non vengono toccati. Test con la scheda vera: `cargo test -p ffgui-core -- --ignored`.
- **Stime NVENC** (`quality::estimate_correction`): a parità di CQ i file NVIDIA pesano più di quanto dica il modello (H.265 ×1,4, H.264 ×1,7, AV1 ×1,25, su sei video reali). La correzione vale solo per le stime mostrate, non per la scelta della qualità.
- **`apply_quality_to_job`** in Auto: stesso codec video e nessuna scala → **copia** del flusso (qualità identica); audio con `quality::auto_audio` (stesso formato → copia; da senza perdita → bitrate trasparente: Opus 160k, AAC 256k, MP3 V0; da formato con perdita → bitrate equivalente ×1.1 fra un minimo e il trasparente, arrotondato alle scelte del TOML; frequenza di campionamento del sorgente conservata); immagini con `quality::auto_image` (da senza perdita → WebP lossless, da JPEG → WebP 90, JPEG q 2, PNG livello 9).

**Profili** (`BatchProfile`, tutti in **Auto** di default): `archive_video` (HEVC/MKV + Opus), `compatible_video` (H.264/MP4 + AAC), `default_video_with(gpu_codec)` usa l'encoder GPU **realmente rilevato**, `audio_profile(opus|m4a|mp3|flac)`, `image_profile(webp|jpg|png)` (codec `libwebp`, `mjpeg`, `png`; l'uscita immagine diventa uno stream `Image` → `-frames:v 1`). `describe()` produce righe leggibili + warning di compatibilità.

**Sezioni** (`BatchScope`): `Video`, `Audio` (solo audio), `Image`, `All` (ogni tipo con le sue regole). Nelle sezioni singole gli altri file multimediali sono ignorati (`out_of_scope_count`).

**Piano live** (`plan_batch`): walkdir (escludendo **la cartella di destinazione stessa**), sort deterministico, `naming_template` con segnaposto `{nome} {codec} {qualita} {risoluzione} {n}`, **collisioni a tre livelli** (stesso file input → sempre rinominato; collisione su disco o dentro il piano → policy Skip/Rename/Overwrite), immagini già nel formato scelto in Auto → copiate, **stima per file** con `estimate_plan_output` (rapporto di efficienza fra codec dedotto dall'estensione, bitrate audio Auto, rapporti tipici per le immagini; ±40%) e **spazio libero reale** via `statvfs`/`GetDiskFreeSpaceExW`.

**Report**: JSON pretty + CSV (`BatchReport::write_json/write_csv`).

### 5.8 cmdview.rs — la vista umana del comando

`cmdview` **non ricostruisce** il comando: pulisce gli argv reali del builder in `Token { text, kind }` colorati (`build_compact`, `cmdview.rs:330`):
- `-i` + percorso → segnaposto `{INPUT}`, ultimo argomento → `{OUTPUT}.<ext>`;
- specificatori `:v:0` rimossi **solo se sicuro** (un solo stream di quel tipo; le copertine contano come video; `b`/`profile`/`level`… mantengono sempre la lettera);
- `-map` nascosto solo se coincide con la scelta automatica di ffmpeg (serve l'`InputSummary` del probe);
- `to_args()` rigenera argv **eseguibili**;
- il grafo di una foto a riquadri si abbrevia a schermo (`[48 riquadri]xstack,…`) ma si copia per intero.

**Test forte**: equivalenza byte-level con ffmpeg reale — MD5 (`-f md5`) degli stream prodotti con argv esatti vs compatti.

### 5.9 containers.rs e size_estimator.rs

- **containers.rs**: tabella statica `container_caps(ext) → ContainerCaps { video, cover_art, multi_audio, subtitles, attachments }` tarata su ffmpeg 6.1.1 (mkv tutto; mp4 no allegati; webm/avi no cover/subs; opus/ogg no video…). Consumata da **tre** livelli: `model::instantiate`, `validate`, `describe` — difesa in profondità.
- **size_estimator.rs**: `estimate_job_size` stima la dimensione output: Copy → bitrate **del singolo flusso** dal probe (±3%); Encode con bitrate esplicito (±8%); Encode CRF/CQ → modello di `quality.rs` alla risoluzione di uscita, limitato a 1.2× l'equivalente del sorgente (±35%); MP3 VBR e FLAC con stime dedicate. `EstimatedSize::uncertainty_pct` viene mostrato in interfaccia (es. `Totale ~120 MB (±35%)`). I numeri senza suffisso sono bit/s, come in ffmpeg.

### 5.10 storage.rs — impostazioni e percorsi

- **Percorsi XDG** (fallback relativo): `~/.config/ffgui/` (con `presets/` e `codecs/`), `~/.local/share/ffgui/` (venv Whisper + `whisper_run.py`), `~/.cache/ffgui/`. `ensure_whisper_script` (`storage.rs:200`) scrive lo script Python **embedded** solo se il contenuto differisce (aggiornamento trasparente).
- **`AppSettings`**: tutti i campi con `#[serde(default = …)]` → **retrocompatibilità garantita** (test dedicato su settings.json vecchi). Campi: percorsi binari, log level, modello Whisper, GPU (`gpu_enabled/gpu_mode/vaapi_device/hwaccel_decode/auto_cpu_fallback/max_gpu_sessions/parallel_jobs`), modalità qualità, `video2x_path` e **`video2x`** (ultime opzioni di upscaling, `Video2xOptions`), **`theme`** (default `"studio"`) e **`ui_language`** (default `"it"`).
- `load_settings` (`storage.rs:217`): file corrotto → **copia in `settings.json.bak`** e riparte dai default. `atomic_write`: temp file + `persist` (nessun file parziale).
- **Preset utente**: `preset_filename` (`storage.rs:312`) = nome sanitizzato (24 char) + **hash FNV-1a** → niente collisioni tra nomi che sanitizzano uguale ("a b" vs "a_b").

### 5.11 backends/ — GPU, Whisper, helper ffmpeg

**gpu.rs (502 righe)** — `GpuBackend`:
- **Rilevamento con encode reale**: `probe_encoder` (`gpu.rs:89`) lancia ffmpeg con sorgente sintetica `lavfi color=black` verso l'encoder candidato (VAAPI con `-init_hw_device` + `format=nv12,hwupload`; QSV con `extra_hw_frames=64`), **timeout 2500 ms** con kill. "Disponibile" = encode riuscito — non un parsing di `-encoders`.
- `detect_all` (`gpu.rs:180`): 12 candidati in ordine NVENC → QSV → AMF → VAAPI; per VAAPI prova **tutti i render node** di `/dev/dri` e memorizza quello che funziona.
- **Fallback GPU→CPU**: `get_cpu_counterpart` (AV1→libsvtav1, HEVC→libx265, H264→libx264) + `map_gpu_params_to_cpu` (`gpu.rs:325`: `cq/qp/global_quality/qp_i`→`crf`, preset p1-p7→named, preserva `b_v` per i job con size cap).
- `looks_like_gpu_failure` (`gpu.rs:294`): ~30 firme di errore hw sulle ultime 300 righe di log, **escludendo** righe con percorsi file (un disco pieno non è un fallimento GPU) — decide se il fallback è sensato.

**whisper.rs (288 righe)**: venv self-contained in `data/whisper/venv`; `setup_env` esegue `python3 -m venv` + `pip install faster-whisper` in un thread con stream di log; `start_transcription` lancia `tools/whisper_run.py` con `ProgressParser::WhisperJson` (righe JSON `{start, end, text}` → progress + log).

**ffmpeg.rs (268 righe)**: estrazione audio per Whisper (WAV mono 16 kHz), mux sottotitoli soft (`mov_text` MP4 / `srt` MKV, metadato lingua via `iso639_2`), burn-in (copia sicura dell'SRT in cache + `escape_filter_path` per i filtri `subtitles=`).

---

### 5.12 Elaborazione: trasparenza, animazioni, HDR, sottotitoli, audio, metadati

Tutto passa da `ProcessingOptions` (`model.rs`), presente in `BatchProfile`/`JobTemplate` (campo `options`) e in `AppSettings.processing` per il pannello principale; le funzioni sono condivise così batch e file singolo si comportano allo stesso modo.

| Funzione | Dove | Come |
|---|---|---|
| Trasparenza → colore | `apply_image_options` | se `pix_fmt` del sorgente ha alfa e il codec di uscita non la conserva (`codec_keeps_alpha`: png, apng, libwebp, tiff, jxl, gif) si antepone `split → drawbox(colore) → overlay` |
| Animazioni | `apply_image_options`, `is_animated_source` | GIF/APNG/WebP con più fotogrammi verso gif/apng/libwebp: `OutStream.animated = true` e il builder non emette `-frames:v 1` |
| HDR | `apply_hdr` | sorgente `smpte2084`/`arib-std-b67`: con encoder a 10 bit (`hdr_pix_fmt`) → `pix_fmt` 10 bit + `setparams` BT.2020; altrimenti tone mapping `TONEMAP_FILTER` (zscale + hable); senza zscale avviso. `HdrMode` Auto/Keep/ToneMap |
| Sottotitoli | `subtitle_plan` | mp4/mov → mov_text, webm → webvtt, mkv copia (mov_text → srt), .srt/.ass/.vtt in uscita; a immagini verso mp4/webm saltati con avviso in `Job.warnings` |
| Lingue | `language_matches` | filtro tracce audio/sottotitoli per codice ISO (ita/it); se nessuna traccia audio corrisponde si tengono tutte |
| Volume | `audio_filters` | `loudnorm` single-pass (-14/-16/-23 LUFS) + `aresample` alla frequenza del sorgente; mai sulle tracce copiate (avviso) |
| Downmix | `audio_filters` | `aformat=channel_layouts=stereo`; l'Auto audio sceglie il bitrate per lo stereo |
| Metadati e copertina | `apply_metadata_options` | `-map_metadata -1`, tag (`Output.metadata`), copertina esterna come secondo ingresso (`Output.extra_inputs`, `OutStream.input_index`) con `-disposition attached_pic` |

ProRes/DNxHR (`resolve_intra_quality` in `batch.rs`, `intra_profiles`/`auto_intra_profile` in `quality.rs`): in Auto e nei livelli si sceglie il **profilo** (distribuzione → Standard/SQ, 10 bit o da montaggio → HQ/HQX, alfa → 4444/444) con il formato pixel corretto; il tetto di dimensione si rispetta scendendo di profilo; le stime usano i bitrate nominali per profilo scalati su risoluzione e fps.

### 5.13 verify.rs, batch_log.rs, calibration.rs — affidabilità del batch

- **`verify::verify_output`**: dopo ogni file del batch (opzione `RunOptions.verify_outputs`, attiva di default) controlla tracce presenti, durata attesa (taglio compreso, tolleranza 2% o 1 s) e decodifica degli ultimi 3 s; i file troncati falliscono. Se non passa, l'errore nasce da `verify::failure_reason` (lo riconosce `is_verify_failure`) e la GUI **non cancella** il `.part`.
- **`verify::measure_quality`**: VMAF (`libvmaf`, 1 fotogramma su 5) o SSIM, uscita riportata alla risoluzione del sorgente (`RunOptions.quality_check`).
- **`batch_log::BatchLog`**: nella cartella comune delle uscite crea `ffgui_batch_<data>.log` (eventi e righe ffmpeg senza statistiche) e `..._info.txt` (per file: esito, profilo, parametri Auto, avvisi, dimensioni, stima, tempo, verifica, qualità, comando). Scritture in append a blocchi: sicure con più lavori in parallelo.
- **`calibration`**: dopo ogni lavoro riuscito confronta dimensione reale e stima "grezza" (`estimate_job_size_raw`) e aggiorna per encoder un fattore (media mobile, limiti 0,3–3) in `~/.config/ffgui/calibration.json`; il fattore si applica da 2 campioni in su a `estimate_job_size` e a `estimate_plan_output`.

L'orchestrazione è nel thread di `StepKind::FfmpegTemplate` (`app.rs`): intercetta `Finished`, esegue verifica → qualità → taratura → record, e solo dopo inoltra l'evento finale. Le opzioni del batch viaggiano nel passo come `queue::BatchRunInfo`.

### 5.14 preview.rs e tools.rs — stima a campioni, confronto, strumenti rapidi

- **`preview::sample_estimate`**: codifica 3 spezzoni da 8 s (20/50/80%) con gli stessi argomenti del lavoro e proietta dimensione e tempo (file ≤ 24 s: tutto).
- **`preview::compare_frame`**: codifica 2 s, estrae lo stesso fotogramma da sorgente e risultato come RGBA via pipe (`-f rawvideo -pix_fmt rgba`), calcola la mappa delle differenze (`blend=difference`, ×8, `pseudocolor=turbo`) e il PSNR. Nessuna libreria di immagini: le texture egui si creano direttamente dai byte.
- **`tools`**: costruttori di argomenti per taglio senza ricodifica, unione (`concat` demuxer se `can_concat_copy`, altrimenti filtro `concat` con scala/pad/fps e audio 48 kHz stereo), estrazione audio, GIF (palettegen/paletteuse) o WebP animata, miniature, foglio provini (`tile`), copertina aggiungi/estrai. La GUI li mette in coda come `StepKind::FfmpegArgs`.

### 5.15 naming.rs, ffmpeg_status.rs, temp_files.rs, i18n.rs — servizi comuni

- **`naming::free_path(path, taken)`**: il nome chiesto se è libero, altrimenti `nome (2)`, `nome (3)`… (un anno come `Film (1982)` non è un contatore). La GUI lo usa ovunque il nome sia proposto dal programma: `FfGuiApp::final_output` per Converti, `free_output` per Upscaling e sottotitoli, `tools_panel::final_output` per gli Strumenti. Sono occupati i file sul disco **e** quelli che la coda deve ancora scrivere. Si sostituisce un file esistente solo se l'utente lo chiede (`overwrite_ok`, valido per una conversione): il consenso viaggia in `Output.overwrite` e `BatchRunInfo.overwrite`, e alla rinomina del `.part` si ricontrolla.
- **`ffmpeg_status`**: presenza, versione e codificatori di ffmpeg e ffprobe, più il comando per installarli in base a `/etc/os-release`. Il controllo parte all'avvio e ogni volta che cambia il percorso nelle impostazioni (`FfGuiApp::check_ffmpeg`, che rifà anche il rilevamento delle schede). Se manca, `shell::render_ffmpeg_missing` mostra un riquadro in ogni pagina. `catalog::has_ffmpeg_filter` interroga il ffmpeg scelto nelle impostazioni, non quello di sistema.
- **`temp_files`**: i file di lavoro in `~/.cache/ffgui/` (`sub_audio_*`, `sub_transcribed_*`, `sub_burn_safe_*`, `concat_*`). Si cancellano appena usati; all'avvio si tolgono quelli dimenticati (1 giorno, 7 per le trascrizioni). `discard` tocca solo file con quei prefissi e solo nella cache.
- **`i18n`**: vedi §6.4.

---

## 6. La GUI (ffgui)

### 6.1 Ciclo di vita e modello di concorrenza

La GUI è **immediate-mode** (egui/eframe 0.31): ogni frame ridisegna tutto; ogni pannello è una funzione `render(ui, app: &mut FfGuiApp)` che riceve lo stato intero.

`update()` (`gui/src/main.rs:25`) — ordine esecutivo del frame:

1. **Polling**: `poll_runner_events`, `poll_probe`, `poll_gpu_detection`, `poll_batch_scan`;
2. **Repaint condizionale** (`main.rs`): con attività in corso → `request_repaint_after(50ms)` (20 fps per drenare i canali); senza attività egui dorme (zero CPU);
3. **Drag & drop**: cartella → batch scan; file → apertura file singolo;
4. **Header** (tab + impostazioni + toggle terminale + toast 3s);
5. **Dock terminale** (pannello bottom ridimensionabile);
6. **Finestra impostazioni** (modal);
7. **CentralPanel** con i tre tab.

**Modello di concorrenza** — uniforme su tutto il codice:
- ogni operazione bloccante è `thread::spawn` + `std::sync::mpsc`; la GUI possiede solo il `Receiver` e lo drena con `try_recv` non bloccante a ogni frame;
- **nessun lock condiviso**: i canali sono l'unico sync (più `Arc<AtomicBool>` per i flag di cancellazione);
- cinque sorgenti di eventi (probe, GPU, batch scan, whisper setup, task in corsa) più i canali dell'upscaling (probe del sorgente, eventi video2x, ricerca GPU), drenati da `upscale_panel::poll_events` a ogni frame.

### 6.2 Lo stato centrale FfGuiApp

`FfGuiApp` (`gui/src/app.rs:174`) contiene tutto: catalogo, settings, percorsi input/output, `probe_result`, `stream_controls: Vec<StreamControlState>` (allineati agli stream del probe), trim, opzioni sottotitoli, i canali asincroni, `running_tasks: Vec<RunningTask>` (processi vivi con controller e rx), `batch_settings/batch_plan_v2`, `queue: JobQueue`, log globali e per-item, progresso aggregato, stato anteprima comando, preset utente, stato del pannello Upscaling (`upscale: UpscaleState`).

Punti chiave del ciclo di vita:
- `FfGuiApp::new` (`app.rs:254`): carica settings, applica lo stile globale e **il tema salvato** (`theme::apply_theme`), carica catalogo + preset, lancia in background il check Whisper e la **GPU detection**;
- `StreamControlState::new_default` (`app.rs`): video → codec default con **preset pre-applicato**; audio/sottotitoli → `copy` (mai ricodificare senza richiesta). Ogni modifica manuale **stacca il preset** (`selected_preset = None`);
- `set_mode` (`app.rs:402`): al cambio modalità ricalcola quali stream sono abilitati e i codec di default;
- **Output atomico**: ogni conversione scrive su `{stem}.part.{ext}` e rinomina **solo a successo** (`poll_runner_events` in `app.rs`); al fallimento il `.part` viene rimosso — mai file corrotti sul disco;
- **Chiusura**: con un lavoro in corso `shell::confirm_close` chiede conferma; all'uscita `stop_conversions` ferma subito i processi (`ProcessController::kill_now`) e cancella i `.part`. Prima ffmpeg continuava da solo e il file restava `.part`.

### 6.3 I pannelli

**Struttura della finestra** (`ui/shell.rs`, ordine in `main.rs::update`): barra laterale a sinistra (Converti, Batch, Strumenti, Upscaling; in fondo Impostazioni e Riduci, larghezza animata 184↔64 px); in basso il **pannello Log/Coda** (richiudibile e ridimensionabile, altezza in `app.dock_height`) e sopra di esso la **barra del comando** fissa (46 px): comando live su una riga sulla pagina Converti (passandoci sopra si vede intero con le note), riepilogo della coda sulle altre, avanzamento sotto forma di riempimento con %, velocità e Interrompi durante la conversione. Nella pagina Upscaling, che ha il suo log, la barra non compare e il pannello si vede solo se la coda non è vuota. Le notifiche sono un toast in basso a destra. Il cambio di pagina fa una breve dissolvenza (`app.last_tab`, `app.tab_switch_time`).

**Apertura di un file**: dalla finestra, trascinandolo, o passandolo all'avvio (`ffgui FILE`, «Apri con»; una cartella va nel Batch; accettati anche gli indirizzi `file://`). `kind_of_source` riconosce foto, audio e video e `adapt_mode_to` imposta la modalità adatta, tornando a quella di prima al video successivo.

**Pagina Converti** (`ui/convert_page.rs`): senza file, una grande area da cliccare o su cui trascinare; con un file, intestazione (nome, dati del sorgente, Tracce, Cambia file), **tessere "Cosa vuoi ottenere"** (`Goal`: set diverso per video, audio e immagini; `apply_goal` imposta codec, qualità, audio e contenitore e salva le impostazioni), chip dei preset utente, sezione **Personalizza** richiudibile (riassunto delle impostazioni nell'intestazione, stato in `settings.ui_customize_open`, dentro c'è il vecchio pannello Controlli completo) e riquadro finale con nome del file d'uscita, dimensione stimata, avvisi e i pulsanti Prova 10 s / Accoda / Converti. Modificando a mano le impostazioni la tessera scelta si deseleziona.

**Font**: Inter (testo; Inter Medium come famiglia `"medium"` per titoli e pulsanti) e JetBrains Mono (comando e log), sottoinsiemi in `gui/assets/fonts/` con le licenze OFL, caricati da `theme::install_fonts` prima dei font predefiniti di egui, che restano come riserva per simboli ed emoji.

**Screenshot di prova** (solo sviluppo): `FFGUI_SCREENSHOT=out.png` salva la finestra dopo 90 frame e chiude; con `FFGUI_TAB`, `FFGUI_OPEN`, `FFGUI_GOAL`, `FFGUI_THEME`, `FFGUI_CUSTOMIZE`, `FFGUI_SETTINGS`, `FFGUI_NODOCK`, `FFGUI_COLLAPSED`, `FFGUI_ENGINE`, `FFGUI_EXPAND`, `FFGUI_ACTION` (`install`, `upscale`, `convert`, `batch`, `subtitles`), `FFGUI_BATCH_DIR`, `FFGUI_GOAL_FRAME`, `FFGUI_ACTION_FRAME`, `FFGUI_CLOSE_FRAME` e `FFGUI_FRAME` si sceglie cosa mostrare e quando. Conviene puntare `XDG_CONFIG_HOME`/`XDG_DATA_HOME` su una cartella temporanea per non toccare le impostazioni reali.

| Pannello | File | Cosa fa |
|---|---|---|
| **Stream** | `ui/stream_panel.rs` | `render_tracks` (lista tracce mostrata con «Tracce») e `render_output` (nome e contenitore d'uscita); lista stream con badge per tipo e abilitazione (**forzata a off** se il contenitore non supporta lo stream), destinazione e contenitore per modalità |
| **Controls** | `ui/controls_panel.rs` | modalità Video/Audio/Image/Sub; renderer **data-driven** `render_param` (slider/choice/checkbox generati dai TOML, con `only_if`); toggle GPU/CPU con codec selector partizionato (4 famiglie GPU + CPU, con disponibilità dalla detection); scala, trim; UI Whisper (installazione venv, traccia audio, modalità, modello, VAD); `render_quality_mode_ui` **condivisa col batch** |
| **Queue** | `ui/queue_panel.rs` | scheda Coda del pannello in basso: accoda/avvia/ferma/svuota; item con stato colorato, retry, riordino, progress; selezione = filtro log per job; **preset utente** salva/carica la configurazione completa |
| **Preview** | `ui/preview_panel.rs` | funzioni usate dalla barra del comando e dalla pagina Converti: comando live in vista **Compatta** (token colorati, segnaposto) o **Esatta** (`.part`, `-progress`, `-loglevel`); **lampeggio dei token cambiati** (900 ms, repaint autolimitato); copia con percorsi reali o con segnaposto; stima dimensione; **validazione live** (gli stessi errori che bloccherebbero l'avvio) |
| **Log** | `ui/log_panel.rs` | scheda Log del pannello in basso (`render_terminal`) e stato della conversione (`render_status`): terminale monospace **virtualizzato** (`show_rows`, regge decine di migliaia di righe), colorazione a cascata di pattern, filtro live, coalescenza delle righe di statistiche (replace in place invece di appendere); progress indeterminata animata quando il progresso non è ancora noto; **rimedi a un click**: catalogo errori noti (NVENC → riprova con CPU, output dir mancante → creala, cover art non supportata → disabilitala, …) che applicano la correzione **e riavviano** |
| **Batch** | `ui/batch_dialog.rs` | due colonne: sorgente (chips estensioni con conteggi), profili per tipo (con editor qualità/codec/contenitore), destinazione (template naming, collision policy); piano live (stato per file: NUOVO/SALTA/SOVRASCRIVI/RINOMINA, escludi/ripristina), riepilogo spazio, esecuzione concorrente (slider paralleli + sessioni GPU, on-error, fallback CPU) |
| **Opzioni avanzate** | `ui/options_panel.rs` | sezione richiudibile condivisa (batch video/audio/immagini e pannello principale): HDR, volume, downmix, lingue (solo batch), metadati, tag, copertina |
| **Confronto / Stima precisa** | `ui/compare_view.rs` | pulsante in Converti e in Upscaling; `preview::compare_points` elabora ~2 s per punto (`pick_points`: uno per quinto del video, `skip_dark` evita il buio) tramite il Runner, quindi annullabile; finestra con miniature, linea prima/dopo, zoom e heatmap (PSNR solo in Converti). `preview::heat_color` colora sia la mappa sia la scala; `write_export` salva i PNG di ogni punto in `<nome>_confronto`, senza mai sovrascrivere. Per l'upscaling il pezzo è tagliato in FFV1 con i colori dichiarati, e intanto gli upscaling in coda aspettano |
| **Strumenti** | `ui/tools_panel.rs` | scheda con taglio, unione, estrai audio, GIF/WebP, miniature/provini, copertina |
| **Settings** | `ui/settings_dialog.rs` | vedi §6.4 e §8 |
| **Upscaling** | `ui/upscale_panel.rs`, `ui/upscale_engines.rs` | vedi §7 |

**Esecuzione della coda** (`spawn_next_queue_items`, `app.rs:1156`): scheduler che avvia job fino a `parallel_jobs`, con **vincolo GPU**: i task GPU vivi non superano `max_gpu_sessions` (il job in eccesso resta pending e riparte al frame successivo). Il `StepKind::FfmpegTemplate` (batch) viene eseguito da un **thread orchestratore** che fa probe → instantiate → qualità → validate → build → run, trasformando tutto in un flusso uniforme di `Event` (con `attach_from` per propagare la cancellazione).

**Più video insieme** (upscaling e sottotitoli): `multi::select` (core) scandisce file o cartella in un thread, saltando i risultati del programma; `upscale_panel::start_multi` accoda uno `StepKind::Upscale` per video con una copia delle opzioni, `start_subtitles_multi` accoda una terna di passaggi per video. `StepKind::exclusive` impedisce due upscaling o due trascrizioni insieme senza fermare i lavori dietro; un upscaling in coda aspetta anche quello singolo della sua pagina.

**Fallback CPU automatico** (`poll_runner_events` in `app.rs`): job GPU fallito + `auto_cpu_fallback` + `looks_like_gpu_failure(logs)` → sostituzione automatica codec/parametri con la controparte CPU e **rimessa in coda** con log `[GPU Fallback]`.

### 6.4 Temi e multi-lingua

**Temi** (`gui/src/ui/theme.rs`): 11 temi — `studio` (default: grafite + indaco), `dark` (egui originale), `light`, `midnight`, `synthwave`, `dracula`, `nord`, `matrix`, `sunset`, `ocean`, `cyberpunk`. Ogni tema è una `Palette` di pochi colori semantici (pannello, superficie, incassato, bordo, widget, hover, accento, testo) trasformata da `build()` in `egui::Visuals` con regole comuni: bordi sottili, accento solo su hover/selezione, angoli arrotondati, ombre morbide. Attenzione: in egui il testo *strong* usa `widgets.active.fg_stroke`, che quindi resta il colore del testo principale; il testo sopra l'accento usa `theme::on_color()` (scuro o bianco in base alla luminanza). `apply_style()` fissa tipografia e spaziature per tutti i temi. Il test `test_every_theme_differs_from_fallback` coglie una voce in `THEMES` senza braccio in `palette()`.

**Componenti** (`gui/src/ui/widgets.rs`): `card`, `section_title`, `step_title` (passaggi numerati), `badge`, `callout`, `primary_button`, `danger_button`, `segmented`, `hint` — usati da tutti i pannelli per una gerarchia visiva uniforme. Aggiunti `subtle_frame` e `list_item` (voce di elenco usata negli Strumenti e nelle Impostazioni). La finestra Impostazioni ha una navigazione a sezioni e salva ogni modifica subito.

**Lingue** (`core/src/i18n.rs`): italiano e inglese in tutto il programma, messaggi del core e log compresi. Le due versioni stanno una accanto all'altra nel codice: `tr("Unisci file", "Join files")` per i testi fissi, `trf!("Uniti {} file", "Joined {} files", n)` per quelli con valori (controllati dal compilatore come `format!`). I testi delle tabelle (etichette e suggerimenti dei TOML, formati, nomi dei profili) restano in italiano nei dati, perché finiscono anche nei preset salvati, e si traducono quando si mostrano con `lookup()` e il dizionario `core/src/i18n_en.toml`; un test fallisce se manca una voce. Un codec aggiunto dall'utente resta nella sua lingua. La lingua è globale (`set_english`, impostata all'avvio e dalle Impostazioni). `gui/src/ui/i18n.rs` contiene ancora il dizionario a chiavi (`app.t("chiave")`) di barra laterale e impostazioni.

**Persistenza**: `settings.theme` e `settings.ui_language` in `AppSettings` con `#[serde(default)]` → i vecchi `settings.json` continuano a funzionare (test `test_settings_backward_compat_theme_language`).

---

## 7. Upscaling (motori opzionali)

Tre motori, scelti nella pagina con `AppSettings.upscale.engine`: **ArtCNN**, **NVIDIA RTX** e **Video2X**. Nessuno è incluso nel programma e nessuno è necessario al resto. Guida per l'utente (installazione su Linux e Windows, uso, problemi): **[GUIDA_UPSCALING.md](GUIDA_UPSCALING.md)**.

Misure su RTX 4070 SUPER, 1080p → 4K, H.265 NVENC `p3`: ArtCNN Veloce 159 fps, NVIDIA Alta 158, NVIDIA Massima 129, ArtCNN Accurata circa 30. Con i primi due il limite è il codificatore video, non il modello. Fedeltà all'originale 4K (VMAF 4K, una clip reale ridotta a 1080p): ArtCNN Nitido 93,8 (Accurata 93,9), NVIDIA Alta 91,3, Massima 90,9, Lanczos 88,5.

### 7.1 ArtCNN e NVIDIA (`engines.rs`)

- **`SourceVideo::from_probe`**: dimensioni come si vedono (rotazione dei telefoni applicata), frequenza esatta come frazione, 10 bit, interlacciamento, proporzioni dei pixel, livelli e colori. I campi nuovi di `MediaStream` (`rotation`, `sample_aspect`, `interlaced`, `frame_rate`, `color_range`) vengono da `probe.rs`.
- **`EngineJob`** costruisce i comandi. `artcnn_commands` ne restituisce una lista in ordine di preferenza:
  1. **tutto su GPU NVIDIA**: `-hwaccel cuda` → `hwupload=derive_device=vulkan` → `libplacebo` con lo shader → `hwupload=derive_device=cuda` → NVENC. I fotogrammi non passano mai dalla memoria di sistema. Si usa solo se la scheda sa decodificare quel formato e non servono rotazione, deinterlacciamento o ritaglio;
  2. **compatibile**: decodifica normale e filtro Vulkan, per qualunque scheda ed encoder.

  `start_first_working` passa al successivo se un comando fallisce **prima** di produrre fotogrammi.
- **3× e 4×**: la rete raddoppia, quindi servono due passaggi `libplacebo`.
- **1× (Rifinisci)**: ArtCNN dimezza l'immagine in 4:4:4, per non perdere altro colore, e la rete la riporta alla misura di partenza. NVIDIA usa i modelli Deblur 12 e Denoise 9 di `QualityLevel`, che vogliono uscita uguale all'ingresso. Il numero sceglie il modello, non la forza: quella è `Strength` (0–1). `NvRefine::Both` li esegue in fila sulla scheda (`VsrJob.passes`), prima la pulizia. Ingrandire e poi ridurre è stato misurato e scartato: cambia quasi nulla.
- **Tracce** (`track_args`): audio copiato se il contenitore lo ammette, altrimenti AAC; sottotitoli secondo `model::subtitle_plan`; font allegati nei MKV; capitoli e metadati. Ciò che non si può conservare compare come nota nella pagina.
- **Colori**: se il sorgente non dichiara la matrice, si scrive quella che i lettori avrebbero usato alla sua risoluzione. Senza, un video in definizione standard ingrandito cambierebbe tinta.
- **Codifica automatica** (`resolve_codec`): `hevc_nvenc`, `hevc_qsv`, `hevc_amf`, altrimenti `libx264`. Qualità Alta/Media/Bassa da `quality::base_quality`.
- **Tetto NVENC**: `-maxrate`/`-bufsize` da `quality::nvenc_max_rate_kbps`, come nelle conversioni normali (vedi §5.7).
- I percorsi degli shader nel filtro passano da `filter_value`, che applica le due riscritture richieste da ffmpeg (nomi con apostrofi, parentesi, due punti).

### 7.2 Il processo NVIDIA (`nvvsr.rs`)

Usa **RTX Video Super Resolution** tramite l'interfaccia C ufficiale dell'SDK Video Effects (header MIT in `NVIDIA-Maxine/Maxine-VFX-SDK`), caricata a richiesta con `libloading`. Niente Python né PyTorch.

- **Processo separato**: il programma lancia sé stesso con `--nvidia-vsr-worker <JSON>` (`run_worker_if_requested` è la prima riga di `main`). Un errore delle librerie o del driver non può chiudere l'interfaccia.
- **Catena**: ffmpeg decodifica (NVDEC se possibile) e scrive fotogrammi grezzi → memoria bloccata → GPU: NV12→RGBA, modello, RGBA→NV12 → ffmpeg codifica e aggiunge le altre tracce dal file originale.
- **`pump`**: lettura, GPU e scrittura in tre thread che si scambiano sempre gli stessi quattro buffer per lato. A fine video la scrittura svuota la coda prima di chiudere; il numero di fotogrammi scritti viene confrontato con quelli elaborati. È generica sul tipo di buffer, così i test la provano senza scheda video.
- **10 bit**: le librerie non leggono il P010, quindi i fotogrammi viaggiano come RGB a 10 bit (`x2bgr10le`) e la conversione la fa ffmpeg (circa 80 fps invece di 158). Con H.264 si resta a 8 bit.
- **Ritmo costante**: i fotogrammi grezzi non portano i tempi, quindi un sorgente a frequenza variabile viene portato a frequenza fissa con `fps=…:start_time=0`, che conserva il sincronismo con l'audio.
- **Annullamento**: `q` su stdin o chiusura della pipe (programma terminato) fermano la decodifica; la catena si svuota e il file parziale resta leggibile.
- **Progresso**: righe nel formato di `ffmpeg -progress`, lette da `ProgressParser::Ffmpeg`.
- Le librerie si caricano tutte prima, con percorso completo e in ordine di dipendenza: così non servono `LD_LIBRARY_PATH` o `PATH`, che erediterebbe anche ffmpeg.

### 7.3 Componenti scaricabili (`components.rs`)

- `Component::ArtCnn` (6 shader, 2,9 MB, da un commit fisso di GitHub) e `Component::NvidiaVsr` (13 librerie su Linux, 11 su Windows; 114 MB da scaricare, 182 MB su disco).
- Le librerie NVIDIA stanno in un pacchetto PyPI da 444 MB: di ogni file si scarica solo il suo tratto compresso con una richiesta HTTP Range e lo si espande qui. Posizioni, dimensioni e **sha256** sono fisse nel codice.
- Download con `curl` (per ArtCNN basta anche `wget`), in una cartella `.parziale`: un'installazione interrotta riprende. La cartella definitiva compare solo quando tutti i file sono verificati.
- Per aggiornare NVIDIA a una versione nuova vanno ricalcolate le tabelle (voci dello zip: inizio dei dati, dimensioni, sha256) e controllati i nomi in `LOAD_ORDER`.

### 7.4 Video2X (`upscaler.rs`)

> **Storico**: fino a dicembre 2026 esisteva anche un motore "Veyra" (Veyra.exe sotto Proton + layer Vulkan `veyra-bridge` con shared memory POSIX). È stato **rimosso**: era instabile su Linux, inutile su Windows e il suo codice `mmap`/`std::os::unix` impediva la compilazione del progetto per Windows. Le impostazioni vecchie (`veyra_dir`, `proton_dir`, `vbridge_layer_dir`, `upscaler_engine`) vengono semplicemente ignorate al caricamento.

[Video2X](https://github.com/k4yt3x/video2x) 6.x è un upscaler/interpolatore AI nativo per **Linux e Windows** (Vulkan). DPC lo lancia come processo esterno: se manca, il pannello mostra come installarlo e il resto del programma funziona normalmente.

- **`Video2xOptions`** (serializzabile, salvata in `AppSettings.video2x` con `#[serde(default)]`): processore, scala, modelli per processore, rumore Real-CUGAN, shader e dimensione libplacebo, modello/moltiplicatore/soglia scena RIFE, GPU Vulkan (`-d`), decodifica HW (`-a`), encoder (`-c`), qualità, preset, `--pix-fmt`, copia audio/sottotitoli, argomenti extra.
- **Tabelle dei vincoli** (dal sorgente di Video2X, `tools/video2x/src/argparse.cpp`): `REALESRGAN_MODELS` / `REALCUGAN_MODELS` con le scale ammesse per modello, `realcugan_noise_levels(model, scale)`, `LIBPLACEBO_SHADERS`, `RIFE_MODELS`.
- **`normalize_options`** riporta le opzioni in uno stato coerente dopo ogni modifica (es. `models-nose` ammette solo 2× e rumore 0; preset dell'encoder ricalcolato quando cambia l'encoder). **`validate_options`** restituisce gli stessi errori che darebbe il binario, mostrati in GUI prima dell'avvio.
- **Encoder**: Video2X non ha `--crf`/`--preset`; la qualità passa con `-e chiave=valore`. `quality_encoder_options` mappa il valore "tipo CRF" per famiglia: x264/x265/SVT-AV1 → `crf=N`; NVENC → `rc=vbr`, `cq=N`; QSV → `global_quality=N`; AMF → `rc=cqp`, `qp_i/qp_p`. I preset di velocità sono per famiglia (`slow`, `p5`, `6`…).
- **libplacebo** accetta solo `-w/-h`: in modalità "fattore" DPC calcola la risoluzione dalle dimensioni del sorgente lette con ffprobe (`Video2xParams.source_size`).
- **`build_video2x_args`** produce la riga completa (verificata da unit test per ogni processore); **`split_args`** divide gli argomenti extra rispettando le virgolette.
- **`start_video2x`**: guardie in ordine — binario disponibile, input esistente, **output ≠ sorgente** (`validate::paths_refer_to_same_file`), dimensioni note per libplacebo-fattore, opzioni valide. Poi runner generico con `ProgressParser::Percent` in un **process group dedicato** (su Unix `killpg` al cancel, così muoiono anche i worker).
- **`video2x_available`**: PATH per i nomi semplici (su Windows prova anche `.exe`), CWD per i percorsi con separatori. **`list_devices`** esegue `video2x --list-devices` per il selettore GPU.
- **Progresso**: barre tqdm/indicatif su stderr ridisegnate con `\r`; `parse_percent_from_line` (runner) è conservativo per evitare falsi positivi.

### 7.5 La pagina (`upscale_panel.rs`, `upscale_engines.rs`)

In alto le **tessere** dei tre motori con lo stato (*Pronto* / *Da installare*). Sotto, per ArtCNN e NVIDIA, il riquadro di installazione (un clic, progresso, comandi manuali da copiare, requisiti mancanti), che si riduce a una riga quando è tutto a posto. Poi video sorgente, ingrandimento e qualità, uscita e codifica, avvio. Con la codifica automatica e un driver NVIDIA presente si parte senza aspettare il rilevamento completo delle schede.

Con **Video2X** i passaggi sono:

1. **Video sorgente** — "Scegli video…", "Usa il file aperto" (quello della scheda File Singolo) o drag & drop sulla finestra mentre la scheda è attiva; ffprobe in background mostra risoluzione, fps, durata e codec.
2. **Cosa vuoi ottenere?** — profili a un clic (`upscaler::PROFILES`): Anime veloce (Real-ESRGAN animevideov3 2×), Anime qualità (Real-CUGAN SE 2× con denoise), Film/video reali (Real-ESRGAN generalv3 4×), Anime in 4K rapido (Anime4K a 3840×2160), Più fluido (RIFE 2× FPS).
3. **Algoritmo** — Real-ESRGAN / Real-CUGAN / Anime4K / RIFE con i soli controlli pertinenti; le scale non supportate dal modello sono disabilitate.
4. **Uscita e codifica** — riepilogo "1280×720 ▶ 2560×1440" (o fps), nome automatico `<nome>_x2.<ext>` (cartella di output predefinita o accanto al sorgente; contenitori diversi da mp4/mkv/mov → mkv), encoder, qualità, velocità, copia tracce; sezione **Avanzate** con GPU ("🔍 Rileva" elenca i dispositivi), decodifica HW, formato pixel, argomenti extra.

**Avvio**: i problemi bloccanti sono elencati sopra il pulsante; durante l'elaborazione barra con % + tempo trascorso/rimanente, **⏹ Ferma**; a fine lavoro "Apri in File Singolo". Il comando esatto è visibile e copiabile; il log è nel pannello (il terminale FFmpeg in basso è nascosto in questa scheda). Gli output incompleti vengono **rinominati `*.partial`**. Le opzioni sono salvate all'avvio dell'elaborazione e alla chiusura dell'app (`Drop for FfGuiApp` ferma anche il processo).

### 7.6 Installazione e problemi comuni

ArtCNN e NVIDIA: vedi [GUIDA_UPSCALING.md](GUIDA_UPSCALING.md). Prova da terminale, con lo stesso codice della pagina:

```bash
cargo run --release -p ffgui-core --bin ffcli -- --install artcnn
```

```bash
cargo run --release -p ffgui-core --bin ffcli -- --upscale in.mp4 out.mkv '{"engine":"nvidia","scale":2}'
```

Video2X:

- Scarica da <https://github.com/k4yt3x/video2x/releases> (Windows: installer o .zip; Linux: AppImage/pacchetto). Se non è nel PATH, nel pannello: **"Scegli eseguibile…"**.
- Serve una GPU con driver **Vulkan**; con più GPU usa "Avanzate → Rileva".
- Equivalente da terminale di un profilo:

```bash
video2x -i in.mp4 -o in_x2.mp4 -p realesrgan -s 2 --realesrgan-model realesr-animevideov3 -c libx264 -e crf=18 -e preset=slow
```

- Barra ferma ma processo vivo → guarda il log: le righe arrivano anche quando la percentuale no.

---

## 8. Impostazioni utente e percorsi sul disco

```
~/.config/ffgui/
├── settings.json          # AppSettings (tutti i campi con default → retrocompatibile)
├── presets/               # preset utente (nome+hash FNV-1a.json)
├── batch_presets/         # preset del batch (regole per tipo, opzioni, esecuzione)
├── calibration.json       # taratura automatica delle stime per encoder
└── codecs/                # override dei codec TOML

~/.local/share/ffgui/
├── upscale/artcnn/        # shader ArtCNN (opzionali)
├── upscale/nvidia-vsr/    # librerie NVIDIA Video Super Resolution (opzionali)
├── whisper/venv/          # venv Python per faster-whisper
└── whisper_run.py         # scritto automaticamente (embedded, solo se cambia)

~/.cache/ffgui/            # file di lavoro, cancellati appena usati (temp_files.rs)
├── sub_audio_*.wav        # audio estratto per Whisper
├── sub_transcribed_*.srt  # trascrizione in attesa di finire nel video
├── sub_burn_safe_*.srt    # copie sicure per il burn-in sottotitoli
└── concat_*.txt           # elenco dei file di un'unione
```

Le impostazioni vengono scritte da più punti (autosave del dialog impostazioni a ogni modifica, pannello Upscaling) — tutte le scritture passano da `Storage::save_settings` con `atomic_write`.

---

## 9. Test

```bash
cargo test --workspace              # tutti
cargo test -p ffgui-core --lib      # solo core
```

Categorie principali:
- **Catalogo**: validazione di tutti i TOML in `codecs/`, preset coerenti, **encoding sintetico reale** (lavfi `testsrc`/`sine`) per ogni codec CPU supportato dalla build;
- **Builder**: ordine posizionale degli argomenti (input_args prima di `-i`), determinismo su build ripetute, patch NVENC, filter_suffix solo sullo stream che codifica;
- **cmdview**: **equivalenza byte-level** con ffmpeg reale (MD5 degli stream con argv compatti vs esatti);
- **Validate**: regole di contenitore, regole TOML when/unless, stessi file, trim;
- **Runner**: gli ultimi log arrivano **prima** dell'evento di fine;
- **Storage**: retrocompatibilità settings (nuovi campi tema/lingua assenti nel JSON vecchio), collisioni nomi preset;
- **Conversioni reali** (`batch.rs`, `preview.rs`, `tools.rs`): nuovi codec in Auto, trasparenza con colore di sfondo, animazioni, sottotitoli per contenitore, lingue, HDR conservato/tone mapping, ProRes Auto e tetto, volume a -16 LUFS misurato con `ebur128`, downmix, tag e copertine, verifica (anche file troncati), SSIM/VMAF, stima a campioni (errore < 35% sul file reale), confronto con heatmap, strumenti rapidi;
- **Video2X**: riga di comando per ogni processore, normalizzazione/validazione dei vincoli modello-scala-rumore, profili validi, argomenti tra virgolette; test d'integrazione (solo Unix) con un finto binario. I test sono serializzati: eseguire uno script appena scritto mentre un altro test fa `fork` dà ETXTBSY (era la causa dei fallimenti intermittenti).

---

## 10. Limiti noti e punti di attenzione

- **Stima output batch**: il piano usa rapporti di efficienza tra codec (senza probe); per un valore affidabile c'è la «Stima precisa» a campioni e la taratura automatica;
- **Loudnorm a un passaggio**: preciso entro ~1 LU; la versione a due passaggi richiederebbe una prima analisi completa del file;
- **HDR**: il programma imposta primarie, trasferimento e matrice BT.2020; i metadati di mastering (MaxCLL, mastering display) li riporta ffmpeg da solo (verificato con ffmpeg 9.1 verso AV1 NVENC e SVT-AV1);
- **Sottotitoli a immagini** (PGS/DVD) non si convertono in testo (servirebbe OCR): verso MP4/WebM si perdono, con un avviso prima di avviare;
- **10 bit sulle schede Intel e AMD**: gli encoder QSV, AMF, VAAPI e Vulkan lavorano a 8 bit;
- **Foto**: data di scatto e altri dati EXIF si conservano solo in PNG;
- **Quirk ffmpeg**: `out_time_ms` è in **microsecondi** nonostante il nome (gestito correttamente nel runner);
- **Pannello preview** con fill hardcoded: resta scuro anche con il tema Light (coerenza visiva parziale, scelta di compromesso).

---

*Per l'uso di tutti i giorni vedi [GUIDA_RAPIDA.md](GUIDA_RAPIDA.md) e [GUIDA_UPSCALING.md](GUIDA_UPSCALING.md).*
