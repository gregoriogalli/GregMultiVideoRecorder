# GregMultiVideoRecorder

Registra da un unico computer **più webcam USB e più microfoni** in file separati e sincronizzati, su **macOS, Windows e Linux**. È il secondo strumento della suite Greg, dopo [GregCam](https://github.com/gregoriogalli/GregCam): usa la stessa libreria per le camere, quindi applica i profili di GregCam prima di registrare.

## Cosa fa

- Elenca camere e ingressi audio, con i modi video di ogni camera (risoluzione, fotogrammi, formato) e propone il migliore in **MJPEG o H.264**, che occupano meno banda USB.
- **Mappa USB**: raggruppa le sorgenti per controller e bus, stima la banda che ogni camera riserva alla risoluzione scelta e avvisa prima di registrare se un bus è saturo.
- **Uno schermo per ogni camera** collegata e **un indicatore di livello per ogni microfono**, anche durante la registrazione. Clic su uno schermo per ingrandirlo a 1280 pixel e regolare fuoco ed esposizione.
- **Nickname per ogni camera** (matita accanto al nome): distingue due camere uguali, compare in tutta l'app e diventa il nome del file registrato. Due camere con lo stesso modello e lo stesso seriale si riconoscono dalla porta USB: vanno lasciate sulle loro porte.
- Registra ogni sorgente in un file a parte: **copia diretta** dello stream della camera (nessuna ricodifica) oppure **encoder hardware** della scheda video (VideoToolbox, NVENC, Quick Sync, AMF, Media Foundation, VAAPI).
- **Sincronia**: tutti i file prendono l'ora dallo stesso orologio di sistema. Alla fine il video diventa MOV con **timecode** e l'audio WAV Broadcast con `time_reference`: DaVinci Resolve e Premiere li allineano da soli ("sincronizza per timecode"). Un file `sessione.json` riporta l'ora di inizio e lo scostamento di ogni traccia.
- L'audio di ogni microfono USB viene riallineato all'orologio del computer, così non deriva nelle registrazioni lunghe.
- Interfaccia in italiano e inglese, aggiornamenti automatici.

## Come funziona una registrazione

```
camere e microfoni ──► un processo FFmpeg per sorgente, ora di sistema su ogni pacchetto
                       (-use_wallclock_as_timestamps 1 -copyts) ──► file .mkv / .mka
                                                                      (sicuri se il PC si spegne)
stop ──► rimux senza ricodifica ──► .mov con timecode, .wav con time_reference, sessione.json
```

## Struttura

```
crates/gvmr-core   libreria: sorgenti, mappa USB e banda, comandi FFmpeg, registrazione, timecode
  src/devices/       camere (via gregcam-core) e microfoni (ALSA, dshow, AVFoundation)
  src/usb.rs         banda per bus e avvisi
  src/plan.rs        argomenti di FFmpeg per ogni sorgente
  src/session.rs     avvio, stop, finalizzazione
crates/gvmr-cli    comando `gvmr` per provare tutto senza interfaccia
app/               app Tauri 2 (interfaccia in TypeScript, nessun framework)
scripts/           FFmpeg LGPL da includere nell'app
```

`gregcam-core` arriva dal repository di GregCam come dipendenza git.

## Sviluppo

Requisiti: [Rust](https://rustup.rs), Node.js 22, FFmpeg nel PATH. Su Mac Xcode o i Command Line Tools; su Linux `libwebkit2gtk-4.1-dev librsvg2-dev`.

```sh
# prova senza interfaccia
cargo run -p gvmr-cli -- list
cargo run -p gvmr-cli -- usb
cargo run -p gvmr-cli -- encoders
cargo run -p gvmr-cli -- monitor 5           # anteprime e livelli per 5 secondi
cargo run -p gvmr-cli -- record 10            # tutte le sorgenti, 10 secondi

# senza camere: due camere e un microfono finti generati da FFmpeg
GVMR_DEMO=1 cargo run -p gvmr-cli -- record 5

# app: copia l'FFmpeg installato come sidecar, poi avvia
scripts/fetch-ffmpeg.sh system
cd app && npm install && npm run tauri dev
```

Le build per i tre sistemi le fa GitHub Actions a ogni push (`.github/workflows/build.yml`); da "Run workflow" con *release* attivo pubblica gli installer e il `latest.json` per gli aggiornamenti.

## Stato

Prima versione (0.1.0). Il core e la riga di comando sono provati su Linux con sorgenti dimostrative; nessuna camera vera è ancora stata provata.

Da fare: allineamento al fotogramma per chi non usa il timecode, firma Windows con il certificato di GregCam, firma Apple.

## Installazione su Mac

L'app non è ancora firmata da Apple. Dopo averla trascinata in Applicazioni, al primo avvio macOS la blocca: premi "Fine" (non "Sposta nel Cestino"), apri Impostazioni di Sistema > Privacy e sicurezza, scorri in fondo e clicca "Apri comunque". Poi consenti l'accesso a camera e microfono. Le istruzioni, in italiano e inglese, sono anche nel file `LEGGIMI - Installazione.txt` dentro il DMG.

## Installazione su Windows

Gli installer non sono ancora firmati. Se compare SmartScreen, clicca "Ulteriori informazioni" e poi "Esegui comunque". Se è attivo Smart App Control, Windows blocca l'app senza eccezioni: dettagli in `LEGGIMI-Windows.txt`, allegato a ogni release.

## Privacy

GregMultiVideoRecorder non raccoglie né invia dati: le registrazioni restano nella cartella che scegli. L'unica connessione è il controllo degli aggiornamenti sulle release di GitHub di questo repository, disattivabile in Preferenze.

## Licenza

GregMultiVideoRecorder è di Gregorio Galli ed è distribuita con licenza [Apache 2.0](LICENSE).
Chi la ridistribuisce, anche modificata, deve conservare il file [NOTICE](NOTICE) e citare Gregorio Galli come autore originale.
Gli installer includono [FFmpeg](https://ffmpeg.org) in versione LGPL, come programma separato.
