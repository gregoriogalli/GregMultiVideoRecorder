// Traduzioni dell'interfaccia. Le chiavi sono il testo italiano: se manca una voce resta l'italiano.
// {0}, {1}... sono i segnaposto dei valori. Stesso schema di GregCam.

export type Lang = "it" | "en";

const EN: Record<string, string> = {
  // Schede
  "Registra": "Record",
  "Mappa USB": "USB map",
  "Preferenze": "Preferences",
  // Registra
  "Camere": "Cameras",
  "Microfoni e ingressi audio": "Microphones and audio inputs",
  "Ogni microfono diventa un file WAV a 48 kHz. L'audio di ogni microfono USB viene riallineato all'orologio del computer, così non va fuori sincrono nelle registrazioni lunghe. Per molti microfoni un'interfaccia audio con più ingressi resta la scelta più solida.":
    "Each microphone becomes a 48 kHz WAV file. The audio of every USB microphone is realigned to the computer clock, so it does not drift in long recordings. For many microphones, an audio interface with several inputs is still the most solid choice.",
  "Dove e come": "Where and how",
  "Cartella": "Folder",
  "Scegli": "Choose",
  "Codifica video": "Video encoding",
  "● Registra": "● Record",
  "■ Ferma": "■ Stop",
  "Apri cartella": "Open folder",
  "Nessuna camera trovata.": "No camera found.",
  "Nessuna camera attiva.": "No active camera.",
  "{0}: nessuna immagine in {1}, passo a {2}": "{0}: no image in {1}, switching to {2}",
  "Camere non attive": "Inactive cameras",
  "Nessun ingresso audio trovato.": "No audio input found.",
  "Risoluzione": "Resolution",
  "Fotogrammi al secondo": "Frames per second",
  "Nickname": "Nickname",
  "Dai un nickname a questa camera": "Give this camera a nickname",
  "Un'altra camera si chiama già {0}": "Another camera is already called {0}",
  "Premi ✎ per dare un nickname a una camera: distingue due camere uguali e diventa il nome del suo file.":
    "Press ✎ to give a camera a nickname: it tells two identical cameras apart and becomes the name of its file.",
  "Profilo GregCam": "GregCam profile",
  "Nessun profilo GregCam": "No GregCam profile",
  "Profilo GregCam: {0}": "GregCam profile: {0}",
  "Copia diretta dalla camera (consigliato, nessuna ricodifica)": "Direct copy from the camera (recommended, no re-encoding)",
  "Encoder hardware: {0}": "Hardware encoder: {0}",
  "Encoder software: {0}": "Software encoder: {0}",
  "La copia diretta salva lo stream MJPEG o H.264 così come esce dalla camera: nessun carico sul computer, qualità piena, file grandi in MJPEG. Su Mac non è possibile e si usa l'encoder della scheda video.":
    "Direct copy saves the MJPEG or H.264 stream exactly as the camera sends it: no load on the computer, full quality, large files with MJPEG. On Mac it is not possible and the graphics card encoder is used.",
  "L'encoder hardware della scheda video comprime in H.264 o HEVC: file piccoli, poco carico sul processore.":
    "The graphics card hardware encoder compresses to H.264 or HEVC: small files, little CPU load.",
  "Bus USB {0} al {1}%: {2} potrebbero non partire insieme. Spostane una su un altro controller o abbassa risoluzione e fotogrammi.":
    "USB bus {0} at {1}%: {2} may not start together. Move one to another controller or lower resolution and frame rate.",
  "Bus USB {0} al {1}%: senza margine.": "USB bus {0} at {1}%: no headroom.",
  "Registra lo stesso": "Record anyway",
  "Registrazione avviata in {0}": "Recording started in {0}",
  "Registrazione salvata: {0} file": "Recording saved: {0} files",
  "Chiusura dei file...": "Closing files...",
  "registra": "recording",
  "fermata ({0})": "stopped ({0})",
  "Seleziona almeno una sorgente": "Select at least one source",
  // Anteprime
  "Clic per ingrandire": "Click to enlarge",
  "In attesa dell'immagine...": "Waiting for the image...",
  "Camera non disponibile: {0}": "Camera not available: {0}",
  "Saturazione": "Clipping",
  "Anteprima a 1280 pixel per regolare fuoco ed esposizione": "1280-pixel preview to adjust focus and exposure",
  "Dimensione reale": "Actual size",
  "Chiudi": "Close",
  "Clic su un'immagine per ingrandirla. Le anteprime sono a bassa risoluzione per non pesare sul computer: quella ingrandita sale a 1280 pixel.":
    "Click an image to enlarge it. Previews are low resolution to keep the load on the computer down: the enlarged one goes up to 1280 pixels.",
  // Mappa USB
  "Banda per bus USB": "Bandwidth per USB bus",
  "Le camere sullo stesso bus si dividono la banda. Una webcam USB 2.0 può riservarne metà anche in MJPEG: se un bus è pieno, sposta una camera su una porta di un altro controller (spesso le porte sul retro e quelle frontali sono controller diversi) o abbassa risoluzione e fotogrammi.":
    "Cameras on the same bus share its bandwidth. A USB 2.0 webcam can reserve half of it even in MJPEG: if a bus is full, move a camera to a port on another controller (back and front ports are often different controllers) or lower resolution and frame rate.",
  "Posizione USB non nota": "USB position unknown",
  "porta": "port",
  "Su questo sistema la posizione USB non è ancora letta: arriverà nelle prossime versioni.":
    "On this system the USB position is not read yet: it will come in a future version.",
  "Controller {0} · bus {1} · {2} · {3}%": "Controller {0} · bus {1} · {2} · {3}%",
  "Seleziona delle sorgenti nella scheda Registra.": "Select some sources in the Record tab.",
  // Preferenze
  "Lingua": "Language",
  "Automatica (lingua del sistema)": "Automatic (system language)",
  "FFmpeg non trovato: {0}": "FFmpeg not found: {0}",
  "Aggiornamenti": "Updates",
  "Controlla all'avvio": "Check at startup",
  "Cerca aggiornamenti": "Check for updates",
  "Installa e riavvia": "Install and restart",
  "Versione installata: -": "Installed version: -",
  "Versione installata: {0}": "Installed version: {0}",
  "Versione installata: {0} · controllo in corso...": "Installed version: {0} · checking...",
  "Versione installata: {0} · disponibile la {1}": "Installed version: {0} · {1} available",
  "Versione installata: {0} · è la più recente": "Installed version: {0} · up to date",
  "È disponibile GregMultiVideoRecorder {0}: installala da Preferenze": "GregMultiVideoRecorder {0} is available: install it from Preferences",
  "Controllo aggiornamenti non riuscito: {0}": "Update check failed: {0}",
  "Scaricamento {0}%": "Downloading {0}%",
  "Scaricamento...": "Downloading...",
  "Installazione...": "Installing...",
  "Aggiornamento non riuscito: {0}": "Update failed: {0}",
  "Supportami seguendomi su:": "Support me by following me on:",
  "È GRATIS!": "IT'S FREE!",
  "Versione - beta": "Version - beta",
  "Versione {0} - beta": "Version {0} - beta",
};

const STORE_KEY = "gvmr.lang";

export function langSetting(): "auto" | Lang {
  const v = localStorage.getItem(STORE_KEY);
  return v === "it" || v === "en" ? v : "auto";
}

export function setLangSetting(v: "auto" | Lang) {
  localStorage.setItem(STORE_KEY, v);
}

export const lang: Lang = (() => {
  const s = langSetting();
  if (s !== "auto") return s;
  return (navigator.language || "en").toLowerCase().startsWith("it") ? "it" : "en";
})();

export function t(it: string, ...args: (string | number)[]): string {
  const base = lang === "en" ? (EN[it] ?? it) : it;
  return base.replace(/\{(\d+)\}/g, (_, i) => String(args[Number(i)] ?? ""));
}

/** Traduce i testi statici della pagina (nodi di testo e attributi title, placeholder, aria-label). */
export function translatePage() {
  document.documentElement.lang = lang;
  if (lang === "it") return;
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const nodes: Text[] = [];
  while (walker.nextNode()) nodes.push(walker.currentNode as Text);
  for (const n of nodes) {
    const raw = n.nodeValue ?? "";
    const text = raw.trim();
    if (text && EN[text]) n.nodeValue = raw.replace(text, EN[text]);
  }
  document.querySelectorAll<HTMLElement>("[title],[placeholder],[aria-label]").forEach((el) => {
    for (const attr of ["title", "placeholder", "aria-label"]) {
      const v = el.getAttribute(attr);
      if (v && EN[v]) el.setAttribute(attr, EN[v]);
    }
  });
}

// Messaggi che arrivano dal motore (Rust), in italiano.
const EN_ERRORS: [RegExp, string][] = [
  [/FFmpeg non trovato/g, "FFmpeg not found"],
  [/ne accanto all'app ne nel PATH/g, "neither next to the app nor in PATH"],
  [/errore di FFmpeg/g, "FFmpeg error"],
  [/sorgente non trovata/g, "source not found"],
  [/registrazione gia in corso/g, "recording already in progress"],
  [/nessuna registrazione in corso/g, "no recording in progress"],
  [/Nessuna sorgente selezionata/g, "No source selected"],
  [/profilo "(.*)" non trovato/g, 'profile "$1" not found'],
  [/controlli non applicati/g, "controls not applied"],
];

export function tError(msg: string): string {
  if (lang === "it") return msg;
  return EN_ERRORS.reduce((m, [re, en]) => m.replace(re, en), msg);
}
