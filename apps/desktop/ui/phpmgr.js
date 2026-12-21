import { esc, icon, StatusPill, Button, PageSection, DataTable, ActionMenu, EmptyStateCard, showModal, closeModal, toast, confirmDialog, pending } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api, invoke } from "./ctx.js";
import { withProgress } from "./busy.js";
import { settingsForm } from "./sitephp.js";
import { tzControl } from "./tzfield.js";

// PHP manager: installed builds under <root>\bin\php, download list from php.net, default tick,
// per-version Extensions / Quick settings / php.ini. All real work happens in rustampd.

const QUICK = [
  { key: "memory_limit", label: "Memory limit", hint: "e.g. 256M" },
  { key: "upload_max_filesize", label: "Upload max filesize", hint: "e.g. 64M" },
  { key: "post_max_size", label: "Post max size", hint: "e.g. 64M" },
  { key: "max_execution_time", label: "Max execution time (s)", hint: "e.g. 120" },
  { key: "display_errors", label: "Display errors", choices: ["On", "Off"] },
  { key: "error_reporting", label: "Error reporting", hint: "e.g. E_ALL" },
  { key: "date.timezone", label: "Timezone", hint: "e.g. Asia/Ho_Chi_Minh", zones: true },
];

const S = { defaults: null, releases: null, relError: "", loadingRel: false, detail: null, extQ: "" };
const php = () => ctx.state.php;
export const busy = (j) => j && !["done", "error"].includes(j.state);
const jobFor = (id) => (php()?.downloads || []).find((j) => j.id === id);
export const phpBusy = () => (php()?.downloads || []).some(busy);
const tail = (p) => String(p || "").replace(/[\\/]+$/, "").split(/[\\/]/).pop();

export async function loadPhp(manual = false) {
  try { ctx.state.php = await api("GET", "/api/php"); }
  catch (e) { if (manual) toast(String(e), "bad"); ctx.state.php = ctx.state.php || { installed: [], external: [], downloads: [], folder: "", root: "" }; }
  try { S.defaults = await api("GET", "/api/php/defaults"); } catch { /* section shows a loading line */ }
  if (ctx.state.page === "php") ctx.rerender();
}

export async function loadReleases(force = false) {
  if (S.loadingRel || (S.releases && !force)) return;
  S.loadingRel = true; S.relError = ""; if (ctx.state.page === "php") ctx.rerender();
  try { S.releases = (await api("GET", "/api/php/releases")).releases || []; }
  catch (e) { S.relError = String(e); S.releases = S.releases || []; }
  S.loadingRel = false;
  if (ctx.state.page === "php") ctx.rerender();
}

export function progress(j) {
  const label = { downloading: t("Downloading"), verifying: t("Verifying"), extracting: t("Extracting") }[j.state] || j.state;
  const pct = j.state === "downloading" && j.total ? Math.min(99, Math.round((j.received / j.total) * 100)) : j.state === "downloading" ? 0 : 100;
  return `<div class="dl"><div class="bar"><i style="width:${pct}%"></i></div><span>${esc(label)}${j.state === "downloading" ? ` ${pct}%` : "…"}</span></div>`;
}

function installedTable(list) {
  return DataTable({
    columns: [
      { label: t("Default"), render: (x) => `<button type="button" class="radio${x.is_default ? " is-on" : ""}" data-action="php-default" data-arg="${esc(x.id)}" title="${esc(x.is_default ? t("Default PHP") : t("Make default"))}" aria-pressed="${x.is_default}">${x.is_default ? icon("check", 14) : ""}</button>` },
      { label: t("Version"), render: (x) => `<div class="cell-title">PHP ${esc(x.version)}</div><div class="cell-sub" title="${esc(x.id)}">${esc(x.id)}</div>` },
      { label: t("Location"), render: (x) => `<span class="mono muted">${esc(x.dir)}</span>` },
      { label: "php.ini", render: (x) => StatusPill({ tone: x.has_ini ? "ok" : "neutral", dot: false, value: x.has_ini ? t("Ready") : t("Created on first use") }) },
      { label: t("Actions"), cls: "right", render: (x) => ActionMenu({ items: [
        { label: t("Extensions"), action: "php-detail", arg: `${x.id}|ext` },
        { label: t("Quick settings"), action: "php-detail", arg: `${x.id}|quick` },
        { label: t("Edit php.ini"), action: "php-detail", arg: `${x.id}|ini` },
        { sep: true },
        { label: t("Make default"), action: "php-default", arg: x.id, disabled: x.is_default },
        { label: t("Open folder"), action: "open-folder", arg: x.dir },
      ] }) },
    ],
    rows: list,
  });
}

function releasesTable() {
  if (S.loadingRel && !S.releases) return `<div class="table-wrap"><div class="empty-row">${esc(t("Loading the version list from php.net…"))}</div></div>`;
  if (S.relError && !(S.releases || []).length) return `<div class="note note--bad">${esc(t("Could not load the version list: {e}", { e: S.relError }))}<br>${esc(t("You can still download a build yourself and unzip it into the PHP folder."))}</div>`;
  return DataTable({
    columns: [
      { label: t("Version"), render: (r) => `<div class="cell-title">PHP ${esc(r.version)}</div><div class="cell-sub">${esc(t("Branch {b} · NTS · x64", { b: r.branch }))}</div>` },
      { label: t("Size"), render: (r) => `<span class="num">${esc(r.size)}</span>` },
      { label: t("Status"), cls: "right", render: (r) => {
        const j = jobFor(r.id);
        if (busy(j)) return progress(j);
        if (j && j.state === "error") return `<span class="msg err" title="${esc(j.error)}">${esc(j.error)}</span> ${Button({ label: t("Retry"), variant: "secondary", action: "php-download", arg: r.version })}`;
        if (r.installed || (j && j.state === "done")) return StatusPill({ tone: "ok", value: t("Installed") });
        return Button({ label: t("Download"), variant: "secondary", action: "php-download", arg: r.version, iconName: "download" });
      } },
    ],
    rows: S.releases || [],
  });
}

export function phpPage(pageTitle) {
  const p = php();
  const actions = Button({ label: t("Open folder"), variant: "secondary", action: "open-folder", arg: p?.folder || "", iconName: "folder", disabled: !p?.folder }) + Button({ label: t("Refresh"), variant: "secondary", action: "php-refresh", iconName: "refresh" });
  const head = pageTitle(t("PHP"), t("Versions are stored in {f}. Download one here, or unzip a build into that folder yourself.", { f: p?.folder || "…" }), actions);
  if (!p) return head + `<div class="table-wrap"><div class="empty-row">${esc(t("Scanning for PHP…"))}</div></div>`;
  const list = p.installed || [];
  const inst = list.length
    ? installedTable(list)
    : EmptyStateCard({ iconName: "runtimes", title: t("No PHP installed yet"), text: t("Pick a version below and press Download. It is verified against the official checksum and unpacked into your PHP folder.") });
  const ext = (p.external || []).length
    ? PageSection({ title: t("Found in Laragon / LocalWP"), subtitle: t("Copy a build into RUSTAMP to use it here. The original stays where it is; Move takes it out of the other app."), body: DataTable({
        columns: [
          { label: t("Runtime"), render: (r) => `<div class="cell-title">PHP</div><div class="cell-sub">${esc(tail(r.dir))}</div>` },
          { label: t("Found in"), render: (r) => StatusPill({ tone: "neutral", dot: false, value: String(r.origin) }) },
          { label: t("Location"), render: (r) => `<span class="mono muted">${esc(r.build)}</span>` },
          { label: t("Actions"), cls: "right", render: (r) => {
            const copying = pending.has("copy|php|" + r.build), moving = pending.has("move|php|" + r.build), any = copying || moving;
            return `<div class="row-actions">${Button({ label: copying ? t("Copying…") : t("Copy to RUSTAMP"), variant: "secondary", action: "php-copy", arg: r.build, iconName: "download", loading: copying, disabled: any })}${Button({ label: moving ? t("Moving…") : t("Move"), variant: "ghost", action: "php-import", arg: r.build, loading: moving, disabled: any })}</div>`;
          } },
        ],
        rows: p.external,
      }) })
    : "";
  return head +
    PageSection({ title: t("Installed"), subtitle: t("Tick the default: new sites on the Preferred environment use it."), body: inst }) +
    PageSection({ title: t("Defaults for new PHP versions"), subtitle: t("Every PHP you install or import starts with these values in its php.ini. Change them here once instead of editing each php.ini."),
      body: S.defaults ? settingsForm(S.defaults.defaults, "pd-form") + `<div class="sp-save">${Button({ label: t("Save defaults"), variant: "primary", action: "pd-save", iconName: "check" })}${Button({ label: t("Apply to installed versions"), variant: "secondary", action: "pd-apply", iconName: "refresh" })}${Button({ label: t("Reset to built-in"), variant: "ghost", action: "pd-reset" })}<span class="msg" id="pd-msg"></span></div>` : `<div class="empty-row">${esc(t("Loading…"))}</div>` }) +
    PageSection({ title: t("Available from php.net"), subtitle: t("Latest release of each supported branch (Windows, NTS, x64: what php-cgi needs)."),
      actions: Button({ label: t("Reload list"), variant: "ghost", action: "php-reload", iconName: "refresh" }), body: releasesTable() }) +
    ext;
}

/* ---------- per-version detail: Extensions | Quick settings | php.ini ---------- */

async function openDetail(id, tab) {
  S.detail = { id, tab, ext: null, settings: null, ini: null, path: "", err: "" };
  S.extQ = "";
  drawDetail();
  await loadTab();
}

async function loadTab() {
  const d = S.detail; if (!d) return;
  try {
    if (d.tab === "ext") d.ext = (await api("GET", `/api/php/${d.id}/extensions`)).extensions;
    if (d.tab === "quick") d.settings = (await api("GET", `/api/php/${d.id}/settings`)).settings;
    if (d.tab === "ini") { const r = await api("GET", `/api/php/${d.id}/ini`); d.ini = r.content; d.path = r.path; }
    d.err = "";
  } catch (e) { d.err = String(e); }
  drawDetail();
}

function tabBody(d) {
  if (d.err) return `<div class="note note--bad">${esc(d.err)}</div>`;
  if (d.tab === "ext") {
    if (!d.ext) return `<div class="empty-row">${esc(t("Loading…"))}</div>`;
    const q = S.extQ.trim().toLowerCase();
    const rows = d.ext.filter((e) => !q || e.name.includes(q));
    return `<label class="search" style="margin-bottom:12px">${icon("search", 16)}<input id="ext-q" placeholder="${esc(t("Filter extensions"))}" value="${esc(S.extQ)}" autocomplete="off" spellcheck="false"></label>` +
      (rows.length ? `<div class="exts">${rows.map((e) => `<button type="button" class="ext${e.enabled ? " is-on" : ""}" data-action="ext-toggle" data-arg="${esc(e.name)}" aria-pressed="${e.enabled}"><i></i><span>${esc(e.name)}</span></button>`).join("")}</div>` : `<div class="empty-row">${esc(d.ext.length ? t("No extensions match.") : t("No extensions found in this build."))}</div>`) +
      `<p class="hint">${esc(t("Changes are written to php.ini. Sites pick them up the next time PHP restarts."))}</p>`;
  }
  if (d.tab === "quick") {
    if (!d.settings) return `<div class="empty-row">${esc(t("Loading…"))}</div>`;
    return `<form id="quick-form" class="qgrid">${QUICK.map((q) => {
      const v = d.settings[q.key] ?? "";
      const input = q.zones ? tzControl(q.key, v) : q.choices
        ? `<select name="${q.key}">${["", ...q.choices].map((c) => `<option value="${c}"${c.toLowerCase() === v.toLowerCase() ? " selected" : ""}>${c || "—"}</option>`).join("")}</select>`
        : `<input name="${q.key}" value="${esc(v)}" placeholder="${esc(q.hint)}" autocomplete="off" spellcheck="false">`;
      return `<div class="field"><span>${esc(t(q.label))}</span>${input}</div>`;
    }).join("")}</form><p class="msg" id="detail-msg"></p>`;
  }
  if (!d.ini && d.ini !== "") return `<div class="empty-row">${esc(t("Loading…"))}</div>`;
  return `<div class="hint mono" style="margin-bottom:8px">${esc(d.path)}</div><textarea id="ini-text" class="ini" spellcheck="false" wrap="off">${esc(d.ini)}</textarea><p class="msg" id="detail-msg"></p>`;
}

function drawDetail() {
  const d = S.detail; if (!d) return;
  const inst = (php()?.installed || []).find((x) => x.id === d.id);
  const tabs = [["ext", t("Extensions")], ["quick", t("Quick settings")], ["ini", "php.ini"]];
  showModal({
    title: `PHP ${inst?.version || d.id}`, wide: true,
    body: `<div class="tabs">${tabs.map(([k, l]) => `<button type="button" class="${d.tab === k ? "is-active" : ""}" data-action="php-tab" data-arg="${k}">${esc(l)}</button>`).join("")}</div>${tabBody(d)}`,
    footer: Button({ label: t("Close"), variant: "ghost", action: "close-modal" }) + (d.tab === "quick" ? Button({ label: t("Save"), variant: "primary", action: "quick-save" }) : d.tab === "ini" ? Button({ label: t("Save php.ini"), variant: "primary", action: "ini-save" }) : ""),
  });
  const m = document.querySelector(".modal"); if (m) m.classList.add("modal--tall");
  if (d.tab === "ext" && S.extQ) { const i = document.getElementById("ext-q"); if (i) { i.focus(); i.setSelectionRange(S.extQ.length, S.extQ.length); } }
}

const msg = (text, ok) => { const el = document.getElementById("detail-msg"); if (el) { el.textContent = text; el.className = "msg " + (ok ? "ok" : "err"); } };

export const PHP_ACTIONS = {
  "php-refresh": () => loadPhp(true),
  "php-reload": () => loadReleases(true),
  "php-default": async (id) => {
    try { ctx.state.php = await api("POST", "/api/php/default", { id }); toast(t("Default PHP changed")); ctx.rerender(); } catch (e) { toast(String(e), "bad"); }
  },
  "php-download": async (version) => {
    try { await api("POST", "/api/php/download", { version }); toast(t("Download started")); await loadPhp(); } catch (e) { toast(String(e), "bad"); }
  },
  "php-copy": async (build) => {
    const key = `copy|php|${build}`;
    pending.add(key); ctx.rerender();
    const res = await withProgress({ title: t("Copying PHP into RUSTAMP"), steps: [{ id: "c", label: t("Copy the PHP folder") }, { id: "l", label: t("Reload PHP versions") }] }, async (p) => {
      p.start("c"); const r = await api("POST", "/api/php/import", { build, copy: true }); p.done("c");
      p.start("l"); if (r.overview) ctx.state.php = r.overview; else await loadPhp(); p.done("l");
    });
    if (res.ok) toast(t("Copied into RUSTAMP. The original is untouched."));
    pending.delete(key); ctx.rerender();
  },
  "php-import": async (build) => {
    const ok = await confirmDialog({ title: t("Move this PHP into RUSTAMP?"), text: t("The folder {f} is moved to {to}. The app it came from (Laragon or LocalWP) will no longer find it.", { f: build, to: php()?.folder || "" }), confirmLabel: t("Move") });
    if (!ok) return;
    const key = `move|php|${build}`;
    pending.add(key); ctx.rerender();
    const res = await withProgress({ title: t("Moving PHP into RUSTAMP"), steps: [{ id: "m", label: t("Move the PHP folder") }, { id: "l", label: t("Reload PHP versions") }] }, async (p) => {
      p.start("m"); const r = await api("POST", "/api/php/import", { build }); p.done("m");
      p.start("l"); if (r.overview) ctx.state.php = r.overview; else await loadPhp(); p.done("l");
      return r;
    });
    if (res.ok) toast(res.value.warning || t("Moved into RUSTAMP"), res.value.warning ? "bad" : "ok");
    pending.delete(key); ctx.rerender();
  },
  "php-detail": (a) => { const [id, tab] = a.split("|"); openDetail(id, tab); },
  "php-tab": (tab) => { if (!S.detail) return; S.detail.tab = tab; S.detail.err = ""; drawDetail(); loadTab(); },
  "ext-toggle": async (name) => {
    const d = S.detail; if (!d?.ext) return;
    const cur = d.ext.find((e) => e.name === name);
    try { d.ext = (await api("POST", `/api/php/${d.id}/extensions`, { name, enabled: !cur.enabled })).extensions; d.err = ""; } catch (e) { d.err = String(e); }
    drawDetail();
  },
  "quick-save": async () => {
    const d = S.detail; if (!d) return;
    const settings = {};
    document.querySelectorAll("#quick-form [name]").forEach((el) => { if (el.value.trim()) settings[el.name] = el.value.trim(); });
    try { await api("PUT", `/api/php/${d.id}/settings`, { settings }); msg(t("Saved. Restart sites to apply."), true); toast(t("PHP settings saved")); } catch (e) { msg(String(e), false); }
  },
  "ini-save": async () => {
    const d = S.detail; if (!d) return;
    const content = document.getElementById("ini-text").value;
    const r = await withProgress({ title: t("Saving php.ini"), subtitle: d.path || "", steps: [{ id: "w", label: t("Write php.ini") }], delay: 0, minMs: 600 }, async (p) => { p.start("w"); await api("PUT", `/api/php/${d.id}/ini`, { content }); p.done("w"); });
    if (r.ok) { msg(t("Saved. Restart sites to apply."), true); toast(t("php.ini saved")); } else msg(r.error, false);
  },
  "pd-save": async () => {
    const m = pdMsg;
    try { S.defaults = await api("PUT", "/api/php/defaults", { settings: pdValues() }); m(t("Saved. New PHP versions will start with these values."), true); toast(t("PHP defaults saved")); } catch (e) { m(String(e), false); }
  },
  "pd-reset": async () => {
    if (!(await confirmDialog({ title: t("Reset the defaults?"), text: t("The saved defaults go back to RUSTAMP's built-in values (memory limit 1024M and so on)."), confirmLabel: t("Reset") }))) return;
    try { S.defaults = await api("PUT", "/api/php/defaults", { settings: S.defaults.built_in }); ctx.rerender(); toast(t("PHP defaults reset")); } catch (e) { toast(String(e), "bad"); }
  },
  "pd-apply": async () => {
    const list = php()?.installed || [];
    if (!list.length) { pdMsg(t("No PHP installed yet."), false); return; }
    if (!(await confirmDialog({ title: t("Apply to installed versions?"), text: t("These values are written into the php.ini of all {n} installed PHP versions. Other settings in those files stay as they are.", { n: list.length }), confirmLabel: t("Apply") }))) return;
    const vals = pdValues();
    try { for (const i of list) await api("PUT", `/api/php/${i.id}/settings`, { settings: vals }); pdMsg(t("Applied. Restart sites to apply."), true); toast(t("Applied to {n} PHP versions", { n: list.length })); } catch (e) { pdMsg(String(e), false); }
  },
  "open-folder": async (path) => { try { await invoke("open_folder", { path }); } catch (e) { toast(String(e), "bad"); } },
};

const pdMsg = (text, ok) => { const el = document.getElementById("pd-msg"); if (el) { el.textContent = text; el.className = "msg " + (ok ? "ok" : "err"); } };
const pdValues = () => { const v = {}; document.querySelectorAll("#pd-form [name]").forEach((el) => { if (String(el.value).trim()) v[el.name] = String(el.value).trim(); }); return v; };

export function phpInput(e) {
  if (e.target.id === "ext-q") {
    S.extQ = e.target.value; drawDetail();
    return true;
  }
  return false;
}
export function phpModalClosed() { S.detail = null; }
export { closeModal };
