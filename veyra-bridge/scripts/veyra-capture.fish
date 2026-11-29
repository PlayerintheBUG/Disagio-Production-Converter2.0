#!/usr/bin/env fish
# veyra-capture.fish - run Veyra under Proton with the VBridge Vulkan layer and
# encode the captured stream with NVENC on the Linux side.
#
# Usage:
#   ./scripts/veyra-capture.fish                          # playback + capture (shm only, no file)
#   ./scripts/veyra-capture.fish --record out.mp4         # capture + encode HEVC NVENC
#   ./scripts/veyra-capture.fish --record out.mp4 --fps 120 --audio

set -l script_path (status filename)
set -l app_dir (realpath (dirname $script_path)/..)
set -l bridge_dir $app_dir

argparse h/help r/record= f/fps= audio -- $argv
or exit 1

if set -q _flag_help
    sed -n '2,9p' $script_path
    exit 0
end

set -l record_out ""
if set -q _flag_record
    set record_out $_flag_record
end
set -l fps 60
if set -q _flag_fps
    set fps $_flag_fps
end
set -l audio 0
if set -q _flag_audio
    set audio 1
end

# ---- Proton discovery (from the verified Veyra.sh) -------------------------
set -l proton_dir ""
for candidate in \
    /usr/share/steam/compatibilitytools.d/proton-cachyos-slr \
    "$HOME/.local/share/Steam/compatibilitytools.d/Proton-CachyOS Latest" \
    "$HOME/.local/share/Steam/compatibilitytools.d/GE-Proton11-7-x86_64"
    if test -x $candidate/proton
        set proton_dir $candidate
        break
    end
end
if test -z "$proton_dir"
    echo "Errore: nessuna installazione di Proton trovata." >&2
    exit 1
end
echo "Proton in uso: $proton_dir"

set -gx STEAM_COMPAT_DATA_PATH (set -q XDG_DATA_HOME; and echo $XDG_DATA_HOME; or echo $HOME/.local/share)/veyra-prefix
set -gx STEAM_COMPAT_CLIENT_INSTALL_PATH $HOME/.local/share/Steam
mkdir -p $STEAM_COMPAT_DATA_PATH

set -gx PROTON_ENABLE_NVAPI 1
if string match -q '*cachyos*' $proton_dir
    set -gx PROTON_NVIDIA_LIBS 1
    set -gx PROTON_NVIDIA_LIBS_NO_32BIT 1
end
set -gx WINEDLLOVERRIDES "dxgi=n;d3d12=n;d3d12core=n;d3d11=n;nvapi64=n;nvofapi64=n;nvcuda=n,b;nvencodeapi64=n"

# ---- VBridge layer injection -----------------------------------------------
set -g shm_name /veyra-bridge-(random)
set -g workdir (mktemp -d /tmp/veyra-bridge.XXXXXX)
set -gx VBRIDGE_ENABLE 1
set -gx VBRIDGE_SHM $shm_name
set -gx VBRIDGE_VERBOSE 1
set -gx VK_LAYER_PATH $bridge_dir
set -gx VK_INSTANCE_LAYERS VK_LAYER_VBridge_present
rm -f /dev/shm/(string trim --chars=/ $shm_name)

set -g reader_pid ""
set -g enc_pid ""
set -g audio_pid ""

function cleanup --on-event fish_exit
    for pid in $enc_pid $reader_pid $audio_pid
        if test -n "$pid"
            kill $pid 2>/dev/null
        end
    end
    rm -rf $workdir /dev/shm/(string trim --chars=/ $shm_name)
end

# ---- Optional audio (PipeWire loopback of the default sink monitor) --------
if test "$audio" = 1
    if not type -q pw-record
        echo "pw-record non trovato" >&2
        exit 1
    end
    pw-record --target (pactl get-default-sink).monitor $workdir/audio.wav &
    set audio_pid $last_pid
end

# ---- Reader + encoder ------------------------------------------------------
if test -n "$record_out"
    if not type -q ffmpeg
        echo "ffmpeg non trovato" >&2
        exit 1
    end
    if not test -x $bridge_dir/vbridge_reader
        echo "vbridge_reader non compilato: make" >&2
        exit 1
    end

    mkfifo $workdir/raw
    $bridge_dir/vbridge_reader --shm $shm_name --out $workdir/raw 2> $workdir/reader.log &
    set reader_pid $last_pid

    echo "In attesa del primo frame (apri un video in Veyra)..."
    set detected ""
    for i in (seq 1 600)
        set detected (sed -n 's/^vbridge_reader: \([0-9]*x[0-9]*\) fourcc=\([0-9]*\).*/\1 \2/p' $workdir/reader.log | head -1)
        if test -n "$detected"
            break
        end
        if not kill -0 $reader_pid 2>/dev/null
            break
        end
        sleep 0.5
    end
    if test -z "$detected"
        echo "Nessun frame ricevuto dal layer. Controlla reader.log e il log '[vbridge]' di Veyra." >&2
        exit 1
    end
    set -l parts (string split ' ' $detected)
    set -l size $parts[1]
    set -l fmt $parts[2]
    switch $fmt
        case 1
            set in_pixfmt bgra
            set enc_pixfmt yuv420p
            set hdr_args
        case 2
            set in_pixfmt rgba
            set enc_pixfmt yuv420p
            set hdr_args
        case 3
            set in_pixfmt p010le
            set enc_pixfmt p010le
            set hdr_args -profile:v main10 -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -color_range tv
        case 4
            set in_pixfmt x2rgb10le
            set enc_pixfmt p010le
            set hdr_args -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc
        case '*'
            echo "formato non gestito: $fmt" >&2
            exit 1
    end
    echo "Cattura $size ($in_pixfmt) -> $record_out"
    ffmpeg -hide_banner -loglevel warning -y \
        -f rawvideo -pixel_format $in_pixfmt -video_size $size -framerate $fps -i $workdir/raw \
        -c:v hevc_nvenc -preset p5 -rc vbr -cq 19 -pix_fmt $enc_pixfmt $hdr_args \
        $record_out 2> $workdir/ffmpeg.log &
    set enc_pid $last_pid
    echo "Registrazione avviata (PID $enc_pid, log: $workdir/ffmpeg.log). Chiudi Veyra per terminare."
end

# ---- Lock cleanup + launch --------------------------------------------------
if test -f $app_dir/.veyra-running.lock; and not pgrep -f 'veyra_qml_ui\.exe|Veyra\.exe' >/dev/null 2>&1
    rm -f $app_dir/.veyra-running.lock
end

$proton_dir/proton run $app_dir/Veyra.exe $argv
or true
echo "Veyra terminato."
