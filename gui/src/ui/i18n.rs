//! Supporto multi-lingua per la GUI.
//!
//! La lingua attiva è salvata in `AppSettings.ui_language` ("it" | "en").
//! `t(lang, key)` restituisce la traduzione; chiave mancante → italiano (fallback),
//! chiave assente anche in italiano → la chiave stessa.

pub const LANGUAGES: &[(&str, &str)] = &[("it", "🇮🇹 Italiano"), ("en", "🇬🇧 English")];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    It,
    En,
}

impl Lang {
    /// Normalizza il valore salvato nelle impostazioni.
    pub fn from_setting(s: &str) -> Self {
        match s {
            "en" => Lang::En,
            _ => Lang::It,
        }
    }

    #[allow(dead_code)]
    pub fn id(self) -> &'static str {
        match self {
            Lang::It => "it",
            Lang::En => "en",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Lang::It => "🇮🇹 Italiano",
            Lang::En => "🇬🇧 English",
        }
    }
}

/// Traduzioni delle superfici principali della GUI.
pub fn t(lang: Lang, key: &str) -> &'static str {
    let (it, en): (&str, &str) = match key {
        // Header / tabs
        "app.tagline" => ("– Interfaccia trasparente per FFmpeg", "– A transparent front-end for FFmpeg"),
        "tab.single" => ("🎬 File Singolo", "🎬 Single File"),
        "tab.batch" => ("📁 Conversione Batch", "📁 Batch Conversion"),
        "tab.upscaling" => ("🪄 Upscaling", "🪄 Upscaling"),
        "btn.settings" => ("⚙ Impostazioni", "⚙ Settings"),
        "btn.show_terminal" => ("🖥 Mostra Terminale", "🖥 Show Terminal"),
        "btn.hide_terminal" => ("🖥 Nascondi Terminale", "🖥 Hide Terminal"),

        // Settings dialog
        "settings.title" => ("⚙ Impostazioni Programma", "⚙ Program Settings"),
        "settings.general" => ("Generali & Percorsi", "General & Paths"),
        "settings.appearance" => ("Aspetto & Lingua", "Appearance & Language"),
        // Pannello di upscaling (selettore motore + sezione Video2X)
        "upscale.engine" => ("Motore di upscaling:", "Upscaling engine:"),
        "upscale.engine.veyra" => ("Veyra (Proton/RTX)", "Veyra (Proton/RTX)"),
        "upscale.engine.video2x" => ("Video2X (nativo)", "Video2X (native)"),
        "upscale.busy_hint" => ("⚠ Sessione attiva: fermala prima di cambiare motore", "⚠ Session running: stop it before switching engine"),
        "upscale.browse" => ("📂 Sfoglia…", "📂 Browse…"),
        "upscale.v2x.desc" => (
            "Upscaling AI nativo con Video2X (Real-ESRGAN / Real-CUGAN / libplacebo): non richiede Proton né Veyra. Componente OPZIONALE: senza di esso il programma continua a funzionare normalmente con solo FFmpeg.",
            "Native AI upscaling with Video2X (Real-ESRGAN / Real-CUGAN / libplacebo): no Proton or Veyra needed. OPTIONAL component: without it the program keeps working normally with FFmpeg alone.",
        ),
        "upscale.v2x.binary" => ("Binario video2x:", "video2x binary:"),
        "upscale.v2x.path_default" => ("video2x (nel PATH)", "video2x (in PATH)"),
        "upscale.v2x.available" => ("🟢 Video2X disponibile", "🟢 Video2X available"),
        "upscale.v2x.missing" => (
            "⚪ Video2X non trovato: è opzionale. Installalo da github.com/K4yt3x/video2x (release con AppImage o binario) oppure indica il percorso qui sopra.",
            "⚪ Video2X not found: it is optional. Install it from github.com/K4yt3x/video2x (AppImage or binary release) or point to it above.",
        ),
        "upscale.v2x.pick_video" => ("📁 Scegli video…", "📁 Choose video…"),
        "upscale.v2x.no_video" => ("(nessun video scelto)", "(no video chosen)"),
        "upscale.v2x.processor" => ("Processore:", "Processor:"),
        "upscale.v2x.realesrgan" => ("realesrgan (consigliato)", "realesrgan (recommended)"),
        "upscale.v2x.scale" => ("Fattore di scala:", "Scale factor:"),
        "upscale.v2x.extra" => ("Argomenti extra (opzionali):", "Extra arguments (optional):"),
        "upscale.v2x.extra_hint" => ("es. --verbose", "e.g. --verbose"),
        "upscale.v2x.output" => ("📁 File di uscita…", "📁 Output file…"),
        "upscale.v2x.out_label" => ("Uscita", "Output"),
        "upscale.v2x.exec" => ("⚙ Esecuzione", "⚙ Execution"),
        "upscale.v2x.processing" => ("Elaborazione in corso…", "Processing…"),
        "upscale.v2x.idle" => ("⚪ Nessuna elaborazione in corso", "⚪ Nothing in progress"),
        "upscale.v2x.start" => ("▶ Avvia Video2X", "▶ Start Video2X"),
        "upscale.v2x.stop" => ("⏹ Ferma", "⏹ Stop"),
        "settings.upscaling" => ("Upscaling (opzionale)", "Upscaling (optional)"),
        "settings.upscaling_optional_hint" => (
            "Questi motori sono opzionali: il programma funziona completamente anche con solo FFmpeg. Scegli quale usare per il pannello di upscaling.",
            "These engines are optional: the program works fully with FFmpeg alone. Choose which one the upscaling panel should use.",
        ),
        "settings.upscaler_engine" => ("Motore di upscaling:", "Upscaling engine:"),
        "settings.video2x_binary" => ("Binario video2x:", "video2x binary:"),
        "settings.theme" => ("Tema:", "Theme:"),
        "settings.language" => ("Lingua:", "Language:"),
        "settings.output_dir" => ("Cartella di output predefinita:", "Default output folder:"),
        "settings.browse" => ("📂 Sfoglia...", "📂 Browse..."),
        "settings.output_dir_hint" => ("(predefinita: stessa cartella dell'input)", "(default: same folder as the input)"),
        "settings.ffmpeg_path" => ("Percorso binario ffmpeg:", "ffmpeg binary path:"),
        "settings.ffmpeg_hint" => ("(predefinito: ffmpeg di sistema)", "(default: system ffmpeg)"),
        "settings.ffprobe_path" => ("Percorso binario ffprobe:", "ffprobe binary path:"),
        "settings.ffprobe_hint" => ("(predefinito: ffprobe di sistema)", "(default: system ffprobe)"),
        "settings.log_level" => ("Livello log di FFmpeg (-loglevel):", "FFmpeg log level (-loglevel):"),
        "settings.log_info" => ("Info (consigliato)", "Info (recommended)"),
        "settings.whisper_model" => ("Modello Whisper predefinito:", "Default Whisper model:"),
        "settings.gpu_section" => ("Accelerazione Hardware / GPU", "Hardware Acceleration / GPU"),
        "settings.gpu_toggle" => ("Abilita codifica con GPU hardware (NVENC / VAAPI / QSV / AMF)", "Enable hardware GPU encoding (NVENC / VAAPI / QSV / AMF)"),
        "settings.encoder_priority" => ("Priorità encoder:", "Encoder priority:"),
        "settings.gpu_auto" => ("Automatica", "Automatic"),
        "settings.vaapi_device" => ("Dispositivo VAAPI:", "VAAPI device:"),
        "settings.hwaccel" => ("Decodifica Hardware (-hwaccel):", "Hardware decoding (-hwaccel):"),
        "settings.hwaccel_auto" => ("Automatica (-hwaccel auto, consigliato)", "Automatic (-hwaccel auto, recommended)"),
        "settings.hwaccel_disabled" => ("Disabilitata (solo CPU)", "Disabled (CPU only)"),
        "settings.hwaccel_note" => ("La decodifica automatica sgombera la CPU usando la GPU per leggere i file, con fallback software trasparente.", "Automatic decoding offloads the CPU by using the GPU to read files, with transparent software fallback."),
        "settings.detecting" => ("Verifica encoder GPU in corso...", "Checking GPU encoders..."),
        "settings.detection_title" => ("Disponibilità hardware verificata su questo sistema (test sintetico):", "Hardware availability verified on this system (synthetic test):"),
        "settings.ok" => ("✔ FUNZIONANTE", "✔ WORKING"),
        "settings.unavailable" => ("✖ NON DISPONIBILE", "✖ NOT AVAILABLE"),
        "settings.queue_section" => ("Coda & Concorrenza (Scheduler Parallelo)", "Queue & Concurrency (Parallel Scheduler)"),
        "settings.parallel_jobs" => ("Attività di codifica simultanee in coda:", "Simultaneous encode jobs in queue:"),
        "settings.parallel_hint" => ("Numero massimo di conversioni parallele per sfruttare tutti i core della CPU.", "Maximum number of parallel conversions to use all CPU cores."),
        "settings.max_gpu_sessions" => ("Sessioni GPU simultanee massime:", "Maximum simultaneous GPU sessions:"),
        "settings.sessions_hint" => ("Limita le sessioni GPU simultanee per non saturare la memoria VRAM della scheda video.", "Limits simultaneous GPU sessions to avoid saturating the video card's VRAM."),
        "settings.cpu_fallback" => ("Fallback automatico su CPU se la codifica GPU fallisce", "Automatic CPU fallback if GPU encoding fails"),
        "settings.fallback_hint" => ("Se un'attività con encoder GPU fallisce per memoria o driver, viene automaticamente rieseguita con l'equivalente CPU senza bloccare la coda.", "If a GPU-encoder job fails due to memory or drivers, it is automatically retried on CPU without blocking the queue."),
        "settings.save" => ("💾 Salva Impostazioni", "💾 Save Settings"),
        "settings.close" => ("Chiudi", "Close"),
        "toast.saved" => ("Impostazioni salvate con successo!", "Settings saved successfully!"),
        "toast.save_error" => ("Errore salvataggio impostazioni:", "Error saving settings:"),

        _ => {
            // Chiave non tradotta: nessun testo (evita fughe di costanti sbagliate).
            debug_missing_key(key);
            return "";
        }
    };
    match lang {
        Lang::It => it,
        Lang::En => en,
    }
}

fn debug_missing_key(key: &str) {
    // In debug build rende visibile la chiave mancante nei log; in release è silenzioso.
    #[cfg(debug_assertions)]
    eprintln!("[i18n] chiave mancante: {key}");
    #[cfg(not(debug_assertions))]
    let _ = key;
}
