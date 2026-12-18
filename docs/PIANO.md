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
| Aggiornamenti | Stessa chiave di firma di GregCam (stesso secret `TAURI_SIGNING_PRIVATE_KEY`) | Una sola chiave per la suite. |

## Tappe

1. **0.1 - fondamenta** (questa versione): elenco sorgenti, mappa USB su Linux, registrazione e timecode, app con Registra / Mappa USB / Preferenze, CI per i tre sistemi.
2. **0.2 - prove vere**: camere di test (Elgato Facecam, Depstech, "WEB CAM") su MacGreg, WinSalotto, WinScrittoio e MintBook; posizione USB su Windows (SetupAPI) e Mac (IOKit); correzioni ai nomi dei dispositivi.
3. **0.3 - comodità**: anteprima a bassa frequenza per inquadrare, VU meter dei microfoni, spazio disco stimato, pulsante "allinea" che taglia tutti i file allo stesso istante per chi non usa il timecode.
4. **Poi**: scorciatoie e comandi per Stream Deck come GregCam, firma Windows (Certum) e Apple, libreria della suite in un repository separato se serve a un terzo strumento.

## Cose da verificare sulle macchine di test

- Windows: che FFmpeg apra le camere con il "nome alternativo" `@device_pnp_...` (gestisce due camere con lo stesso nome).
- Mac: permesso camera e microfono chiesto dall'app e valido anche per FFmpeg avviato da lei.
- Due camere USB 2.0 sullo stesso hub: che l'avviso di saturazione corrisponda a quello che succede davvero.
- Depstech 3A05:6366 e "WEB CAM" 1B3F:1147: quali modi MJPEG dichiarano e a quanti fps arrivano davvero.
