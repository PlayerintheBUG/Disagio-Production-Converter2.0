# ffgui – Interfaccia grafica trasparente per FFmpeg

GUI avanzata e trasparente per **FFmpeg** sviluppata in **Rust** (con motore `core` indipendente e GUI reattiva in `egui`).

Non nasconde FFmpeg: genera i comandi in tempo reale, mostra sempre la riga di comando esatta, valida i parametri prima dell'avvio e visualizza il log e l'avanzamento in streaming come in un terminale.

---

## 🎯 Principi di Design

1. **FFmpeg resta il motore**: La GUI genera argomenti e lancia i processi con stream pipe standard, senza reimplementare nulla.
2. **Trasparenza totale**: Il comando generato è sempre visibile in un campo dedicato, con evidenziazione sintattica dei parametri modificati e pulsante rapido per la copia. I log di FFmpeg appaiono in tempo reale in una console monospace virtualizzata ad alte prestazioni con il comando `$ ffmpeg <args>` come prima riga.
3. **Controllo completo**: Tutti i parametri dei codec (CRF/CQ, preset di velocità, formato colore/pixel, bitrate, ecc.) sono esposti tramite controlli dinamici.
4. **Accelerazione Hardware GPU**: Rilevamento automatico hardware NVENC (NVIDIA), VAAPI (Intel/AMD), QSV (Intel) e AMF (AMD), con supporto completo a codifica AV1 hardware (`av1_nvenc`, `av1_vaapi`, `av1_qsv`, `av1_amf`), commutazione rapida CPU ↔ GPU e decodifica hardware (`-hwaccel auto/cuda/vaapi/qsv`).
5. **Dati al posto del codice (Catalogo TOML)**: I codec vivono in file `.toml` all'interno della cartella `codecs/` (e in `~/.config/ffgui/codecs/`). Aggiungere o modificare un codec o i suoi preset non richiede alcuna ricompilazione!
6. **Upscaling con IA, facoltativo**: ArtCNN (qualsiasi scheda), NVIDIA RTX Video Super Resolution e Video2X, installabili con un clic. Vedi la [guida all'upscaling](https://github.com/PlayerintheBUG/Disagio-Production-Converter2.0/blob/main/GUIDA_UPSCALING.md).
7. **Architettura a due strati**:
   - `ffgui-core`: libreria autonoma (catalog, probe, validate, builder, runner, queue, batch, storage). Testabile al 100% senza aprire alcuna finestra.
   - `ffgui`: applicazione grafica sottile costruita con `egui` / `eframe`.

---

## 🏗 Struttura del Progetto

```
DPC2.0/
├── Cargo.toml                  # Workspace Rust (core + gui)
├── codecs/                     # Definizioni TOML dei codec (dati, non codice!)
│   ├── libx265.toml            # H.265 / HEVC con preset Max, Media, Bassa
│   ├── libx264.toml            # H.264 / AVC
│   ├── libsvtav1.toml          # AV1 SVT (CPU)
│   ├── av1_nvenc.toml          # AV1 NVENC (GPU NVIDIA)
│   ├── av1_vaapi.toml          # AV1 VAAPI (GPU Intel/AMD Linux)
│   ├── hevc_nvenc.toml         # H.265 / HEVC NVENC
│   ├── h264_nvenc.toml         # H.264 / AVC NVENC
│   ├── libopus.toml            # Opus Audio
│   ├── aac.toml                # AAC Audio
│   ├── flac.toml               # FLAC Lossless
│   ├── libmp3lame.toml         # MP3 LAME
│   ├── prores_ks.toml          # Apple ProRes
│   └── libwebp.toml            # WebP Immagine
├── core/                       # Libreria core indipendente
│   ├── src/
│   │   ├── catalog.rs          # Parser TOML, fallback e filtro encoder ffmpeg
│   │   ├── model.rs            # Strutture dati Job, Input, Output, OutStream
│   │   ├── probe.rs            # Analisi stream e metadati tramite ffprobe JSON
│   │   ├── validate.rs         # Validazione a monte (incompatibilità container/filtri/limiti)
│   │   ├── builder.rs          # Modello -> argomenti Vec<String> e stringa preview
│   │   ├── runner.rs           # Process runner, pipe stdout/stderr, progress parsing, kill pulito
│   │   ├── queue.rs            # Coda di lavori (JobQueue) e step pipeline
│   │   ├── batch.rs            # Motore batch: scansione, calcolo CQ, piano live, report
│   │   ├── storage.rs          # Gestione configurazioni XDG, AppSettings e salvataggio preset
│   │   └── backends/
│   │       ├── ffmpeg.rs       # Estrazione audio whisper, muxing sottotitoli ed escape filtri
│   │       ├── gpu.rs          # Rilevamento GPU NVIDIA / VAAPI / QSV / AMF
│   │       └── whisper.rs      # Isolamento venv Python e runner faster-whisper
│   └── src/bin/ffcli.rs        # Tool CLI di verifica e diagnostica automatizzata
├── gui/                        # Interfaccia grafica egui
│   └── src/
│       ├── main.rs             # Avvio, file passati da riga di comando, drag & drop, pagine
│       ├── app.rs              # Stato dell'applicazione, polling eventi, scan batch asincrono
│       └── ui/
│           ├── stream_panel.rs # Selezione file, riepilogo probe e tracce sorgente
│           ├── controls_panel.rs # Controlli dinamici TOML, slider, dropdown, filtri e whisper
│           ├── queue_panel.rs  # Coda di conversione con progress bar aggregata e preset personali
│           ├── preview_panel.rs# Barra comando live, token diff, copia clipboard e validazione
│           ├── log_panel.rs    # Terminale monospace virtualizzato, progress bar indeterminata/percentuale
│           ├── batch_dialog.rs # Pagina a due colonne per conversione batch
│           └── settings_dialog.rs # Finestra impostazioni (GPU sessions, whisper, log level, fallback CPU)
└── tools/
    └── whisper_run.py          # Script standalone per trascrizione con faster-whisper
```

---

## 🚀 Istruzioni d'Uso

### 1. Avviare l'Applicazione
Dalla cartella principale del workspace:
```bash
cargo run --bin ffgui
```
Per compilare la versione ottimizzata finale:
```bash
cargo build --release
```
L'eseguibile compilato si troverà in `target/release/ffgui`.

### 2. Usarlo
Trascina un file nella finestra, scegli una tessera in **Cosa vuoi ottenere** e premi **Converti**. Codec, qualità, tracce e opzioni avanzate stanno in **Personalizza**; una cartella intera si converte dalla pagina **Batch**.

- [Guida rapida](https://github.com/PlayerintheBUG/Disagio-Production-Converter2.0/blob/main/GUIDA_RAPIDA.md): installazione, qualità, Batch, sottotitoli, problemi comuni.
- [Guida all'upscaling](https://github.com/PlayerintheBUG/Disagio-Production-Converter2.0/blob/main/GUIDA_UPSCALING.md): i motori facoltativi per ingrandire i video.
- [Documentazione tecnica](https://github.com/PlayerintheBUG/Disagio-Production-Converter2.0/blob/main/DOCUMENTAZIONE.md): come è fatto il programma.
