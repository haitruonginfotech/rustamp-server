import { esc, icon, Button, showModal, closeModal, toast } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api, invoke, syncHosts } from "./ctx.js";
import { loadDb, dbRunning, dbInfo } from "./dbpage.js";
import { openProgress } from "./progress.js";

// Add Site wizard: Name → Type (icon tiles) → Domain → Folder → Environment (Preferred | Custom), like LocalWP.

const TYPES = [
  { id: "wordpress", icon: "wordpress", title: "WordPress", text: "Downloads the latest WordPress and sets up the database." },
  { id: "laravel", icon: "laravel", title: "Laravel", text: "Creates a fresh Laravel project with Composer, served from website/public." },
  { id: "opencart", icon: "sites", title: "OpenCart", text: "Downloads the latest OpenCart and installs the store and its database." },
  { id: "php", icon: "code", title: "PHP", text: "Any PHP project you already have. The folder to serve (website/, public/) is found automatically." },
  { id: "nodejs", icon: "node", title: "Node.js", text: "Express, Next.js, Vite… RUSTAMP starts and restarts it for you." },
  { id: "python", icon: "terminal", title: "Python", text: "Flask, Django, FastAPI… RUSTAMP starts and restarts it for you." },
  { id: "static", icon: "file", title: "Static", text: "Plain HTML, CSS and JavaScript files." },
  { id: "proxy", icon: "proxy", title: "Proxy", text: "Forward the domain to an app you already run (Node, Vite, Docker)." },
];

const INSTALLERS = ["wordpress", "laravel", "opencart"];
const W = { kind: "php", env: "preferred", domainTouched: false };
const slug = (s) => String(s).toLowerCase().trim().replace(/\.(local|test)$/, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
// Short, readable tag for a site name: "thebananaleafapolo" -> "ban", "my-shop" -> "sho", "blog" -> "blo".
const abbr = (s) => {
  let w = slug(s).split("-").filter((x) => x && !["the", "my", "a", "an"].includes(x))[0] || slug(s).replace(/-/g, "");
  const m = w.match(/^(?:the|my)(.{3,})$/); if (m) w = m[1];
  return w.slice(0, 3) || "site";
};
const WP_EMAIL = "haitruonginfotech@gmail.com";
const sep = (p) => (String(p).includes("\\") ? "\\" : "/");
const www = () => ctx.state.php?.www || "";
const installed = () => ctx.state.php?.installed || [];
const preferred = () => installed().find((i) => i.is_default) || installed()[0] || null;

function dbRow() {
  const i = dbInfo();
  if (INSTALLERS.includes(W.kind)) {
    const eng = i && (i.running ? i.engine : i.chosen);
    return eng ? esc(eng) : `<span class="warn-text">${esc(t("none installed yet"))}</span>`;
  }
  return `<span class="subtle">${esc(t("None"))}</span>`;
}

/** Apache is the default web server once a build is installed; until then the built-in gateway serves the site. */
const apacheReady = () => (ctx.state.stack?.apache?.installed?.length || 0) > 0;
const defaultServer = () => (apacheReady() ? "apache" : "gateway");
const serverLabel = () => (defaultServer() === "apache" ? "Apache" : t("RUSTAMP gateway"));
async function loadApache() {
  try { const d = await api("GET", "/api/stack/apache"); ctx.state.stack = { ...(ctx.state.stack || {}), apache: d }; } catch {}
}

function envSummary() {
  const p = preferred();
  const row = (k, v) => `<div class="env__row"><span>${esc(k)}</span><b>${v}</b></div>`;
  if (W.kind === "static") return row(t("Web server"), esc(serverLabel())) + `<p class="hint">${esc(t("Static sites need no PHP or database."))}</p>`;
  return row(t("Web server"), esc(serverLabel())) +
    row("PHP", p ? esc(`PHP ${p.version}`) : `<span class="warn-text">${esc(t("none installed yet"))}</span>`) +
    row(t("Database"), dbRow());
}

/** Database choices for a PHP site: nothing, or a new database on RUSTAMP's own server (MySQL or MariaDB, whichever is selected there). */
function dbOptions() {
  const i = dbInfo();
  const eng = i && (i.running ? i.engine : i.chosen);
  if (!eng) return `<option value="">${esc(t("None"))}</option><option value="" disabled>${esc(t("Install MySQL or MariaDB first"))}</option>`;
  const e = (i.engines || []).find((x) => x.key === eng);
  const label = e ? `${e.kind === "mysql" ? "MySQL" : "MariaDB"} ${e.version}` : eng;
  return `<option value="">${esc(t("None"))}</option><option value="create">${esc(t("New database on {e}", { e: label }))}</option>`;
}

function customEnv() {
  const opts = installed().map((i) => `<option value="${esc(i.dir)}"${preferred() && i.id === preferred().id ? " selected" : ""}>PHP ${esc(i.version)}</option>`).join("");
  return `<div class="env__grid">
    <div class="field"><span>${esc(t("Web server"))}</span><select id="f-server"><option value="gateway"${defaultServer() === "gateway" ? " selected" : ""}>${esc(t("RUSTAMP gateway"))}</option><option value="apache"${defaultServer() === "apache" ? " selected" : ""}>Apache</option><option value="nginx">Nginx</option></select></div>
    <div class="field" id="row-phpver"><span>PHP</span><select id="f-php">${opts || `<option value="">${esc(t("No PHP installed"))}</option>`}</select></div>
    <div class="field" id="row-db"><span>${esc(t("Database"))}</span><select id="f-db">${dbOptions()}</select><small>${esc(t("Creates an empty database named after the site on RUSTAMP's database server."))}</small></div>
  </div>`;
}

function body() {
  const tiles = TYPES.map((x) => `<button type="button" class="tile${W.kind === x.id ? " is-active" : ""}" data-action="wiz-kind" data-arg="${x.id}"${x.soon ? " disabled" : ""}>
      <span class="tile__ic">${icon(x.icon, 22)}</span><b>${esc(x.title)}</b><small>${esc(t(x.text))}</small>${x.soon ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`).join("");
  const https = ctx.state.status?.https_port ?? "";
  return `<form id="add-form" class="wiz" autocomplete="off">
    <div class="field"><span>${esc(t("Site name"))}</span><input id="f-name" placeholder="website" required spellcheck="false"></div>
    <div class="field"><span>${esc(t("Site type"))}</span><div class="tiles">${tiles}</div></div>
    <div class="field"><span>${esc(t("Domain"))}</span><div class="suffix"><input id="f-domain" placeholder="website" spellcheck="false"><em>.local</em></div>
      <small>${esc(t("Served at"))} <b id="f-preview">https://name.local${https && https !== 443 ? ":" + https : ""}</b></small></div>
    <div class="field" id="row-root"><span>${esc(t("Folder"))}</span><div class="pick"><input id="f-root" placeholder="${esc(www() ? www() + sep(www()) + "name" : "")}" spellcheck="false">${Button({ label: t("Browse…"), variant: "secondary", action: "wiz-browse", iconName: "folder" })}</div>
      <small id="f-root-hint">${esc(t("Leave empty to create it in your RUSTAMP folder."))}</small></div>
    <div class="field" id="row-port"><span>${esc(t("Port of the running app"))}</span><input id="f-port" type="number" min="1" max="65535" placeholder="3000"><small>${esc(t("RUSTAMP forwards https://name.local to http://127.0.0.1:<port>."))}</small></div>
    <div class="field" id="row-cmd"><span>${esc(t("Start command (optional)"))}</span><input id="f-cmd" placeholder="npm start" spellcheck="false"><small>${esc(t("Leave empty to detect it (package.json, manage.py, app.py…). RUSTAMP sets the PORT variable."))}</small></div>
    <div class="field" id="row-env"><span>${esc(t("Environment"))}</span>
      <div class="segmented segmented--2"><button type="button" data-action="wiz-env" data-arg="preferred" class="${W.env === "preferred" ? "is-active" : ""}">${esc(t("Preferred"))}</button><button type="button" data-action="wiz-env" data-arg="custom" class="${W.env === "custom" ? "is-active" : ""}">${esc(t("Custom"))}</button></div>
      <div class="env" id="env-box">${W.env === "preferred" ? envSummary() : customEnv()}</div>
      <div class="note note--bad" id="no-php" hidden>${esc(t("No PHP is installed yet."))} <button type="button" class="link" data-action="wiz-open-php">${esc(t("Open the PHP page"))}</button></div>
    </div>
    <div id="wp-fields" hidden>
      <div class="field"><span>${esc(t("Site title"))}</span><input id="wp-title" autocomplete="off"></div>
      <div class="env__grid">
        <div class="field"><span>${esc(t("Admin user"))}</span><input id="wp-user" value="ad_site" autocomplete="off" spellcheck="false"></div>
        <div class="field"><span>${esc(t("Admin password"))}</span><input id="wp-pass" value="Ad_site_67890" autocomplete="off" spellcheck="false"></div>
      </div>
      <div class="field"><span>${esc(t("Admin email"))}</span><input id="wp-email" value="${WP_EMAIL}" autocomplete="off" spellcheck="false"></div>
      <small>${esc(t("The folder must be empty or not exist yet. RUSTAMP starts the database server for you if it is stopped."))}</small>
    </div>
    <p class="msg err" id="add-msg"></p>
  </form><div id="wp-progress"></div>`;
}

export function openWizard(kind = "php") {
  W.kind = ["php", "wordpress", "laravel", "opencart", "static", "proxy", "nodejs", "python"].includes(kind) ? kind : "php";
  W.env = "preferred"; W.domainTouched = false;
  showModal({
    title: t("Add Site"), wide: true, body: body(),
    footer: `${Button({ label: t("Cancel"), variant: "ghost", action: "close-modal" })}${Button({ label: t("Add Site"), variant: "primary", action: "wiz-submit", id: "wiz-go" })}`,
  });
  document.querySelector(".modal")?.classList.add("modal--tall");
  apply();
  loadDb().then(() => apply());
  loadApache().then(() => apply());
}

const $ = (id) => document.getElementById(id);
function apply() {
  if (!$("row-root")) return;
  const k = W.kind;
  const isApp = k === "nodejs" || k === "python";
  const isWp = INSTALLERS.includes(k);
  $("wp-fields").hidden = !(k === "wordpress" || k === "opencart");
  const ttl = $("wp-title")?.closest(".field"); if (ttl) ttl.hidden = k !== "wordpress";
  $("row-root").hidden = k === "proxy"; $("row-port").hidden = k !== "proxy"; $("row-env").hidden = k === "proxy" || isApp; $("row-cmd").hidden = !isApp;
  document.querySelectorAll(".tile").forEach((b) => b.classList.toggle("is-active", b.dataset.arg === k));
  document.querySelectorAll(".segmented--2 button").forEach((b) => b.classList.toggle("is-active", b.dataset.arg === W.env));
  $("env-box").innerHTML = W.env === "preferred" ? envSummary() : customEnv();
  if (k === "static" && W.env === "custom") { const r = $("row-phpver"), d = $("row-db"); if (r) r.hidden = true; if (d) d.hidden = true; }
  if (isWp && W.env === "custom") { const d = $("row-db"); if (d) d.hidden = true; } // WordPress always gets its own database
  $("no-php").hidden = !((k === "php" || isWp) && !installed().length && (W.env === "preferred" || !$("f-php")?.value));
  updatePreview();
}
function updatePreview() {
  if ($("wp-title") && !$("wp-title").dataset.touched) $("wp-title").value = $("f-name")?.value.trim() || "";
  const tag = abbr($("f-name")?.value || $("f-domain")?.value || "");
  if ($("wp-user") && !$("wp-user").dataset.touched) $("wp-user").value = `ad_${tag}`;
  if ($("wp-pass") && !$("wp-pass").dataset.touched) $("wp-pass").value = `Ad_${tag}_67890`;
  if ($("wp-email") && !$("wp-email").dataset.touched) $("wp-email").value = WP_EMAIL;
  const d = slug($("f-domain")?.value || $("f-name")?.value || "") || "name";
  if ($("f-preview")) $("f-preview").textContent = `https://${d}.local${(p => (p && p !== 443 ? ":" + p : ""))(ctx.state.status?.https_port)}`;
  const name = slug($("f-name")?.value || "") || "name";
  const r = $("f-root"); if (r && www()) r.placeholder = www() + sep(www()) + (slug($("f-domain")?.value || "") || name);
}

async function submit() {
  const err = $("add-msg"); err.textContent = "";
  const name = $("f-name").value.trim();
  if (!name) { err.textContent = t("Give the site a name."); return; }
  const domain = slug($("f-domain").value || name);
  if (!domain) { err.textContent = t("The domain needs letters or digits."); return; }
  const isApp = W.kind === "nodejs" || W.kind === "python";
  const isWp = INSTALLERS.includes(W.kind);
  const body = { domain, kind: isApp ? "app" : isWp ? "php" : W.kind };
  let wp = null;
  if (isWp) {
    wp = { title: $("wp-title").value.trim() || name, admin_user: $("wp-user").value.trim(), admin_pass: $("wp-pass").value, admin_email: $("wp-email").value.trim() };
    if (W.kind !== "laravel" && (!wp.admin_user || !wp.admin_pass || !wp.admin_email)) { err.textContent = t("Fill in the admin user, password and email."); return; }
    if (!dbInfo()?.engines?.length) { err.textContent = t("No MySQL or MariaDB installed yet. Download one on the MySQL page first."); return; }
  }
  if (isApp) { body.runtime = W.kind; const c = $("f-cmd").value.trim(); if (c) body.cmd = c; }
  if (W.kind !== "proxy") body.root = $("f-root").value.trim() || null;
  if (!isApp && W.kind !== "proxy") body.public = true; // serve from <project>/website
  if (W.kind === "php" || isWp) {
    const dir = W.env === "custom" ? $("f-php")?.value : preferred()?.dir;
    if (!dir) { err.textContent = t("No PHP installed yet: open the PHP page and download a version first."); return; }
    body.php_dir = dir;
  }
  if (W.kind === "proxy") { body.port = parseInt($("f-port").value, 10) || null; if (!body.port) { err.textContent = t("Enter the port your app listens on."); return; } }
  if (W.kind === "wordpress") { await createWordpress(body, wp, err); return; }
  if (isWp) { await createApp(W.kind, body, wp, err); return; }
  await createPlain(body, domain, isApp, err);
}

const warnNote = (list) => list.length ? `<div class="note note--warn">${list.map((w) => `<div>${esc(w)}</div>`).join("")}</div>` : "";
const siteUrl = (domain) => { const p = ctx.state.status?.https_port; return `https://${domain}${p && p !== 443 ? ":" + p : ""}`; };

/** PHP / static / Node / Python / proxy: create the site, then the optional database and web server, then the hosts file. */
async function createPlain(body, domain, isApp, err) {
  const go = $("wiz-go"); if (go) go.disabled = true;
  const wantDb = W.env === "custom" && W.kind === "php" && $("f-db")?.value === "create";
  const srv = !isApp && W.kind !== "proxy" ? (W.env === "custom" ? $("f-server")?.value : defaultServer()) : "";
  const steps = [{ id: "site", label: t("Creating the site") }];
  if (wantDb) steps.push({ id: "db", label: t("Creating the database") });
  if (srv && srv !== "gateway") steps.push({ id: "srv", label: t("Setting up the web server") });
  steps.push({ id: "hosts", label: t("Updating the hosts file") });
  const p = openProgress({ title: t("Creating {d}", { d: `${domain}.local` }), steps, onClose: (ph) => { if (ph === "ok") closeModal(); else if (go) go.disabled = false; } });
  const warns = [];
  try {
    p.start("site", t("Making the project folder and registering the site…"));
    let r;
    try { r = await api("POST", "/api/sites", body); } catch (e) { p.fail("site", String(e)); return; }
    p.done("site", r.root || "");
    if (wantDb) {
      const name = domain.replace(/[^A-Za-z0-9_]/g, "_").slice(0, 48);
      try {
        if (!dbRunning()) { p.start("db", t("Starting the database server…")); await api("POST", "/api/db/start"); await loadDb(); }
        p.start("db", t("Creating database {n}…", { n: name }));
        await api("POST", "/api/db/databases", { name });
        loadDb();
        p.done("db", name);
      } catch (e) { p.warn("db", t("not created")); warns.push(t("The site was created, but its database could not be: {e}", { e: String(e) })); }
    }
    if (srv && srv !== "gateway") {
      p.start("srv", srv);
      try { await api("POST", `/api/sites/${r.domain}/server`, { server: srv }); p.done("srv", srv); } catch (e) { p.warn("srv", t("not applied")); warns.push(String(e)); }
    }
    await ctx.refresh(true);
    p.start("hosts", t("Windows may ask for administrator approval…"));
    const h = await syncHosts();
    if (h.ok) p.done("hosts"); else { p.warn("hosts", t("not updated")); warns.push(t("The site was created, but the hosts file was not updated: {e}", { e: h.msg })); }
    const open = !isApp && W.kind !== "proxy" ? `<p>${Button({ label: t("View website"), variant: "primary", action: "wp-admin", arg: siteUrl(r.domain), iconName: "external" })}</p>` : "";
    p.finish(`<div class="note note--row">${icon("check", 14)}<span>${esc(r.root ? t("Site created in {p}", { p: r.root }) : t("Site added."))}</span></div>${warnNote(warns)}${open}`);
  } catch (e) { p.fail("", String(e)); }
}

/** WordPress: database server → site → hosts → download → verify → unpack → tables and admin account, with the real job state. */
async function createWordpress(body, wp, err) {
  const go = $("wiz-go"); if (go) go.disabled = true;
  const srv = W.env === "custom" ? $("f-server")?.value : defaultServer();
  const steps = [];
  if (!dbRunning()) steps.push({ id: "dbs", label: t("Starting the database server") });
  steps.push({ id: "site", label: t("Creating the site") });
  if (srv && srv !== "gateway") steps.push({ id: "srv", label: t("Setting up the web server") });
  steps.push({ id: "hosts", label: t("Updating the hosts file") }, { id: "prep", label: t("Creating the database") }, { id: "download", label: t("Downloading WordPress") }, { id: "verify", label: t("Verifying the download") }, { id: "extract", label: t("Unpacking WordPress") }, { id: "config", label: t("Creating the tables and your admin account") });
  const p = openProgress({ title: t("Creating {d}", { d: `${body.domain}.local` }), steps, onClose: (ph) => { if (ph === "ok") closeModal(); else if (go) go.disabled = false; } });
  const warns = [];
  let cur = "";
  const at = (id, detail = "") => { if (cur && cur !== id) p.done(cur); cur = id; p.start(id, detail); };
  try {
    if (steps[0].id === "dbs") {
      p.start("dbs", t("This can take a few seconds the first time…"));
      try { await api("POST", "/api/db/start"); await loadDb(); } catch (e) { p.fail("dbs", String(e)); return; }
      p.done("dbs");
    }
    let r;
    p.start("site", t("Making the project folder and registering the site…"));
    try { r = await api("POST", "/api/sites", body); } catch (e) { p.fail("site", String(e)); return; }
    p.done("site", r.root || "");
    if (srv && srv !== "gateway") {
      p.start("srv", srv);
      try { await api("POST", `/api/sites/${r.domain}/server`, { server: srv }); p.done("srv", srv); } catch (e) { p.warn("srv", t("not applied")); warns.push(String(e)); }
    }
    await ctx.refresh(true);
    p.start("hosts", t("Windows may ask for administrator approval…"));
    const h = await syncHosts();
    if (h.ok) p.done("hosts"); else { p.warn("hosts", t("not updated")); warns.push(t("The site was created, but the hosts file was not updated: {e}", { e: h.msg })); }
    p.start("prep");
    let job;
    try { job = await api("POST", "/api/wordpress/install", { domain: r.domain, ...wp }); }
    catch (e) { p.fail("prep", t("The site was created, but WordPress could not be installed: {e}", { e: String(e) })); return; }
    p.done("prep", job.database || "");
    const map = { downloading: "download", verifying: "verify", extracting: "extract", configuring: "config" };
    const text = { download: t("Downloading from wordpress.org…"), verify: t("Checking the SHA-1 checksum…"), extract: t("Unpacking the files into the site…"), config: t("Creating the tables and your admin account…") };
    at("download", text.download);
    const t0 = Date.now();
    for (;;) {
      await new Promise((ok) => setTimeout(ok, 700));
      if (Date.now() - t0 > 15 * 60 * 1000) { p.fail(cur, t("WordPress took too long to install.")); return; }
      let j; try { j = ((await api("GET", "/api/wordpress/jobs")).jobs || []).find((x) => x.id === job.id); } catch { continue; }
      if (!j) continue;
      if (j.state === "error") { p.fail(cur, t("The site was created, but WordPress could not be installed: {e}", { e: j.error || "" })); return; }
      if (j.state === "done") break;
      const id = map[j.state];
      if (id && id !== cur) at(id, text[id]);
      if (id === "download") p.bytes("download", j.received || 0, j.total || 0);
    }
    p.done(cur);
    loadDb(); await ctx.refresh(true);
    p.finish(`<div class="note note--row">${icon("check", 14)}<span>${esc(t("WordPress is installed."))}</span></div>
      <div class="kvlist"><div class="kvrow"><span>${esc(t("Admin user"))}</span><b>${esc(wp.admin_user)}</b></div><div class="kvrow"><span>${esc(t("Admin password"))}</span><b>${esc(wp.admin_pass)}</b></div><div class="kvrow"><span>${esc(t("Database"))}</span><b>${esc(job.database || "")}</b></div></div>
      ${warnNote(warns)}<p>${Button({ label: t("View website"), variant: "primary", action: "wp-admin", arg: siteUrl(r.domain), iconName: "external" })}</p>`);
  } catch (e) { p.fail(cur, String(e)); }
}

/** Laravel (Composer) and OpenCart: database server → site → hosts → database → download → unpack/install → configure, with the real job state. */
async function createApp(app, body, wp, err) {
  const go = $("wiz-go"); if (go) go.disabled = true;
  const lv = app === "laravel", label = lv ? "Laravel" : "OpenCart";
  const srv = W.env === "custom" ? $("f-server")?.value : defaultServer();
  const steps = [];
  if (!dbRunning()) steps.push({ id: "dbs", label: t("Starting the database server") });
  steps.push({ id: "site", label: t("Creating the site") });
  if (srv && srv !== "gateway") steps.push({ id: "srv", label: t("Setting up the web server") });
  steps.push({ id: "hosts", label: t("Updating the hosts file") }, { id: "prep", label: t("Creating the database") },
    { id: "download", label: lv ? t("Getting Composer") : t("Downloading OpenCart") },
    lv ? { id: "install", label: t("Installing Laravel with Composer") } : { id: "extract", label: t("Unpacking OpenCart") },
    { id: "config", label: lv ? t("Setting up the .env file and tables") : t("Creating the store and your admin account") });
  const p = openProgress({ title: t("Creating {d}", { d: `${body.domain}.local` }), steps, onClose: (ph) => { if (ph === "ok") closeModal(); else if (go) go.disabled = false; } });
  const warns = [];
  let cur = "";
  const at = (id, detail = "") => { if (cur && cur !== id) p.done(cur); cur = id; p.start(id, detail); };
  try {
    if (steps[0].id === "dbs") {
      p.start("dbs", t("This can take a few seconds the first time…"));
      try { await api("POST", "/api/db/start"); await loadDb(); } catch (e) { p.fail("dbs", String(e)); return; }
      p.done("dbs");
    }
    let r;
    p.start("site", t("Making the project folder and registering the site…"));
    try { r = await api("POST", "/api/sites", body); } catch (e) { p.fail("site", String(e)); return; }
    p.done("site", r.root || "");
    if (srv && srv !== "gateway") {
      p.start("srv", srv);
      try { await api("POST", `/api/sites/${r.domain}/server`, { server: srv }); p.done("srv", srv); } catch (e) { p.warn("srv", t("not applied")); warns.push(String(e)); }
    }
    await ctx.refresh(true);
    p.start("hosts", t("Windows may ask for administrator approval…"));
    const h = await syncHosts();
    if (h.ok) p.done("hosts"); else { p.warn("hosts", t("not updated")); warns.push(t("The site was created, but the hosts file was not updated: {e}", { e: h.msg })); }
    p.start("prep");
    let job;
    try { job = await api("POST", "/api/apps/install", { app, domain: r.domain, admin_user: wp.admin_user, admin_pass: wp.admin_pass, admin_email: wp.admin_email }); }
    catch (e) { p.fail("prep", t("The site was created, but {a} could not be installed: {e}", { a: label, e: String(e) })); return; }
    p.done("prep", job.database || "");
    const map = { downloading: "download", extracting: "extract", installing: "install", configuring: "config" };
    const text = {
      download: lv ? t("Downloading Composer from getcomposer.org (first time only)…") : t("Downloading from GitHub…"),
      extract: t("Unpacking the files into the site…"), install: t("Composer is downloading Laravel and its packages. This takes a few minutes…"),
      config: lv ? t("Writing .env and creating the tables…") : t("Creating the tables and your admin account…"),
    };
    at("download", text.download);
    const t0 = Date.now();
    for (;;) {
      await new Promise((ok) => setTimeout(ok, 800));
      if (Date.now() - t0 > 30 * 60 * 1000) { p.fail(cur, t("{a} took too long to install.", { a: label })); return; }
      let j; try { j = ((await api("GET", "/api/apps/jobs")).jobs || []).find((x) => x.id === job.id); } catch { continue; }
      if (!j) continue;
      if (j.state === "error") { p.fail(cur, t("The site was created, but {a} could not be installed: {e}", { a: label, e: j.error || "" })); return; }
      if (j.state === "done") break;
      const id = map[j.state];
      if (id && id !== cur) at(id, text[id]);
    }
    p.done(cur);
    loadDb(); await ctx.refresh(true);
    const creds = lv ? "" : `<div class="kvlist"><div class="kvrow"><span>${esc(t("Admin user"))}</span><b>${esc(wp.admin_user)}</b></div><div class="kvrow"><span>${esc(t("Admin password"))}</span><b>${esc(wp.admin_pass)}</b></div><div class="kvrow"><span>${esc(t("Database"))}</span><b>${esc(job.database || "")}</b></div></div>`;
    const buttons = `${Button({ label: t("View website"), variant: "primary", action: "wp-admin", arg: siteUrl(r.domain), iconName: "external" })}${lv ? "" : ` ${Button({ label: t("Open admin"), variant: "secondary", action: "wp-admin", arg: job.admin_url || siteUrl(r.domain), iconName: "external" })}`}`;
    p.finish(`<div class="note note--row">${icon("check", 14)}<span>${esc(t("{a} is installed.", { a: label }))}</span></div>${creds}${warnNote(warns)}<p>${buttons}</p>`);
  } catch (e) { p.fail(cur, String(e)); }
}

export const WIZ_ACTIONS = {
  "add-site": (a) => openWizard(a),
  "wiz-kind": (a) => { W.kind = a; apply(); },
  "wiz-env": (a) => { W.env = a; apply(); },
  "wiz-submit": () => submit(),
  "wiz-open-php": () => { closeModal(); ctx.go("php"); },
  "wiz-browse": async () => {
    try { const p = await invoke("pick_folder"); if (p) { $("f-root").value = p; } } catch (e) { toast(String(e), "bad"); }
  },
};

export function wizInput(e) {
  const id = e.target.id;
  if (id === "f-name") { if (!W.domainTouched) $("f-domain").value = slug(e.target.value); updatePreview(); return true; }
  if (id === "f-domain") { W.domainTouched = true; updatePreview(); return true; }
  if (id === "wp-title" || id === "wp-email" || id === "wp-user" || id === "wp-pass") { e.target.dataset.touched = "1"; return true; }
  return false;
}
export function wizSubmitEvent(e) { if (e.target.id === "add-form") { e.preventDefault(); submit(); return true; } return false; }
