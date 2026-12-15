# DPC 2.0 — v1.4 (15/12/2026) · modifiche dalla 1.3

> Per il funzionamento interno vedi **DOCUMENTAZIONE.md** §6.4 (grafica) e §7 (Video2X).

## 🪟 Compila di nuovo su Windows
- La causa era il motore **Veyra**: usava `mmap`/`std::os::unix` (shared memory POSIX) senza `#[cfg(unix)]`. Rimosso insieme a `veyra-bridge/`.
- Il test d'integrazione Video2X (script `sh` finto) ora è marcato `#![cfg(unix)]`, così anche `cargo test` compila su Windows.
- Verifica da Linux: `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` → 0 errori, 0 warning.

## 🗑 Veyra rimosso
- Niente più selettore del motore: l'upscaling usa solo **Video2X**. I vecchi campi nel `settings.json` (`veyra_dir`, `proton_dir`, `vbridge_layer_dir`, `upscaler_engine`) vengono ignorati.

## ✨ Video2X: opzioni complete
- Tutti i processori di Video2X 6.x: **Real-ESRGAN** (4 modelli), **Real-CUGAN** (3 modelli + riduzione rumore), **Anime4K/libplacebo** (7 shader, fattore o risoluzione libera), **RIFE** (interpolazione 2×/3×/4× FPS, 14 modelli, rilevamento cambi scena).
- **Profili a un clic**: Anime veloce, Anime qualità, Film e video reali, Anime in 4K rapido, Più fluido (2× FPS).
- **Codifica**: encoder CPU/NVIDIA/AMD/Intel, qualità tipo CRF, preset di velocità, copia audio/sottotitoli; **Avanzate**: scelta GPU con "Rileva", decodifica HW, formato pixel, argomenti extra (con virgolette).
- **Vincoli rispettati**: le scale non supportate dal modello sono disabilitate e gli errori appaiono prima dell'avvio.
- Info sul sorgente (risoluzione, fps, durata, codec), riepilogo "1280×720 ▶ 2560×1440", nome di uscita automatico, ETA, comando copiabile, "Apri in File Singolo" a fine lavoro. Le opzioni vengono ricordate.

## 🎨 Redesign grafico
- Nuovo tema predefinito **Studio**; tutti i temi riscritti su una palette comune (bordi sottili, accento solo dove serve, testo sempre leggibile).
- Sezioni in **card** con titoli e passaggi numerati; schede a pillola nella barra superiore; Impostazioni con navigazione a sezioni e salvataggio automatico.
- Il terminale FFmpeg è nascosto nella scheda Upscaling (che ha il suo log); il drag & drop di un file va nella scheda attiva.

### Checklist rapida
1. Upscaling senza video2x → riquadro "NON TROVATO" con istruzioni; il resto dell'app funziona.
2. Con video2x: scegli un video → compaiono i badge; prova ogni profilo e controlla il "Comando video2x".
3. Real-CUGAN `models-nose` → solo 2× e rumore "Conservativa" selezionabili.
4. Avvia, poi ⏹ Ferma → il file diventa `*.partial`.
5. Cambia tema in Impostazioni → Aspetto: testo leggibile in tutte le schede.

---

# DPC 2.0 — Note di release 29/11/2026

> Tutte le modifiche della giornata, con una checklist per provarle a mano.
> Per il funzionamento interno dettagliato vedi **DOCUMENTAZIONE.md** (in particolare §7).

---

## ✨ Novità

### 🎨 Temi e multi-lingua
- **10 temi** in Impostazioni → Aspetto: Dark, Light, Midnight Blue (default), Synthwave, Dracula, Nord, Matrix, Sunset, Ocean, **Cyberpunk** (novo: ciano neon + magenta). Applicati al volo, senza riavvio.
- **Italiano / Inglese** (`ui_language`): header, tab, impostazioni e sezione upscaling tradotti. Impostazioni → Aspetto → Lingua.

### 🪄 Upscaling Veyra — fix del "video accelerato / perde pezzi"
- **Pacing del framerate**: i frame vengono consegnati a ffmpeg a ritmo costante (1 tick per frame target), duplicando l'ultimo frame quando la scena è ferma. Niente più video accorciati o veloce.
- **Recupero drift**: se l'encoder va lento, i tick persi vengono riempiti (durata reale sempre rispettata, con log "encoder in ritardo di N tick").
- **Parti pulite dopo un resize**: le parti da <5 frame vengono eliminate automaticamente; le parti valide con la stessa geometria vengono **ricomposte in un unico file**; se l'output principale era una parte inutile, una parte valida ne prende il posto.
- Fix resize rilevato anche durante l'attesa del primo frame (prima poteva congelare la cattura) e fix ordine frame alla riapertura.

### 🧩 Nuovo motore: Video2X (opzionale)
- Secondo metodo di upscaling **nativo Linux** (Real-ESRGAN / Real-CUGAN / libplacebo): **niente Proton, niente Veyra, niente NVIDIA**.
- Si sceglie con i radio **"Veyra (Proton/RTX)" | "Video2X (nativo)"** in cima al pannello Upscaling (e in Impostazioni → "Upscaling (opzionale)"); la scelta è salvata e la **tab mostra sempre il motore attivo** ("🪄 Upscaling · Video2X").
- Barra di progresso in % letta dall'output di video2x (barre tqdm, anche su stderr).
- Percorso del binario configurabile (o nel PATH); se manca, appare solo un avviso con le istruzioni.
- L'output non può coincidere con il sorgente (protegge l'originale); un output interrotto viene rinominato **`*.partial`** con toast.

### 🛡️ Affidabilità (da review con 3 subagent)
- Chiusura dell'app: le sessioni attive (Proton/Veyra, encoder, video2x e i suoi worker) vengono fermate — niente processi orfani che continuano a scrivere.
- "⏹ Ferma" su Video2X non mostra più un finto errore rosso; uccide l'intero process group.
- Gli eventi di upscaling vengono consumati anche su altre tab (sessione in background sempre aggiornata, niente accumulo infinito).
- Radio del motore disabilitate mentre una sessione è attiva (i controlli di stop non spariscono più).
- Encoder ffmpeg killabile anche se bloccato; exit != 0 segnalato come errore; errori di salvataggio mostrati con toast; disponibilità video2x in cache (niente scansioni PATH a ogni frame).

---

## 📦 Dipendenze

| Componente | Necessario? |
|---|---|
| **FFmpeg / FFprobe** | ✅ l'unica dipendenza fondamentale |
| Veyra + Proton + layer VBridge | opzionale (motore 1) |
| **Video2X** | opzionale (motore 2) |
| Whisper | opzionale |

---

## ✅ Checklist di test manuale

**Temi e lingua (2 min)**
1. ⚙ Impostazioni → Aspetto & Lingua → prova **Cyberpunk** e gli altri temi: cambiano al volo.
2. Lingua → **English**: header/tab/impostazioni in inglese. Riavvia: tema e lingua restano salvati.

**Conversione normale (2 min)**
3. Converti un video qualsiasi **senza upscaler installati**: tutto funziona come prima (solo FFmpeg).

**Video2X (5 min)**
4. Pannello 🪄 Upscaling → radio **Video2X**: la tab passa a "· Video2X" e appare la sezione nativa; senza binario vedi l'avviso ⚪ con il link GitHub.
5. Installa video2x (o "Binario video2x: Sfoglia…") → label "🟢 Video2X disponibile".
6. Scegli un video → **▶ Avvia Video2X** → barra in % che avanza + log. → Prova anche **⏹ Ferma**: niente errore rosso, il file incompleto diventa `*.partial`.
7. Prova a scegliere come output lo *stesso* file di input → errore bloccante chiaro (l'originale resta integro).

**Veyra (quando vuoi testare il fix principale)**
8. Avvia una cattura e **ridimensiona la finestra di Veyra a inizio registrazione** → nessun file "perso" da pochi frame; le parti valide vengono ricomposte in un unico video.
9. Guarda il file finale: durata reale, senza accelerazioni (prima accorciava).

**Chiusura pulita (1 min)**
10. Lancia una cattura o video2x e chiudi la finestra dell'app → nessun processo ffmpeg/video2x rimasto attivo (`ps aux | grep -e ffmpeg -e video2x`).

---

## 🔧 Compilazione

```bash
cargo build --release -p ffgui   # binario: target/release/ffgui
cargo test -p ffgui-core --test video2x_integration   # test motore Video2X
```

*Nota: 3 test preesistenti falliscono indipendentemente da queste modifiche (bug noto in `size_estimator.rs` e test `catalog` ambientali).*

---

**Commits**: `250eb7c` temi+i18n · `2607cfc` documentazione · `c02c66f` pacing+Video2X · `e1305e9` fix da review+cyberpunk
