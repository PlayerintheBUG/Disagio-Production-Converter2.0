use ffgui_core::builder::CommandBuilder;
use ffgui_core::catalog::Catalog;
use ffgui_core::model::{Job, OutStream, StreamKind};
use ffgui_core::probe::probe_file;
use ffgui_core::runner::{Event, Runner};
use ffgui_core::validate::validate_job;
use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Stesso processo di elaborazione NVIDIA del programma grafico (per le prove).
    if let Some(code) = ffgui_core::nvvsr::run_worker_if_requested() {
        std::process::exit(code);
    }
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--install") => return install(args.get(2).map(String::as_str).unwrap_or_default()),
        Some("--upscale") if args.len() >= 4 => {
            return upscale(&args[2], &args[3], args.get(4).map(String::as_str).unwrap_or("{}"));
        }
        _ => {}
    }
    if args.len() < 3 {
        eprintln!("Uso: ffcli <input_file> <output_file> [codec: libx265|libx264|copy]");
        eprintln!("     ffcli --install artcnn|nvidia-vsr");
        eprintln!("     ffcli --upscale <input> <output> [opzioni JSON, es. '{{\"engine\":\"nvidia\",\"scale\":2}}']");
        std::process::exit(1);
    }

    let input_path = PathBuf::from(&args[1]);
    let output_path = PathBuf::from(&args[2]);
    let codec_choice = args.get(3).map(|s| s.as_str()).unwrap_or("libx265");

    println!("=== ffgui Core CLI Test Utility ===");
    println!("File di input: {:?}", input_path);
    println!("File di output: {:?}", output_path);

    // 1. Probe input file
    println!("\n[1] Esecuzione probe con ffprobe...");
    let probe_info = probe_file(&input_path)?;
    println!(
        "Formato: {}, Durata: {:.2}s, Stream rilevati: {}",
        probe_info.format_name.as_deref().unwrap_or("sconosciuto"),
        probe_info.duration_s.unwrap_or(0.0),
        probe_info.streams.len()
    );

    for s in &probe_info.streams {
        println!(
            "  - Stream #{}: {:?} ({}) - {}x{} @ {:?} fps / {} canali @ {:?} Hz",
            s.index,
            s.kind,
            s.codec_name.as_deref().unwrap_or("?"),
            s.width.unwrap_or(0),
            s.height.unwrap_or(0),
            s.fps,
            s.channels.unwrap_or(0),
            s.sample_rate
        );
    }

    // 2. Load Catalog
    println!("\n[2] Caricamento catalogo codec...");
    let catalog_dir = Path::new("codecs");
    let catalog = Catalog::load_from_dirs(Some(catalog_dir), None, false)?;
    println!("Codec caricati nel catalogo: {}", catalog.codecs.len());

    // 3. Build Job Model
    println!("\n[3] Creazione del modello Job...");
    let mut job = Job::new(&input_path, &output_path);

    // Map each probe stream
    for s in &probe_info.streams {
        match s.kind {
            StreamKind::Video => {
                if codec_choice == "copy" {
                    job.output.streams.push(OutStream::new_copy(StreamKind::Video, s.index));
                } else {
                    let mut params = HashMap::new();
                    if codec_choice == "libx265" {
                        params.insert("crf".to_string(), serde_json::json!(23));
                        params.insert("preset".to_string(), serde_json::json!("medium"));
                        params.insert("pix_fmt".to_string(), serde_json::json!("yuv420p"));
                    }
                    job.output.streams.push(OutStream::new_encode(
                        StreamKind::Video,
                        s.index,
                        codec_choice,
                        params,
                    ));
                }
            }
            StreamKind::Audio => {
                job.output.streams.push(OutStream::new_copy(StreamKind::Audio, s.index));
            }
            _ => {}
        }
    }

    // 4. Validate
    println!("\n[4] Validazione del modello...");
    let issues = validate_job(&job, &catalog);
    let mut has_errors = false;
    for issue in &issues {
        if issue.is_error() {
            eprintln!("  [ERRORE] {}", issue.message);
            has_errors = true;
        } else {
            println!("  [AVVISO] {}", issue.message);
        }
    }
    if has_errors {
        eprintln!("La validazione ha rilevato errori bloccanti. Arresto.");
        std::process::exit(2);
    }
    println!("Validazione superata senza errori.");

    // 5. Build Command
    println!("\n[5] Generazione argomenti ffmpeg...");
    let cmd_args = CommandBuilder::build(&job, &catalog);
    let preview = CommandBuilder::to_preview_string(&cmd_args);
    println!("Comando generato:\n  {}", preview);

    // 6. Run process
    println!("\n[6] Avvio del processo ffmpeg...");
    let (_controller, rx) = Runner::start_ffmpeg(cmd_args, probe_info.duration_s)?;

    while let Ok(event) = rx.recv() {
        match event {
            Event::Log { line, is_stderr } => {
                if is_stderr {
                    eprintln!("  [log] {}", line);
                } else {
                    println!("  [out] {}", line);
                }
            }
            Event::Progress {
                time_s,
                percent,
                speed,
                fps,
            } => {
                let pct_str = percent.map(|p| format!("{:.1}%", p)).unwrap_or_else(|| "N/A".to_string());
                let spd_str = speed.map(|s| format!("{:.1}x", s)).unwrap_or_else(|| "N/A".to_string());
                let fps_str = fps.map(|f| format!("{:.0}fps", f)).unwrap_or_else(|| "N/A".to_string());
                print!("\r  -> Avanzamento: {} ({:.1}s) | vel: {} | {}", pct_str, time_s, spd_str, fps_str);
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
            Event::Finished { exit_code } => {
                println!("\nProcesso terminato con codice: {}", exit_code);
                if exit_code == 0 {
                    println!("Conversione riuscita!");
                }
            }
            Event::Failed { reason } => {
                eprintln!("\nProcesso fallito: {}", reason);
            }
        }
    }

    Ok(())
}

/// Stampa gli eventi fino alla fine; errore se il lavoro non riesce.
fn follow(rx: std::sync::mpsc::Receiver<Event>) -> Result<(), Box<dyn std::error::Error>> {
    let mut last = -1.0;
    for ev in rx {
        match ev {
            Event::Log { line, .. } => println!("{}", line),
            Event::Progress { percent: Some(p), fps, .. } if p - last >= 10.0 || p >= 100.0 => {
                last = p;
                println!("{:5.1}%  {}", p, fps.map(|f| format!("{:.0} fps", f)).unwrap_or_default());
            }
            Event::Progress { .. } => {}
            Event::Finished { exit_code: 0 } => return Ok(()),
            Event::Finished { exit_code } => return Err(format!("terminato con codice {}", exit_code).into()),
            Event::Failed { reason } => return Err(reason.into()),
        }
    }
    Err("processo interrotto".into())
}

/// Installa un componente opzionale di upscaling.
fn install(id: &str) -> Result<(), Box<dyn std::error::Error>> {
    use ffgui_core::components::{install, Component};
    let c = Component::ALL.into_iter().find(|c| c.id() == id).ok_or("componente sconosciuto: usa artcnn o nvidia-vsr")?;
    follow(install(c)?.1)?;
    println!("Installato in {}", c.dir().display());
    Ok(())
}

/// Upscaling con ArtCNN o NVIDIA (stesso percorso della pagina Upscaling).
fn upscale(input: &str, output: &str, options: &str) -> Result<(), Box<dyn std::error::Error>> {
    use ffgui_core::backends::gpu::GpuBackend;
    use ffgui_core::engines::{normalize, resolve_codec, start, EngineJob, SourceVideo, UpscaleOptions};
    let mut options: UpscaleOptions = serde_json::from_str(options)?;
    normalize(&mut options);
    let probe = probe_file(Path::new(input))?;
    let source = SourceVideo::from_probe(&probe).ok_or("nessuna traccia video")?;
    let gpu = GpuBackend::detect_all("ffmpeg");
    let codec = resolve_codec(&options.codec, |c| gpu.is_encoder_available(c));
    let job = EngineJob { ffmpeg: "ffmpeg".into(), input: input.into(), output: output.into(), probe: &probe, source, options, codec };
    println!("{}", job.preview());
    for n in job.notes() {
        println!("Nota: {}", n);
    }
    let started = std::time::Instant::now();
    follow(start(&job, &env::current_exe()?)?.1)?;
    println!("Fatto in {:.1} s", started.elapsed().as_secs_f64());
    Ok(())
}
