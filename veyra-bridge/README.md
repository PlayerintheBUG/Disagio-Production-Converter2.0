# Veyra Bridge

Cattura il flusso video **già migliorato** (Super Resolution NVIDIA, NR, RTX Video HDR,
Frame Generation) di un'applicazione Windows eseguita con Proton — ad esempio
[Veyra-NRVideo](https://github.com/Likely7/Veyra-NRVideo) — e lo codifica lato Linux
con NVENC. Il principio: tutte le enhancement sono "bruciate nei pixel" al momento del
present, quindi basta intercettare la swapchain e il resto è un flusso video normale.

## Architettura

```
Veyra.exe (Proton/DXVK)                    Linux
┌────────────────────────────┐
│ vkQueuePresentKHR          │
│   └─ VK_LAYER_VBridge      │   shared memory ring    vbridge_reader ──> ffmpeg NVENC ──> MP4/MKV
│      barrier→copy→barrier  │ ─── /dev/shm/… ───────> (scRGB→P010)      (HEVC Main10)
└────────────────────────────┘                                ↘ pw-record (audio) ↗
```

Componenti:

| Componente | Cosa fa |
|---|---|
| `libvbridge.so` | Layer Vulkan esplicito: aggancia `vkCreateSwapchainKHR` (aggiunge `TRANSFER_SRC` usage), `vkGetSwapchainImagesKHR`, `vkGetDeviceQueue(2)` (mappa coda→famiglia) e `vkQueuePresentKHR`. A ogni present: barrier `PRESENT_SRC→TRANSFER_SRC`, `vkCmdCopyImageToBuffer` su buffer host-visible, barrier di ritorno, copia nell'anello di shared memory. |
| `vbridge_reader` | Legge l'anello e scrive rawvideo su stdout o su `--out FILE|FIFO` (apertura non-bloccante con retry). BGRA/RGBA passthrough; scRGB fp16 → P010 (BT.2020, OETF PQ via LUT, matrice non-constant-luminance sui canali PQ, croma mediata 2×2, range limitato). |
| `scripts/veyra-capture.fish` | Orchestratore in fish: Proton (env del `Veyra.sh` verificato) + iniezione layer + reader + ffmpeg NVENC + audio PipeWire opzionale. |

Formati supportati dalla swapchain: `B8G8R8A8` (SDR), `R8G8B8A8` (SDR),
`R16G16B16A16_SFLOAT` (**scRGB HDR**, 1.0 = 80 nit), `A2R10G10B10` (HDR10 PQ).

## Build

```fish
git clone --depth 1 https://github.com/KhronosGroup/Vulkan-Headers /tmp/Vulkan-Headers
make                                 # produce libvbridge.so e vbridge_reader
python3 tools/test_reader.py        # smoke test del reader (nessuna GPU richiesta)
```

## Integrazione in DPC 2.0 (GUI)

DPC 2.0 include il bridge nativamente: la tab **🪄 Upscaling (Veyra)** della GUI
avvia Veyra sotto Proton, aggancia il layer e codifica con NVENC senza passare
dallo script. I percorsi (cartella Veyra, Proton, layer compilato) si impostano
nel pannello e vengono salvati nelle impostazioni.

```fish
# compila il layer e il reader, poi lancia la GUI
cd veyra-bridge && make; cd ..
cargo run -p ffgui
```

Lo script fish qui sotto resta utile per debug manuale o uso da terminale.

## Uso (fish)

```fish
# solo cattura (nessun file): utile per verificare che il layer si attacchi
./scripts/veyra-capture.fish

# registrazione con encode NVENC (chiudi Veyra per finalizzare il file)
./scripts/veyra-capture.fish --record out.mp4 --fps 60 --audio
```

Lo script aspetta il primo frame (apri un video in Veyra), rileva formato e
risoluzione dalla swapchain, configura i flag colore corretti (bt2020/smpte2084 per
l'HDR) e avvia `hevc_nvenc`.

Iniezione manuale (senza script): aggiungi al tuo `Veyra.sh`:

```fish
set -x VK_LAYER_PATH /percorso/veyra-bridge
set -x VK_INSTANCE_LAYERS VK_LAYER_VBridge_present
set -x VBRIDGE_ENABLE 1
set -x VBRIDGE_SHM /veyra-bridge
```

Debug: `VBRIDGE_VERBOSE=1` fa loggare il layer su stderr di Veyra
(`[vbridge] swapchain 3840x2160 fmt=... fourcc=3`).

## Limiti noti (v1 del layer)

- **Cattura sincrona**: la copia attende la GPU a ogni frame (~1–3 ms). Per
  4K120 con Frame Gen serve l'evoluzione con thread dedicato + anello di staging
  senza attesa.
- **scRGB→P010**: croma mediata nel dominio PQ e matrice non-constant-luminance,
  come la pipeline ffmpeg/zimg; non è un resampling lineare-ottico completo.
- **Timing**: il reader non rigenera timestamp; ffmpeg li deduce da `--fps`. Con
  cadence irregolare (FG attivo) può servire `-fps_mode cfr` o vsync del player.
- Richiede che la swapchain supporti `TRANSFER_SRC`: il layer lo aggiunge alla
  creazione, ma se un driver la rifiuta si vede nel log.
- L'export *interno* di Veyra resta inutilizzabile (interop D3D12↔NVENC non
  esiste sotto vkd3d-proton); qui lo bypassiamo completamente.
