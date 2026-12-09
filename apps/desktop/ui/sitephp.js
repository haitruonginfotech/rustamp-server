// "PHP" tab inside a website card: extensions as switches, common settings as a tidy form, and php.ini for the rest.
// Talks to the same /api/php/<id>/... endpoints as the PHP manager page; nothing here touches files directly.
import { esc, icon, toast } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api } from "./ctx.js";

const SP = { by: {}, sub: {}, q: "" }; // by: phpId -> { ext, settings, ini, path, err }
const norm = (p) => String(p || "").replace(/[\\/]+$/, "").replace(/\\/g, "/").toLowerCase();
const tail = (p) => norm(p).split("/").pop();

/** The RUSTAMP-managed PHP build a site runs on, or null when it is an external runtime. */
export function phpIdOf(x) {
  const list = ctx.state?.php?.installed || [];
  const d = norm(x.php_dir);
  const hit = list.find((i) => norm(i.dir) === d) || list.find((i) => d && (d.startsWith(norm(i.dir) + "/") || norm(i.dir).startsWith(d + "/"))) || list.find((i) => i.id.toLowerCase() === tail(x.php_dir));
  return hit ? hit.id : null;
}
const subOf = (domain) => SP.sub[domain] || "ext";

const TZ = ["UTC", "Asia/Ho_Chi_Minh", "Asia/Bangkok", "Asia/Singapore", "Asia/Tokyo", "Asia/Seoul", "Asia/Shanghai", "Asia/Kolkata", "Asia/Dubai", "Europe/London", "Europe/Paris", "Europe/Berlin", "Europe/Moscow", "America/New_York", "America/Chicago", "America/Los_Angeles", "America/Sao_Paulo", "Australia/Sydney"];
const ERR = () => [["E_ALL", t("Everything (recommended)")], ["E_ALL & ~E_DEPRECATED", t("Everything except deprecations")], ["E_ALL & ~E_NOTICE & ~E_DEPRECATED", t("Hide notices and deprecations")], ["E_ERROR | E_WARNING | E_PARSE", t("Only errors and warnings")]];
const GROUPS = () => [
  { title: t("Performance"), ic: "runtimes", fields: [
    { key: "memory_limit", label: t("Memory limit"), hint: t("Most a single request may use."), presets: ["128M", "256M", "512M", "1G"] },
    { key: "max_execution_time", label: t("Max execution time"), hint: t("Seconds before a script is stopped. 0 means no limit."), presets: ["30", "60", "120", "300"], suffix: "s" } ] },
  { title: t("Uploads"), ic: "download", fields: [
    { key: "upload_max_filesize", label: t("Upload max filesize"), hint: t("Largest single file."), presets: ["8M", "64M", "128M", "512M"] },
    { key: "post_max_size", label: t("Post max size"), hint: t("Keep it at or above the upload size."), presets: ["8M", "64M", "128M", "512M"] } ] },
  { title: t("Errors"), ic: "alert", fields: [
    { key: "display_errors", label: t("Display errors"), hint: t("Show errors in the page. Turn off for a production-like test."), toggle: true },
    { key: "error_reporting", label: t("Error reporting"), hint: t("Which problems PHP reports."), choices: ERR() } ] },
  { title: t("Locale"), ic: "sites", fields: [
    { key: "date.timezone", label: t("Timezone"), hint: t("Used by date() and friends."), zones: true } ] },
];


/** The grouped settings form, shared by the website PHP tab and the PHP page defaults. values: { key: value }. */
export function settingsForm(S, id = "sp-form") {
  const ctl = (f) => {
        const v = S[f.key] ?? "";
        if (f.toggle) return `<button type="button" class="swrow swrow--solo${/^(on|1|true)$/i.test(v) ? " is-on" : ""}" role="switch" aria-checked="${/^(on|1|true)$/i.test(v)}" data-action="sp-flip" data-arg="${esc(f.key)}" data-key="${esc(f.key)}"><span>${esc(/^(on|1|true)$/i.test(v) ? t("On") : t("Off"))}</span><i class="sw" aria-hidden="true"></i><input type="hidden" name="${esc(f.key)}" value="${/^(on|1|true)$/i.test(v) ? "On" : "Off"}"></button>`;
        if (f.choices) { const known = f.choices.some(([k]) => k === v); return `<select name="${esc(f.key)}">${known || !v ? "" : `<option value="${esc(v)}" selected>${esc(v)}</option>`}${f.choices.map(([k, l]) => `<option value="${esc(k)}"${k === v ? " selected" : ""}>${esc(l)}</option>`).join("")}</select>`; }
        if (f.zones) { const zs = [...new Set([v, ...TZ].filter(Boolean))]; return `<select name="${esc(f.key)}">${v ? "" : `<option value="" selected>—</option>`}${zs.map((z) => `<option value="${esc(z)}"${z === v ? " selected" : ""}>${esc(z)}</option>`).join("")}</select>`; }
        return `<div class="sp-in"><input name="${esc(f.key)}" value="${esc(v)}" autocomplete="off" spellcheck="false">${f.suffix ? `<em>${esc(f.suffix)}</em>` : ""}</div><div class="chips chips--sm">${f.presets.map((pr) => `<button type="button" class="chip${pr === v ? " is-active" : ""}" data-action="sp-preset" data-arg="${esc(f.key + "|" + pr)}">${esc(pr)}</button>`).join("")}</div>`;
      };
  return `<form id="${id}" class="sp-form">${GROUPS().map((g) => `<section class="spanel"><h4>${icon(g.ic, 15)}${esc(g.title)}</h4>${g.fields.map((f) => `<div class="sp-field"><div><b>${esc(f.label)}</b><small>${esc(f.hint)}</small></div><div class="sp-ctl">${ctl(f)}</div></div>`).join("")}</section>`).join("")}</form>`;
}

const cache = (id) => (SP.by[id] = SP.by[id] || {});

export async function loadSitePhp(x, sub = subOf(x.domain)) {
  if (!ctx.state.php) { try { ctx.state.php = await api("GET", "/api/php"); } catch { /* shown below */ } }
  const id = phpIdOf(x); if (!id) { ctx.rerender(true); return; }
  const c = cache(id);
  try {
    if (sub === "ext") c.ext = (await api("GET", `/api/php/${id}/extensions`)).extensions;
    else if (sub === "set") c.settings = (await api("GET", `/api/php/${id}/settings`)).settings;
    else { const r = await api("GET", `/api/php/${id}/ini`); c.ini = r.content; c.path = r.path; }
    c.err = "";
  } catch (e) { c.err = String(e); }
  ctx.rerender(true);
}

const loading = `<div class="empty-row">${"…"}</div>`;

function extPane(c) {
  if (!c.ext) return loading;
  const q = SP.q.trim().toLowerCase();
  const on = c.ext.filter((e) => e.enabled), off = c.ext.filter((e) => !e.enabled);
  const list = (arr) => arr.filter((e) => !q || e.name.toLowerCase().includes(q));
  const sw = (e, id) => `<button type="button" class="swrow${e.enabled ? " is-on" : ""}" role="switch" aria-checked="${e.enabled}" data-action="sp-ext" data-arg="${esc(id + "|" + e.name)}"><span>${esc(e.name)}</span><i class="sw" aria-hidden="true"></i></button>`;
  const sect = (title, arr, id) => (arr.length ? `<h5 class="sp-h">${esc(title)} <span class="subtle">${arr.length}</span></h5><div class="swgrid">${arr.map((e) => sw(e, id)).join("")}</div>` : "");
  return { on, off, list, sect };
}

function render(x) {
  const id = phpIdOf(x);
  if (!id) {
    return `<div class="scols"><section class="spanel"><h4>${icon("runtimes", 15)}PHP</h4><p class="subtle sp-note">${esc(t("This site uses a PHP outside RUSTAMP, so its settings are not managed here. Copy that build into RUSTAMP from the PHP page to tune it."))}</p><div class="sp-actions"><button type="button" class="act" data-action="nav" data-arg="php">${icon("runtimes", 16)}<span>${esc(t("Open PHP manager"))}</span></button></div></section></div>`;
  }
  const c = cache(id), sub = subOf(x.domain);
  const seg = [["ext", t("Extensions")], ["set", t("Settings")], ["ini", "php.ini"]];
  const head = `<div class="spseg" role="tablist">${seg.map(([k, l]) => `<button type="button" role="tab" aria-selected="${sub === k}" class="${sub === k ? "is-active" : ""}" data-action="sp-sub" data-arg="${esc(x.domain + "|" + k)}">${esc(l)}</button>`).join("")}</div>`;
  const err = c.err ? `<div class="note note--bad">${esc(c.err)}</div>` : "";
  let pane = "";
  if (sub === "ext") {
    const p = extPane(c);
    if (typeof p === "string") pane = p;
    else {
      const a = p.list(p.on), b = p.list(p.off);
      pane = `<div class="sp-bar"><label class="search">${icon("search", 16)}<input id="sp-q" placeholder="${esc(t("Filter extensions"))}" value="${esc(SP.q)}" autocomplete="off" spellcheck="false"></label><span class="subtle">${esc(t("{n} of {m} enabled", { n: p.on.length, m: c.ext.length }))}</span></div>` +
        (a.length + b.length ? p.sect(t("Enabled"), a, id) + p.sect(t("Available"), b, id) : `<div class="empty-row">${esc(c.ext.length ? t("No extensions match.") : t("No extensions found in this build."))}</div>`) +
        `<p class="hint">${esc(t("Saved to php.ini straight away. Sites pick it up the next time PHP restarts."))}</p>`;
    }
  } else if (sub === "set") {
    if (!c.settings) pane = loading;
    else {
      const S = c.settings;
      pane = `${settingsForm(S)}
        <div class="sp-save"><button type="button" class="act act--primary" data-action="sp-save" data-arg="${esc(id)}">${icon("check", 16)}<span>${esc(t("Save settings"))}</span></button><button type="button" class="act" data-action="sp-reload" data-arg="${esc(x.domain)}">${icon("refresh", 16)}<span>${esc(t("Discard changes"))}</span></button><span class="msg" id="sp-msg"></span></div>`;
    }
  } else {
    pane = c.ini === undefined ? loading : `<div class="sp-path mono" title="${esc(c.path)}">${esc(c.path)}</div><textarea id="sp-ini" class="ini" spellcheck="false" wrap="off">${esc(c.ini)}</textarea>
      <div class="sp-save"><button type="button" class="act act--primary" data-action="sp-ini-save" data-arg="${esc(id)}">${icon("check", 16)}<span>${esc(t("Save php.ini"))}</span></button><button type="button" class="act" data-action="sp-reload" data-arg="${esc(x.domain)}">${icon("refresh", 16)}<span>${esc(t("Discard changes"))}</span></button><span class="msg" id="sp-msg"></span></div>`;
  }
  return `<div class="sphp">${head}${err}${pane}</div>`;
}
export const sitePhpPane = render;

const msg = (text, ok) => { const el = document.getElementById("sp-msg"); if (el) { el.textContent = text; el.className = "msg " + (ok ? "ok" : "err"); } };
const siteOf = (d) => (ctx.state.status?.sites || []).find((s) => s.domain === d);

export const SITEPHP_ACTIONS = {
  "sp-sub": (a) => { const i = a.lastIndexOf("|"), d = a.slice(0, i), sub = a.slice(i + 1); SP.sub[d] = sub; SP.q = ""; const x = siteOf(d); ctx.rerender(true); if (x) loadSitePhp(x, sub); },
  "sp-reload": (d) => { const x = siteOf(d); if (x) loadSitePhp(x); },
  "sp-ext": async (a) => {
    const i = a.indexOf("|"), id = a.slice(0, i), name = a.slice(i + 1), c = cache(id), cur = (c.ext || []).find((e) => e.name === name); if (!cur) return;
    try { c.ext = (await api("POST", `/api/php/${id}/extensions`, { name, enabled: !cur.enabled })).extensions; c.err = ""; toast(t("{n} {s}", { n: name, s: cur.enabled ? t("disabled") : t("enabled") })); } catch (e) { c.err = String(e); }
    ctx.rerender(true);
  },
  "sp-preset": (a) => { const i = a.indexOf("|"), k = a.slice(0, i), v = a.slice(i + 1); const el = document.querySelector(`.sp-form [name="${k}"]`); if (el) { el.value = v; el.closest(".sp-ctl")?.querySelectorAll(".chip").forEach((b) => b.classList.toggle("is-active", b.dataset.arg === a)); } },
  "sp-flip": (k) => { const b = document.querySelector(`.sp-form .swrow[data-key="${k}"]`); if (!b) return; const on = !b.classList.contains("is-on"); b.classList.toggle("is-on", on); b.setAttribute("aria-checked", on); b.querySelector("span").textContent = on ? t("On") : t("Off"); b.querySelector("input").value = on ? "On" : "Off"; },
  "sp-save": async (id) => {
    const settings = {}; document.querySelectorAll(".sp-form [name]").forEach((el) => { if (String(el.value).trim()) settings[el.name] = String(el.value).trim(); });
    try { await api("PUT", `/api/php/${id}/settings`, { settings }); Object.assign(cache(id).settings || {}, settings); msg(t("Saved. Restart sites to apply."), true); toast(t("PHP settings saved")); } catch (e) { msg(String(e), false); }
  },
  "sp-ini-save": async (id) => {
    try { const v = document.getElementById("sp-ini").value; await api("PUT", `/api/php/${id}/ini`, { content: v }); cache(id).ini = v; cache(id).settings = undefined; cache(id).ext = undefined; msg(t("Saved. Restart sites to apply."), true); toast(t("php.ini saved")); } catch (e) { msg(String(e), false); }
  },
};

export function sitePhpInput(e) {
  if (e.target.id === "sp-q") { SP.q = e.target.value; ctx.rerender(true); return true; }
  return false;
}
