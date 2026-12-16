//! Test d'integrazione del motore Video2X.
//!
//! video2x non è una dipendenza: qui usiamo un **binario finto** (script shell)
//! che simula l'output reale di video2x (barre tqdm tipo `50%|█████| 25/50`)
//! per verificare l'intera catena: `start_video2x` → runner → parser percento
//! → eventi `Progress{percent}` / `Log` / `Finished` verso la GUI.
//!
//! Solo Unix: il finto binario è uno script `sh` reso eseguibile con chmod.
#![cfg(unix)]

use ffgui_core::runner::Event;
use ffgui_core::upscaler::{start_video2x, Video2xParams};
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// I test di questo file creano uno script e subito dopo lo eseguono. Se un altro test fa
/// `fork` mentre lo script è ancora aperto in scrittura, il processo figlio eredita il
/// descrittore e l'esecuzione fallisce con ETXTBSY («Text file busy»): era la causa del
/// fallimento intermittente (video2x installato o meno non c'entra, il binario è finto).
/// Serializzare i test elimina la gara.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Avvia il finto video2x riprovando se il kernel segnala ETXTBSY (prudenza in più).
fn start_retry(
    params: &Video2xParams,
) -> (ffgui_core::runner::ProcessController, std::sync::mpsc::Receiver<Event>) {
    let mut last = String::new();
    for _ in 0..20 {
        match start_video2x(params) {
            Ok(r) => return r,
            // Lo script esiste: qualunque errore qui è transitorio (anche il controllo
            // di disponibilità, che esegue `video2x --version`, può incappare in ETXTBSY).
            Err(e) => {
                last = e;
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    panic!("avvio fake video2x: {}", last);
}

/// Crea uno script eseguibile che simula video2x: alcune righe di log e una
/// barra di progresso tqdm, poi exit code configurabile.
fn fake_video2x_script(dir: &std::path::Path, exit_code: i32) -> std::path::PathBuf {
    let path = dir.join("video2x");
    let script = format!(
        "#!/bin/sh\n\
         echo 'Reading input video'\n\
         printf '50%%|█████     | 25/50\\r\\n'\n\
         echo 'Processing frame 25 of 50'\n\
         exit {}\n",
        exit_code
    );
    std::fs::write(&path, script).expect("scrittura fake video2x");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

/// Raccoglie gli eventi fino a un Finished/Failed o timeout.
fn collect_events(rx: std::sync::mpsc::Receiver<Event>, timeout: Duration) -> Vec<Event> {
    let deadline = Instant::now() + timeout;
    let mut events = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            panic!("timeout in attesa di Finished/Failed (eventi ricevuti: {:?})", events);
        }
        match rx.recv_timeout(remaining) {
            Ok(ev) => {
                let done = matches!(ev, Event::Finished { .. } | Event::Failed { .. });
                events.push(ev);
                if done {
                    return events;
                }
            }
            Err(e) => panic!("canale chiuso inattivamente: {:?} (eventi: {:?})", e, events),
        }
    }
}

fn make_params(binary: &std::path::Path, dir: &std::path::Path) -> Video2xParams {
    let input = dir.join("input.mp4");
    std::fs::write(&input, b"video di prova").expect("scrittura input");
    Video2xParams {
        binary: binary.to_string_lossy().into_owned(),
        input,
        output: dir.join("output.mp4"),
        ..Default::default()
    }
}

#[test]
fn test_video2x_end_to_end_fake_binary() {
    let _g = serial();
    let dir = tempfile::tempdir().expect("tempdir");
    let binary = fake_video2x_script(dir.path(), 0);
    let params = make_params(&binary, dir.path());

    let (_ctrl, rx) = start_retry(&params);
    let events = collect_events(rx, Duration::from_secs(30));

    // Deve essere arrivato un Progress con il 50% letto dalla barra tqdm...
    let has_percent = events.iter().any(|ev| matches!(
        ev,
        Event::Progress { percent: Some(p), .. } if (*p - 50.0).abs() < 0.001
    ));
    assert!(has_percent, "manca il Progress al 50%: {:?}", events);

    // ...un log per le righe senza percentuale...
    assert!(
        events.iter().any(|ev| matches!(ev, Event::Log { line, .. } if line.contains("Reading input"))),
        "manca il log: {:?}",
        events
    );

    // ...e il Finished con exit 0.
    assert!(matches!(events.last(), Some(Event::Finished { exit_code: 0 })), "{:?}", events);
}

#[test]
fn test_video2x_fake_binary_failure_exit_code() {
    let _g = serial();
    let dir = tempfile::tempdir().expect("tempdir");
    let binary = fake_video2x_script(dir.path(), 3);
    let params = make_params(&binary, dir.path());

    let (_ctrl, rx) = start_retry(&params);
    let events = collect_events(rx, Duration::from_secs(30));
    assert!(matches!(events.last(), Some(Event::Finished { exit_code: 3 })), "{:?}", events);
}

#[test]
fn test_video2x_start_fails_without_binary() {
    let _g = serial();
    let dir = tempfile::tempdir().expect("tempdir");
    let mut params = make_params(std::path::Path::new("/percorso/inesistente/video2x"), dir.path());
    params.binary = "/percorso/inesistente/video2x".into();
    let err = match start_video2x(&params) {
        Err(e) => e,
        Ok(_) => panic!("deve fallire senza binario"),
    };
    assert!(err.contains("opzionale") || err.contains("OPZIONALE") || err.contains("non trovato"), "{}", err);
}

#[test]
fn test_video2x_start_fails_without_input() {
    let _g = serial();
    let dir = tempfile::tempdir().expect("tempdir");
    let binary = fake_video2x_script(dir.path(), 0);
    let params = Video2xParams {
        binary: binary.to_string_lossy().into_owned(),
        input: dir.path().join("inesistente.mp4"),
        output: dir.path().join("out.mp4"),
        ..Default::default()
    };
    let err = match start_video2x(&params) {
        Err(e) => e,
        Ok(_) => panic!("deve fallire senza input"),
    };
    assert!(err.contains("input"), "{}", err);
}
