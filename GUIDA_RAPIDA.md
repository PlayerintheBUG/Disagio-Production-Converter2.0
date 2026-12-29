# Guida rapida

Disagio Production Converter (DPC) converte video, audio e foto usando FFmpeg. Questa guida copre l'uso di tutti i giorni. Per ingrandire i video c'è la [guida all'upscaling](GUIDA_UPSCALING.md), per i dettagli tecnici la [documentazione](DOCUMENTAZIONE.md).

- [Installazione](#installazione)
- [Convertire un file](#convertire-un-file)
- [Scegliere la qualità](#scegliere-la-qualità)
- [Convertire una cartella intera](#convertire-una-cartella-intera)
- [Strumenti rapidi](#strumenti-rapidi)
- [Sottotitoli automatici](#sottotitoli-automatici)
- [Dove finiscono i file](#dove-finiscono-i-file)
- [Foto da iPhone e foto RAW](#foto-da-iphone-e-foto-raw)
- [Se qualcosa non va](#se-qualcosa-non-va)

---

## Installazione

Scarica il programma dalla pagina [Releases](https://github.com/PlayerintheBUG/Disagio-Production-Converter2.0/releases).

**Linux**

1. Scarica `ffgui-linux-x86_64.tar.gz` ed estrailo.
2. Installa FFmpeg con il gestore dei pacchetti:
   - Arch, CachyOS, Manjaro: `sudo pacman -S ffmpeg`
   - Debian, Ubuntu, Mint: `sudo apt install ffmpeg`
   - Fedora: `sudo dnf install ffmpeg-free`
3. Avvia `ffgui`.

**Windows**

1. Scarica `ffgui-windows-x86_64.zip` ed estrailo.
2. Apri il Terminale e installa FFmpeg con `winget install Gyan.FFmpeg`.
3. Avvia `ffgui.exe`.

Se FFmpeg manca, il programma lo dice in alto e mostra il comando giusto per il tuo sistema. Se lo hai già in una cartella tua, premi **Ce l'ho già: scegli dov'è…**.

---

## Convertire un file

1. Trascina il file nella finestra, oppure aprilo dal gestore file con **Apri con**.
2. Scegli una tessera in **Cosa vuoi ottenere**.
3. Premi **Converti**.

| Tessera | Che cosa ottieni |
|---|---|
| **Stessa qualità** | Video più leggero (HEVC, in MKV) che si vede come l'originale. Audio e sottotitoli restano intatti. |
| **Da condividere** | MP4 che si apre su ogni telefono e computer. I video più grandi scendono a 1080p. |
| **Per il web** | MP4 di alta qualità per YouTube o un sito. |
| **Per il montaggio** | ProRes con audio non compresso: file grandi ma fluidi da montare. |
| **Solo l'audio** | MP3 della traccia audio. |

Con un file audio o una foto le tessere cambiano: AAC, Opus, MP3 e FLAC per l'audio; WebP, JPEG, PNG e AVIF per le foto.

Prima di avviare puoi controllare:

- **Tracce**: quali video, audio e sottotitoli tenere.
- **Dimensione stimata**. **Stima precisa** codifica alcuni pezzi per avvicinarsi di più.
- **Prova 10 s**: converte solo l'inizio.
- **Confronta prima/dopo**: prova la conversione in 5 punti del video. Trascina la linea per passare da prima a dopo e usa la rotella per lo zoom. **Heatmap** colora le zone cambiate di più, con una scala che dice quanto; **Altri punti** ne sceglie di nuovi e **Esporta** salva prima, dopo e heatmap di tutti i punti in una cartella. C'è anche nella pagina Upscaling.

In basso c'è sempre il comando FFmpeg che verrà eseguito, da copiare se ti serve. **Accoda** mette la conversione in coda, così ne prepari altre e le avvii insieme.

---

## Scegliere la qualità

Apri **Personalizza** per cambiare codec, risoluzione, taglio e opzioni avanzate (HDR, volume, metadati, copertina).

- **Auto (stessa qualità)**: il programma calcola i valori dal file di partenza. È la scelta consigliata. Un video a 10 bit resta a 10 bit se il codec lo permette.
- **Alta, Media, Bassa**: tre livelli pronti.
- **Manuale**: decidi tu ogni parametro.

**Limite di dimensione.** Con Auto puoi indicare un massimo in MB o una riduzione in percentuale. Il file resta sotto il limite. Se è troppo stretto, un avviso dice quanti MB servirebbero e a quale risoluzione conviene scendere.

**Scheda video.** Con **GPU (Hardware)** la conversione è molto più veloce, con file un po' più grandi. Se la scheda non ce la fa, i lavori in coda ripartono da soli sul processore.

---

## Convertire una cartella intera

Nella pagina **Batch**, oppure trascinando una cartella nella finestra:

1. Scegli se convertire solo video, solo audio, solo immagini o tutto.
2. Scegli la cartella. Clic su un'estensione per escluderla o includerla.
3. Imposta le regole per ogni tipo di file.
4. Scegli la destinazione e controlla il piano a destra: file, dimensioni stimate e spazio libero.
5. Premi **Avvia Batch Adesso**.

I file già nel formato scelto vengono copiati, senza perdere qualità. Alla fine, nella cartella di destinazione trovi un log e un riepilogo di ciò che è stato fatto a ogni file.

---

## Strumenti rapidi

La pagina **Strumenti** fa in pochi secondi le operazioni che non richiedono una conversione:

- **Taglia senza ricodificare**
- **Unisci file**
- **Estrai audio**
- **Video in GIF / WebP**
- **Miniature e provini**
- **Copertina**: aggiungila, sostituiscila o estraila

---

## Sottotitoli automatici

In **Personalizza**, scheda **Sottotitoli**, il programma trascrive il parlato con Whisper. La prima volta premi **Installa ambiente Whisper** (serve Python).

Puoi aggiungere i sottotitoli come traccia, imprimerli nel video o salvare solo il file. I modelli più grandi sono più precisi ma più lenti. Con una scheda NVIDIA scegli **CUDA (GPU)**.

**Su più video.** Premi **Scegli più video…** o **Scegli cartella…** (sottocartelle comprese). Senza file aperti li trovi con **Sottotitoli per più video…** nella pagina Converti. Le opzioni valgono per tutti e i video vengono trascritti uno alla volta, nella coda. I risultati si chiamano `nome_sub`, oppure `nome.srt` se salvi solo il file. Se un video non ha la traccia audio scelta o non contiene parlato viene segnalato, e gli altri proseguono.

---

## Dove finiscono i file

Il risultato va accanto all'originale, con `_converted` nel nome. Dalle **Impostazioni** puoi scegliere un'altra cartella.

Un file che c'è già non viene mai coperto: il nuovo si chiama `… (2)`, `… (3)` e così via. Per sostituirlo premi **Sostituiscilo**. Nel Batch lo decidi alla voce **Se il file esiste già**.

Durante il lavoro il file ha `.part` nel nome: prende quello definitivo solo se tutto è andato bene.

---

## Foto da iPhone e foto RAW

- **HEIC**: si convertono intere e già raddrizzate. Serve FFmpeg 7.1 o successivo.
- **RAW** (DNG, CR2, NEF, ARW…): non si convertono, perché FFmpeg ne sbaglia i colori. Esportale prima in TIFF o JPEG con darktable, RawTherapee o Lightroom.

---

## Se qualcosa non va

| Problema | Che cosa fare |
|---|---|
| **«Manca FFmpeg»** | Installalo con il comando mostrato e premi **Ricontrolla**. Su Windows chiudi e riapri il programma. |
| **Un codec non compare** | Il tuo FFmpeg non lo ha. Installa una versione completa. |
| **La conversione è lenta** | Attiva **GPU (Hardware)**, oppure scegli una velocità di codifica più alta. |
| **Il file non si apre altrove** | Usa la tessera **Da condividere**: H.264 in MP4 si legge ovunque. |
| **I sottotitoli spariscono in MP4** | Quelli dei Blu-ray e dei DVD sono immagini e MP4 non li accetta. Scegli `.mkv`. |
| **Errore durante la conversione** | Apri **Log e coda** in basso: per i problemi più comuni c'è un pulsante che li risolve. |

Lingua (italiano o inglese) e tema si cambiano in **Impostazioni**, sezione **Aspetto**.

Per segnalare un problema apri una [Issue](https://github.com/PlayerintheBUG/Disagio-Production-Converter2.0/issues) e allega il testo del log.
