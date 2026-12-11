// Logs page: a live activity feed (gateway requests, PHP errors, database / web-server / app events, what RUSTAMP did)
// plus the raw log files the servers write.
import { esc, icon, toast, Button, Chips } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api, invoke } from "./ctx.js";

const SOURCES = [
  { id: "", label: "All" }, { id: "gateway", label: "Requests" }, { id: "php", label: "PHP" }, { id: "database", label: "Database" },
  { id: "webserver", label: "Web server" }, { id: "app", label: "Apps" }, { id: "mail", label: "Mail" }, { id: "system", label: "RUSTAMP" },
];
const KEEP = 1500;

const LOG = { tab: "live", source: "", site: "", level: "info", q: "", follow: true, entries: [], last: 0, files: [], dir: "", file: "", text: "", size: 0, cut: false, err: "", timer: 0, busy: false, gen: 0 };
try { const u = JSON.parse(localStorage.getItem("rustamp.logs.ui") || "{}"); for (const k of ["tab", "source", "site", "level", "follow"]) if (u[k] !== undefined) LOG[k] = u[k]; } catch { /* defaults */ }
const save = () => { try { localStorage.setItem("rustamp.logs.ui", JSON.stringify({ tab: LOG.tab, source: LOG.source, site: LOG.site, level: LOG.level, follow: LOG.follow })); } catch { /* not persisted */ } };

const two = (n) => String(n).padStart(2, "0");
const clock = (ts) => { const d = new Date(ts); return `${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`; };
const fmtSize = (n) => (n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : n >= 1024 ? Math.round(n / 1024) + " KB" : n + " B");
const srcLabel = (id) => t((SOURCES.find((s) => s.id === id) || { label: id }).label);

const row = (e) => `<div class="logrow logrow--${esc(e.level)}"><time>${clock(e.ts)}</time><span class="logrow__src logrow__src--${esc(e.source)}">${esc(srcLabel(e.source))}</span><span class="logrow__site">${esc(e.site)}</span><span class="logrow__msg">${esc(e.msg)}</span></div>`;

const $ = (id) => document.getElementById(id);
const atBottom = (el) => el.scrollHeight - el.scrollTop - el.clientHeight < 40;

function paint() {
  const box = $("log-rows");
  if (!box) return;
  box.innerHTML = LOG.entries.length ? LOG.entries.map(row).join("") : `<div class="log__empty subtle">${esc(LOG.err || t("Nothing logged yet. Open a website and its requests show up here."))}</div>`;
  if (LOG.follow) box.scrollTop = box.scrollHeight;
  const n = $("log-count"); if (n) n.textContent = t("{n} lines", { n: LOG.entries.length });
}

function paintFile() {
  const pre = $("log-filetext"), meta = $("log-filemeta");
  if (pre) { pre.textContent = LOG.file ? LOG.text || t("(empty)") : t("Pick a log file."); if (LOG.follow) pre.scrollTop = pre.scrollHeight; }
  if (meta) meta.textContent = LOG.file ? `${fmtSize(LOG.size)}${LOG.cut ? " · " + t("showing the last 256 KB") : ""}` : "";
}

/** Called by the app after it swaps in the page HTML. */
export function logsAfterRender() { LOG.tab === "live" ? paint() : paintFile(); }

const query = (after) => `/api/logs?after=${after}&limit=${after ? 500 : 800}&source=${encodeURIComponent(LOG.source)}&site=${encodeURIComponent(LOG.site)}&level=${LOG.level}&q=${encodeURIComponent(LOG.q)}`;

async function pull(reset = false) {
  if (LOG.busy && !reset) return;
  const gen = reset ? ++LOG.gen : LOG.gen;
  LOG.busy = true;
  try {
    if (reset) { LOG.entries = []; LOG.last = 0; }
    const r = await api("GET", query(LOG.last));
    if (gen !== LOG.gen) return; // filters changed while this was in flight
    LOG.err = "";
    LOG.last = r.last;
    if (r.entries.length || reset) {
      const box = $("log-rows"), stick = !box || atBottom(box) || LOG.follow;
      LOG.entries = LOG.entries.concat(r.entries).slice(-KEEP);
      if (reset || !box || LOG.entries.length >= KEEP) paint();
      else {
        box.querySelector(".log__empty")?.remove();
        box.insertAdjacentHTML("beforeend", r.entries.map(row).join(""));
        if (stick && LOG.follow) box.scrollTop = box.scrollHeight;
        const n = $("log-count"); if (n) n.textContent = t("{n} lines", { n: LOG.entries.length });
      }
    }
  } catch (e) { LOG.err = String(e); if (reset) paint(); }
  finally { LOG.busy = false; }
}

async function loadFiles() {
  try {
    const r = await api("GET", "/api/logs/files");
    LOG.files = r.files; LOG.dir = r.dir;
    if (!LOG.file || !LOG.files.some((f) => f.name === LOG.file)) LOG.file = LOG.files[0]?.name || "";
  } catch (e) { LOG.err = String(e); }
}

async function loadFile() {
  if (!LOG.file) { LOG.text = ""; paintFile(); return; }
  try { const r = await api("GET", `/api/logs/file?name=${encodeURIComponent(LOG.file)}`); LOG.text = r.text; LOG.size = r.size; LOG.cut = r.truncated; }
  catch (e) { LOG.text = String(e); LOG.size = 0; LOG.cut = false; }
  paintFile();
}

async function tick() {
  if (ctx.state.page !== "logs") return;
  if (LOG.tab === "live") await pull(false);
  else if (LOG.follow) await loadFile();
}

export async function startLogs() {
  stopLogs();
  if (LOG.tab === "live") await pull(true); else { await loadFiles(); ctx.rerender(true); await loadFile(); }
  LOG.timer = setInterval(tick, 1500);
}
export function stopLogs() { clearInterval(LOG.timer); LOG.timer = 0; }

export function logsPage(pageTitle, sites) {
  const live = LOG.tab === "live";
  const actions = Button({ label: t("Open folder"), action: "open-folder", arg: LOG.dir || "", iconName: "folder", disabled: !LOG.dir }) + Button({ label: live ? t("Clear") : t("Empty this file"), action: "log-clear", iconName: "refresh" });
  const tabs = Chips({ items: [{ id: "live", label: t("Activity") }, { id: "files", label: t("Files") }], active: LOG.tab, action: "log-tab" });
  const follow = `<label class="log__follow"><input type="checkbox" id="log-follow"${LOG.follow ? " checked" : ""}> ${esc(t("Follow"))}</label>`;
  let body;
  if (live) {
    const opts = [`<option value="">${esc(t("All websites"))}</option>`, ...sites.map((s) => `<option value="${esc(s.domain)}"${s.domain === LOG.site ? " selected" : ""}>${esc(s.domain)}</option>`)].join("");
    const lv = [["info", "All levels"], ["warn", "Warnings and errors"], ["error", "Errors only"]].map(([v, l]) => `<option value="${v}"${v === LOG.level ? " selected" : ""}>${esc(t(l))}</option>`).join("");
    body = `<div class="log__bar">${Chips({ items: SOURCES.map((s) => ({ id: s.id || "all", label: t(s.label) })), active: LOG.source || "all", action: "log-src" })}</div>
      <div class="log__bar"><select id="log-site" class="select">${opts}</select><select id="log-level" class="select">${lv}</select>
        <input id="log-q" class="input log__q" type="search" placeholder="${esc(t("Search the log…"))}" value="${esc(LOG.q)}" autocomplete="off">${follow}
        <span class="subtle" id="log-count"></span><button type="button" class="btn btn--ghost btn--sm" data-action="log-copy">${icon("logs", 14)}<span>${esc(t("Copy"))}</span></button></div>
      <div id="log-rows" class="log__rows" role="log" aria-live="off"></div>`;
  } else {
    const opts = LOG.files.map((f) => `<option value="${esc(f.name)}"${f.name === LOG.file ? " selected" : ""}>${esc(f.name)} (${fmtSize(f.size)})</option>`).join("") || `<option value="">${esc(t("No log files yet"))}</option>`;
    body = `<div class="log__bar"><select id="log-file" class="select log__file">${opts}</select>${follow}<span class="subtle" id="log-filemeta"></span>
      <button type="button" class="btn btn--ghost btn--sm" data-action="log-refresh">${icon("refresh", 14)}<span>${esc(t("Refresh"))}</span></button></div>
      <pre id="log-filetext" class="log__file-text"></pre>`;
  }
  return pageTitle(t("Logs"), t("Requests, PHP errors and server events of your websites, live."), actions) + `<div class="log">${tabs}${body}</div>`;
}

const reload = () => { save(); ctx.rerender(true); startLogs(); };

export const LOGS_ACTIONS = {
  "log-tab": (a) => { LOG.tab = a; reload(); },
  "log-src": (a) => { LOG.source = a === "all" ? "" : a; reload(); },
  "log-refresh": async () => { await loadFiles(); ctx.rerender(true); await loadFile(); },
  "log-copy": async () => {
    const text = LOG.entries.map((e) => `${clock(e.ts)} ${e.level.toUpperCase()} ${e.source}${e.site ? " [" + e.site + "]" : ""} ${e.msg}`).join("\n");
    try { await navigator.clipboard.writeText(text); toast(t("Copied"), "ok"); } catch { toast(t("Could not copy"), "bad"); }
  },
  "log-clear": async () => {
    try {
      await api("POST", "/api/logs/clear", LOG.tab === "live" ? {} : { file: LOG.file });
      if (LOG.tab === "live") { LOG.entries = []; paint(); } else { await loadFiles(); ctx.rerender(true); await loadFile(); }
    } catch (e) { toast(String(e), "bad"); }
  },
};

let qTimer = 0;
/** Input / change events from the page controls. Returns true when handled. */
export function logsInput(e) {
  const id = e.target.id;
  if (id === "log-site") { LOG.site = e.target.value; reload(); }
  else if (id === "log-level") { LOG.level = e.target.value; reload(); }
  else if (id === "log-q") { LOG.q = e.target.value; clearTimeout(qTimer); qTimer = setTimeout(() => { ctx.rerender(true); pull(true); }, 250); }
  else if (id === "log-file") { LOG.file = e.target.value; loadFile(); }
  else if (id === "log-follow") { LOG.follow = e.target.checked; save(); LOG.tab === "live" ? paint() : paintFile(); }
  else return false;
  return true;
}
