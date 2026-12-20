# Piano di GregMultiVideoRecorder

## Scelte di architettura

| Tema | Scelta | Perché |
| --- | --- | --- |
| Cattura | FFmpeg come programma separato (sidecar), un processo per sorgente | Stesso comando sui tre sistemi; se una camera si blocca le altre continuano; nessun legame di licenza con l'app (FFmpeg LGPL resta un eseguibile a parte). GStreamer avrebbe richiesto di installare decine di plugin per sistema. |
| Sincronia | Ora di sistema su ogni pacchetto (`-use_wallclock_as_timestamps 1 -copyts`), poi timecode nel MOV e `time_reference` nel WAV | Gli editor sincronizzano per timecode senza claps. Scostamento misurato fra tre sorgenti dimostrative: 16 ms. |
| Deriva audio | `aresample=async` sull'orologio di sistema | Ogni microfono USB ha il suo quarzo: senza correzione in un'ora deriva di decine di millisecondi. |
| File durante la registrazione | MKV/MKA, poi rimux senza ricodifica | Se il computer si spegne il MKV resta leggibile. |
| Codifica | Copia diretta dello stream MJPEG/H.264 (default), oppure encoder hardware | Copia = zero CPU con molte camere. Su Mac AVFoundation consegna frame già decompressi: si usa VideoToolbox. |
| Camere e profili | `gregcam-core` dal repository di GregCam (dipendenza git) | Stessi id camera: i profili di GregCam si applicano prima di registrare. Più avanti si può spostare in un repository "suite" separato. |
| Banda USB | Stima della banda riservata per bus, avviso sopra il 75%, conferma sopra il 100% | Una webcam USB 2.0 può riservare fino a 24,6 MB/s anche in MJPEG; il bus ne concede circa 48. |
| FFmpeg incluso | Windows e Linux: build statiche LGPL di BtbN. Mac: compilato in CI (universale, VideoToolbox), con cache | Nessuna build LGPL universale per Mac affidabile da scaricare. |
| Anteprime e livelli | Seconda uscita dello stesso FFmpeg su stdout: JPEG per le camere (480 px a 6 fps, 1280 px a 15 fps per quella ingrandita), PCM mono 16 kHz per i microfoni (picco e RMS ogni 50 ms) | Una camera non si può aprire due volte. Le anteprime restano attive anche durante la registrazione, e le sorgenti non selezionate restano in anteprima. Ingrandire una camera la riapre per un istante, solo quando non registra. |
| Posizione USB su Mac | `ioreg -p IOUSB`: il byte alto del locationID è il controller (ogni USB-C del MacBook ha il suo), USB 2 e USB 3 contati a parte | Abbinata alla camera con l'id di GregCam (vid, pid, seriale o location). |
| Aggiornamenti | Stessa chiave di firma di GregCam (stesso secret `TAURI_SIGNING_PRIVATE_KEY`) | Una sola chiave per la suite. |

## Tappe

1. **0.1 - fondamenta** (questa versione): elenco sorgenti, mappa USB su Linux, registrazione e timecode, app con Registra / Mappa USB / Preferenze, CI per i tre sistemi.
2. **0.2 - prove vere e monitoraggio** (richiesta di Gregorio del 20/12): uno schermo per ogni camera collegata, ingrandibile per regolare; un indicatore di livello per ogni microfono; posizione USB su Mac. Prove con le camere di test (Elgato Facecam, Depstech, "WEB CAM", 12MP USB3) su MacGreg, WinSalotto, WinScrittoio e MintBook.
3. **0.3 - comodità**: posizione USB su Windows (SetupAPI), spazio disco stimato, pulsante "allinea" che taglia tutti i file allo stesso istante per chi non usa il timecode.
4. **Poi**: scorciatoie e comandi per Stream Deck come GregCam, firma Windows (Certum) e Apple, libreria della suite in un repository separato se serve a un terzo strumento.

## Cose da verificare sulle macchine di test

- Windows: che FFmpeg apra le camere con il "nome alternativo" `@device_pnp_...` (gestisce due camere con lo stesso nome).
- Mac: permesso camera e microfono chiesto dall'app e valido anche per FFmpeg avviato da lei.
- Due camere USB 2.0 sullo stesso hub: che l'avviso di saturazione corrisponda a quello che succede davvero.
- Depstech 3A05:6366 e "WEB CAM" 1B3F:1147: quali modi MJPEG dichiarano e a quanti fps arrivano davvero.
