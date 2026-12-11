// Website card extras: a screenshot of the running frontend, and a PHP version switch for the site.
import { esc, icon, toast, Chips } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api } from "./ctx.js";
import { withProgress } from "./busy.js";
import { phpIdOf } from "./sitephp.js";

const USAGE = {}; // domain -> { loading, at, ...api result }
const FAV = {};   // domain -> { loading, data }
let queue = Promise.resolve(), rerenderTimer = 0;
const later = () => { clearTimeout(rerenderTimer); rerenderTimer = setTimeout(() => ctx.rerender(true), 60); };
const fmtSize = (n) => (n >= 1073741824 ? (n / 1073741824).toFixed(2) + " GB" : n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : n >= 1024 ? Math.round(n / 1024) + " KB" : n + " B");

/** Disk the project uses (folder + database). Measured one site at a time and re-measured after a minute. */
export function diskChip(x) {
  let u = USAGE[x.domain];
  if (!u || (!u.loading && Date.now() - u.at > 60000)) {
    const keep = u && !u.loading ? u : null;
    u = USAGE[x.domain] = { ...(keep || {}), loading: true, at: Date.now() };
    queue = queue.then(() => api("GET", `/api/sites/${x.domain}/usage`).then((r) => { USAGE[x.domain] = { ...r, at: Date.now() }; }).catch(() => { USAGE[x.domain] = { err: true, at: Date.now() }; }).then(later));
  }
  if (u.total_bytes == null) return `<span class="sitecard__disk subtle" title="${esc(t("Disk usage"))}">${icon("databases", 13)}<span>${u.err ? "—" : "…"}</span></span>`;
  const tip = [`${t("Project files")}: ${fmtSize(u.folder_bytes)} (${u.files} ${t("files")}${u.partial ? "+" : ""})`, u.database ? `${t("Database")} ${u.database}: ${u.db_bytes == null ? t("not measured") : fmtSize(u.db_bytes)}` : ""].filter(Boolean).join("\n");
  return `<span class="sitecard__disk" title="${esc(tip)}">${icon("databases", 13)}<span>${esc(fmtSize(u.total_bytes))}${u.partial ? "+" : ""}</span></span>`;
}

/** The site's own favicon (a data: URI) or "" when it has none. */
export function faviconOf(x) {
  if (x.kind !== "php" && x.kind !== "static") return "";
  let f = FAV[x.domain];
  if (!f) {
    f = FAV[x.domain] = { loading: true, data: "" };
    queue = queue.then(() => api("GET", `/api/sites/${x.domain}/favicon`).then((r) => { FAV[x.domain] = { data: r.data || "" }; }).catch(() => { FAV[x.domain] = { data: "" }; }).then(later));
  }
  return f.data || "";
}

const SHOTS = {}; // domain -> { loading, exists, taken, data, browser_found, err }

function ensure(domain) {
  if (SHOTS[domain]) return SHOTS[domain];
  const s = (SHOTS[domain] = { loading: true });
  api("GET", `/api/sites/${domain}/screenshot`).then((r) => Object.assign(s, r, { loading: false })).catch((e) => Object.assign(s, { loading: false, err: String(e) })).finally(() => ctx.rerender(true));
  return s;
}
const when = (ts) => { try { return new Date(ts * 1000).toLocaleString(); } catch { return ""; } };

export function previewPanel(x) {
  const s = ensure(x.domain);
  let inner;
  if (s.loading) inner = `<div class="shot shot--empty subtle">${esc(t("Loading…"))}</div>`;
  else if (s.exists && s.data) inner = `<div class="shot"><img src="${s.data}" alt="${esc(t("Preview of {d}", { d: x.domain }))}"></div>`;
  else inner = `<div class="shot shot--empty subtle">${icon("sites", 28)}<span>${esc(s.err || (s.browser_found === false ? t("No Chrome, Edge or Brave was found to take the picture.") : t("No preview yet.")))}</span></div>`;
  const can = s.browser_found !== false && !s.loading;
  const label = s.exists ? t("Refresh preview") : t("Take preview");
  const tip = s.exists && s.taken ? `${label} · ${t("Taken {w}", { w: when(s.taken) })}` : label;
  return `<section class="spanel spanel--shot"><div class="shotwrap">${inner}
    <button type="button" class="shot__refresh" data-action="site-shot" data-arg="${esc(x.domain)}" title="${esc(tip)}" aria-label="${esc(label)}"${can ? "" : " disabled"}>${icon("refresh", 16)}</button></div></section>`;
}

export function phpChooser(x) {
  if (x.kind !== "php") return "";
  const list = ctx.state?.php?.installed || [];
  if (!list.length) return "";
  const cur = phpIdOf(x);
  const items = list.map((i) => ({ id: x.domain + "|" + i.id, label: `PHP ${i.version || i.id}` }));
  return `<section class="spanel"><h4>${icon("runtimes", 15)}${esc(t("PHP version"))}</h4>
    <p class="subtle sp-note">${esc(cur ? t("The version this website runs on. Switching restarts its PHP workers.") : t("This site uses a PHP outside RUSTAMP. Pick a RUSTAMP build to switch."))}</p>
    ${Chips({ active: cur ? x.domain + "|" + cur : "", action: "site-php", items })}</section>`;
}

export const PREVIEW_ACTIONS = {
  "site-power": async (a) => {
    const i = a.lastIndexOf("|"), domain = a.slice(0, i), on = a.slice(i + 1) === "on";
    const r = await withProgress({ title: on ? t("Starting {d}", { d: domain }) : t("Stopping {d}", { d: domain }), delay: 200, steps: [{ id: "p", label: on ? t("Start PHP and the site") : t("Stop everything this site runs") }, { id: "l", label: t("Reload the site list") }] }, async (p) => {
      p.start("p"); await api("POST", `/api/sites/${domain}/power`, { on }); p.done("p");
      p.start("l"); await ctx.refresh(true); p.done("l");
    });
    if (r.ok) toast(on ? t("{d} is running", { d: domain }) : t("{d} is stopped", { d: domain }));
  },
  "site-shot": async (domain) => {
    const s = SHOTS[domain] || (SHOTS[domain] = {});
    const r = await withProgress({ title: t("Taking a picture of {d}", { d: domain }), subtitle: t("A hidden browser opens the site and captures it."), steps: [{ id: "s", label: t("Capture the page") }, { id: "l", label: t("Save the preview") }] }, async (p) => {
      p.start("s"); await api("POST", `/api/sites/${domain}/screenshot`); p.done("s");
      p.start("l"); Object.assign(s, await api("GET", `/api/sites/${domain}/screenshot`), { err: "" }); p.done("l");
    });
    if (!r.ok) s.err = "";
    ctx.rerender(true);
  },
  "site-php": async (a) => {
    const i = a.indexOf("|"), domain = a.slice(0, i), id = a.slice(i + 1);
    const r = await withProgress({ title: t("Switching {d} to PHP {v}", { d: domain, v: id.replace(/^php-/, "").split("-")[0] }), steps: [{ id: "sw", label: t("Change the PHP build") }, { id: "ld", label: t("Reload the site list") }] }, async (p) => {
      p.start("sw"); await api("POST", `/api/sites/${domain}/php`, { id }); p.done("sw");
      p.start("ld"); await ctx.refresh(true); p.done("ld");
    });
    if (r.ok) { delete SHOTS[domain]; toast(t("{d} now runs on a different PHP", { d: domain })); }
  },
};
