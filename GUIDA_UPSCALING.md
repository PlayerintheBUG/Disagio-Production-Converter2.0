# Guida all'upscaling

La pagina **Upscaling** ingrandisce i video con l'intelligenza artificiale. Ci sono tre motori, tutti **opzionali**: il resto del programma funziona anche senza.

| Motore | Quando usarlo | Cosa serve | Da scaricare |
|---|---|---|---|
| **ArtCNN** | Anime e uso generale | Una scheda con Vulkan (NVIDIA, AMD, Intel) e ffmpeg completo | 2,9 MB |
| **NVIDIA RTX** | Video reali compressi: streaming, vecchi download | Una scheda NVIDIA RTX, serie 20 o successiva | 114 MB |
| **Video2X** | Altri modelli, oppure più fotogrammi al secondo | Una scheda con Vulkan e il programma Video2X | circa 230 MB |

Se non sai quale scegliere, parti da **ArtCNN**.

## Installare su Linux

### 1. Controlla ffmpeg (serve ad ArtCNN)

```bash
ffmpeg -hide_banner -h filter=libplacebo | grep custom_shader_path
```

Se compare una riga con `custom_shader_path` sei a posto. Se non compare nulla, installa ffmpeg dai pacchetti della tua distribuzione:

```bash
sudo pacman -S ffmpeg          # Arch, CachyOS, Manjaro
```

```bash
sudo apt install ffmpeg        # Debian 12+, Ubuntu 24.04+
```

### 2. Installa il motore dal programma

1. Apri la pagina **Upscaling** e scegli **ArtCNN** o **NVIDIA RTX**.
2. Premi **Installa**. Il programma scarica i file e li controlla uno per uno.
3. Quando sulla tessera compare **Pronto**, puoi usarlo.

Se interrompi il download, la volta dopo riprende da dove era arrivato. Per togliere un motore premi **Rimuovi**. Per scaricare serve `curl`, di solito già presente.

Per il motore NVIDIA servono anche i driver proprietari, versione **570.190 o successiva**. Per vedere la tua:

```bash
nvidia-smi --query-gpu=name,driver_version --format=csv
```

NVIDIA garantisce il funzionamento su Ubuntu, Debian e RHEL. Sulle altre distribuzioni non dà garanzie, ma noi l'abbiamo provato su CachyOS (Arch) con una RTX 4070 SUPER e funziona.

### 3. Installazione a mano (facoltativa)

Fa la stessa cosa del pulsante. Gli stessi comandi sono nella pagina, alla voce **Installazione manuale**, da copiare con un clic.

ArtCNN:

```bash
mkdir -p ~/.local/share/ffgui/upscale/artcnn && cd ~/.local/share/ffgui/upscale/artcnn
for f in C4F16 C4F16_DN C4F16_DS C4F32 C4F32_DN C4F32_DS; do
  curl -fLO "https://raw.githubusercontent.com/Artoriuz/ArtCNN/0837e5326e710f49e2ab0a8d995da0708047442e/GLSL/ArtCNN_$f.glsl"
done
```

NVIDIA RTX (a mano si scarica il pacchetto intero, 444 MB):

```bash
mkdir -p ~/.local/share/ffgui/upscale/nvidia-vsr
curl -fL -o /tmp/nvidia_vfx.zip https://pypi.nvidia.com/nvidia-vfx/nvidia_vfx-0.2.1.0-cp312-abi3-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl
unzip -j -o /tmp/nvidia_vfx.zip 'nvvfx/libs/*' 'nvidia_vfx.libs/*' -d ~/.local/share/ffgui/upscale/nvidia-vsr
```

### Video2X

Scarica l'AppImage da <https://github.com/k4yt3x/video2x/releases>, rendila eseguibile e indicala nel programma con **Scegli eseguibile…**.

## Installare su Windows

> Il motore NVIDIA su Windows usa la stessa interfaccia ufficiale di NVIDIA, ma **non è ancora stato provato** su un PC Windows con scheda RTX. Se qualcosa non va, apri una segnalazione con il testo del **Log** della pagina.

1. Installa ffmpeg **completo** da PowerShell. La versione «essentials» non va bene per ArtCNN, perché non ha libplacebo:

   ```powershell
   winget install Gyan.FFmpeg
   ```

2. Riapri il programma, vai in **Upscaling**, scegli il motore e premi **Installa**.
3. Per il motore NVIDIA servono i driver **570.65 o successivi** e il [Visual C++ Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe), spesso già presente.

Per installare a mano, apri **Installazione manuale** nella pagina e incolla i comandi in PowerShell. I file vanno in `%APPDATA%\ffgui\upscale\`.

## Usarlo

1. Scegli il video, oppure trascinalo nella finestra.
2. Scegli quanto ingrandire: **2×**, **3×** o **4×**. Da Full HD a 4K è 2×. Con **1× · Rifinisci** la risoluzione resta la stessa e l'immagine viene migliorata.
3. Premi **Avvia upscaling**. Audio, sottotitoli e capitoli restano nel file. Se qualcosa non si può conservare, per esempio la copertina, la pagina lo dice prima di iniziare.

### Vedere prima come verrà

Premi **Confronta prima/dopo**: il programma ingrandisce circa 2 secondi in 5 punti del video, con le opzioni scelte. A sinistra della linea c'è l'originale ingrandito normalmente, a destra il risultato.

- Rotella per lo zoom, trascina per spostarti, doppio clic per rivedere tutto.
- **Heatmap** mostra dove l'immagine è cambiata di più. Non sono errori: è dove il motore ha lavorato. La scala sotto l'immagine dice quanto: il rosso pieno è una differenza dal 12,5% in su.
- **💾 Esporta** salva in una cartella le immagini prima, dopo e heatmap di tutti i punti pronti.
- Cambi un'opzione? Premi **Aggiorna**: i punti restano gli stessi.
- Con più video selezionati scegli dall'elenco quale provare. Con Video2X il confronto non c'è ancora.

### Migliorare un video senza ingrandirlo

Scegli **1× · Rifinisci**: un 4K resta 4K. Utile se il video è morbido, compresso male o è un «4K finto», cioè ricavato da uno più piccolo.

- **NVIDIA RTX, Nitidezza**: è la più efficace sulle immagini morbide. Parti dal 50%: più su i bordi possono diventare ruvidi e il rumore risalta.
- **NVIDIA RTX, Pulizia**: toglie rumore e blocchi di compressione, ma ammorbidisce un po'.
- **NVIDIA RTX, Pulizia + Nitidezza**: prima toglie il rumore, poi definisce i bordi, con due intensità separate. È la scelta per i video morbidi e rumorosi, e impiega circa il doppio.
- **ArtCNN**: dimezza l'immagine e la ricostruisce. È più discreto e adatto ai 4K finti; su un video già nitido può togliere dettagli fini.
- Il risultato si chiama `film_rifinito.mkv`. Prova prima con **Confronta prima/dopo**: dipende molto dal video.
- Con Video2X non c'è.

### Più video insieme

Premi **Scegli più video…** o **Scegli cartella…**, oppure trascina una cartella sulla pagina. Le opzioni valgono per tutti.

- I video entrano nella coda e vengono elaborati **uno alla volta**, con le opzioni che c'erano quando hai premuto **Avvia**.
- Da una cartella si prendono anche le sottocartelle. I video che sembrano già ingranditi, come `film_x2.mkv` o `film_rifinito.mkv`, vengono saltati; se li scegli a mano vengono elaborati.
- Ogni risultato va accanto all'originale, o nella cartella di uscita predefinita, senza coprire file esistenti.
- Se un video dà errore gli altri proseguono: il motivo si legge nella coda. Un risultato interrotto resta con `.partial` nel nome.

**ArtCNN**
- **Rete**: *Veloce* va bene quasi sempre. *Accurata* cambia pochissimo ed è circa quattro volte più lenta.
- **Aspetto**: *Nitido* toglie il rumore e definisce i contorni, *Neutro* ingrandisce e basta, *Morbido* toglie il rumore e ammorbidisce.

**NVIDIA RTX**
- **Alta** è il punto di partenza consigliato.
- **Massima** interviene di più, per video compressi male.
- **Video pulito** è per sorgenti di ottima qualità.
- Per i video **HDR** è meglio ArtCNN: il modello NVIDIA è pensato per i video normali e perde i metadati di luminosità.

Il video finale si codifica in automatico con la scheda video, se è possibile. Con la sola CPU in 4K ci vuole molto di più.

**Qualità del file** su *Media* è già visivamente identica al risultato senza perdita. Un film di 2 ore in 4K pesa comunque parecchio: nelle prove con un video da telefono, circa 27 GB con *Media* e 16 GB con *Bassa*.

### Quanto è veloce

Da Full HD a 4K, con una RTX 4070 SUPER e codifica H.265 sulla scheda:

| Motore | Fotogrammi al secondo | Un film di 2 ore |
|---|---|---|
| ArtCNN, rete Veloce | circa 160 | circa 18 minuti |
| ArtCNN, rete Accurata | circa 30 | circa 1 ora e 35 minuti |
| NVIDIA RTX, qualità Alta | circa 160 | circa 18 minuti |
| NVIDIA RTX, qualità Massima | circa 130 | circa 22 minuti |

I tempi del film sono calcolati a 24 fotogrammi al secondo, senza contare imprevisti.

### Cosa aspettarsi

L'upscaling rende il video più definito, ma non ricrea dettagli che non ci sono. Su filmati molto rovinati o molto piccoli il miglioramento è modesto con tutti i motori.

## Se qualcosa non va

| Messaggio | Cosa fare |
|---|---|
| *ffmpeg non ha il filtro libplacebo* | Installa ffmpeg completo, come indicato sopra |
| *Vulkan non è disponibile* | Aggiorna il driver della scheda video. Su Linux AMD e Intel serve anche il pacchetto Vulkan di Mesa: `vulkan-radeon` o `vulkan-intel` su Arch, `mesa-vulkan-drivers` su Debian e Ubuntu |
| *scheda video non supportata* | Il motore NVIDIA vuole una RTX: usa ArtCNN |
| *driver NVIDIA troppo vecchio* | Aggiorna il driver |
| *memoria video insufficiente* | Chiudi giochi e altri programmi pesanti, oppure ingrandisci di meno |
| *Verifica fallita per…* | Il download era danneggiato: premi di nuovo **Installa** |

## Licenze

- **ArtCNN** è di João Chrisóstomo, con licenza MIT: <https://github.com/Artoriuz/ArtCNN>
- **NVIDIA Video Super Resolution** è un componente proprietario che si scarica direttamente da NVIDIA. Installandolo accetti la [licenza NVIDIA](https://www.nvidia.com/en-us/agreements/enterprise-software/nvidia-software-license-agreement/). DPC non lo include e non lo distribuisce.
