import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { openPath, openUrl } from "@tauri-apps/plugin-opener";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { langSetting, setLangSetting, t, tError, translatePage } from "./i18n";

interface VideoMode { width: number; height: number; fps: number | null; format: string }
interface UsbLocation { controller: string; bus: string; port_path: string; speed_mbps: number | null }
interface Source {
  id: string;
  kind: "video" | "audio";
  name: string;
  input: { format: string; device: string };
  usb: UsbLocation | null;
  modes: VideoMode[];
  /** Chiave stabile per ricordare le impostazioni (l'id, o la porta USB per due camere gemelle). */
  key: string;
  position_key: string | null;
}
interface Choice { source_id: string; mode: VideoMode | null; gregcam_profile: string | null; nickname: string | null }
interface BusLoad {
  controller: string;
  bus: string;
  speed_mbps: number | null;
  sources: string[];
  reserved: number;
  budget: number;
  level: "ok" | "tight" | "saturated" | "unknown";
}
interface TrackStatus { source_id: string; name: string; file: string; bytes: number; exited: number | null; last_log: string | null }
interface Manifest { tracks: { name: string; file: string; timecode: string; offset: number; error: string | null }[] }
type Codec = { type: "copy" } | { type: "encoder"; name: string };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const status = $("status");
let statusTimer: number | undefined;

function say(msg: string, isError = false) {
  status.textContent = isError ? tError(msg) : msg;
  status.classList.toggle("error", isError);
  clearTimeout(statusTimer);
  statusTimer = window.setTimeout(() => (status.textContent = ""), isError ? 10000 : 4000);
}

let sources: Source[] = [];
/** Scelte per sorgente: selezionata, modo, profilo GregCam. */
const choices = new Map<string, { on: boolean; mode: VideoMode | null; profile: string | null }>();
let recording = false;
/** Sorgenti spente dall'utente (camere virtuali, telefono...): restano spente ai riavvii. */
const offIds = new Set<string>(JSON.parse(localStorage.getItem("gvmr.off") || "[]"));
const saveOff = () => localStorage.setItem("gvmr.off", JSON.stringify([...offIds]));
/** Impostazioni di ogni sorgente (modalita video, profilo GregCam), ricordate tra un uso e l'altro. */
const prefs: Record<string, { mode?: string; profile?: string | null; bad?: string[] }> = JSON.parse(localStorage.getItem("gvmr.prefs") || "{}");
// Le modalita scartate valgono solo per questa sessione: una camera che non parte in
// nessuna modalita ha un altro problema, e non deve perdere le sue modalita per sempre.
for (const p of Object.values(prefs)) delete p.bad;
function savePref(key: string, p: { mode?: string; profile?: string | null; bad?: string[] }) {
  prefs[key] = { ...prefs[key], ...p };
  localStorage.setItem("gvmr.prefs", JSON.stringify(prefs));
}
/**
 * Nickname delle camere per chiave. `at` e la porta USB dell'ultima volta: se poi si collega
 * una gemella con lo stesso seriale, il nickname resta alla camera che era su quella porta.
 */
const nicks: Record<string, { name: string; at?: string }> = JSON.parse(localStorage.getItem("gvmr.nicks") || "{}");
const saveNicks = () => localStorage.setItem("gvmr.nicks", JSON.stringify(nicks));

/** Voce del nickname di una camera: prima quella legata alla porta (gemelle), poi quella dell'id. */
function nickKey(s: Source): string {
  if (s.position_key && nicks[s.position_key]) return s.position_key;
  if (nicks[s.key] || s.key !== s.position_key) return s.key;
  return Object.keys(nicks).find((k) => nicks[k].at === s.position_key) ?? s.key;
}
const nickOf = (s: Source): string | null => (s.kind === "video" ? (nicks[nickKey(s)]?.name ?? null) : null);
/** Nome da mostrare: nickname se c'e, altrimenti quello del dispositivo. */
const labelOf = (s: Source): string => nickOf(s) ?? s.name;

function setNick(s: Source, value: string) {
  const name = value.trim().replace(/\s+/g, " ");
  const old = nickKey(s);
  // Una gemella appena comparsa: da qui in poi il nickname segue la porta.
  const key = s.key === s.position_key ? s.key : old;
  delete nicks[old];
  if (name && name !== s.name) nicks[key] = { name, at: s.position_key ?? undefined };
  saveNicks();
}

/** Ricorda su che porta sta ogni camera con nickname finche e distinguibile dall'id. */
function rememberPositions() {
  for (const s of sources) {
    const n = nicks[s.key];
    if (n && s.position_key && n.at !== s.position_key) n.at = s.position_key;
  }
  saveNicks();
}

let recStart = 0;
let recTimer: number | undefined;
let lastFolder = "";
let lastLoads: BusLoad[] = [];

const modeKey = (m: VideoMode) => `${m.width}x${m.height}@${m.fps ?? ""}/${m.format}`;
const modeLabel = (m: VideoMode) =>
  `${m.width}×${m.height} · ${m.fps ? Math.round(m.fps * 100) / 100 : "?"} fps · ${m.format}`;
const speedLabel = (s: number | null) =>
  s == null ? "?" : s >= 10000 ? "USB 3.2 (10 Gbit/s)" : s >= 5000 ? "USB 3 (5 Gbit/s)" : s >= 480 ? "USB 2.0" : "USB 1.1";

function currentChoices(): Choice[] {
  return sources
    .filter((s) => choices.get(s.id)?.on)
    .map((s) => {
      const c = choices.get(s.id)!;
      return { source_id: s.id, mode: c.mode, gregcam_profile: c.profile, nickname: nickOf(s) };
    });
}

/** Modalita della sorgente, senza quelle in cui la camera non ha mai mandato immagini. */
const usableModes = (s: Source) => s.modes.filter((m) => !prefs[s.key]?.bad?.includes(modeKey(m)));

/** Modi ordinati: prima i compressi, poi risoluzione e fps decrescenti. */
function sortedModes(modes: VideoMode[]): VideoMode[] {
  const compressed = (m: VideoMode) => /MJP|JPEG|H26|AVC|HEVC/i.test(m.format);
  return [...modes].sort(
    (a, b) =>
      Number(compressed(b)) - Number(compressed(a)) ||
      b.width * b.height - a.width * a.height ||
      (b.fps ?? 0) - (a.fps ?? 0),
  );
}

const sizeKey = (m: VideoMode) => `${m.width}x${m.height}/${m.format}`;
const fpsLabel = (m: VideoMode) => `${m.fps ? Math.round(m.fps * 100) / 100 : "?"} fps`;

/**
 * Due menu: risoluzione (con il formato) e, accanto, solo le frequenze che la camera
 * ha a quella risoluzione. Cambiando risoluzione resta la frequenza scelta, o la piu vicina.
 */
function modeMenus(s: Source, c: { mode: VideoMode | null }): HTMLElement[] {
  const modes = sortedModes(usableModes(s));
  const sizeSel = document.createElement("select");
  sizeSel.setAttribute("aria-label", t("Risoluzione"));
  for (const key of new Set(modes.map(sizeKey))) {
    const m = modes.find((x) => sizeKey(x) === key)!;
    sizeSel.add(new Option(`${m.width}×${m.height} · ${m.format}`, key));
  }
  const fpsSel = document.createElement("select");
  fpsSel.className = "fps";
  fpsSel.setAttribute("aria-label", t("Fotogrammi al secondo"));
  const fillFps = () => {
    fpsSel.replaceChildren(...modes.filter((m) => sizeKey(m) === sizeSel.value).map((m) => new Option(fpsLabel(m), modeKey(m))));
    if (c.mode) fpsSel.value = modeKey(c.mode);
  };
  if (c.mode) sizeSel.value = sizeKey(c.mode);
  fillFps();
  sizeSel.disabled = fpsSel.disabled = recording;
  const choose = (m: VideoMode | undefined) => {
    if (!m) return;
    c.mode = m;
    savePref(s.key, { mode: modeKey(m) });
    fillFps();
    refreshUsb();
    scheduleMonitor();
  };
  sizeSel.addEventListener("change", () => {
    const fps = c.mode?.fps ?? 30;
    const off = (m: VideoMode) => Math.abs((m.fps ?? 30) - fps);
    choose(modes.filter((m) => sizeKey(m) === sizeSel.value).sort((a, b) => off(a) - off(b))[0]);
  });
  fpsSel.addEventListener("change", () => choose(modes.find((m) => modeKey(m) === fpsSel.value)));
  return [sizeSel, fpsSel];
}

async function renderSources() {
  const vlist = $("video-list");
  const alist = $("audio-list");
  const offList = $("video-off-list");
  vlist.replaceChildren();
  alist.replaceChildren();
  offList.replaceChildren();
  for (const s of sources) {
    if (!choices.has(s.id)) {
      const mode = s.kind === "video" ? await invoke<VideoMode | null>("suggested_mode", { sourceId: s.id, minFps: 24 }) : null;
      const saved = usableModes(s).find((m) => modeKey(m) === prefs[s.key]?.mode);
      choices.set(s.id, {
        on: !offIds.has(s.key),
        mode: saved ?? (mode && usableModes(s).some((m) => modeKey(m) === modeKey(mode)) ? mode : null) ?? sortedModes(usableModes(s))[0] ?? null,
        profile: prefs[s.key]?.profile ?? null,
      });
    }
    const c = choices.get(s.id)!;
    if (s.kind === "video" && !c.on) {
      offList.append(inactiveRow(s, c));
      continue;
    }
    const row = document.createElement("div");
    row.className = s.kind === "video" ? "source tile" : "source";
    row.dataset.id = s.id;
    if (s.kind === "video") {
      const screen = document.createElement("div");
      screen.className = "screen";
      screen.title = t("Clic per ingrandire");
      const img = document.createElement("img");
      img.alt = "";
      const last = lastFrames.get(s.id);
      if (last) img.src = last;
      const msg = document.createElement("span");
      msg.className = "screen-msg";
      msg.textContent = t("In attesa dell'immagine...");
      screen.append(img, msg);
      screen.addEventListener("click", () => openFocus(s.id));
      row.append(screen);
    }
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = c.on;
    box.disabled = recording;
    box.addEventListener("change", () => setOn(s, c, box.checked));
    row.append(box, nameCell(s));
    const meta = document.createElement("span");
    meta.className = "meta";
    meta.textContent = s.usb
      ? `${speedLabel(s.usb.speed_mbps)} · bus ${s.usb.bus} · ${t("porta")} ${s.usb.port_path}`
      : t("Posizione USB non nota");
    row.append(meta);
    if (s.kind === "video") {
      const opts = document.createElement("div");
      opts.className = "opts";
      opts.append(...modeMenus(s, c));
      const profiles = await invoke<string[]>("gregcam_profiles", { cameraId: s.id }).catch((): string[] => []);
      if (c.profile && !profiles.includes(c.profile)) c.profile = null;
      if (profiles.length) {
        const pSel = document.createElement("select");
        pSel.setAttribute("aria-label", t("Profilo GregCam"));
        pSel.add(new Option(t("Nessun profilo GregCam"), ""));
        for (const p of profiles) pSel.add(new Option(t("Profilo GregCam: {0}", p), p, false, p === c.profile));
        pSel.disabled = recording;
        pSel.addEventListener("change", () => {
          c.profile = pSel.value || null;
          savePref(s.key, { profile: c.profile });
        });
        opts.append(pSel);
      }
      row.append(opts);
      vlist.append(row);
    } else {
      const meter = document.createElement("div");
      meter.className = "meter";
      meter.innerHTML = `<span class="rms"></span><span class="peak"></span><span class="clip" title="${t("Saturazione")}"></span>`;
      row.append(meter);
      alist.append(row);
    }
  }
  $("video-off").hidden = !offList.children.length;
  if (!vlist.children.length)
    vlist.innerHTML = `<p class="hint">${t(offList.children.length ? "Nessuna camera attiva." : "Nessuna camera trovata.")}</p>`;
  if (!alist.children.length) alist.innerHTML = `<p class="hint">${t("Nessun ingresso audio trovato.")}</p>`;
}

/** Accende o spegne una sorgente: una camera spenta perde lo schermo e si chiude. */
async function setOn(s: Source, c: { on: boolean }, on: boolean) {
  c.on = on;
  if (on) offIds.delete(s.key);
  else offIds.add(s.key);
  saveOff();
  if (s.kind === "video") {
    if (!on && focusId === s.id) await closeFocus();
    await renderSources();
    scheduleMonitor();
  }
  await refreshUsb();
}

/** Riga compatta di una camera non attiva, nell'elenco sotto gli schermi. */
function inactiveRow(s: Source, c: { on: boolean }): HTMLElement {
  const row = document.createElement("label");
  row.className = "source off";
  row.dataset.id = s.id;
  const box = document.createElement("input");
  box.type = "checkbox";
  box.checked = false;
  box.disabled = recording;
  box.addEventListener("change", () => setOn(s, c, box.checked));
  row.append(box, nameCell(s));
  return row;
}

/** Nome della sorgente; per le camere con la matita per dare o cambiare il nickname. */
function nameCell(s: Source): HTMLElement {
  const cell = document.createElement("span");
  cell.className = "name";
  const text = document.createElement("span");
  text.textContent = labelOf(s);
  cell.append(text);
  if (s.kind !== "video") return cell;
  if (nickOf(s)) {
    const device = document.createElement("span");
    device.className = "device";
    device.textContent = s.name;
    cell.append(device);
  }
  const edit = document.createElement("button");
  edit.className = "nick-edit";
  edit.textContent = "✎";
  edit.title = t("Dai un nickname a questa camera");
  edit.setAttribute("aria-label", `${edit.title}: ${labelOf(s)}`);
  edit.disabled = recording;
  edit.addEventListener("click", (e) => {
    e.preventDefault();
    editNick(s, cell);
  });
  cell.append(edit);
  return cell;
}

/** Vero mentre si scrive un nickname: gli elenchi non vanno ridisegnati sotto le dita. */
const editingNick = () => document.querySelector(".nick-input") != null;

/** Invio o clic altrove salva, Esc annulla, vuoto torna al nome del dispositivo. */
function editNick(s: Source, cell: HTMLElement) {
  const input = document.createElement("input");
  input.type = "text";
  input.className = "nick-input";
  input.maxLength = 40;
  input.value = nickOf(s) ?? "";
  input.placeholder = s.name;
  input.setAttribute("aria-label", t("Nickname"));
  let closed = false;
  const close = (save: boolean) => {
    if (closed) return;
    closed = true;
    if (save) {
      setNick(s, input.value);
      const nick = nickOf(s);
      if (nick && sources.some((o) => o.id !== s.id && nickOf(o)?.toLowerCase() === nick.toLowerCase()))
        say(t("Un'altra camera si chiama già {0}", nick), true);
    }
    cell.replaceWith(nameCell(s));
    if (save) refreshUsb();
  };
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") close(true);
    if (e.key === "Escape") close(false);
  });
  input.addEventListener("blur", () => close(true));
  cell.replaceChildren(input);
  input.focus();
  input.select();
}

let listing = false;

/** Camere e microfoni collegati o staccati ad app aperta: ricontrolla ogni pochi secondi. */
async function watchDevices() {
  if (recording || listing || document.hidden || editingNick()) return;
  listing = true;
  try {
    const now = await invoke<Source[]>("list_sources");
    const key = (l: Source[]) => l.map((s) => `${s.id} ${s.key} ${s.position_key}`).sort().join("\n");
    if (!recording && !editingNick() && key(now) !== key(sources)) {
      sources = now;
      // Id uguali possono indicare camere diverse (gemelle scambiate di porta): si riparte dalle impostazioni salvate.
      choices.clear();
      rememberPositions();
      await renderSources();
      await refreshUsb();
      scheduleMonitor();
    }
  } catch {
    // Riprova al giro dopo.
  } finally {
    listing = false;
  }
}

async function loadSources() {
  try {
    sources = await invoke<Source[]>("list_sources");
    rememberPositions();
  } catch (e) {
    say(String(e), true);
    sources = [];
  }
  await renderSources();
  await refreshUsb();
  scheduleMonitor();
}

// ---------- Anteprime e livelli ----------

const lastFrames = new Map<string, string>();
let monitorTimer: number | undefined;
let focusId: string | null = null;

/** Tutte le camere e i microfoni collegati, anche quelli non selezionati per registrare. */
function monitorChoices(): Choice[] {
  return sources.filter((s) => s.kind === "audio" || choices.get(s.id)?.on).map((s) => {
    const c = choices.get(s.id);
    return { source_id: s.id, mode: c?.mode ?? null, gregcam_profile: null, nickname: nickOf(s) };
  });
}

/** Riapre le anteprime poco dopo l'ultima modifica, per non riaprire le camere a ogni clic. */
function scheduleMonitor() {
  if (recording) return;
  clearTimeout(monitorTimer);
  monitorTimer = window.setTimeout(() => {
    monitorSince = Date.now();
    invoke("start_monitor", { choices: monitorChoices() }).catch((e) => say(String(e), true));
  }, 400);
}

function rowOf(id: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`.source[data-id="${CSS.escape(id)}"]`);
}

/** Quando sono state (ri)aperte le anteprime e quando e arrivato l'ultimo fotogramma di ogni camera. */
let monitorSince = 0;
const frameAt = new Map<string, number>();
/** Secondi senza immagini dopo i quali una modalita si considera non funzionante. */
const NO_FRAME_MS = 10000;

function onPreview(id: string, jpeg: string) {
  frameAt.set(id, Date.now());
  const url = `data:image/jpeg;base64,${jpeg}`;
  lastFrames.set(id, url);
  const row = rowOf(id);
  const img = row?.querySelector<HTMLImageElement>(".screen img");
  if (img) {
    img.src = url;
    row!.querySelector(".screen")!.classList.add("live");
  }
  if (focusId === id) $<HTMLImageElement>("focus-img").src = url;
}

/** dBFS -> percentuale della barra (da -60 a 0 dB). */
const dbToPct = (db: number) => Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
const clipUntil = new Map<string, number>();

function onLevel(id: string, peak: number, rms: number) {
  const meter = rowOf(id)?.querySelector<HTMLElement>(".meter");
  if (!meter) return;
  meter.querySelector<HTMLElement>(".rms")!.style.width = `${dbToPct(rms)}%`;
  const p = meter.querySelector<HTMLElement>(".peak")!;
  p.style.left = `calc(${dbToPct(peak)}% - 2px)`;
  p.className = `peak ${peak > -3 ? "hot" : peak > -12 ? "warm" : ""}`;
  if (peak > -0.5) clipUntil.set(id, Date.now() + 2000);
  meter.querySelector(".clip")!.classList.toggle("on", (clipUntil.get(id) ?? 0) > Date.now());
}

async function pollMonitorStatus() {
  const list = recording
    ? await invoke<TrackStatus[] | null>("recording_status").catch(() => null)
    : await invoke<TrackStatus[]>("monitor_status").catch(() => []);
  for (const st of list ?? []) {
    const row = rowOf(st.source_id);
    const msg = row?.querySelector<HTMLElement>(".screen-msg");
    if (msg && st.exited != null) {
      msg.textContent = t("Camera non disponibile: {0}", st.last_log ?? String(st.exited));
      row!.querySelector(".screen")!.classList.remove("live");
    }
    if (!recording) await checkNoFrames(st.source_id, st.exited != null ? st.last_log : null);
  }
}

/**
 * Una camera aperta che non manda immagini in una modalita (succede quando il sistema
 * la dichiara ma la camera non la regge): la modalita viene scartata e ricordata,
 * e si passa alla successiva.
 */
/** Cambi automatici di modalita per sorgente in questa sessione: oltre un limite il problema non e la modalita. */
const autoSwitches = new Map<string, number>();

async function checkNoFrames(id: string, exitLog: string | null) {
  const s = sources.find((x) => x.id === id);
  const c = choices.get(id);
  if (!s || s.kind !== "video" || !c?.on || !c.mode || editingNick()) return;
  const since = monitorSince;
  if ((frameAt.get(id) ?? 0) > since) return;
  // Processo uscito senza un fotogramma: subito, a meno che la camera sia occupata da un'altra app.
  const exited = exitLog != null;
  if (exited && /busy|lock|occupat|denied|permission/i.test(exitLog)) return;
  if (!exited && Date.now() - since < NO_FRAME_MS) return;
  if ((autoSwitches.get(id) ?? 0) >= 3) return;
  autoSwitches.set(id, (autoSwitches.get(id) ?? 0) + 1);
  const bad = modeKey(c.mode);
  const next = sortedModes(usableModes(s)).find((m) => modeKey(m) !== bad);
  if (!next) return;
  savePref(s.key, { bad: [...(prefs[s.key]?.bad ?? []), bad] });
  say(t("{0}: nessuna immagine in {1}, passo a {2}", labelOf(s), modeLabel(c.mode), modeLabel(next)), true);
  c.mode = next;
  savePref(s.key, { mode: modeKey(next) });
  await renderSources();
  await refreshUsb();
  scheduleMonitor();
}

async function openFocus(id: string) {
  const s = sources.find((x) => x.id === id);
  focusId = id;
  $("focus-name").textContent = s ? labelOf(s) : id;
  const img = $<HTMLImageElement>("focus-img");
  img.src = lastFrames.get(id) ?? "";
  $("focus").hidden = false;
  $("focus").classList.remove("actual");
  monitorSince = Date.now();
  await invoke("set_focus", { sourceId: id }).catch((e) => say(String(e), true));
}

async function closeFocus() {
  focusId = null;
  $("focus").hidden = true;
  monitorSince = Date.now();
  await invoke("set_focus", { sourceId: null }).catch(() => {});
}

async function refreshUsb() {
  lastLoads = await invoke<BusLoad[]>("usb_check", { choices: currentChoices() }).catch(() => []);
  const list = $("bus-list");
  list.replaceChildren();
  const nameOf = (id: string) => {
    const s = sources.find((x) => x.id === id);
    return s ? labelOf(s) : id;
  };
  for (const l of lastLoads) {
    const div = document.createElement("div");
    div.className = `bus ${l.level}`;
    const pct = Math.round((l.reserved / (l.budget || 1)) * 100);
    const title = document.createElement("div");
    title.textContent =
      l.level === "unknown"
        ? t("Posizione USB non nota")
        : t("Controller {0} · bus {1} · {2} · {3}%", l.controller || "?", l.bus, speedLabel(l.speed_mbps), pct);
    div.append(title);
    if (l.level !== "unknown") {
      const bar = document.createElement("div");
      bar.className = "bar";
      const fill = document.createElement("span");
      fill.style.width = `${Math.min(pct, 100)}%`;
      bar.append(fill);
      div.append(bar);
    } else {
      const p = document.createElement("p");
      p.className = "hint";
      p.textContent = t("Su questo sistema la posizione USB non è ancora letta: arriverà nelle prossime versioni.");
      div.append(p);
    }
    const ul = document.createElement("ul");
    ul.className = "members";
    for (const id of l.sources) {
      const li = document.createElement("li");
      li.textContent = nameOf(id);
      ul.append(li);
    }
    div.append(ul);
    list.append(div);
  }
  if (!lastLoads.length) list.innerHTML = `<p class="hint">${t("Seleziona delle sorgenti nella scheda Registra.")}</p>`;

  const warn = $("usb-warning");
  const msgs = lastLoads
    .filter((l) => l.level === "saturated" || l.level === "tight")
    .map((l) => {
      const pct = Math.round((l.reserved / (l.budget || 1)) * 100);
      return l.level === "saturated"
        ? t("Bus USB {0} al {1}%: {2} potrebbero non partire insieme. Spostane una su un altro controller o abbassa risoluzione e fotogrammi.", l.bus, pct, l.sources.map(nameOf).join(", "))
        : t("Bus USB {0} al {1}%: senza margine.", l.bus, pct);
    });
  warn.hidden = msgs.length === 0;
  warn.textContent = msgs.join(" ");
}

async function loadEncoders() {
  const sel = $<HTMLSelectElement>("codec");
  sel.replaceChildren(new Option(t("Copia diretta dalla camera (consigliato, nessuna ricodifica)"), "copy"));
  const hint = $("codec-hint");
  hint.textContent = t(
    "La copia diretta salva lo stream MJPEG o H.264 così come esce dalla camera: nessun carico sul computer, qualità piena, file grandi in MJPEG. Su Mac non è possibile e si usa l'encoder della scheda video.",
  );
  try {
    const list = await invoke<string[]>("encoders");
    for (const e of list) {
      const hw = /_(videotoolbox|nvenc|qsv|amf|mf|vaapi)$/.test(e);
      sel.add(new Option(hw ? t("Encoder hardware: {0}", e) : t("Encoder software: {0}", e), e));
    }
    const saved = localStorage.getItem("gvmr.codec");
    if (saved && [...sel.options].some((o) => o.value === saved)) sel.value = saved;
  } catch (e) {
    say(String(e), true);
  }
  sel.addEventListener("change", () => {
    localStorage.setItem("gvmr.codec", sel.value);
    hint.textContent =
      sel.value === "copy"
        ? t(
            "La copia diretta salva lo stream MJPEG o H.264 così come esce dalla camera: nessun carico sul computer, qualità piena, file grandi in MJPEG. Su Mac non è possibile e si usa l'encoder della scheda video.",
          )
        : t("L'encoder hardware della scheda video comprime in H.264 o HEVC: file piccoli, poco carico sul processore.");
  });
}

function codec(): Codec {
  const v = $<HTMLSelectElement>("codec").value;
  return v === "copy" ? { type: "copy" } : { type: "encoder", name: v };
}

const pad = (n: number) => String(n).padStart(2, "0");
function tick() {
  const s = Math.floor((Date.now() - recStart) / 1000);
  $("timer").textContent = `${pad(Math.floor(s / 3600))}:${pad(Math.floor(s / 60) % 60)}:${pad(s % 60)}`;
}

const mb = (b: number) => `${(b / 1048576).toFixed(1)} MB`;

async function pollStatus() {
  const st = await invoke<TrackStatus[] | null>("recording_status").catch(() => null);
  if (!st) return;
  const ul = $("track-status");
  ul.replaceChildren();
  for (const s of st) {
    const li = document.createElement("li");
    li.className = s.exited == null ? "" : "failed";
    const a = document.createElement("span");
    a.textContent = s.name;
    const b = document.createElement("span");
    b.textContent = s.exited == null ? `${t("registra")} · ${mb(s.bytes)}` : t("fermata ({0})", s.last_log ?? s.exited);
    li.append(a, b);
    ul.append(li);
  }
}

async function startStop() {
  const btn = $<HTMLButtonElement>("rec-button");
  if (!recording) {
    const ch = currentChoices();
    if (!ch.length) return say(t("Seleziona almeno una sorgente"), true);
    if (lastLoads.some((l) => l.level === "saturated") && btn.dataset.confirm !== "1") {
      btn.dataset.confirm = "1";
      btn.textContent = t("Registra lo stesso");
      $("usb-warning").scrollIntoView({ behavior: "smooth" });
      return;
    }
    btn.dataset.confirm = "";
    try {
      const folder = $<HTMLInputElement>("folder").value;
      localStorage.setItem("gvmr.folder", folder);
      const res = await invoke<{ folder: string; warnings: string[] }>("start_recording", { choices: ch, folder, codec: codec() });
      recording = true;
      lastFolder = res.folder;
      recStart = Date.now();
      recTimer = window.setInterval(() => {
        tick();
        pollStatus();
      }, 1000);
      btn.textContent = t("■ Ferma");
      btn.classList.add("recording");
      $("open-folder").hidden = true;
      say(res.warnings.length ? res.warnings.join(" · ") : t("Registrazione avviata in {0}", res.folder), res.warnings.length > 0);
      await renderSources();
    } catch (e) {
      say(String(e), true);
    }
  } else {
    btn.disabled = true;
    say(t("Chiusura dei file..."));
    try {
      const m = await invoke<Manifest>("stop_recording");
      const ul = $("track-status");
      ul.replaceChildren();
      for (const tr of m.tracks) {
        const li = document.createElement("li");
        li.className = tr.error ? "failed" : "";
        li.textContent = tr.error ? `${tr.name}: ${tr.error}` : `${tr.file} · TC ${tr.timecode} · +${tr.offset.toFixed(3)} s`;
        ul.append(li);
      }
      say(t("Registrazione salvata: {0} file", m.tracks.filter((x) => !x.error).length));
    } catch (e) {
      say(String(e), true);
    }
    recording = false;
    clearInterval(recTimer);
    btn.disabled = false;
    btn.textContent = t("● Registra");
    btn.classList.remove("recording");
    $("open-folder").hidden = false;
    await renderSources();
    scheduleMonitor();
  }
}

let pendingUpdate: Update | null = null;

async function checkUpdates(manual: boolean) {
  const info = $("update-info");
  const install = $<HTMLButtonElement>("update-install");
  const current = await getVersion().catch(() => "?");
  if (manual) info.textContent = t("Versione installata: {0} · controllo in corso...", current);
  try {
    pendingUpdate = await check();
    if (pendingUpdate) {
      info.textContent = t("Versione installata: {0} · disponibile la {1}", current, pendingUpdate.version);
      install.hidden = false;
      say(t("È disponibile GregMultiVideoRecorder {0}: installala da Preferenze", pendingUpdate.version));
    } else {
      info.textContent = t("Versione installata: {0} · è la più recente", current);
      install.hidden = true;
    }
  } catch (e) {
    info.textContent = t("Versione installata: {0}", current);
    if (manual) say(t("Controllo aggiornamenti non riuscito: {0}", String(e)), true);
  }
}

async function installUpdate() {
  if (!pendingUpdate || recording) return;
  const info = $("update-info");
  const install = $<HTMLButtonElement>("update-install");
  install.disabled = true;
  let total = 0;
  let done = 0;
  try {
    await pendingUpdate.downloadAndInstall((ev) => {
      if (ev.event === "Started") total = ev.data.contentLength ?? 0;
      if (ev.event === "Progress") {
        done += ev.data.chunkLength;
        info.textContent = total ? t("Scaricamento {0}%", Math.round((done / total) * 100)) : t("Scaricamento...");
      }
      if (ev.event === "Finished") info.textContent = t("Installazione...");
    });
    await relaunch();
  } catch (e) {
    say(t("Aggiornamento non riuscito: {0}", String(e)), true);
    install.disabled = false;
  }
}

function wire() {
  document.querySelectorAll<HTMLButtonElement>("#tabs button").forEach((b) =>
    b.addEventListener("click", () => {
      document.querySelectorAll("#tabs button").forEach((x) => x.classList.toggle("active", x === b));
      document.querySelectorAll(".tab").forEach((s) => s.classList.toggle("active", s.id === b.dataset.tab));
    }),
  );
  $("rec-button").addEventListener("click", startStop);
  $("focus-close").addEventListener("click", closeFocus);
  $("focus-actual").addEventListener("click", () => $("focus").classList.toggle("actual"));
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !$("focus").hidden) closeFocus();
  });
  $("open-folder").addEventListener("click", () => lastFolder && openPath(lastFolder).catch((e) => say(String(e), true)));
  $("folder-pick").addEventListener("click", async () => {
    const dir = await openDialog({ directory: true, defaultPath: $<HTMLInputElement>("folder").value });
    if (typeof dir === "string") $<HTMLInputElement>("folder").value = dir;
  });
  const lang = $<HTMLSelectElement>("pref-lang");
  lang.value = langSetting();
  lang.addEventListener("change", () => {
    setLangSetting(lang.value as "auto" | "it" | "en");
    location.reload();
  });
  const auto = $<HTMLInputElement>("pref-update-check");
  auto.checked = localStorage.getItem("gvmr.updateCheck") !== "0";
  auto.addEventListener("change", () => localStorage.setItem("gvmr.updateCheck", auto.checked ? "1" : "0"));
  $("update-check").addEventListener("click", () => checkUpdates(true));
  $("update-install").addEventListener("click", installUpdate);
  getVersion()
    .then((v) => {
      $("update-info").textContent = t("Versione installata: {0}", v);
      $("app-version").textContent = t("Versione {0} - beta", v);
    })
    .catch(() => {});
  document.querySelectorAll<HTMLAnchorElement>("a.ext").forEach((a) =>
    a.addEventListener("click", (e) => {
      e.preventDefault();
      openUrl(a.href).catch((err) => say(String(err), true));
    }),
  );
  if (auto.checked) setTimeout(() => checkUpdates(false), 3000);
}

async function init() {
  translatePage();
  wire();
  await listen<{ source_id: string; jpeg: string }>("preview", (e) => onPreview(e.payload.source_id, e.payload.jpeg));
  await listen<{ source_id: string; peak_db: number; rms_db: number }>("level", (e) =>
    onLevel(e.payload.source_id, e.payload.peak_db, e.payload.rms_db),
  );
  window.setInterval(pollMonitorStatus, 2000);
  $<HTMLInputElement>("folder").value = localStorage.getItem("gvmr.folder") || (await invoke<string>("default_folder"));
  invoke<string>("ffmpeg_version")
    .then((v) => ($("ffmpeg-info").textContent = v))
    .catch((e) => ($("ffmpeg-info").textContent = tError(String(e))));
  await loadSources();
  window.setInterval(watchDevices, 4000);
  loadEncoders();
}

init();
