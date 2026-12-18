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
        "tab.upscaling" => ("✨ Upscaling", "✨ Upscaling"),
        "tab.tools" => ("🔧 Strumenti", "🔧 Tools"),
        "nav.convert" => ("Converti", "Convert"),
        "nav.batch" => ("Batch", "Batch"),
        "nav.tools" => ("Strumenti", "Tools"),
        "nav.upscaling" => ("Upscaling", "Upscaling"),
        "nav.settings" => ("Impostazioni", "Settings"),
        "btn.settings" => ("⚙ Impostazioni", "⚙ Settings"),
        "btn.show_terminal" => ("🖥 Mostra Terminale", "🖥 Show Terminal"),
        "btn.hide_terminal" => ("🖥 Nascondi Terminale", "🖥 Hide Terminal"),

        // Settings dialog
        "settings.title" => ("Impostazioni", "Settings"),
        "settings.general" => ("Generali & Percorsi", "General & Paths"),
        "settings.appearance" => ("Aspetto & Lingua", "Appearance & Language"),
        "upscale.v2x.path_default" => ("video2x (nel PATH)", "video2x (in PATH)"),
        "settings.upscaling" => ("Upscaling (opzionale)", "Upscaling (optional)"),
        "settings.upscaling_optional_hint" => (
            "Video2X è opzionale: il programma funziona completamente anche con solo FFmpeg.",
            "Video2X is optional: the program works fully with FFmpeg alone.",
        ),
        "settings.upscaling_panel_hint" => (
            "Algoritmo, modello, GPU ed encoder si scelgono nella scheda «✨ Upscaling»: le ultime opzioni usate vengono ricordate.",
            "Algorithm, model, GPU and encoder are chosen in the “✨ Upscaling” tab: the last options used are remembered.",
        ),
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
