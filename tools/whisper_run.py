#!/usr/bin/env python3
"""
whisper_run.py - Runner script for faster-whisper used by ffgui.
Outputs JSON lines for each segment to stdout for live progress tracking,
and writes the final SRT or VTT file.
"""

import argparse
import json
import os
import sys

def _np():
    try:
        import numpy as np
        return np
    except ImportError:
        return None


def load_pcm_wav_16k_mono(path: str):
    """Lettore WAV minimale (senza il modulo `wave` né PyAV): PCM 16 bit a 16 kHz,
    anche in formato WAVE_FORMAT_EXTENSIBLE. Ritorna None se il file è diverso."""
    np = _np()
    if np is None:
        return None
    try:
        with open(path, "rb") as f:
            data = f.read()
    except OSError:
        return None
    if len(data) < 12 or data[0:4] != b"RIFF" or data[8:12] != b"WAVE":
        return None
    pos = 12
    fmt = None
    while pos + 8 <= len(data):
        cid = data[pos:pos + 4]
        size = int.from_bytes(data[pos + 4:pos + 8], "little")
        body = data[pos + 8:pos + 8 + size]
        if cid == b"fmt " and len(body) >= 16:
            tag = int.from_bytes(body[0:2], "little")
            if tag == 0xFFFE and len(body) >= 26:  # EXTENSIBLE: il sottoformato è nel GUID
                tag = int.from_bytes(body[24:26], "little")
            fmt = (tag, int.from_bytes(body[2:4], "little"),
                   int.from_bytes(body[4:8], "little"), int.from_bytes(body[14:16], "little"))
        elif cid == b"data" and fmt is not None:
            tag, channels, rate, bits = fmt
            if tag != 1 or bits != 16 or rate != 16000 or channels < 1:
                return None
            body = body[: len(body) - len(body) % (2 * channels)]
            audio = np.frombuffer(body, dtype="<i2").astype(np.float32) / 32768.0
            if channels > 1:
                audio = audio.reshape(-1, channels).mean(axis=1)
            return audio
        pos += 8 + size + (size & 1)
    return None


def load_with_ffmpeg(path: str):
    """Decodifica qualsiasi file con ffmpeg (16 kHz mono) senza passare da PyAV."""
    np = _np()
    if np is None:
        return None
    import shutil
    import subprocess
    ffmpeg = os.environ.get("FFGUI_FFMPEG") or shutil.which("ffmpeg")
    if not ffmpeg:
        return None
    try:
        out = subprocess.run(
            [ffmpeg, "-v", "error", "-nostdin", "-i", path, "-ac", "1", "-ar", "16000", "-f", "s16le", "-"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    if not out:
        return None
    return np.frombuffer(out[: len(out) - len(out) % 2], dtype="<i2").astype(np.float32) / 32768.0


def apply_pyav_compat_shim():
    """PyAV 19 ha tolto l'argomento `metadata_errors` di av.open, che faster-whisper usa
    ancora: lo si scarta, così anche il percorso di decodifica interno resta utilizzabile."""
    try:
        import av
    except Exception:
        return
    try:
        major = int(str(getattr(av, "__version__", "0")).split(".")[0])
    except ValueError:
        major = 0
    if major < 19 or getattr(av.open, "_ffgui_shim", False):
        return
    original = av.open

    def patched(*args, **kwargs):
        kwargs.pop("metadata_errors", None)
        return original(*args, **kwargs)

    patched._ffgui_shim = True
    av.open = patched


def load_audio(path: str):
    audio = load_pcm_wav_16k_mono(path)
    if audio is None:
        audio = load_with_ffmpeg(path)
    if audio is None:
        sys.stderr.write("Audio non leggibile direttamente: uso il decoder di faster-whisper (PyAV)\n")
        return path
    return audio


def ts(seconds: float, sep: str) -> str:
    ms = int(round(seconds * 1000))
    h, ms = divmod(ms, 3600000)
    m, ms = divmod(ms, 60000)
    s, ms = divmod(ms, 1000)
    return f"{h:02d}:{m:02d}:{s:02d}{sep}{ms:03d}"

def format_timestamp_srt(seconds: float) -> str:
    return ts(seconds, ",")

def format_timestamp_vtt(seconds: float) -> str:
    return ts(seconds, ".")

def write_srt(segments, output_path: str):
    with open(output_path, "w", encoding="utf-8") as f:
        for i, seg in enumerate(segments, start=1):
            start_str = format_timestamp_srt(seg.start)
            end_str = format_timestamp_srt(seg.end)
            f.write(f"{i}\n{start_str} --> {end_str}\n{seg.text.strip()}\n\n")

def write_vtt(segments, output_path: str):
    with open(output_path, "w", encoding="utf-8") as f:
        f.write("WEBVTT\n\n")
        for i, seg in enumerate(segments, start=1):
            start_str = format_timestamp_vtt(seg.start)
            end_str = format_timestamp_vtt(seg.end)
            f.write(f"{i}\n{start_str} --> {end_str}\n{seg.text.strip()}\n\n")

def main():
    parser = argparse.ArgumentParser(description="ffgui faster-whisper runner")
    parser.add_argument("--audio", required=True, help="Path to input audio/wav file")
    parser.add_argument("--output", required=True, help="Path to output subtitle file (.srt or .vtt)")
    parser.add_argument("--model", default="base", help="Model name: tiny, base, small, medium, large-v3")
    parser.add_argument("--language", default=None, help="Language code (e.g. it, en) or auto if omitted")
    parser.add_argument("--device", default="cpu", choices=["cpu", "cuda"], help="Computation device")
    parser.add_argument("--compute-type", default="default", help="Compute type: default, float16, int8, etc.")
    parser.add_argument("--vad", action="store_true", help="Enable Voice Activity Detection filter")
    parser.add_argument("--format", default=None, choices=["srt", "vtt"], help="Output subtitle format")

    args = parser.parse_args()

    if not os.path.exists(args.audio):
        sys.stderr.write(f"Error: audio file does not exist: {args.audio}\n")
        sys.exit(1)

    try:
        from faster_whisper import WhisperModel
    except ImportError:
        sys.stderr.write("faster-whisper is not installed in this environment.\n")
        sys.exit(2)

    compute_type = args.compute_type
    if compute_type == "default":
        compute_type = "float16" if args.device == "cuda" else "int8"

    apply_pyav_compat_shim()

    def load_model(device, ctype):
        sys.stderr.write(f"Caricamento modello '{args.model}' su {device} ({ctype})...\n")
        return WhisperModel(args.model, device=device, compute_type=ctype)

    device = args.device
    try:
        model = load_model(device, compute_type)
    except Exception as e:  # CUDA/cuDNN mancanti o GPU non compatibile
        if device != "cuda":
            raise
        sys.stderr.write(f"GPU non utilizzabile ({e}): passo alla CPU\n")
        device, compute_type = "cpu", "int8"
        model = load_model(device, compute_type)

    lang = args.language if args.language and args.language.lower() != "auto" else None

    audio_input = load_audio(args.audio)

    sys.stderr.write("Inizio trascrizione audio...\n")
    try:
        segments_gen, info = model.transcribe(audio_input, language=lang, vad_filter=args.vad)
    except Exception as e:
        if device != "cuda":
            raise
        # Alcuni errori CUDA (es. libcublas mancante) emergono solo alla prima inferenza.
        sys.stderr.write(f"Errore GPU durante la trascrizione ({e}): riprovo sulla CPU\n")
        device, compute_type = "cpu", "int8"
        model = load_model(device, compute_type)
        segments_gen, info = model.transcribe(audio_input, language=lang, vad_filter=args.vad)

    sys.stderr.write(f"Lingua rilevata: {info.language} (probabilità {info.language_probability:.2f}), durata: {info.duration:.2f}s\n")

    segments_list = []
    for segment in segments_gen:
        segments_list.append(segment)
        # Emit single JSON line for progress tracking
        data = {
            "start": segment.start,
            "end": segment.end,
            "text": segment.text.strip(),
            "total_duration": info.duration,
        }
        print(json.dumps(data), flush=True)

    fmt = args.format
    if not fmt:
        if args.output.lower().endswith(".vtt"):
            fmt = "vtt"
        else:
            fmt = "srt"

    if fmt == "vtt":
        write_vtt(segments_list, args.output)
    else:
        write_srt(segments_list, args.output)

    sys.stderr.write(f"Trascrizione completata con successo: {args.output}\n")

if __name__ == "__main__":
    main()
