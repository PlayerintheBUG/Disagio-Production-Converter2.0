#!/usr/bin/env bash
# veyra-capture.sh - run Veyra under Proton with the VBridge Vulkan layer and
# encode the captured stream with NVENC on the Linux side.
#
# Usage:
#   ./scripts/veyra-capture.sh                         # playback + capture (shm only, no file)
#   ./scripts/veyra-capture.sh --record out.mp4        # capture + encode HEVC NVENC
#   ./scripts/veyra-capture.sh --record out.mp4 --fps 120 --audio
set -euo pipefail

APP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BRIDGE_DIR="$APP_DIR"
RECORD_OUT=""
FPS=60
AUDIO=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --record) RECORD_OUT="$2"; shift 2 ;;
        --fps) FPS="$2"; shift 2 ;;
        --audio) AUDIO=1; shift ;;
        -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
        *) echo "argomento sconosciuto: $1" >&2; exit 1 ;;
    esac
done

# ---- Proton discovery (from the verified Veyra.sh) -------------------------
PROTON_DIR=""
for candidate in \
    "/usr/share/steam/compatibilitytools.d/proton-cachyos-slr" \
    "$HOME/.local/share/Steam/compatibilitytools.d/Proton-CachyOS Latest" \
    "$HOME/.local/share/Steam/compatibilitytools.d/GE-Proton11-7-x86_64"
do
    if [[ -x "$candidate/proton" ]]; then
        PROTON_DIR="$candidate"
        break
    fi
done
if [[ -z "$PROTON_DIR" ]]; then
    echo "Errore: nessuna installazione di Proton trovata." >&2
    exit 1
fi
echo "Proton in uso: $PROTON_DIR"

export STEAM_COMPAT_DATA_PATH="${XDG_DATA_HOME:-$HOME/.local/share}/veyra-prefix"
export STEAM_COMPAT_CLIENT_INSTALL_PATH="$HOME/.local/share/Steam"
mkdir -p "$STEAM_COMPAT_DATA_PATH"

export PROTON_ENABLE_NVAPI=1
if [[ "$PROTON_DIR" == *cachyos* ]]; then
    export PROTON_NVIDIA_LIBS=1
    export PROTON_NVIDIA_LIBS_NO_32BIT=1
fi
export WINEDLLOVERRIDES="dxgi=n;d3d12=n;d3d12core=n;d3d11=n;nvapi64=n;nvofapi64=n;nvcuda=n,b;nvencodeapi64=n"

# ---- VBridge layer injection -----------------------------------------------
SHM_NAME="/veyra-bridge-$$"
WORKDIR="$(mktemp -d /tmp/veyra-bridge.XXXXXX)"
export VBRIDGE_ENABLE=1
export VBRIDGE_SHM="$SHM_NAME"
export VBRIDGE_VERBOSE=1
export VK_LAYER_PATH="$BRIDGE_DIR"
export VK_INSTANCE_LAYERS="VK_LAYER_VBridge_present"
rm -f "/dev/shm/${SHM_NAME#/}"

READER_PID=""; ENC_PID=""; AUDIO_PID=""; RAWFD=""
cleanup() {
    for pid in "$ENC_PID" "$READER_PID" "$AUDIO_PID"; do
        [[ -n "$pid" ]] && kill "$pid" 2>/dev/null || true
    done
    [[ -n "$RAWFD" ]] && eval "exec ${RAWFD}>&-" 2>/dev/null || true
    rm -rf "$WORKDIR" "/dev/shm/${SHM_NAME#/}"
}
trap cleanup EXIT

# ---- Optional audio (PipeWire loopback of the default sink monitor) --------
if [[ "$AUDIO" == 1 ]]; then
    command -v pw-record >/dev/null || { echo "pw-record non trovato" >&2; exit 1; }
    pw-record --target "$(pactl get-default-sink).monitor" "$WORKDIR/audio.wav" &
    AUDIO_PID=$!
fi

# ---- Reader + encoder ------------------------------------------------------
if [[ -n "$RECORD_OUT" ]]; then
    command -v ffmpeg >/dev/null || { echo "ffmpeg non trovato" >&2; exit 1; }
    [[ -x "$BRIDGE_DIR/vbridge_reader" ]] || { echo "vbridge_reader non compilato: make" >&2; exit 1; }

    mkfifo "$WORKDIR/raw"
    exec {RAWFD}<>"$WORKDIR/raw"

    "$BRIDGE_DIR/vbridge_reader" --shm "$SHM_NAME" >&"$RAWFD" 2> "$WORKDIR/reader.log" &
    READER_PID=$!

    echo "In attesa del primo frame (apri un video in Veyra)..."
    detected=""
    for _ in $(seq 1 600); do
        detected=$(sed -n 's/^vbridge_reader: \([0-9]*x[0-9]*\) fourcc=\([0-9]*\).*/\1 \2/p' "$WORKDIR/reader.log" | head -1)
        [[ -n "$detected" ]] && break
        kill -0 "$READER_PID" 2>/dev/null || break
        sleep 0.5
    done
    if [[ -z "$detected" ]]; then
        echo "Nessun frame ricevuto dal layer. Controlla reader.log e il log '[vbridge]' di Veyra." >&2
        exit 1
    fi
    read -r SIZE FMT <<< "$detected"
    case "$FMT" in
        1) IN_PIXFMT="bgra";     ENC_PIXFMT="yuv420p"; HDR_ARGS=() ;;
        2) IN_PIXFMT="rgba";     ENC_PIXFMT="yuv420p"; HDR_ARGS=() ;;
        3) IN_PIXFMT="p010le";   ENC_PIXFMT="p010le"
           HDR_ARGS=(-profile:v main10 -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -color_range tv) ;;
        4) IN_PIXFMT="x2rgb10le"; ENC_PIXFMT="p010le"
           HDR_ARGS=(-color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc) ;;
        *) echo "formato non gestito: $FMT" >&2; exit 1 ;;
    esac
    echo "Cattura $SIZE ($IN_PIXFMT) -> $RECORD_OUT"
    ffmpeg -hide_banner -loglevel warning -y \
        -f rawvideo -pixel_format "$IN_PIXFMT" -video_size "$SIZE" -framerate "$FPS" -i "$WORKDIR/raw" \
        -c:v hevc_nvenc -preset p5 -rc vbr -cq 19 -pix_fmt "$ENC_PIXFMT" "${HDR_ARGS[@]}" \
        "$RECORD_OUT" 2> "$WORKDIR/ffmpeg.log" &
    ENC_PID=$!
    echo "Registrazione avviata (PID $ENC_PID, log: $WORKDIR/ffmpeg.log). Chiudi Veyra per terminare."
fi

# ---- Lock cleanup + launch --------------------------------------------------
if [[ -f "$APP_DIR/.veyra-running.lock" ]] && ! pgrep -f "veyra_qml_ui\.exe|Veyra\.exe" >/dev/null 2>&1; then
    rm -f "$APP_DIR/.veyra-running.lock"
fi

"$PROTON_DIR/proton" run "$APP_DIR/Veyra.exe" "$@" || true
echo "Veyra terminato."
