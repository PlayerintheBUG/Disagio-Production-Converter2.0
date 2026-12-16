//! Strumenti rapidi: taglio senza ricodifica, unione di file, estrazione dell'audio, video →
//! GIF/WebP animata, miniature/foglio provini, copertina (aggiungi/estrai). Ogni funzione
//! restituisce gli argomenti di ffmpeg (senza il nome del programma), da mettere in coda.

use crate::probe::ProbeResult;
use crate::model::StreamKind;
use std::path::{Path, PathBuf};

fn s(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

fn secs(v: f64) -> String {
    format!("{:.3}", v.max(0.0))
}

/// Taglio senza ricodifica (istantaneo, nessuna perdita). Il punto d'inizio si allinea al
/// fotogramma chiave precedente: con `precise` si ricodifica il video per un taglio esatto.
pub fn trim_args(input: &Path, output: &Path, start: f64, end: f64, precise: bool) -> Vec<String> {
    // Con -ss prima di -i si usa la durata (-t): -to sarebbe relativo all'inizio del taglio.
    let mut a = vec!["-y".into(), "-ss".into(), secs(start), "-t".into(), secs(end - start), "-i".into(), s(input)];
    a.extend(["-map".into(), "0".into()]);
    if precise {
        a.extend(["-c".into(), "copy".into(), "-c:v".into(), "libx264".into(), "-crf".into(), "18".into(), "-preset".into(), "medium".into()]);
    } else {
        a.extend(["-c".into(), "copy".into(), "-avoid_negative_ts".into(), "make_zero".into()]);
    }
    a.push(s(output));
    a
}

/// I file sono unibili senza ricodifica (stessi codec, risoluzione e audio)?
pub fn can_concat_copy(probes: &[ProbeResult]) -> bool {
    let sig = |p: &ProbeResult| {
        let v = p.streams.iter().find(|s| s.kind == StreamKind::Video);
        let a = p.streams.iter().find(|s| s.kind == StreamKind::Audio);
        (
            v.and_then(|v| v.codec_name.clone()),
            v.and_then(|v| v.width),
            v.and_then(|v| v.height),
            v.and_then(|v| v.pix_fmt.clone()),
            a.and_then(|a| a.codec_name.clone()),
            a.and_then(|a| a.sample_rate),
            a.and_then(|a| a.channels),
        )
    };
    match probes.first() {
        None => false,
        Some(first) => {
            let f = sig(first);
            probes.iter().all(|p| sig(p) == f)
        }
    }
}

/// Testo del file elenco per il demuxer concat (apici singoli protetti).
pub fn concat_list(inputs: &[PathBuf]) -> String {
    inputs
        .iter()
        .map(|p| format!("file '{}'\n", s(p).replace('\'', "'\\''")))
        .collect()
}

/// Unione senza ricodifica tramite file elenco.
pub fn concat_copy_args(list_file: &Path, output: &Path) -> Vec<String> {
    vec![
        "-y".into(), "-f".into(), "concat".into(), "-safe".into(), "0".into(), "-i".into(), s(list_file),
        "-map".into(), "0".into(), "-c".into(), "copy".into(), s(output),
    ]
}

/// Unione con ricodifica: porta tutti i video alla risoluzione e fps del primo (con bande se
/// serve) e l'audio a 48 kHz stereo. `with_audio` = tutti i file hanno una traccia audio.
pub fn concat_reencode_args(inputs: &[PathBuf], output: &Path, width: u32, height: u32, fps: f64, has_video: bool, with_audio: bool) -> Vec<String> {
    let mut a: Vec<String> = vec!["-y".into()];
    for i in inputs {
        a.extend(["-i".into(), s(i)]);
    }
    let w = (width / 2 * 2).max(2);
    let h = (height / 2 * 2).max(2);
    let mut graph = String::new();
    let mut labels = String::new();
    for i in 0..inputs.len() {
        if has_video {
            graph.push_str(&format!(
                "[{i}:v:0]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={fps:.3},format=yuv420p[v{i}];"
            ));
            labels.push_str(&format!("[v{i}]"));
        }
        if with_audio {
            graph.push_str(&format!("[{i}:a:0]aresample=48000,aformat=channel_layouts=stereo[a{i}];"));
            labels.push_str(&format!("[a{i}]"));
        }
    }
    graph.push_str(&format!(
        "{labels}concat=n={}:v={}:a={}{}{}",
        inputs.len(),
        has_video as u8,
        with_audio as u8,
        if has_video { "[v]" } else { "" },
        if with_audio { "[a]" } else { "" }
    ));
    a.extend(["-filter_complex".into(), graph]);
    if has_video {
        a.extend(["-map".into(), "[v]".into(), "-c:v".into(), "libx264".into(), "-crf".into(), "20".into(), "-preset".into(), "medium".into()]);
    }
    if with_audio {
        let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let acodec = match ext.as_str() {
            "mp3" => "libmp3lame",
            "flac" => "flac",
            "wav" => "pcm_s16le",
            "opus" | "ogg" => "libopus",
            _ => "aac",
        };
        a.extend(["-map".into(), "[a]".into(), "-c:a".into(), acodec.into()]);
        if acodec == "aac" || acodec == "libopus" {
            a.extend(["-b:a".into(), "192k".into()]);
        }
    }
    a.push(s(output));
    a
}

/// Estensione adatta a contenere senza ricodifica una traccia audio del codec indicato.
pub fn audio_ext_for_codec(codec: &str) -> &'static str {
    match codec {
        "aac" => "m4a",
        "mp3" => "mp3",
        "opus" => "opus",
        "vorbis" => "ogg",
        "flac" => "flac",
        "alac" => "m4a",
        "ac3" => "ac3",
        "eac3" => "eac3",
        c if c.starts_with("pcm_") => "wav",
        _ => "mka",
    }
}

/// Estrai una traccia audio (copia senza perdita).
pub fn extract_audio_args(input: &Path, output: &Path, audio_index: usize) -> Vec<String> {
    vec![
        "-y".into(), "-i".into(), s(input), "-map".into(), format!("0:a:{}", audio_index),
        "-vn".into(), "-c".into(), "copy".into(), s(output),
    ]
}

/// Video → GIF (palette ottimizzata) o WebP animata, secondo l'estensione di uscita.
pub fn gif_args(input: &Path, output: &Path, start: f64, duration: f64, fps: u32, width: u32) -> Vec<String> {
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("gif").to_lowercase();
    let mut a = vec!["-y".into(), "-ss".into(), secs(start), "-t".into(), secs(duration), "-i".into(), s(input)];
    let base = format!("fps={},scale={}:-2:flags=lanczos", fps.clamp(1, 50), width.max(16));
    if ext == "webp" {
        a.extend([
            "-vf".into(), base, "-c:v".into(), "libwebp".into(), "-quality".into(), "75".into(),
            "-loop".into(), "0".into(), "-an".into(),
        ]);
    } else {
        a.extend([
            "-filter_complex".into(),
            format!("[0:v]{},split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle", base),
            "-loop".into(), "0".into(), "-an".into(),
        ]);
    }
    a.push(s(output));
    a
}

/// N miniature distribuite su tutto il video (`pattern` es. `.../miniatura_%03d.jpg`).
pub fn thumbnails_args(input: &Path, pattern: &Path, count: u32, duration: f64, width: u32) -> Vec<String> {
    let rate = count.max(1) as f64 / duration.max(1.0);
    vec![
        "-y".into(), "-i".into(), s(input),
        "-vf".into(), format!("fps={:.6},scale={}:-2", rate, width.max(16)),
        "-frames:v".into(), count.max(1).to_string(), "-q:v".into(), "3".into(), s(pattern),
    ]
}

/// Foglio provini: griglia `cols`×`rows` di fotogrammi in un'unica immagine.
pub fn contact_sheet_args(input: &Path, output: &Path, cols: u32, rows: u32, duration: f64, tile_width: u32) -> Vec<String> {
    let n = (cols * rows).max(1);
    let rate = n as f64 / duration.max(1.0);
    vec![
        "-y".into(), "-i".into(), s(input),
        "-vf".into(), format!("fps={:.6},scale={}:-2,tile={}x{}:padding=4:margin=4", rate, tile_width.max(16), cols, rows),
        "-frames:v".into(), "1".into(), "-q:v".into(), "3".into(), s(output),
    ]
}

/// Aggiungi (o sostituisci) la copertina di un file audio/video senza ricodificare.
pub fn set_cover_args(input: &Path, cover: &Path, output: &Path, probe: &ProbeResult) -> Vec<String> {
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if matches!(ext.as_str(), "mkv" | "mka" | "webm") {
        let mime = if cover.extension().map(|e| e.eq_ignore_ascii_case("png")).unwrap_or(false) { "image/png" } else { "image/jpeg" };
        let fname = if mime == "image/png" { "cover.png" } else { "cover.jpg" };
        return vec![
            "-y".into(), "-i".into(), s(input), "-map".into(), "0".into(), "-map".into(), "-0:v:m:attached_pic?".into(),
            "-c".into(), "copy".into(), "-attach".into(), s(cover),
            "-metadata:s:t".into(), format!("mimetype={}", mime), "-metadata:s:t".into(), format!("filename={}", fname),
            s(output),
        ];
    }
    // Le copertine già presenti si scartano; la nuova è l'ultima traccia video.
    let real_videos = probe.streams.iter().filter(|s| s.kind == StreamKind::Video).count();
    let mut a: Vec<String> = vec!["-y".into(), "-i".into(), s(input), "-i".into(), s(cover)];
    for st in &probe.streams {
        if st.kind != StreamKind::CoverArt {
            a.extend(["-map".into(), format!("0:{}", st.index)]);
        }
    }
    a.extend(["-map".into(), "1:0".into(), "-c".into(), "copy".into()]);
    if ext == "mp3" {
        a.extend(["-id3v2_version".into(), "3".into()]);
    }
    a.extend([format!("-disposition:v:{}", real_videos), "attached_pic".into(), s(output)]);
    a
}

/// Estrai la copertina incorporata.
pub fn extract_cover_args(input: &Path, output: &Path, probe: &ProbeResult) -> Option<Vec<String>> {
    let cover = probe.streams.iter().find(|s| s.kind == StreamKind::CoverArt)?;
    Some(vec![
        "-y".into(), "-i".into(), s(input), "-map".into(), format!("0:{}", cover.index),
        "-c".into(), "copy".into(), "-frames:v".into(), "1".into(), s(output),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn ff(args: &[String]) -> bool {
        Command::new("ffmpeg").args(["-v", "error"]).args(args).status().map(|s| s.success()).unwrap_or(false)
    }
    fn ffs(args: &[&str]) -> bool {
        ff(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn real_quick_tools() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        let mk = |name: &str, size: &str, d: &str| {
            assert!(ffs(&[
                "-y", "-f", "lavfi", "-i", &format!("testsrc=duration={}:size={}:rate=25", d, size),
                "-f", "lavfi", "-i", &format!("sine=duration={}", d),
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "25", "-c:a", "aac", p(name).to_str().unwrap(),
            ]));
        };
        mk("a.mp4", "320x240", "4");
        mk("b.mp4", "320x240", "3");
        mk("c.mp4", "640x360", "2");
        let probe = |n: &str| crate::probe::probe_file(&p(n)).unwrap();

        // Taglio
        assert!(ff(&trim_args(&p("a.mp4"), &p("trim.mp4"), 1.0, 3.0, false)));
        let d = probe("trim.mp4").duration_s.unwrap();
        assert!((d - 2.0).abs() < 0.6, "durata taglio {}", d);

        // Unione senza ricodifica (stessi formati) e con ricodifica (risoluzioni diverse)
        assert!(can_concat_copy(&[probe("a.mp4"), probe("b.mp4")]));
        assert!(!can_concat_copy(&[probe("a.mp4"), probe("c.mp4")]));
        std::fs::write(p("list.txt"), concat_list(&[p("a.mp4"), p("b.mp4")])).unwrap();
        assert!(ff(&concat_copy_args(&p("list.txt"), &p("join.mp4"))));
        assert!((probe("join.mp4").duration_s.unwrap() - 7.0).abs() < 0.5);
        assert!(ff(&concat_reencode_args(&[p("a.mp4"), p("c.mp4")], &p("join2.mp4"), 320, 240, 25.0, true, true)));
        assert!((probe("join2.mp4").duration_s.unwrap() - 6.0).abs() < 0.5);

        // Estrai audio
        assert!(ff(&extract_audio_args(&p("a.mp4"), &p("audio.m4a"), 0)));
        assert_eq!(probe("audio.m4a").audio_streams()[0].codec_name.as_deref(), Some("aac"));

        // GIF e WebP animata
        assert!(ff(&gif_args(&p("a.mp4"), &p("clip.gif"), 0.5, 2.0, 10, 160)));
        assert!(ff(&gif_args(&p("a.mp4"), &p("clip.webp"), 0.5, 2.0, 10, 160)));

        // Miniature e foglio provini
        assert!(ff(&thumbnails_args(&p("a.mp4"), &p("thumb_%02d.jpg"), 4, 4.0, 160)));
        assert!(p("thumb_04.jpg").exists());
        assert!(ff(&contact_sheet_args(&p("a.mp4"), &p("sheet.jpg"), 3, 2, 4.0, 120)));

        // Copertina: aggiungi a M4A ed estrai
        assert!(ffs(&["-y", "-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1", p("cov.jpg").to_str().unwrap()]));
        let pr = probe("audio.m4a");
        assert!(ff(&set_cover_args(&p("audio.m4a"), &p("cov.jpg"), &p("withcover.m4a"), &pr)));
        let wc = probe("withcover.m4a");
        assert!(wc.streams.iter().any(|s| s.kind == StreamKind::CoverArt), "{:?}", wc.streams);
        let args = extract_cover_args(&p("withcover.m4a"), &p("out_cover.jpg"), &wc).unwrap();
        assert!(ff(&args));
        assert!(p("out_cover.jpg").exists());
        // MKV: come allegato
        assert!(ff(&set_cover_args(&p("a.mp4"), &p("cov.jpg"), &p("withcover.mkv"), &probe("a.mp4"))));
    }
}
