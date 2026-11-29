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
