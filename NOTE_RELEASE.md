# DPC 2.0 — v1.7.0-beta.3 (30/12/2026) · rifinire senza ingrandire (versione di prova)

## ✨ Novità
- **1× · Rifinisci** nella pagina Upscaling: migliora il video e lascia la stessa risoluzione, un 4K resta 4K. Funziona anche con più video in coda e con «Confronta prima/dopo».
- **Con NVIDIA RTX**: Nitidezza, Pulizia oppure **Pulizia + Nitidezza** insieme, con intensità da 0 a 100%.
- **Con ArtCNN**: dimezza l'immagine e la ricostruisce, utile per i «4K finti» ricavati da video più piccoli.

## 🧪 Da provare
- Riprese vere, video HDR e Windows: finora le prove sono state fatte su Linux con immagini in movimento. Segnala eventuali problemi.
- In 4K serve memoria video libera: chiudi giochi e programmi di montaggio.
- Con Video2X la rifinitura non c'è.

---

# DPC 2.0 — v1.7.0-beta.2 (29/12/2026) · confronto prima/dopo (versione di prova)

## ✨ Novità
- **Confronto su 5 punti del video**, prima di convertire o ingrandire: «🔍 Confronta prima/dopo» in Converti e in Upscaling (ArtCNN e NVIDIA RTX). Linea da trascinare, zoom con la rotella, altri punti a caso o un momento preciso.
- **Heatmap con la scala dei colori**: mostra dove l'immagine cambia e di quanto.
- **💾 Esporta**: salva in una cartella le immagini prima, dopo e heatmap di tutti i punti.

## 🛠 Correzioni
- **Heatmap in bianco e nero**: ora è a colori.
- **Foto JPG**: il confronto dava sempre errore.
- **Video girati in verticale**: nel confronto, se copiati senza ricodifica, uscivano schiacciati.

## 🧪 Da provare
- La finestra del confronto con il mouse e su Windows: segnala eventuali problemi.
- Con Video2X il confronto non c'è ancora.

---

# DPC 2.0 — v1.7.0-beta.1 (27/12/2026) · più video insieme (versione di prova)

## ✨ Novità
- **Upscaling di più video**: scegli i file o una cartella, anche con sottocartelle. Entrano nella coda e vengono elaborati uno alla volta, con ArtCNN, NVIDIA RTX o Video2X.
- **Sottotitoli Whisper su più video**: come traccia, impressi nel video o solo `.srt`. Li trovi in Personalizza, Sottotitoli, oppure con «Sottotitoli per più video…» nella pagina Converti.
- Un video che dà errore non ferma gli altri, e i file esistenti non vengono coperti.

## 🛠 Correzioni
- **La coda mostra il motivo degli errori**, non solo «Fallito».
- **Sottotitoli negli AVI**: con alcuni file l'aggiunta della traccia falliva e lasciava un video rotto.
- **Video senza parlato**: il programma lo dice, invece di dare un errore incomprensibile o un `.srt` vuoto.

## 🧪 Da provare
- Video2X su più video è stato provato solo con un programma simulato: segnala eventuali problemi.

---

# DPC 2.0 — v1.6.2 (24/12/2026) · codec

## 🛠 Correzioni
- **DNxHR funziona**: il programma lo chiedeva a FFmpeg con il nome sbagliato, e dalla 1.6.1 non compariva più.
- **Solo i codec della tua scheda video**: quelli per altre marche non compaiono più negli elenchi. Per rivederli: Impostazioni, GPU, «Mostra anche i codec per altre schede video».
- Il rilevamento della scheda video all'avvio è più rapido.

---

# DPC 2.0 — v1.6.1 (23/12/2026) · correzioni

## 🛠 Correzioni
- **Foto da iPhone (HEIC) intere**: prima ne usciva solo un angolo di 512×512, dato per riuscito. Ora sono complete e raddrizzate.
- **Foto RAW** (DNG, CR2, NEF, ARW…): non vengono più convertite, perché FFmpeg ne sbaglia i colori. Il programma lo dice e spiega cosa fare.
- **Video a 10 bit**: con «stessa qualità» restano a 10 bit anche nel Batch, se il codec lo permette.
- **Profilo «Compatibile»**: un H.264 a 10 bit viene ricodificato invece che copiato, così si apre davvero su telefoni e TV.
- **Nessun file sovrascritto senza chiedere**, in Converti, Strumenti e coda: il nuovo diventa «… (2)», e «Sostituiscilo» se lo vuoi proprio lì.
- **Limite in MB rispettato** anche quando è stretto, contando tutte le tracce audio e il pezzo tagliato. Se la qualità ne risente un avviso lo dice prima di avviare, con la risoluzione consigliata.
- **«Apri con»** dal gestore file apre il file scelto; una cartella va nel Batch.
- **Se manca FFmpeg** compare un riquadro con il comando per installarlo.
- **Codec non disponibili**: quelli che il tuo FFmpeg non ha non vengono più proposti. Tolto DSD, che FFmpeg non sa creare; aggiunti all'elenco i codec Vulkan.
- **Inglese completo** in tutto il programma.
- **Sottotitoli che andrebbero persi** (quelli a immagini verso MP4): avviso prima di avviare.
- **Whisper**: i file temporanei si cancellano da soli, anche quelli rimasti dalle versioni precedenti. Il modello scelto nelle impostazioni viene usato davvero.
- **Chiusura durante una conversione**: il programma chiede conferma e ferma tutto. Prima ffmpeg continuava di nascosto e lasciava un file `.part` inutilizzabile.
- **Unione di file**: con due unioni in coda la seconda cambiava i file della prima.
- **«Copia anche i file non multimediali»** nel Batch ora copia davvero; è spenta di partenza.
- **Guida rapida** riscritta.

---

# DPC 2.0 — v1.6.0 (22/12/2026) · upscaling più veloce

> Installazione su Linux e Windows: **GUIDA_UPSCALING.md**. Dettagli tecnici: **DOCUMENTAZIONE.md** §7.

## ✨ Due nuovi motori di upscaling, facoltativi
- **ArtCNN**: reti neurali leggere che lavorano dentro ffmpeg, su schede NVIDIA, AMD e Intel. Si installa con un clic (2,9 MB).
- **NVIDIA RTX Video Super Resolution**: per schede RTX, toglie anche i difetti di compressione. Si installa con un clic (114 MB), senza Python.
- Da Full HD a 4K circa **160 fotogrammi al secondo** con una RTX 4070 SUPER.
- Ingrandimento 2×, 3× e 4×. Audio, sottotitoli, capitoli e 10 bit restano; l'HDR resta completo con ArtCNN. I video interlacciati si sistemano da soli. Ciò che non si può conservare viene elencato prima di iniziare.
- Pagina Upscaling riorganizzata: si sceglie il motore da tre tessere, Video2X resta disponibile.

## 🛠 Correzioni
- **Qualità rispettata con le schede NVIDIA**, in conversioni normali, Batch e upscaling. A qualità costante la scheda si fermava da sola a circa 11 Mbit/s in Full HD e 22 in 4K con H.265, 20 in Full HD con H.264: in 4K «Alta» e «Media» davano lo stesso file. Ora i file in 4K possono essere più grandi, perché hanno davvero la qualità richiesta. Per averli più piccoli scegli «Media» o «Bassa».
- Con un **limite di dimensione** le codifiche NVIDIA hanno un tetto vero.
- **Dimensione stimata** più vicina a quella reale con le schede NVIDIA.
- Nuovi campi «Bitrate massimo» e «Buffer» per H.264 e H.265 NVIDIA, facoltativi.
- L'upscaling non sovrascrive più un risultato precedente con lo stesso nome.

---

# DPC 2.0 — v1.5.1 (18/12/2026) · avvio senza OpenGL

## 🛠 Correzioni
- **Il programma parte anche senza OpenGL 2**: su macchine virtuali senza scheda video, desktop remoto o driver vecchi l'avvio falliva con «egui_glow requires opengl 2.0+». Ora ripiega da solo su Direct3D 12 (Windows) o Vulkan, anche via software. Con `FFGUI_RENDERER=wgpu` lo si può forzare.
- Tolta dal pacchetto una cache Python inutile.

---

# DPC 2.0 — v1.5.0 (18/12/2026) · interfaccia nuova

## ✨ Interfaccia rifatta
- **Barra laterale** per Converti, Batch, Strumenti e Upscaling; si può ridurre a sole icone.
- **Comando live fisso in basso**, sempre visibile, con l'avanzamento della conversione dentro la barra stessa.
- **Pannello Log e Coda** sotto il comando, apribile e ridimensionabile.
- **Pagina Converti più semplice**: trascini il file, scegli cosa vuoi ottenere (stessa qualità, da condividere, per il web, per il montaggio, solo audio; tessere diverse per audio e immagini) e premi Converti. Tutte le opzioni restano in **Personalizza**, che mostra un riassunto anche da chiusa.
- Dimensione stimata con la differenza in % rispetto al file originale.
- Nuovi font **Inter** e **JetBrains Mono**, spazi più ariosi, angoli più morbidi e animazioni discrete. I temi restano tutti, con i colori del comando leggibili anche sui temi chiari.

---

# DPC 2.0 — v1.4.3 (16/12/2026) · codec, elaborazione e strumenti

> Dettagli tecnici: **DOCUMENTAZIONE.md** §4 (codec), §5.12–5.14 (elaborazione, affidabilità, strumenti).

## 🎞 Nuovi codec e formati
- **Video**: VP9 (libvpx), AV1 con libaom, MPEG-2 (DVD/TV), MPEG-4 e Xvid.
- **GPU**: VP9 su Intel/AMD (VAAPI, QuickSync) e **Vulkan** per H.264/HEVC/AV1 (qualsiasi GPU con driver recenti), con rilevamento reale e preferenza nelle impostazioni.
- **Audio**: Vorbis, AC-3, E-AC-3, ALAC, MP2 (anche nel batch, con Auto dedicato).
- **Immagini**: AVIF, JPEG XL, GIF, APNG, TIFF, BMP nel batch e nel pannello.
- **Sottotitoli**: SRT, ASS, WebVTT, mov_text; conversione automatica verso MP4 (mov_text) e WebM (WebVTT), file di soli sottotitoli convertibili.
- Il batch riconosce molte più estensioni: mpg, mts, 3gp, mxf, divx, asf, rmvb, ape, wv, dsf, dts, mka, caf, tta, heic, avif, jxl…

## 🖼 Immagini
- **Colore di sfondo a scelta** al posto della trasparenza quando il formato non la supporta (JPEG, AVIF, BMP, video).
- GIF/APNG/WebP animati **restano animati** verso GIF, WebP e APNG.

## 🎚 Opzioni avanzate (batch e pannello)
- **HDR**: conservato con x265/AV1/VP9/NVENC/ProRes, altrimenti convertito in SDR con tone mapping.
- **Volume normalizzato** (Streaming -14, Podcast -16, TV EBU R128 -23 LUFS) e **downmix 5.1 → stereo**.
- **Lingue** delle tracce audio e dei sottotitoli da tenere nel batch.
- **Metadati**: eliminazione per privacy, titolo dal nome del file, artista/album/genere/anno/commento, **copertina** dalla cartella o da file.

## ✅ Batch più affidabile
- **File di log e di informazioni** del batch: per ogni file cosa è stato fatto, con quali parametri, dimensioni, tempo e comando completo.
- **Verifica** di ogni file prodotto (tracce, durata, file troncati): se non passa resta `.part`.
- **Misura della qualità** VMAF o SSIM rispetto al sorgente (facoltativa).
- **Stime che si tarano da sole** confrontandosi con i file reali.
- **Preset del batch**: salva e ricarica regole e opzioni con un nome.
- **ProRes/DNxHR in Auto**: profilo scelto dal sorgente, tetto di dimensione rispettato scendendo di profilo, stime realistiche.

## 🔍 Anteprima
- **Stima precisa**: codifica 3 campioni da 8 s e prevede dimensione e tempo di conversione.
- **Confronto prima/dopo** con **mappa delle differenze** colorata e PSNR. Solo ffmpeg, nessuna dipendenza in più.

## 🔧 Nuova scheda Strumenti
- Taglio senza ricodifica, unione di file, estrazione audio, video → GIF/WebP, miniature e foglio provini, copertina (aggiungi/estrai).

## 🐞 Correzioni
- **DNxHR**: con i valori predefiniti ffmpeg rifiutava la codifica (HQ con pixel a 10 bit); formati pixel corretti per ogni profilo.
- **Whisper con PyAV 19**: la lettura audio di faster-whisper falliva sempre; ora l'audio si legge senza PyAV (o con ffmpeg), c'è una correzione per PyAV 19 e, se CUDA non funziona, si passa da soli alla CPU.
- **Test Video2X** instabile: era un problema di temporizzazione del test (ETXTBSY), non dell'installazione di video2x.
- Simboli dell'interfaccia che apparivano come quadratini sostituiti.

## 🧪 Test
- 123 test del core, quasi tutti nuovi con conversioni reali; compilazione Windows verificata.

---

# DPC 2.0 — v1.4.2 (15/12/2026) · batch per tipo e Auto "stessa qualità"

> Dettagli tecnici: **DOCUMENTAZIONE.md** §5.7 (batch e qualità) e §5.9 (stima).

## 🗂 Batch diviso in sezioni
- In alto si sceglie cosa convertire: **🎬 Video**, **🎵 Solo audio**, **🖼 Immagini** oppure **Tutto, regole per tipo** (i video in un modo, gli audio in un altro, le immagini in un altro ancora). Nelle sezioni singole gli altri file vengono ignorati e il piano dice quanti.
- Ogni tipo ha la sua scheda di regole e **tutte partono in modalità Auto**.
- **Audio**: Opus, AAC/M4A, MP3 o FLAC con un clic; qualità Auto o Manuale (bitrate, livello VBR, compressione).
- **Immagini**: WebP, JPEG o PNG; qualità Auto o Manuale. **Bug corretto**: prima le immagini venivano solo copiate con l'estensione cambiata, senza conversione reale.
- Il piano mostra per ogni file `dimensione ▶ stima` (o `copia`) e la percentuale totale rispetto al sorgente; l'anteprima comando segue la sezione scelta.

## 🎯 Modalità Auto: stessa qualità del sorgente
- **Stesso formato → copia senza perdita**: H.264→H.264 senza ridimensionare, AAC→AAC, MP3→MP3, immagini già nel formato scelto.
- **Formato diverso → i bit che servono al nuovo codec per eguagliare il sorgente**, non di più (es. H.264 a 3 Mbps → HEVC ≈ 1,9 Mbps; MP3 128k → Opus 96k; FLAC → Opus 160k trasparente).
- Correttivi rivisti: 4K tollera CRF più alti, SD più bassi; fps alti e 10-bit non gonfiano più i file (prima un 4K60 10-bit poteva arrivare a CRF 8–13).
- **Il limite di dimensione è un massimo**: se la qualità piena ci sta, resta il CRF (con `maxrate` di sicurezza); si scende di qualità solo se serve, con avviso e MB necessari se il tetto è irraggiungibile. NVENC/AMF non vanno più in CBR quando non serve.
- **Tabella CRF unica** per preset e Auto (Media: x264 21, x265 24, SVT-AV1 30, GPU H.264 23, GPU HEVC 25).
- Audio Auto conserva la frequenza di campionamento (prima AAC/FLAC/MP3 ricampionavano sempre a 44,1 kHz).

## 📏 Stima della dimensione più realistica
- Bitrate reale del singolo flusso dal probe (prima: bitrate totale diviso in parti uguali, sottotitoli compresi).
- CRF/CQ stimati con un modello (+6 di CRF ≈ metà bitrate) su risoluzione e fps di uscita, al posto di 2,5/1,5 Mbps fissi.
- Mostra l'incertezza: `Totale ~120 MB (±35%)`.
- Corretti i bitrate numerici tra 100 kbit/s e 100 Mbit/s che venivano scartati.

## 🧪 Test
- 109 test del core: i nuovi convertono davvero video, audio e immagini con ffmpeg. Corretti anche i 3 test che fallivano già (preset Opus "Qualità CD" a 44,1 kHz non valido, DNxHD sul campione 160×120, parser dei bitrate).

---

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
