# 📘 DOCUMENTAZIONE COMPLETA — DPC 2.0 / ffgui

> Guida dettagliata al funzionamento del progetto, alla logica dietro ogni componente e alla documentazione del codice.
> Si riferisce al workspace `core` (ffgui-core) + `gui` (ffgui) + subsystem `veyra-bridge`.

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
6. [La GUI (ffgui)](#6-la-gui-ffgui)
   - [6.1 Ciclo di vita e modello di concorrenza](#61-ciclo-di-vita-e-modello-di-concorrenza)
   - [6.2 Lo stato centrale FfGuiApp](#62-lo-stato-centrale-ffguiapp)
   - [6.3 I pannelli](#63-i-pannelli)
   - [6.4 Temi e multi-lingua](#64-temi-e-multi-lingua)
7. [Il subsystem Veyra (upscaling via Proton)](#7-il-subsystem-veyra-upscaling-via-proton)
   - [7.1 Il problema e la strategia](#71-il-problema-e-la-strategia)
   - [7.2 Il layer Vulkan vbridge_layer.c](#72-il-layer-vulkan-vbridge_layerc)
   - [7.3 I reader: C standalone e Rust integrato](#73-i-reader-c-standalone-e-rust-integrato)
   - [7.4 La sessione (session.rs)](#74-la-sessione-sessionrs)
   - [7.5 Resize, inode e riavvio a parti](#75-resize-inode-e-riavvio-a-parti)
   - [7.6 Pacing del framerate e parti inutili](#76-pacing-del-framerate-e-parti-inutili-fix-del-video-accelerato)
   - [7.7 Video2X — motore alternativo opzionale](#77-video2x--motore-alternativo-opzionale-coresrcupscalerrs)
   - [7.8 Come si usa Video2X (guida pratica)](#78-come-si-usa-video2x-guida-pratica)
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
- **Conversione batch intelligente** — scansione cartelle, profili per tipo di media, qualità adattiva con calcolo del CQ, piano live, esecuzione concorrente con fallback CPU;
- **Upscaling via Veyra** — cattura del video "migliorato" da Veyra.exe (Super Resolution / RTX Video HDR di NVIDIA) in esecuzione sotto Proton, tramite un layer Vulkan che intercetta i frame alla swapchain e li codifica con NVENC lato Linux.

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
│  veyra/: bridge.rs (reader shm)  session.rs (orchestrazione)        │
└───────────────┬────────────────────────────────────────────────────┘
                │ processi figli / pipe / shared memory
┌───────────────▼────────────────────────────────────────────────────┐
│  ffmpeg · ffprobe · python (faster-whisper) · Proton+Veyra.exe     │
│  veyra-bridge/: libvbridge.so (layer Vulkan) · vbridge_reader.c    │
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

# Layer VBridge (serve Vulkan-Headers)
make -C veyra-bridge VULKAN_HEADERS=/percorso/Vulkan-Headers/include
```

- **Workspace**: `Cargo.toml` con `members = ["core", "gui"]`, resolver 2.
- **Dipendenze GUI**: `eframe 0.31`, `rfd 0.15` (dialog nativi), `ffgui-core` (path).
- **Requisiti runtime**: ffmpeg + ffprobe nel PATH (o percorsi custom nelle impostazioni); Python opzionale (Whisper); per Veyra: Proton (CachyOS/GE) + driver NVIDIA.

---

## 4. Il catalogo codec: dati al posto del codice

Tutti i codec vivono in **file TOML** (cartella `codecs/`, 28 file), **embedded nel binario** via `include_str!` in `builtin_codecs.rs` e ridefinibili in cascata. Aggiungere un codec non richiede ricompilazione.

**Ordine di caricamento** (`Catalog::load_default(query_ffmpeg)`, `core/src/catalog.rs`):

1. codec **embedded** (builtin_codecs.rs);
2. cartella `./codecs` della repo;
3. `~/.config/ffgui/codecs` (utente — override per `id`);
4. se `query_ffmpeg`: parsing di `ffmpeg -hide_banner -encoders` (`query_available_ffmpeg_encoders`, `catalog.rs`, parsing posizionale `line.get(7..)`) → i codec non presenti in quella build di ffmpeg vengono **eliminati** dal catalogo.

**Schema TOML** (`CodecDef`, `catalog.rs`):

```toml
id = "hevc_nvenc"          # = identificatore esatto dell'encoder ffmpeg
kind = "video"             # video | audio | image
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

[[preset]]
id = "media"; label = "Media"
values = { cq = 24, preset = "p5" }        # override parziali

[[rule]]
when   = { param = "profile", in = ["4444"] }
unless = { param = "pix_fmt", in = ["yuv444p10le"] }
then   = { warn = "Il profilo 4444 richiede un formato 4:4:4..." }
```

**Meccanismo chiave — `only_if`:** `ParamDef::is_active(params, all_params)` (`catalog.rs`) valuta la condizione contro i parametri correnti (con fallback al default del parametro referenziato). È ciò che rende dinamica la UI: `cq` appare solo con `rc=vbr`, `b_v` solo con `rc=cbr`. `values_equal` (`catalog.rs`) confronta numeri con tolleranza `1e-9` per evitare falsi negativi sui float JSON.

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
7. per stream: `Copy` con filtri → errore; codec nel catalogo; contenitore compatibile; **parametri dentro min/max/choices** (solo se attivi secondo `only_if`); **regole custom del TOML** (`when/unless/then`) — es. ProRes profilo 4444 senza pix_fmt 4:4:4 → warning.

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

### 5.7 batch.rs — motore batch e qualità adattiva

Il modulo più corposo (1975 righe). Quattro aree:

**Classificazione**: `MediaKind::Video/Audio/Image/Other` per estensione (`detect_media_kind`, `batch.rs` — 12 est. video, 10 audio, 14 immagine incluse RAW).

**`QualityMode`**: `Manual` | `Preset(High/Medium/Low)` | `Fixed { param_id, value }` | `Auto { size_cap, use_bpp_probe }` con `SizeCap::Megabytes | PercentReduction`.

**`resolve_quality`** (`batch.rs:139`) — il calcolo del CQ, mappato al parametro giusto per famiglia (`rate_control_param`, `batch.rs:114`: nvenc→`cq`, vaapi→`qp`, qsv→`global_quality`, amf→`qp_i`, altro→`crf`):

- **Fixed**: clamp a `[0, crf_max]` (63 per SVT-AV1, 51 altrove);
- **Preset**: base per famiglia (nvenc/vaapi/qsv 24, svt-av1 28, x265 25, altro 22) ± 4 per tier;
- **Auto — fase 1 (size cap)**: se durata nota → `target_bits = cap·8·1024²` (o `src·(1−pct)·8`), **sottrae i bit audio**, divide per la durata → bitrate video; **neutralizza tutti i rate-control con `Null`** (che sopprime i default TOML nel builder) e imposta `b_v="<N>k"` (+`rc=cbr` per nvenc/amf). Floor di sicurezza 100-200 kbps per codec. Durata ignota → cap non applicabile, ricade sul CQ.
- **Auto — fase 2 (CQ adattivo, algoritmo "Disagio")**: base per famiglia (AV1 28, HEVC 24, H264 20) + quattro delta:
  | fattore | regola | delta |
  |---|---|---|
  | risoluzione dest | ≥4320 / 2160 / 1440 / 1080 / 720 / altro | −6 / −4 / −2 / 0 / +2 / +4 |
  | fps | ≤24 / ≤30 / ≤60 / altro | +1 / 0 / −2 / −4 |
  | profondità | 8 / 10 / 12 bit | 0 / −2 / −3 |
  | complessità (bpp sorgente, opzionale) | <0.05 … <3.0 | +6 … −7 |

  Risultato clampato `[8, max]`, con summary completo nel log (es. `AUTO (CQ 22; base 24, ris -4, fps -2, profondità -2, complessità +6; bpp sorgente 0.42)`).

- **Audio automatico**: `resolve_audio_bitrate` (`batch.rs:409`): Opus/AAC ≈ `canali × 64 kbps` con clamp, MP3 96/192.

**Profili** (`BatchProfile`): `archive_video` (HEVC/MKV), `compatible_video` (H.264/MP4), `default_video_with(gpu_codec)` usa l'encoder GPU **realmente rilevato** (`gpu.rs`), `default_audio` (Opus), `default_image` (JPEG). `describe()` produce righe leggibili + warning di compatibilità.

**Piano live** (`plan_batch`, `batch.rs:951`): walkdir (escludendo **la cartella di destinazione stessa** — niente riconversione dei propri output), sort deterministico, `naming_template` con segnaposto `{nome} {codec} {qualita} {risoluzione} {n}`, **collisioni a tre livelli** (stesso file input → sempre rinominato; collisione su disco o dentro il piano → policy Skip/Rename/Overwrite), stima output per riga (0 / input / cap / 60% euristico) e **spazio libero reale** via `statvfs`/`GetDiskFreeSpaceExW` (`get_available_space_bytes`, `batch.rs:1452`).

**Report**: JSON pretty + CSV (`BatchReport::write_json/write_csv`).

### 5.8 cmdview.rs — la vista umana del comando

`cmdview` **non ricostruisce** il comando: pulisce gli argv reali del builder in `Token { text, kind }` colorati (`build_compact`, `cmdview.rs:330`):
- `-i` + percorso → segnaposto `{INPUT}`, ultimo argomento → `{OUTPUT}.<ext>`;
- specificatori `:v:0` rimossi **solo se sicuro** (un solo stream di quel tipo; le copertine contano come video; `b`/`profile`/`level`… mantengono sempre la lettera);
- `-map` nascosto solo se coincide con la scelta automatica di ffmpeg (serve l'`InputSummary` del probe);
- `to_args()` rigenera argv **eseguibili**.

**Test forte**: equivalenza byte-level con ffmpeg reale — MD5 (`-f md5`) degli stream prodotti con argv esatti vs compatti.

### 5.9 containers.rs e size_estimator.rs

- **containers.rs**: tabella statica `container_caps(ext) → ContainerCaps { video, cover_art, multi_audio, subtitles, attachments }` tarata su ffmpeg 6.1.1 (mkv tutto; mp4 no allegati; webm/avi no cover/subs; opus/ogg no video…). Consumata da **tre** livelli: `model::instantiate`, `validate`, `describe` — difesa in profondità.
- **size_estimator.rs**: `estimate_job_size` stima la dimensione output a bitrate (Copy → bitrate contenitore/euristiche per codec; Encode → parametri espliciti o default per famiglia). Dichiaratamente indicativa: non modella il CRF.

### 5.10 storage.rs — impostazioni e percorsi

- **Percorsi XDG** (fallback relativo): `~/.config/ffgui/` (con `presets/` e `codecs/`), `~/.local/share/ffgui/` (venv Whisper + `whisper_run.py`), `~/.cache/ffgui/`. `ensure_whisper_script` (`storage.rs:200`) scrive lo script Python **embedded** solo se il contenuto differisce (aggiornamento trasparente).
- **`AppSettings`**: tutti i campi con `#[serde(default = …)]` → **retrocompatibilità garantita** (test dedicato su settings.json vecchi). Campi: percorsi binari, log level, modello Whisper, GPU (`gpu_enabled/gpu_mode/vaapi_device/hwaccel_decode/auto_cpu_fallback/max_gpu_sessions/parallel_jobs`), modalità qualità, percorsi Veyra (`veyra_dir/proton_dir/vbridge_layer_dir`), **`theme`** (default `"midnight"`) e **`ui_language`** (default `"it"`).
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
- cinque sorgenti di eventi (probe, GPU, batch scan, whisper setup, task in corsa) più il canale Veyra, gestito nel suo pannello.

### 6.2 Lo stato centrale FfGuiApp

`FfGuiApp` (`gui/src/app.rs:174`) contiene tutto: catalogo, settings, percorsi input/output, `probe_result`, `stream_controls: Vec<StreamControlState>` (allineati agli stream del probe), trim, opzioni sottotitoli, i canali asincroni, `running_tasks: Vec<RunningTask>` (processi vivi con controller e rx), `batch_settings/batch_plan_v2`, `queue: JobQueue`, log globali e per-item, progresso aggregato, stato anteprima comando, preset utente, stato pannello Veyra.

Punti chiave del ciclo di vita:
- `FfGuiApp::new` (`app.rs:254`): carica settings, applica lo stile globale e **il tema salvato** (`theme::apply_theme`), carica catalogo + preset, lancia in background il check Whisper e la **GPU detection**;
- `StreamControlState::new_default` (`app.rs`): video → codec default con **preset pre-applicato**; audio/sottotitoli → `copy` (mai ricodificare senza richiesta). Ogni modifica manuale **stacca il preset** (`selected_preset = None`);
- `set_mode` (`app.rs:402`): al cambio modalità ricalcola quali stream sono abilitati e i codec di default;
- **Output atomico**: ogni conversione scrive su `{stem}.part.{ext}` e rinomina **solo a successo** (`poll_runner_events` in `app.rs`); al fallimento il `.part` viene rimosso — mai file corrotti sul disco.

### 6.3 I pannelli

| Pannello | File | Cosa fa |
|---|---|---|
| **Stream** | `ui/stream_panel.rs` | scelta file, stats probe, lista stream con badge per tipo e abilitazione (**forzata a off** se il contenitore non supporta lo stream), destinazione e contenitore per modalità |
| **Controls** | `ui/controls_panel.rs` | modalità Video/Audio/Image/Sub; renderer **data-driven** `render_param` (slider/choice/checkbox generati dai TOML, con `only_if`); toggle GPU/CPU con codec selector partizionato (4 famiglie GPU + CPU, con disponibilità dalla detection); scala, trim; UI Whisper (installazione venv, traccia audio, modalità, modello, VAD); `render_quality_mode_ui` **condivisa col batch** |
| **Queue** | `ui/queue_panel.rs` | accoda/avvia/ferma/svuota; item con stato colorato, retry, riordino, progress; selezione = filtro log per job; **preset utente** salva/carica la configurazione completa |
| **Preview** | `ui/preview_panel.rs` | comando live in vista **Compatta** (token colorati, segnaposto) o **Esatta** (`.part`, `-progress`, `-loglevel`); **lampeggio dei token cambiati** (900 ms, repaint autolimitato); copia con percorsi reali o con segnaposto; stima dimensione; **validazione live** (gli stessi errori che bloccherebbero l'avvio) |
| **Log** | `ui/log_panel.rs` | terminale monospace **virtualizzato** (`show_rows`, regge decine di migliaia di righe), colorazione a cascata di pattern, filtro live, coalescenza delle righe di statistiche (replace in place invece di appendere); progress indeterminata animata quando il progresso non è ancora noto; **rimedi a un click**: catalogo errori noti (NVENC → riprova con CPU, output dir mancante → creala, cover art non supportata → disabilitala, …) che applicano la correzione **e riavviano** |
| **Batch** | `ui/batch_dialog.rs` | due colonne: sorgente (chips estensioni con conteggi), profili per tipo (con editor qualità/codec/contenitore), destinazione (template naming, collision policy); piano live (stato per file: NUOVO/SALTA/SOVRASCRIVI/RINOMINA, escludi/ripristina), riepilogo spazio, esecuzione concorrente (slider paralleli + sessioni GPU, on-error, fallback CPU) |
| **Settings** | `ui/settings_dialog.rs` | vedi §6.4 e §8 |
| **Upscaling** | `ui/upscale_panel.rs` | vedi §7 |

**Esecuzione della coda** (`spawn_next_queue_items`, `app.rs:1156`): scheduler che avvia job fino a `parallel_jobs`, con **vincolo GPU**: i task GPU vivi non superano `max_gpu_sessions` (il job in eccesso resta pending e riparte al frame successivo). Il `StepKind::FfmpegTemplate` (batch) viene eseguito da un **thread orchestratore** che fa probe → instantiate → qualità → validate → build → run, trasformando tutto in un flusso uniforme di `Event` (con `attach_from` per propagare la cancellazione).

**Fallback CPU automatico** (`poll_runner_events` in `app.rs`): job GPU fallito + `auto_cpu_fallback` + `looks_like_gpu_failure(logs)` → sostituzione automatica codec/parametri con la controparte CPU e **rimessa in coda** con log `[GPU Fallback]`.

### 6.4 Temi e multi-lingua

**Temi** (`gui/src/ui/theme.rs`): 10 preset di `egui::Visuals` — `dark`, `light`, `midnight` (default), `synthwave`, `dracula`, `nord`, `matrix`, `sunset`, `ocean`, `cyberpunk` (notti quasi nere, ciano neon `rgb(0,240,255)` per gli accenti, selezione magenta `rgb(255,42,109)`). Ogni tema ridefinisce `panel_fill`/`window_fill`/sfondi estremi + una palette widget con un **colore accent** (synthwave rosa, matrix verde, cyberpunk ciano…). `apply_theme(ctx, id)` è applicabile **a runtime**; id sconosciuto → fallback `dark()`. Applicato all'avvio da `settings.theme` e live dal selettore nel dialog impostazioni. Il test `test_every_theme_differs_from_dark_fallback` (in `theme.rs`) coglie l'errore classico di aggiungere la voce a `THEMES` senza il braccio in `theme_visuals` — che renderebbe Dark in silenzio, visto che i due non sono collegati a compile-time.

**i18n** (`gui/src/ui/i18n.rs`): dizionario IT/EN in un `match` statico (zero allocazioni, `&'static str`). `Lang::from_setting("en")` → `En`, qualunque altro valore → `It`. Accesso da pannelli: `app.t("chiave")`. Chiave assente → stringa vuota + warning su stderr in debug (evita fughe di costanti sbagliate). Copertura attuale: header, tab, finestra impostazioni, toast di salvataggio — i pannelli di lavoro restano in italiano.

**Persistenza**: `settings.theme` e `settings.ui_language` in `AppSettings` con `#[serde(default)]` → i vecchi `settings.json` continuano a funzionare (test `test_settings_backward_compat_theme_language`).

---

## 7. Il subsystem Veyra (upscaling via Proton)

### 7.1 Il problema e la strategia

Le tecnologie NVIDIA di enhancement video (Super Resolution, NR, **RTX Video HDR**, Frame Generation) esistono solo sulla pipeline Windows, e l'export interno di Veyra non funziona sotto vkd3d-proton (interop D3D12↔NVENC assente).

**Strategia**: lasciare `Veyra.exe` fare tutto il processing sotto Proton, e **intercettare i pixel già migliorati al momento del present**, per codificarli lato Linux con NVENC:

```
Veyra.exe (Proton/DXVK)
  └─ vkQueuePresentKHR ← intercettato da libvbridge.so (layer Vulkan esplicito)
       barrier PRESENT→TRANSFER, vkCmdCopyImageToBuffer su staging host-visible,
       barrier inverso, memcpy nell'anello di shared memory POSIX
              │  (ring buffer: header 4096B + meta 64B/slot + dati, sync lock-free)
              ▼
      reader (BridgeReader in core/src/veyra/bridge.rs)
       passthrough BGRA/RGBA/x2rgb10, oppure scRGB fp16 → P010 (HDR)
              ▼  rawvideo su pipe
      ffmpeg -f rawvideo -c:v hevc_nvenc  ──►  output.mkv
```

### 7.2 Il layer Vulkan `vbridge_layer.c`

Layer **esplicito** `VK_LAYER_VBridge_present` (manifest `VkLayer_vbridge.json`, `library_path` relativo → attivato con `VK_LAYER_PATH` + `VK_INSTANCE_LAYERS`). Ogni hook chiama **sempre** la funzione next: il comportamento di Veyra non viene alterato.

Hook essenziali:
- `vb_CreateInstance` (`vbridge_layer.c:457`): cammina la `VK_LAYER_LINK_INFO`, salva `g_next_gipa`/`g_instance`;
- `vb_CreateDevice` (`:476`): risolve tutti i puntatori next via `vkGetDeviceProcAddr` (macro `VB_GDPA`);
- `vb_CreateSwapchainKHR` (`:497`): **orringa `VK_IMAGE_USAGE_TRANSFER_SRC_BIT`** a `imageUsage` — senza quel flag `vkCmdCopyImageToBuffer` sulle swapchain image è illegale. È il punto che rende possibile la cattura;
- `vb_QueuePresentKHR` (`:602`): per ogni swapchain presentata → `vb_publish`.

**Copia del frame** (`vb_copy_frame`, `:403`, sincrona sul thread di present): barrier `PRESENT_SRC → TRANSFER_SRC`, `CmdCopyImageToBuffer` su uno dei 2 buffer di staging host-visible (ping-pong `rotating++ & 1`), barrier di ritorno, `QueueSubmit` + `WaitForFences` con **timeout 250 ms** (rileva GPU hang senza bloccare per sempre), infine `memcpy` nello slot della shm. Costo: ~1-3 ms/frame.

**Due workaround winevulkan indispensabili**:
1. **Registro globale swapchain** `g_scs` (`:135`): sotto winevulkan gli handle di coda/swapchain si condividono tra device, quindi un lookup per-device trova il device sbagliato → lista globale con campo `owner` e risoluzione a tre gradi (owner della swapchain → device proprietario della coda → primo device);
2. **`vkGetPhysicalDeviceMemoryProperties` non passa dal device dispatch** → risolta via catena dell'**istanza** (`g_next_gipa(g_instance, …)`, `:340`).

**Fence create già segnalate** (`VK_FENCE_CREATE_SIGNALED_BIT`, `:383`): senza, il primo `WaitForFences` su una fence mai sottomessa causa deadlock al primo present.

**Formati** (fourcc, contratto condiviso col reader): `1=BGRA8`, `2=RGBA8`, `3=RGBA16F` (scRGB HDR, 1.0 = 80 nit), `4=A2R10G10B10` (HDR10 PQ).

### 7.3 I reader: C standalone e Rust integrato

Due implementazioni dello stesso protocollo di lettura:

- **`vbridge_reader.c`** (standalone, usato dallo script `veyra-capture.fish` per debug/CLI): polla i seq atomici (`usleep(200)` + `ACQUIRE`); se il writer ha sorpassato il reader → **resync al frame più recente** (frame skipping invece di stallo). Per l'HDR scRGB implementa la conversione a P010 **multithread** (fino a 16 pthread).
- **`BridgeReader` in `core/src/veyra/bridge.rs`** (in-process, usato dalla GUI): stessa logica single-threaded; il layout dell'header è **verificato a compile-time** con assert su size/offset (`bridge.rs:86`) — garanzia che il contratto col layer C non possa degradare silenziosamente.

**Conversione scRGB → P010** (`convert_scrgb_to_p010`, `bridge.rs:371`): `half_to_float` manuale (con test di regresso), scRGB→lineare (1.0 = 80 nit → scala 10000, negativi clampati — scRGB ammette negativi fuori gamut), OETF **PQ ST 2084 precomputata in LUT 4096**, matrice BT.2020 non-constant-luminance applicata sui canali PQ, croma 4:2:0 mediata 2×2 nel dominio PQ, output P010 little-endian. Test di riferimento: bianco scRGB → Y ≈ 490 (limit range), chroma 512.

Il reader espone anche `write_seq()` / `dropped()` per il progress in GUI, e l'errore sentinella **`SHM_RECREATED`** (vedi §7.5).

### 7.4 La sessione (`core/src/veyra/session.rs`)

`veyra::start(StartParams, tx)` avvia un thread dedicato (`run_session`, `session.rs:145`) che:

1. **Prepara l'ambiente Proton** (calco del launcher verificato): `STEAM_COMPAT_DATA_PATH`, `PROTON_ENABLE_NVAPI=1`, e — punto delicato — `WINEDLLOVERRIDES="dxgi=n;d3d12=n;d3d11=n;nvapi64=n;nvcuda=n,b;…"`: disabilita le DLL native che turherebbero la pipeline (bypass dell'export NVENC interno di Veyra). Per Proton CachyOS: `PROTON_NVIDIA_LIBS=1`. Poi l'**iniezione del layer**: `VBRIDGE_ENABLE=1`, `VBRIDGE_SHM=/veyra-dpc-{pid}`, `VK_LAYER_PATH=<layer_dir>`, `VK_INSTANCE_LAYERS=VK_LAYER_VBridge_present`.
2. **Cattura il log di Veyra+layer** su `<output>.veyra.log` — senza, un layer che non si attacca è indistinguibile da un bridge muto.
3. **Audio opzionale**: `pw-record` sul monitor del sink PipeWire → `.wav` separato.
4. **Attende il bridge** (timeout 300 s — Veyra a freddo con ProtonFixes/NGX/shader cache può superare i 2 minuti prima del primo present) con log di battito ogni 30 s.
5. **Lancia ffmpeg**: `-f rawvideo -pixel_format <fmt> -video_size WxH -framerate <fps> -i pipe:0 -c:v hevc_nvenc -preset p5 -rc vbr -cq <cq>` + tag HDR (`main10`, `bt2020`, `smpte2084`) se il formato è HDR. Poi pompa i frame: `reader.next_frame()` → `write_all` su stdin di ffmpeg, con progress verso la GUI ogni 500 ms.

**Eventi verso la GUI** (`VeyraEvent`): `Log`, `BridgeReady{width, height, format, slots}`, `Progress{frames, dropped}`, `Finished{exit_code}`, `Failed{reason}`. Il pannello `upscale_panel.rs` li consuma e offre: avvio, **"Ferma codifica (finalizza il file)"** (`stop_encoding()` — ferma cattura+encode lasciando Veyra aperto) e **"Chiudi Veyra"** (`cancel()` — uccide anche i processi figli).

### 7.5 Resize, inode e riavvio a parti

Meccanismo elegante che trasforma un potenziale crash in una feature:

1. Ridimensionare la finestra di Veyra (o cambiare aspect ratio) fa **ricreare la swapchain**;
2. il layer rileva la nuova geometria in `vb_publish` e **ricrea la shm** con `shm_unlink` + `shm_open(O_CREAT|O_EXCL)` → per forza di cose un **nuovo inode**;
3. il `BridgeReader`, mentre attende frame, rifà `stat()` sul path ogni 500 ms e confronta `dev/ino` con quelli mappati (`shm_recreated`, `bridge.rs:218`) → se cambiato, ritorna `SHM_RECREATED`;
4. `run_session` gestisce l'evento: finalizza pulitamente il file corrente (chiude lo stdin → ffmpeg scrive il trailer), riapre un reader sulla nuova shm, e riparte su un **file nuovo**: `out.mkv` → `out-parte2.mkv` (a risoluzione diversa).

Risultato: un resize a metà registrazione **non distrugge il lavoro fatto** — produce una serie di file, ognuno coerente alla geometria della sua finestra. La GUI avverte comunque che la cattura segue la **dimensione della finestra**, non del video: per la risoluzione piena serve fullscreen (warning sotto 720p).

### 7.6 Pacing del framerate, drift e parti inutili (fix del "video accelerato")

La prima versione pompare i frame a ffmpeg *appena arrivavano*: ma il bridge consegna un frame **ogni volta che Veyra ne presenta uno nuovo**, a un ritmo non costante (anche migliaia al secondo su scene in movimento, zero su scene ferme). Con `-framerate` fisso su `rawvideo` ogni pausa senza frame diventa un "buco" temporale → **il video risultava accorciato/accelerato** e i frame persi per overflow dell'anello (`resync` a `latest` in `bridge.rs`) spostavano in avanti la cattura.

La versione attuale (in `session.rs`, loop di cattura) fa **pacing**:

1. **Ancoraggio**: si attende il *primo* frame del bridge (`next_frame_timeout`, senza scrivere nulla) e si fissa l'istante `t₀`.
2. **Un tick per frame target**: ogni `1/fps` secondi si scrive a ffmpeg l'*ultimo* frame catturato nel frattempo (drain fino al target con `next_frame_timeout`, che attende fino alla deadline senza sforare).
3. **Duplicazione**: se in un tick non ne arriva nessuno si duplica il frame precedente — costo zero, durata reale preservata, niente buchi.
4. **Recupero del drift**: se l'encoder va lento (write bloccanti, conversione CPU pesante) e il pacing resta indietro rispetto ai tick attesi, i tick mancanti vengono riempiti con duplicati finché il ritardo ≤ 5 s (log visibile "encoder in ritardo di N tick"); oltre, si ri-ancora per non generare minuti di freeze (con log che quantifica l'accorciamento).

`bridge.rs` espone ora `next_frame_timeout(out, cancel, max_wait)` che restituisce `Ok(None)` alla scadenza: `next_frame()` resta come wrapper ad attesa illimitata. **Dettaglio critico** (regressione trovata in review e corretta): il check del resize (`shm_recreated`) usa il campo persistente `last_shm_check` invece di un `Instant` locale alla chiamata — con attese da pacing (≤ 41 ms a 24 fps) una variabile locale non arriva mai ai 500 ms e il resize passerebbe inosservato → video congelato all'infinito. Inoltre la copia del frame da mmap viene **rivestificata** (`slot_seq >= seq+1`): se il layer ha riscritto lo slot durante la copia (frame strappato), il tick viene scartato e risincronizzato al presente. Alla (ri)apertura, `next_seq` parte da `write_seq()` così i frame non vengono letti in ordine di rotazione dell'anello.

A fine sessione entra in gioco la **pulizia e ricomposizione delle parti** (`MIN_VALID_FRAMES = 5`):

- le parti con meno di 5 frame — l'artefatto classico di un resize avvenuto subito dopo l'avvio — vengono eliminate (con log dell'eventuale fallimento);
- le parti valide con la **stessa geometria** vengono ricomposte in un unico file con il demuxer concat di ffmpeg (`-c copy`, senza ricodifica — `concat_parts` in `session.rs`), scrivendo prima su un file temporaneo per non distruggere mai l'output principale;
- geometrie diverse → le parti restano file separati con log esplicito (unirle richiederebbe una ricodifica);
- se l'output principale è junk, una parte valida ne prende il posto.

L'encoder ffmpeg è registrato nel campo `encoder` di `SessionHandle`: così `cancel()` lo può uccidere anche quando il thread di sessione è bloccato in `write_all` su una pipe morta (il kill rompe la pipe, il write fallisce e il loop si sblocca). Un exit != 0 di ffmpeg non dovuto a uno stop volontario viene segnalato come `Failed`. I drop dei frame vengono **accumulati tra i reader** (non azzerati al resize).

### 7.7 Video2X — motore alternativo opzionale (`core/src/upscaler.rs`)

Veyra richiede Proton, il layer Vulkan e una GPU NVIDIA: un ecosistema fragile. Il **secondo motore** di upscaling usa [Video2X](https://github.com/K4yt3x/video2x), upscaler AI nativo per Linux (Real-ESRGAN / Real-CUGAN / libplacebo), senza Proton né Veyra.

- `Video2xParams`: binario (PATH o percorso impostato), input, output, processore, scala (2–4× nel pannello GUI; il core accetta qualsiasi valore > 1), argomenti extra; `build_video2x_args` produce `-i/-o/-p/-s` (verificato da unit test, inclusi i rami di omissione).
- `start_video2x`: guardie in ordine — binario disponibile, input esistente, **output ≠ sorgente** (stessa regola del resto del progetto: `validate::paths_refer_to_same_file`; senza questo guard video2x troncherebbe il video originale).
- `video2x_available`: PATH per i soli nomi semplici; un percorso **con separatori** (anche relativo, `./tools/video2x`) viene risolto rispetto al CWD, come farebbe `Command::new`.
- Il binario viene lanciato tramite il runner generico con `ProgressParser::Percent` e in un **process group dedicato** (`Command::process_group(0)`): il pulsante ⏹ Ferma fa `killpg` e portarsi dietro anche i worker spawnati da video2x, che altrimenti resterebbero orfani attivi.
- **Progresso**: video2x usa barre tqdm/indicatif su **stderr** ridisegnate con `\r` (senza newline fino a fine job). Il parser Percent usa quindi lo stesso spezzatore `\r`/`\n` di ffmpeg (`for_each_line_cr_aware` in `runner.rs`, UTF-8 lossy) su **entrambi** gli stream, e la funzione `parse_percent_from_line` è conservativa per evitare falsi positivi: accetta solo (1) barre tqdm `NN%|`, (2) righe con parola "progress", (3) righe composte *solo* da una percentuale — "model loaded 100%" resta un log e non fa ballare la barra.
- `not_found_message` spiega che è **opzionale** e come installarlo.

Il motore si sceglie con i radio **"Veyra (Proton/RTX)" | "Video2X (nativo)"** in cima al pannello di upscaling (persistito in `AppSettings.upscaler_engine`, default `veyra`) e anche nella sezione **"Upscaling (opzionale)"** delle impostazioni, che contiene pure il percorso del binario (`video2x_path`). Il valore letto dal disco viene **normalizzato** (`Storage::normalize_upscaler_engine`: trim + minuscole, valori sconosciuti → `veyra`). I radio sono **disabilitati mentre una sessione è attiva** (cambiare motore nasconderebbe i controlli di stop) e la **tab dell'upscaling mostra sempre il motore attivo** (`main.rs`: "🪄 Upscaling · Veyra" o "· Video2X"). Il pannello Video2X condivide la scelta del video (`upscale_input`) ma ha stato, log e progresso propri; `video2x_available` è messo in cache (path → esito) per non scandire il PATH a ogni frame.

**Regola di architettura**: Veyra, Video2X e Whisper sono tutti componenti *opzionali*. Le uniche dipendenze fondamentali del programma restano FFmpeg/FFprobe; ogni motore extra, se assente, degrada a un messaggio chiaro senza bloccare il resto dell'app. Alla chiusura dell'app, `Drop for FfGuiApp` (`main.rs`) ferma le sessioni attive per non lasciare processi orfani. Gli output incompleti (annullati o terminati con errore) vengono **rinominati `*.partial`** con log + toast, per non confonderli con elaborazioni finite.

### 7.8 Come si usa Video2X (guida pratica)

**1. Installazione (una volta sola, opzionale)**

- Scarica la release da <https://github.com/K4yt3x/video2x/releases> (pacchetto Linux: `video2x-<ver>-linux-x86_64.tar.gz` con binario + modelli).
- Scompatta dove vuoi, ad esempio `~/opt/video2x/`, e rendi eseguibile il binario: `chmod +x video2x`.
- Oppure mettilo nel `PATH` (es. `~/.local/bin/`) e non devi configurare nulla.
- Dipendenze interne: video2x porta con sé i modelli; ha bisogno di una GPU con driver Vulkan (o CPU per libplacebo) — nessuna dipendenza aggiuntiva per il resto di DPC.

**2. Configurazione in DPC**

- Pannello 🪄 Upscaling → radio **Video2X (nativo)** in cima (oppure ⚙ Impostazioni → sezione "Upscaling (opzionale)").
- Se non è nel PATH: **"Binario video2x:" → Sfoglia…** e punta al binario (o AppImage). La label passa a "🟢 Video2X disponibile".

**3. Uso dalla GUI**

1. "📁 Scegli video…" → il sorgente (il campo è condiviso con Veyra: si chiama `upscale_input`).
2. Opzionalmente "📁 File di uscita…": altrimenti viene usato `<input>-upscaled.<ext>` accanto al sorgente. **L'uscita non può coincidere con il sorgente** (errore bloccante, protegge l'originale).
3. Scegli il **processore** (`realesrgan` consigliato per qualità/giù bilanciato; `realcugan` per anime/disegni; `libplacebo` per upscale "classico" via shader), il **fattore di scala** (2×–4×) ed eventuali **argomenti extra** (verbatim al binario, es. `--verbose`).
4. **▶ Avvia Video2X**: la barra mostra il progresso letto dalle barre tqdm; il log sotto mostra l'output completo. **⏹ Ferma** interrompe l'intero process group; un output incompleto viene rinominato `*.partial`.
5. Nota: Video2X usa i modelli a seconda dell'impostazione nel suo file YAML/config (`~/.config/video2x/video2x.yaml`): i preset di DPC selezionano solo il processore, i parametri fine restano al tool.

**4. Equivalente da terminale** (cosa fa DPC, per debug):

```bash
video2x -i input.mp4 -o output-upscaled.mp4 -p realesrgan -s 2
```

**5. Risoluzione dei problemi**

- *"Video2X non trovato"* → componente opzionale: installalo o imposta il percorso; il resto del programma funziona comunque.
- Spawn fallito su un file "disponibile" → verifica il bit eseguibile (`chmod +x`) e che l'AppImage abbia i suoi FUSE.
- Errore al primo avvio con `-s` → alcune versioni 6.x collocano il fattore di scala nel file YAML per-processore: rimuovi lo scala dal pannello (lascia 2) e configuralo nel YAML, oppure passa gli argomenti corretti nel campo "Argomenti extra".
- Processo apparentemente vivo ma barra ferma → guarda il log nel pannello: i log arrivano anche quando la percentuale no (righe senza pattern riconosciuti).

---

## 8. Impostazioni utente e percorsi sul disco

```
~/.config/ffgui/
├── settings.json          # AppSettings (tutti i campi con default → retrocompatibile)
├── presets/               # preset utente (nome+hash FNV-1a.json)
└── codecs/                # override dei codec TOML

~/.local/share/ffgui/
├── whisper/venv/          # venv Python per faster-whisper
└── whisper_run.py         # scritto automaticamente (embedded, solo se cambia)

~/.cache/ffgui/
└── sub_burn_safe_*.srt    # copie sicure per il burn-in sottotitoli
```

Le impostazioni vengono scritte da più punti (autosave del dialog impostazioni a ogni modifica, bottone Salva, pannello Veyra) — tutte le scritture passano da `Storage::save_settings` con `atomic_write`.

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
- **Veyra**: conversione scRGB→P010 (`half_to_float`, bianco → Y 490 / chroma 512), layout header.

---

## 10. Limiti noti e punti di attenzione

- **Cattura Veyra sincrona** (~1-3 ms/frame sul thread di present): per 4K120 + Frame Generation servirebbe staging asincrono con thread dedicato;
- **Nessun timestamp** nei frame catturati: ffmpeg deduce il timing da `--fps`; con Frame Generation la cadence irregolare può richiedere `-fps_mode cfr`;
- **Croma mediata nel dominio PQ** con matrice non-CL: fedele alla pipeline ffmpeg/zimg, ma non è un resampling lineare-ottico;
- **Layout shm triplicato** (layer C, reader C, Rust): il Rust è protetto da assert compile-time, gli altri due per convenzione — modificarne uno richiede aggiornare tutti;
- **Stima output batch**: euristica fissa al 60% dell'input nel piano (non dipende dal codec); `size_estimator` non modella il CRF;
- **i18n parziale**: la "cornice" (header/tab/impostazioni) è tradotta, i pannelli di lavoro sono ancora in italiano;
- **Quirk ffmpeg**: `out_time_ms` è in **microsecondi** nonostante il nome (gestito correttamente nel runner);
- **Pannello preview** con fill hardcoded: resta scuro anche con il tema Light (coerenza visiva parziale, scelta di compromesso).

---

*Documento generato dall'analisi del codice (branch `vibe/gui-themes-i18n`, stato del workspace a `250eb7c` + subsystem veyra-bridge della PR #3). Per la guida utente rapida vedi `README.md` e `GUIDA_RAPIDA.md`.*
