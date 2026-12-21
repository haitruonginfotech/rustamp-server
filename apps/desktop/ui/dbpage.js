import { esc, icon, StatusPill, Button, PageSection, DataTable, showModal, closeModal, confirmDialog, toast, pending } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api, invoke } from "./ctx.js";
import { withProgress } from "./busy.js";

// RUSTAMP's own database server (MySQL or MariaDB on port 3306) and one-click WordPress install.

const DB = { info: null, err: "", loading: false };
const PMA = { info: null, err: "", timer: null, busy: new Set() };
const CHK = {}; // tool kind -> { latest, update, installed } | { err }
const $ = (id) => document.getElementById(id);
const SIDE = ["wp-"]; // job ids used by the WordPress installer

export async function loadDb() {
  if (DB.loading) return;
  DB.loading = true;
  try { DB.info = await api("GET", "/api/db"); DB.err = ""; } catch (e) { DB.err = String(e); }
  DB.loading = false; ctx.rerender();
  loadPma();
}

export const loadApps = () => loadPma();

async function loadPma() {
  try { PMA.info = await api("GET", "/api/phpmyadmin"); PMA.err = ""; PMA.tries = 0; } catch (e) {
    PMA.err = String(e);
    // the daemon may still be starting: ask again a few times so the Apps menu does not stay empty
    if (!PMA.info && (PMA.tries = (PMA.tries || 0) + 1) <= 8) setTimeout(loadPma, 2500);
  }
  const jobs = PMA.info?.jobs || [];
  const running = new Set(jobs.filter((j) => !["done", "error"].includes(j.state)).map((j) => j.id));
  for (const id of PMA.busy) {
    if (running.has(id)) continue;
    const j = jobs.find((x) => x.id === id), kind = id.replace("tool:", "");
    if (j?.state === "done") { delete CHK[kind]; toast(t("{n} is ready", { n: KIND[kind] || kind })); ctx.refresh(true); }
    else if (j?.state === "error") toast(j.error, "bad");
  }
  PMA.busy = running;
  ctx.chrome?.(); // the Apps menu follows what is installed
  if (running.size && !PMA.timer) PMA.timer = setInterval(loadPma, 1000);
  if (!running.size && PMA.timer) { clearInterval(PMA.timer); PMA.timer = null; }
  ctx.rerender();
}

const STEP_T = { downloading: "Downloading {n}…", verifying: "Verifying the download…", extracting: "Unpacking…", configuring: "Putting it in place…" };
const KIND = { phpmyadmin: "phpMyAdmin", adminer: "Adminer", adminneo: "AdminNeo", app: "PHP app" };
const SITE = { phpmyadmin: "https://www.phpmyadmin.net/", adminer: "https://www.adminer.org/", adminneo: "https://www.adminneo.org/" };
const jobOf = (kind) => (PMA.info?.jobs || []).find((j) => j.id === "tool:" + kind);
const jobBusy = (kind) => { const j = jobOf(kind); return !!j && !["done", "error"].includes(j.state); };

function toolCard(x, run) {
  const managed = x.managed, kind = x.kind, c = CHK[kind], job = jobOf(kind), busy = jobBusy(kind);
  const checking = pending.has("chk:" + kind);
  const ver = x.version ? `<span class="pill pill--sm pill--accent"><b>v${esc(x.version)}</b></span>` : `<span class="pill pill--sm"><b>${esc(t("version unknown"))}</b></span>`;
  let status = "";
  if (busy) status = `<div class="note note--row"><i class="spin" aria-hidden="true"></i><span>${esc(t(STEP_T[job.state] || "Working…", { n: job.version || KIND[kind] }))}</span></div>`;
  else if (job?.state === "error") status = `<div class="note note--bad">${esc(job.error)}</div>`;
  else if (c?.err) status = `<div class="note note--bad">${esc(c.err)}</div>`;
  else if (c?.update) status = `<div class="note note--row note--new">${icon("download", 14)}<span>${esc(t("New version {v} is available", { v: c.latest }))}</span></div>`;
  else if (c) status = `<div class="note note--row">${icon("check", 14)}<span>${esc(t("You have the newest version ({v})", { v: c.latest }))}</span></div>`;
  const acts = [Button({ label: t("Open"), variant: "primary", action: "pma-open", arg: x.url, iconName: "external", disabled: busy })];
  if (managed) {
    acts.push(Button({ label: checking ? t("Checking…") : t("Check update"), variant: "secondary", action: "tool-check", arg: kind, iconName: "refresh", loading: checking, disabled: checking || busy }));
    if (c?.update) acts.push(Button({ label: t("Update to {v}", { v: c.latest }), variant: "primary", action: "tool-update", arg: kind, iconName: "download", disabled: busy }));
    if ((x.saved || []).length) acts.push(Button({ label: t("Versions ({n})", { n: x.saved.length }), variant: "ghost", action: "tool-versions", arg: kind, disabled: busy }));
  }
  const addr = esc(new URL(x.url).host + "/" + x.name + "/");
  return `<div class="tool">
    <div class="tool__head"><div class="tool__title"><b>${esc(KIND[kind] || x.name)}</b>${ver}</div>
      ${SITE[kind] ? `<button type="button" class="link" data-action="pma-open" data-arg="${esc(SITE[kind])}" title="${esc(t("Official website"))}">${esc(new URL(SITE[kind]).host)}${icon("external", 13)}</button>` : ""}</div>
    <div class="tool__meta"><div><span>${esc(t("Address"))}</span><code>${addr}</code></div><div><span>${esc(t("Folder"))}</span><code>${esc(x.folder)}</code></div></div>
    ${status}
    <div class="tool__actions">${acts.join("")}</div>
  </div>`;
}

const DB_TOOLS = ["phpmyadmin", "adminer", "adminneo"];
const APP_NOTE = {
  phpmyadmin: "Browse tables, edit rows, run SQL, import and export. The classic MySQL / MariaDB web tool.",
  adminer: "One small file that does the same job as phpMyAdmin, with a lighter interface.",
  adminneo: "A maintained fork of Adminer with a modern look and extra features.",
};

/** Sidebar entries for the "Apps" section: what sits in <root>\apps, plus the official tools not installed yet. */
export function appsNav() {
  const i = PMA.info;
  if (!i) return [];
  const have = (i.tools || []).map((x) => ({ id: "app:" + x.name, label: KIND[x.kind] || x.name, iconName: DB_TOOLS.includes(x.kind) ? "databases" : "folder" }));
  const missing = (i.missing || []).map((k) => ({ id: "app:" + k, label: KIND[k] || k, iconName: "databases", muted: true }));
  return [...have, ...missing];
}

/** One app's page: its card (open, check update, versions) or an install card when it is not there yet. */
export function appPage(page, pageTitle) {
  const key = page.replace(/^app:/, "");
  const i = PMA.info;
  const title = (k) => KIND[k] || k;
  const scanning = pending.has("pma-scan");
  const rescan = Button({ label: scanning ? t("Scanning…") : t("Rescan"), variant: "ghost", action: "pma-rescan", iconName: "refresh", loading: scanning, disabled: scanning });
  if (!i) return pageTitle(title(key), "", rescan) + `<div class="table-wrap"><div class="empty-row">${esc(PMA.err || t("Loading…"))}</div></div>`;
  const x = (i.tools || []).find((y) => y.name === key);
  const kind = x?.kind || key;
  let body = "";
  if (!i.php) body += `<div class="note note--bad">${esc(t("These tools need PHP. Download a PHP version on the PHP page first."))}</div>`;
  if (x) {
    if (DB_TOOLS.includes(x.kind) && DB.info && !DB.info.running && DB.info.engines?.length) body += `<div class="note">${esc(t("The database server is stopped. Opening this app starts it first."))}</div>`;
    body += `<div class="tools">${toolCard(x, dbRunning())}</div>`;
    body += `<p class="muted tool__foot">${esc(t("It signs in with the database account automatically; change the account on the Server page and it follows."))}</p>`;
  } else {
    const busy = jobBusy(kind), job = jobOf(kind);
    let st = "";
    if (busy) st = `<div class="note note--row"><i class="spin" aria-hidden="true"></i><span>${esc(t(STEP_T[job.state] || "Working…", { n: job.version || title(kind) }))}</span></div>`;
    else if (job?.state === "error") st = `<div class="note note--bad">${esc(job.error)}</div>`;
    body += `<div class="card"><div class="card__body"><p>${esc(t("{n} is not installed yet. RUSTAMP downloads it from the official website into {p}.", { n: title(kind), p: i.apps_dir }))}</p>${st}<div class="tool__actions">${Button({ label: t("Install {n}", { n: title(kind) }), variant: "primary", action: "tool-install", arg: kind, iconName: "download", loading: busy, disabled: !i.php || busy })}</div></div></div>`;
  }
  return pageTitle(title(kind), t(APP_NOTE[kind] || "A PHP app found in the apps folder. It opens at localhost/<folder>."), rescan) + body;
}

export const dbRunning = () => !!DB.info?.running;
export const dbInfo = () => DB.info;

const fmtSize = (n) => (n >= 1073741824 ? (n / 1073741824).toFixed(1) + " GB" : n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : n >= 1024 ? Math.round(n / 1024) + " KB" : n + " B");
const COLLATIONS = ["utf8mb4_unicode_ci", "utf8mb4_general_ci", "utf8mb4_0900_ai_ci", "utf8mb4_bin", "utf8_general_ci", "latin1_swedish_ci"];

/** Start / stop, engine, address and account of RUSTAMP's database server (shown on the Server page). */
export function dbServerSection() {
  const i = DB.info;
  if (!i) return PageSection({ title: t("Database server"), body: `<div class="table-wrap"><div class="empty-row">${esc(DB.err || t("Loading…"))}</div></div>` });
  const starting = pending.has("db-start"), stopping = pending.has("db-stop");
  const none = !i.engines.length;
  const engine = i.running ? i.engine : i.chosen;
  const pill = i.running ? StatusPill({ tone: "live", value: t("Running") }) : StatusPill({ tone: "neutral", value: t("Stopped") });
  const btn = i.running
    ? Button({ label: stopping ? t("Stopping…") : t("Stop"), variant: "secondary", action: "db-stop", loading: stopping, disabled: starting })
    : Button({ label: starting ? t("Starting… (first start prepares the data folder)") : t("Start"), variant: "primary", action: "db-start", loading: starting, disabled: none });
  const info = `<div class="kvlist">
      <div class="kvrow"><span>${esc(t("Engine"))}</span>${none ? `<b>${esc(t("none installed"))}</b>` : `<span class="inline"><select id="db-engine" aria-label="${esc(t("Engine"))}">${i.engines.map((e) => `<option value="${esc(e.key)}"${e.key === engine ? " selected" : ""}>${esc((e.kind === "mysql" ? "MySQL " : "MariaDB ") + e.version)}</option>`).join("")}</select>${Button({ label: t("Use this engine"), variant: "secondary", action: "db-engine", disabled: starting || stopping })}</span>`}</div>
      <div class="kvrow"><span>${esc(t("Connect to"))}</span><b>127.0.0.1:${esc(i.port)}</b></div>
      <div class="kvrow"><span>${esc(t("User / password"))}</span><span class="inline"><b>${esc(i.user || "root")} / ${i.pass_set ? "••••••••" : esc(t("(empty)"))}</b>${Button({ label: t("Change"), variant: "secondary", action: "db-account", iconName: "settings" })}</span></div>
    </div>`;
  const hint = none ? `<div class="note note--bad">${esc(t("No MySQL or MariaDB installed yet. Download one on the MySQL or MariaDB page, then come back here."))}</div>` : "";
  const foot = `<div class="card__foot">${Button({ label: t("Manage Databases"), variant: "secondary", action: "nav", arg: "databases", iconName: "databases" })}</div>`;
  return PageSection({ title: t("Database server"), subtitle: t("RUSTAMP runs its own server. It starts with the app on port 3306, or on 3307 when another program already holds 3306."), actions: pill + btn, body: `<div class="card"><div class="card__body">${hint}${info}</div>${foot}</div>` });
}

/** "Manage Databases": every database on RUSTAMP's server, with add / edit / drop, no phpMyAdmin needed. */
export function databasesPage(pageTitle) {
  const i = DB.info;
  const title = t("Manage Databases"), sub = t("Create, edit and drop the databases on RUSTAMP's database server. Each site can have its own.");
  if (!i) return pageTitle(title, sub) + `<div class="table-wrap"><div class="empty-row">${esc(DB.err || t("Loading…"))}</div></div>`;
  const add = Button({ label: t("Import .sql"), variant: "secondary", action: "db-import", iconName: "upload", disabled: !i.running }) + Button({ label: t("Add database"), variant: "primary", action: "db-add", iconName: "plus", disabled: !i.running });
  if (!i.running) {
    const starting = pending.has("db-start");
    const none = !i.engines.length;
    return pageTitle(title, sub, add) + `<div class="card"><div class="card__body"><div class="note ${none ? "note--bad" : ""}">${esc(none ? t("No MySQL or MariaDB installed yet. Download one on the MySQL or MariaDB page.") : t("The database server is stopped."))}</div>
      <div class="tool__actions">${none ? Button({ label: t("Open MySQL"), variant: "primary", action: "nav", arg: "mysql" }) : Button({ label: starting ? t("Starting… (first start prepares the data folder)") : t("Start the database server"), variant: "primary", action: "db-start", loading: starting, disabled: starting })}${Button({ label: t("Server settings"), variant: "ghost", action: "nav", arg: "server" })}</div></div></div>`;
  }
  const rows = i.database_details || (i.databases || []).map((name) => ({ name, collation: "", tables: 0, size: 0 }));
  const conn = `<div class="note note--row">${icon("check", 14)}<span>${esc(t("Connected to {e} at 127.0.0.1:{p} as {u}", { e: i.engine, p: i.port, u: i.user || "root" }))}</span></div>`;
  const table = rows.length
    ? DataTable({ columns: [
        { label: t("Database"), render: (x) => `<div class="cell-title">${esc(x.name)}</div>` },
        { label: t("Collation"), render: (x) => `<span class="mono muted">${esc(x.collation || "—")}</span>` },
        { label: t("Tables"), render: (x) => esc(x.tables) },
        { label: t("Size"), render: (x) => esc(fmtSize(x.size)) },
        { label: "", cls: "col-actions", render: (x) => Button({ label: t("Import"), variant: "ghost", action: "db-import", arg: x.name }) + Button({ label: t("Edit"), variant: "ghost", action: "db-edit", arg: x.name }) + Button({ label: t("Drop"), variant: "ghost", action: "db-drop", arg: x.name }) },
      ], rows })
    : `<div class="table-wrap"><div class="empty-row">${esc(t("No databases yet. Add one for a site."))}</div></div>`;
  return pageTitle(title, sub, add) + conn + table;
}

function dbForm(name) {
  const cur = (DB.info?.database_details || []).find((x) => x.name === name);
  const col = cur?.collation || "utf8mb4_unicode_ci";
  const opts = [...new Set([col, ...COLLATIONS])].map((c) => `<option value="${esc(c)}"${c === col ? " selected" : ""}>${esc(c)}</option>`).join("");
  showModal({
    title: name ? t("Edit {n}", { n: name }) : t("Add database"),
    body: `<form class="form" id="dbf" autocomplete="off" data-name="${esc(name || "")}">
      <label class="field"><span>${esc(t("Database name"))}</span><input id="dbf-name" value="${esc(name || "")}" placeholder="${esc(t("new_database_name"))}" spellcheck="false"${name ? " disabled" : ""}></label>
      <label class="field"><span>${esc(t("Collation"))}</span><select id="dbf-col">${opts}</select></label>
      <p class="muted">${esc(name ? t("Changes the default collation for new tables. Existing tables keep theirs. A database cannot be renamed here.") : t("Letters, digits and _ only. utf8mb4_unicode_ci suits WordPress."))}</p></form>`,
    footer: Button({ label: t("Cancel"), variant: "ghost", action: "close-modal" }) + Button({ label: name ? t("Save") : t("Create database"), variant: "primary", action: "db-form-submit" }),
  });
}

function importForm(name) {
  const dbs = DB.info?.databases || [];
  const opts = dbs.filter((d) => !["information_schema", "performance_schema", "mysql", "sys"].includes(d)).map((d) => `<option value="${esc(d)}"${d === name ? " selected" : ""}>${esc(d)}</option>`).join("");
  showModal({
    title: t("Import a .sql file"),
    body: `<form class="form" id="impf" autocomplete="off">
      <label class="field"><span>${esc(t("SQL file"))}</span><span class="inline"><input id="imp-file" placeholder="D:\\backup\\site.sql" spellcheck="false" style="flex:1">${Button({ label: t("Browse…"), variant: "secondary", action: "db-import-browse", iconName: "folder" })}</span></label>
      <label class="field"><span>${esc(t("Import into"))}</span><select id="imp-db"><option value="">${esc(t("Choose a database…"))}</option>${opts}</select></label>
      <label class="field"><span>${esc(t("Or create a new database"))}</span><input id="imp-new" placeholder="${esc(t("new_database_name"))}" spellcheck="false"></label>
      <label class="check"><input type="checkbox" id="imp-replace" checked> <span>${esc(t("Replace the old data: empty the database, then load the file (the result is exactly the file)"))}</span></label>
      <label class="check"><input type="checkbox" id="imp-backup" checked> <span>${esc(t("Save a backup of the old data first, and put it back if the import fails"))}</span></label>
      <p class="muted">${esc(t("Replacing only affects an existing database that already has tables. Untick it to add the file on top of what is there."))}</p>
      <p class="muted">${esc(t("The file is read by the database program itself, so there is no upload size and no PHP time limit. Large files can take a few minutes."))}</p></form>`,
    footer: Button({ label: t("Cancel"), variant: "ghost", action: "close-modal" }) + Button({ label: t("Import"), variant: "primary", action: "db-import-run", iconName: "upload" }),
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const mb = (n) => (n / 1048576).toFixed(n >= 10485760 ? 0 : 1);
const dur = (sec) => (sec >= 90 ? Math.round(sec / 60) + " " + t("min") : Math.max(1, Math.round(sec)) + " s");

/** What the import is doing right now: starting the server, creating the database, then bytes read / total with speed and time left. */
function importProgress(p, s) {
  const say = (msg) => { p.log(msg); return p.progress("i", null, msg); };
  if (s.phase === "backing_up") return say(t("Saving a backup of the old data first…"));
  if (s.phase === "clearing") return say(t("Removing the old data…"));
  if (s.phase === "restoring") return say(t("The import failed: putting the old data back…"));
  if (s.phase === "starting") return say(t("Starting the database server…"));
  if (s.phase === "converting") return say(t("The file is UTF-16 (made by a PowerShell redirect): converting it to UTF-8 first…"));
  if (s.phase === "creating") return say(t("Creating the database…"));
  const total = s.bytes || 0, sent = s.sent || 0;
  if (!total) return say(t("Importing…"));
  if (sent >= total) { p.log(t("All of the file was read; the database is applying the last statements…")); return p.progress("i", 100, t("All of the file was read; the database is applying the last statements…")); }
  const pct = Math.floor((sent / total) * 100);
  const speed = s.seconds > 1 ? sent / s.seconds : 0;
  const eta = speed > 0 ? (total - sent) / speed : 0;
  if (importProgress.last < 0 || pct >= importProgress.last + 10) { importProgress.last = pct - (pct % 10); p.log(t("Importing… {p}% ({a} / {b} MB)", { p: pct, a: mb(sent), b: mb(total) })); }
  p.progress("i", (sent / total) * 100, `${pct}% · ${mb(sent)} / ${mb(total)} MB` + (speed > 0 ? ` · ${mb(speed)} MB/s · ${t("about {t} left", { t: dur(eta) })}` : ""));
}


export const DB_ACTIONS = {
  "db-import": (name) => importForm(name || ""),
  "db-import-browse": async () => {
    try { const p = await invoke("pick_sql"); if (p) $("imp-file").value = p; } catch (e) { toast(String(e), "bad"); }
  },
  "db-import-run": async () => {
    const file = $("imp-file")?.value.trim().replace(/^"|"$/g, ""), neu = $("imp-new")?.value.trim(), pick = $("imp-db")?.value;
    const db = neu || pick;
    if (!file) { toast(t("Choose a .sql file"), "bad"); return; }
    if (!db) { toast(t("Choose a database or type a new name"), "bad"); return; }
    closeModal();
    const name = file.split(/[\\/]/).pop();
    const r = await withProgress({ title: t("Importing {f}", { f: name }), subtitle: t("Large files can take a few minutes. You can leave this window open and keep working."), steps: [{ id: "i", label: t("Import into {d}", { d: db }) }] }, async (p) => {
      importProgress.last = -1;
      p.start("i", t("Sending the file to the database server…"));
      await api("POST", "/api/db/import", { database: db, file, create: !!neu, replace: !neu && !!$("imp-replace")?.checked, backup: !!$("imp-backup")?.checked });
      for (;;) {
        await sleep(700);
        const s = await api("GET", "/api/db/import");
        if (s.state === "running") { importProgress(p, s); continue; }
        await api("DELETE", "/api/db/import");
        if (s.state === "error") throw new Error(s.error);
        p.done("i");
        return s;
      }
    });
    if (r.ok) toast(t("Imported into {d} in {s} s", { d: db, s: r.value.seconds }) + (r.value.backup ? " · " + t("Backup of the old data: {f}", { f: r.value.backup }) : ""));
    await loadDb();
  },
  "db-start": async () => {
    pending.add("db-start"); ctx.rerender();
    const r = await withProgress({ title: t("Starting the database server"), steps: [{ id: "s", label: t("Start the database server") }] }, async (p) => { p.start("s"); await api("POST", "/api/db/start"); p.done("s"); });
    if (r.ok) toast(t("Database server started"));
    pending.delete("db-start"); await loadDb();
  },
  "db-stop": async () => {
    pending.add("db-stop"); ctx.rerender();
    const r = await withProgress({ title: t("Stopping the database server"), steps: [{ id: "s", label: t("Stop the database server") }] }, async (p) => { p.start("s"); await api("POST", "/api/db/stop"); p.done("s"); });
    if (r.ok) toast(t("Database server stopped"));
    pending.delete("db-stop"); await loadDb();
  },
  "db-engine": async () => {
    const i = DB.info, key = $("db-engine")?.value;
    if (!i || !key) return;
    if (key === (i.running ? i.engine : i.chosen)) { toast(t("The database server already uses this engine")); return; }
    if (!(await confirmDialog({ title: t("Switch the database engine?"), text: t("Each engine keeps its own data folder, so databases made with the current one will not show up in the new one (they are not deleted: switch back to see them again). The server restarts."), confirmLabel: t("Switch") }))) return;
    const was = i.running;
    pending.add("db-start"); ctx.rerender();
    const steps = [...(was ? [{ id: "stop", label: t("Stop the database server") }] : []), { id: "eng", label: t("Switch the engine") }, { id: "start", label: t("Start the database server") }];
    const r = await withProgress({ title: t("Switching the database engine"), steps }, async (p) => {
      if (was) { p.start("stop"); await api("POST", "/api/db/stop"); p.done("stop"); }
      p.start("eng"); await api("POST", "/api/db/engine", { engine: key }); p.done("eng");
      p.start("start"); await api("POST", "/api/db/start"); p.done("start");
    });
    if (r.ok) toast(t("Database server started"));
    pending.delete("db-start"); await loadDb();
  },
  "db-add": () => dbForm(""),
  "db-edit": (name) => dbForm(name),
  "db-form-submit": async () => {
    const f = $("dbf"); if (!f) return;
    const editing = f.dataset.name, name = editing || ($("dbf-name").value || "").trim(), collation = $("dbf-col").value;
    if (!/^[A-Za-z0-9_]{1,48}$/.test(name)) { toast(t("Database name: letters, digits and _ only"), "bad"); return; }
    try {
      await api("POST", editing ? "/api/db/databases/alter" : "/api/db/databases", { name, collation });
      closeModal(); toast(editing ? t("Database updated") : t("Database created"));
    } catch (e) { toast(String(e), "bad"); return; }
    await loadDb();
  },
  "db-drop": async (name) => {
    if (!(await confirmDialog({ title: t("Drop {n}?", { n: name }), text: t("This deletes the database and every table in it. It cannot be undone."), confirmLabel: t("Drop database"), danger: true }))) return;
    const r = await withProgress({ title: t("Dropping {n}", { n: name }), steps: [{ id: "d", label: t("Delete the database and its tables") }] }, async (p) => { p.start("d"); await api("POST", "/api/db/databases/drop", { name }); p.done("d"); });
    if (r.ok) toast(t("Database dropped"));
    await loadDb();
  },
  "tool-install": async (kind) => {
    try { await api("POST", "/api/tools/install", { kind }); } catch (e) { toast(String(e), "bad"); return; }
    await loadPma();
  },
  "tool-update": async (kind) => {
    try { await api("POST", "/api/tools/update", { kind }); } catch (e) { toast(String(e), "bad"); return; }
    await loadPma();
  },
  "tool-check": async (kind) => { await checkTools([kind]); },
  "tool-check-all": async () => { await checkTools((PMA.info?.tools || []).filter((x) => x.managed).map((x) => x.kind), "all"); },
  "tool-versions": (kind) => openVersions(kind),
  "tool-restore": async (arg) => {
    const [name, version] = arg.split("|");
    if (!(await confirmDialog({ title: t("Go back to {n} {v}?", { n: KIND[name], v: version }), text: t("The version you have now is kept, so you can come back to it."), confirmLabel: t("Restore") }))) return;
    const r = await withProgress({ title: t("Restoring {n} {v}", { n: KIND[name], v: version }), steps: [{ id: "r", label: t("Switch back to this version") }, { id: "l", label: t("Reload") }] }, async (p) => {
      p.start("r"); await api("POST", "/api/tools/rollback", { name, version }); p.done("r");
      p.start("l"); delete CHK[name]; closeModal(); await loadPma(); ctx.refresh(true); p.done("l");
    });
    if (r.ok) toast(t("Restored {n} {v}", { n: KIND[name], v: version }));
  },
  "db-account": () => openAccount(),
  "db-account-submit": () => submitAccount(),
  "db-pass-show": () => { const el = $("acc-pass"); if (el) el.type = el.type === "password" ? "text" : "password"; },
  "pma-rescan": async () => {
    if (pending.has("pma-scan")) return;
    pending.add("pma-scan"); ctx.rerender();
    const wait = new Promise((r) => setTimeout(r, 700)); // long enough to see the spinner
    await loadPma(); await wait;
    pending.delete("pma-scan"); ctx.rerender();
    const i = PMA.info, list = i?.tools || [];
    if (PMA.err) toast(PMA.err, "bad");
    else if (!Array.isArray(i?.tools)) toast(t("The background service is an older version and cannot scan yet. Quit RUSTAMP completely (tray icon → Quit), then start it again."), "bad");
    else if (list.length) toast(t("Found {n} database tool(s): {names}", { n: list.length, names: list.map((x) => KIND[x.kind] || x.name).join(", ") }));
    else toast(t("No database tool found in {p}", { p: i?.apps_dir || "apps" }), "bad");
  },
  "pma-open": async (url) => {
    // The tools are only useful with the database server up: start it first instead of opening an error page.
    if (/^https?:\/\/(localhost|127\.0\.0\.1)/.test(url) && DB.info && !DB.info.running && DB.info.engines?.length) {
      toast(t("Starting the database server first…"));
      try { await api("POST", "/api/db/start"); await loadDb(); } catch (e) { toast(String(e), "bad"); return; }
    }
    invoke("open_site", { url }).catch((e) => toast(String(e), "bad"));
  },
  // A site's own database in phpMyAdmin (or Adminer / AdminNeo): opens already signed in, on that database.
  "site-db": async (domain) => {
    const x = (ctx.state.status?.sites || []).find((s) => s.domain === domain);
    const tools = PMA.info?.tools || [];
    const tool = ["phpmyadmin", "adminer", "adminneo"].map((k) => tools.find((y) => y.kind === k)).find(Boolean);
    if (!tool) { toast(t("Install phpMyAdmin first (Apps in the menu)."), "bad"); ctx.go("app:phpmyadmin"); return; }
    if (DB.info && !DB.info.running && DB.info.engines?.length) {
      toast(t("Starting the database server first…"));
      try { await api("POST", "/api/db/start"); await loadDb(); } catch (e) { toast(String(e), "bad"); return; }
    }
    const db = x?.database ? encodeURIComponent(x.database) : "";
    let url = tool.url;
    if (db) url += tool.kind === "phpmyadmin" ? `${url.includes("?") ? "&" : "?"}route=/database/structure&db=${db}` : `${url.includes("?") ? "&" : "?"}db=${db}`;
    invoke("open_site", { url }).catch((e) => toast(String(e), "bad"));
  },
  "wp-open": (domain) => openWordpress(domain),
  // One-click login: pick one of the site's administrators, RUSTAMP makes a single-use link and opens the dashboard signed in.
  "wp-login": async (domain) => {
    await loadDb();
    if (DB.info && !DB.info.running && DB.info.engines?.length) {
      toast(t("Starting the database server first…"));
      try { await api("POST", "/api/db/start"); await loadDb(); } catch (e) { toast(String(e), "bad"); return; }
    }
    let r;
    try { r = await api("GET", `/api/sites/${encodeURIComponent(domain)}/wp-users`); } catch (e) { toast(String(e), "bad"); return; }
    const users = r.users || [];
    if (!users.length) { toast(t("No administrator found in this WordPress database."), "bad"); return; }
    WPL = domain;
    if (users.length === 1) {
      // Only one administrator: nothing to choose, sign in straight away.
      try {
        const l = await api("POST", `/api/sites/${encodeURIComponent(domain)}/wp-login`, { user: users[0].id });
        await invoke("open_site", { url: l.url });
      } catch (e) { toast(String(e), "bad"); }
      return;
    }
    const opts = users.map((u) => `<option value="${esc(String(u.id))}">${esc(u.login)}${u.email ? ` — ${esc(u.email)}` : ""}</option>`).join("");
    showModal({
      title: t("Log in to WordPress on {d}", { d: domain }),
      body: `<form id="wpl-form" class="form"><p class="modal__text">${esc(t("Pick the administrator to sign in as. RUSTAMP opens the dashboard already logged in; the link works once and for one minute."))}</p>
        <label class="field"><span>${esc(t("Administrator"))}</span><select id="wpl-user">${opts}</select></label><p class="msg err" id="wpl-msg"></p></form>`,
      footer: `${Button({ label: t("Cancel"), variant: "ghost", action: "close-modal" })}${Button({ label: t("Log in"), variant: "primary", action: "wp-login-go", id: "wpl-go" })}`,
    });
  },
  "wp-login-go": async () => {
    const msg = $("wpl-msg"); msg.textContent = "";
    try {
      const r = await api("POST", `/api/sites/${encodeURIComponent(WPL)}/wp-login`, { user: Number($("wpl-user").value) });
      await invoke("open_site", { url: r.url });
      closeModal();
    } catch (e) { msg.textContent = String(e); }
  },
  "wp-submit": () => submitWordpress(),
  "wp-admin": (url) => invoke("open_site", { url }).catch((e) => toast(String(e), "bad")),
};


async function checkTools(kinds, key) {
  const k = key || kinds[0];
  if (!kinds.length || pending.has("chk:" + k)) return;
  pending.add("chk:" + k); kinds.forEach((x) => pending.add("chk:" + x)); ctx.rerender();
  const wait = new Promise((r) => setTimeout(r, 600));
  let news = 0, fails = 0;
  await Promise.all(kinds.map(async (kind) => {
    try { CHK[kind] = await api("POST", "/api/tools/check", { kind }); if (CHK[kind].update) news++; }
    catch (e) { CHK[kind] = { err: t("Could not reach the official website: {e}", { e: String(e) }) }; fails++; }
  }));
  await wait;
  pending.delete("chk:" + k); kinds.forEach((x) => pending.delete("chk:" + x)); ctx.rerender();
  if (fails && fails === kinds.length) toast(t("Could not check for updates. Is the internet on?"), "bad");
  else if (news) toast(t("{n} update(s) available", { n: news }));
  else toast(t("Everything is up to date"));
}

function openVersions(kind) {
  const x = (PMA.info?.tools || []).find((y) => y.name === kind);
  if (!x) return;
  const rows = (x.saved || []).map((v) => `<div class="kvrow"><span><b>${esc(KIND[kind])}</b> v${esc(v)}</span>${Button({ label: t("Restore"), variant: "secondary", action: "tool-restore", arg: kind + "|" + v })}</div>`).join("");
  showModal({
    title: t("Saved versions of {n}", { n: KIND[kind] }),
    body: `<p class="modal__text">${esc(t("RUSTAMP keeps the version it replaced every time it updates (the last 5). Currently installed: v{v}.", { v: x.version || "?" }))}</p><div class="kvlist">${rows}</div>`,
    footer: Button({ label: t("Close"), variant: "secondary", action: "close-modal" }),
  });
}

function openAccount() {
  const i = DB.info; if (!i) return;
  showModal({
    title: t("Database account"),
    body: `<form id="acc-form" class="form" onsubmit="return false">
      <p class="modal__text">${esc(t("This is the login RUSTAMP, phpMyAdmin, Adminer, AdminNeo and the WordPress sites it installed use. Changing it updates all of them, you do not edit any config file."))}</p>
      ${i.running ? "" : `<div class="note note--bad">${esc(t("The database server is stopped. Start it to change the account, or tick the box below to only update the login RUSTAMP remembers."))}</div>`}
      <label class="field"><span>${esc(t("User name"))}</span><input id="acc-user" value="${esc(i.user || "root")}" autocomplete="off" spellcheck="false"></label>
      <label class="field"><span>${esc(t("Password"))}</span><span class="inline"><input id="acc-pass" type="password" value="" placeholder="${esc(i.pass_set ? t("(type the new password)") : t("(empty)"))}" autocomplete="new-password" spellcheck="false" style="flex:1">${Button({ label: t("Show"), variant: "ghost", action: "db-pass-show" })}</span><small>${esc(t("Leave empty for no password (fine for a local server only reachable from this computer)."))}</small></label>
      <label class="check"><input type="checkbox" id="acc-save-only"${i.running ? "" : " checked"}> <span>${esc(t("Only update the login RUSTAMP remembers (the server was changed from outside)"))}</span></label>
      <p class="msg err" id="acc-msg"></p></form>`,
    footer: `${Button({ label: t("Cancel"), variant: "ghost", action: "close-modal" })}${Button({ label: t("Save"), variant: "primary", action: "db-account-submit", id: "acc-go" })}`,
  });
}

async function submitAccount() {
  const msg = $("acc-msg"); msg.textContent = "";
  const user = $("acc-user").value.trim(), pass = $("acc-pass").value, save = $("acc-save-only").checked;
  if (!/^[A-Za-z0-9_]{1,32}$/.test(user)) { msg.textContent = t("User name: 1-32 letters, digits or _"); return; }
  if (pass.length > 64) { msg.textContent = t("Password: at most 64 characters"); return; }
  const go = $("acc-go"); go.disabled = true; go.classList.add("is-loading");
  try {
    const r = await api("POST", "/api/db/account", { user, pass, mode: save ? "save" : "change" });
    closeModal(); toast(t("Account saved. Tools updated{w}", { w: r.wordpress_sites ? t(", {n} WordPress site(s) too", { n: r.wordpress_sites }) : "" }));
    await loadDb();
  } catch (e) { msg.textContent = String(e); go.disabled = false; go.classList.remove("is-loading"); }
}

/* ---------- WordPress ---------- */
let WP = { domain: "", timer: null };
export const randomPass = () => { const a = new Uint8Array(12); crypto.getRandomValues(a); return Array.from(a, (x) => "abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789"[x % 56]).join(""); };

let WPL = ""; // the site the login picker is open for

export async function openWordpress(domain) {
  await loadDb();
  WP = { domain, timer: null };
  const running = dbRunning();
  const warn = running ? "" : `<div class="note note--bad">${esc(t("The database server is stopped. Start it on the MySQL page first."))}</div>`;
  showModal({
    title: t("Install WordPress on {d}", { d: domain }),
    body: `<form id="wp-form" class="form"><p class="modal__text">${esc(t("Downloads the latest WordPress from wordpress.org, creates a database and finishes the install. The site folder must be empty."))}</p>${warn}
      <label class="field"><span>${esc(t("Site title"))}</span><input id="wp-title" value="${esc(domain)}" autocomplete="off"></label>
      <label class="field"><span>${esc(t("Admin user"))}</span><input id="wp-user" value="admin" autocomplete="off" spellcheck="false"></label>
      <label class="field"><span>${esc(t("Admin password"))}</span><input id="wp-pass" value="${randomPass()}" autocomplete="off" spellcheck="false"></label>
      <label class="field"><span>${esc(t("Admin email"))}</span><input id="wp-email" value="admin@${esc(domain)}" autocomplete="off" spellcheck="false"></label>
      <p class="msg err" id="wp-msg"></p></form><div id="wp-progress"></div>`,
    footer: `${Button({ label: t("Cancel"), variant: "ghost", action: "close-modal" })}${Button({ label: t("Install WordPress"), variant: "primary", action: "wp-submit", disabled: !running, id: "wp-go" })}`,
  });
}

const STEP = { downloading: "Downloading WordPress…", verifying: "Verifying the download…", extracting: "Unpacking…", configuring: "Creating the database tables and your admin account…" };

async function submitWordpress() {
  const msg = $("wp-msg"); msg.textContent = "";
  const body = { domain: WP.domain, title: $("wp-title").value.trim(), admin_user: $("wp-user").value.trim(), admin_pass: $("wp-pass").value, admin_email: $("wp-email").value.trim() };
  let r;
  try { r = await api("POST", "/api/wordpress/install", body); } catch (e) { msg.textContent = String(e); return; }
  $("wp-form").hidden = true; $("wp-go").hidden = true;
  trackWordpress(r, { user: body.admin_user, pass: body.admin_pass });
}

// Polls the installer job and draws progress, then the admin details, into #wp-progress (modal body).
export function trackWordpress(r, keep) {
  const box = $("wp-progress");
  const spin = (k) => `<div class="note note--row"><i class="spin" aria-hidden="true"></i><span>${esc(t(STEP[k] || "Working…"))}</span></div>`;
  const tick = async () => {
    let j; try { j = ((await api("GET", "/api/wordpress/jobs")).jobs || []).find((x) => x.id === r.id); } catch { return; }
    if (!$("wp-progress")) { clearInterval(WP.timer); return; } // modal closed
    if (!j) return;
    if (j.state === "error") { clearInterval(WP.timer); box.innerHTML = `<div class="note note--bad">${esc(j.error)}</div>`; }
    else if (j.state === "done") {
      clearInterval(WP.timer);
      box.innerHTML = `<div class="note note--row">${icon("check", 14)}<span>${esc(t("WordPress is installed."))}</span></div>
        <div class="kvlist"><div class="kvrow"><span>${esc(t("Admin user"))}</span><b>${esc(keep.user)}</b></div><div class="kvrow"><span>${esc(t("Admin password"))}</span><b>${esc(keep.pass)}</b></div><div class="kvrow"><span>${esc(t("Database"))}</span><b>${esc(r.database)}</b></div></div>
        <p>${Button({ label: t("Open wp-admin"), variant: "primary", action: "wp-login", arg: WP.domain, iconName: "external" })}</p>`;
      loadDb(); ctx.refresh(true);
    } else box.innerHTML = spin(j.state);
  };
  box.innerHTML = spin("downloading");
  clearInterval(WP.timer);
  WP.timer = setInterval(tick, 1000);
}
