// Cron: scheduled jobs per site, set up like cPanel (Common Settings + minute / hour / day / month / weekday + command).
// Tools → Cron lists the jobs of every site; each site also has a Cron tab with its own.
import { esc, icon, toast, Button, Chips, StatusPill, showModal, closeModal, confirmDialog } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api } from "./ctx.js";

const CRON = { data: null, err: "", loading: false, filter: "all", site: "", working: "", open: new Set() };

export async function loadCron() {
  CRON.loading = true;
  try { CRON.data = await api("GET", "/api/cron"); CRON.err = ""; } catch (e) { CRON.err = String(e); }
  CRON.loading = false;
  ctx.rerender(true);
}
// the lists show last results and "running": refresh while one is on screen
setInterval(() => { if (typeof document !== "undefined" && document.getElementById?.("cron-live") && !document.getElementById("modal-root")?.firstElementChild) loadCron(); }, 5000);

/* ---------- schedule helpers (same rules as the daemon) ---------- */
const ALIAS = { "@hourly": "0 * * * *", "@daily": "0 0 * * *", "@midnight": "0 0 * * *", "@weekly": "0 0 * * 0", "@monthly": "0 0 1 * *", "@yearly": "0 0 1 1 *", "@annually": "0 0 1 1 *" };
const expand = (s) => ALIAS[String(s).trim()] || String(s).trim();

function fieldSet(text, lo, hi) {
  const out = new Set();
  for (const part of text.split(",")) {
    const [r, st] = part.split("/");
    const step = st === undefined ? 1 : Number(st);
    let a, b;
    if (r === "*") [a, b] = [lo, hi];
    else if (r.includes("-")) [a, b] = r.split("-").map(Number);
    else { a = Number(r); b = st === undefined ? a : hi; }
    if (![a, b, step].every(Number.isInteger) || step < 1 || a < lo || b > hi || a > b || r === "") return null;
    for (let v = a; v <= b; v += step) out.add(v);
  }
  return out;
}
export function parseSched(str) {
  const f = expand(str).split(/\s+/);
  if (f.length !== 5) return null;
  const [min, hour, dom, mon, dow] = [fieldSet(f[0], 0, 59), fieldSet(f[1], 0, 23), fieldSet(f[2], 1, 31), fieldSet(f[3], 1, 12), fieldSet(f[4], 0, 7)];
  if (!min || !hour || !dom || !mon || !dow) return null;
  if (dow.has(7)) { dow.delete(7); dow.add(0); }
  return { min, hour, dom, mon, dow, domStar: f[2].startsWith("*"), dowStar: f[4].startsWith("*") };
}
function dayOk(p, d) {
  if (!p.mon.has(d.getMonth() + 1)) return false;
  const a = p.dom.has(d.getDate()), b = p.dow.has(d.getDay());
  return p.domStar && p.dowStar ? true : p.domStar ? b : p.dowStar ? a : a || b;
}
const NEXT = new Map();
/** The next time the schedule fires (local time), or null. */
export function nextRun(str, from = new Date()) {
  const key = str + "|" + Math.floor(from.getTime() / 60000);
  if (NEXT.has(key)) return NEXT.get(key);
  if (NEXT.size > 200) NEXT.clear();
  const p = parseSched(str);
  let res = null;
  if (p) {
    const start = new Date(from.getFullYear(), from.getMonth(), from.getDate(), from.getHours(), from.getMinutes() + 1);
    scan: for (let i = 0; i < 800; i++) {
      const day = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i);
      if (!dayOk(p, day)) continue;
      for (const h of [...p.hour].sort((x, y) => x - y)) for (const m of [...p.min].sort((x, y) => x - y)) {
        const c = new Date(day.getFullYear(), day.getMonth(), day.getDate(), h, m);
        if (c >= start) { res = c; break scan; }
      }
    }
  }
  NEXT.set(key, res);
  return res;
}
const DOW = () => [t("Sun"), t("Mon"), t("Tue"), t("Wed"), t("Thu"), t("Fri"), t("Sat")];
function dowText(s) {
  const names = DOW();
  return s.split(",").map((p) => {
    const m = p.match(/^(\d)-(\d)$/);
    if (m) return `${names[+m[1] % 7]}–${names[+m[2] % 7]}`;
    return /^\d$/.test(p) ? names[+p % 7] : p;
  }).join(", ");
}
/** A sentence for the schedule, or "Custom schedule" when it is too unusual to word. */
export function describe(str) {
  const f = expand(str).split(/\s+/);
  if (f.length !== 5 || !parseSched(str)) return "";
  const [mi, h, dom, mon, dow] = f, num = /^\d+$/, every = /^\*\/\d+$/;
  const pad = (v) => String(v).padStart(2, "0");
  let when = "";
  if (mi === "*" && h === "*") when = t("Every minute");
  else if (every.test(mi) && h === "*") when = t("Every {n} minutes", { n: mi.slice(2) });
  else if (num.test(mi) && h === "*") when = mi === "0" ? t("Every hour") : t("Every hour at minute {m}", { m: mi });
  else if (num.test(mi) && every.test(h)) when = t("Every {n} hours at minute {m}", { n: h.slice(2), m: mi });
  else if (num.test(mi) && num.test(h)) when = t("At {time}", { time: `${pad(h)}:${pad(mi)}` });
  else if (num.test(mi) && /^\d+-\d+$/.test(h)) when = t("Every hour from {a} to {b}", { a: `${pad(h.split("-")[0])}:${pad(mi)}`, b: `${pad(h.split("-")[1])}:${pad(mi)}` });
  else if (num.test(mi) && /^\d+(,\d+)+$/.test(h)) when = t("At {time}", { time: h.split(",").map((x) => `${pad(x)}:${pad(mi)}`).join(", ") });
  else if (/^\d+(,\d+)+$/.test(mi) && h === "*") when = t("Every hour at minutes {m}", { m: mi });
  if (!when) return t("Custom schedule");
  const more = [];
  if (dow !== "*") more.push(t("on {d}", { d: dowText(dow) }));
  if (dom !== "*") more.push(t("on day {d} of the month", { d: dom }));
  if (mon !== "*") more.push(t("in month {m}", { m: mon }));
  return [when, ...more].join(" ");
}

const COMMON = [
  ["* * * * *", "Once per minute"], ["*/5 * * * *", "Once per 5 minutes"], ["0,30 * * * *", "Twice per hour"], ["0 * * * *", "Once per hour"],
  ["0 0,12 * * *", "Twice per day"], ["0 0 * * *", "Once per day"], ["0 0 * * 0", "Once per week"], ["0 0 1 * *", "Once per month"], ["0 0 1 1 *", "Once per year"],
];
const KINDS = [["php", "PHP script"], ["url", "URL on this site"], ["shell", "Shell command"]];
const HINT = { php: "artisan schedule:run", url: "/wp-cron.php?doing_wp_cron", shell: "node scripts/cleanup.js" };
const TEMPLATES = {
  wp: { kind: "url", command: "/wp-cron.php?doing_wp_cron", schedule: "*/5 * * * *", name: "WP-Cron", app: "wordpress" },
  laravel: { kind: "php", command: "artisan schedule:run", schedule: "* * * * *", name: "Laravel scheduler", app: "laravel" },
};

/* ---------- display helpers ---------- */
const ago = (secs) => {
  const s = Math.max(0, Math.floor(Date.now() / 1000 - secs));
  if (s < 45) return t("just now");
  if (s < 3600) return t("{n} min ago", { n: Math.max(1, Math.round(s / 60)) });
  if (s < 86400) return t("{n} h ago", { n: Math.round(s / 3600) });
  return t("{n} d ago", { n: Math.round(s / 86400) });
};
const clock = (d) => {
  const p = (n) => String(n).padStart(2, "0"), now = new Date();
  const hm = `${p(d.getHours())}:${p(d.getMinutes())}`;
  return d.toDateString() === now.toDateString() ? hm : `${p(d.getDate())}/${p(d.getMonth() + 1)} ${hm}`;
};
const ms = (n) => (n >= 1000 ? (n / 1000).toFixed(n >= 10000 ? 0 : 1) + " s" : n + " ms");
const kindName = (k) => (KINDS.find((x) => x[0] === k) || [k, k])[1];
const appOf = (domain) => (ctx.state?.status?.sites || []).find((s) => s.domain === domain)?.app || "";

/** active | paused | site-off | running | failed, in the order a person cares about. */
function statusOf(j) {
  if (j.running) return "running";
  if (j.site_missing) return "missing";
  if (!j.enabled) return "paused";
  if (j.site_stopped) return "siteoff";
  return "active";
}
const pill = (j) => {
  const s = statusOf(j);
  return StatusPill({ tone: { running: "info", missing: "bad", paused: "neutral", siteoff: "warn", active: "live" }[s], value: { running: t("Running now"), missing: t("Site removed"), paused: t("Paused"), siteoff: t("Site stopped"), active: t("Active") }[s] });
};

function jobRows(jobs, showSite) {
  const cols = showSite ? 7 : 6;
  return jobs.map((j) => {
    const nx = j.enabled && !j.site_stopped && !j.site_missing ? nextRun(j.schedule) : null;
    const last = j.last ? `<span class="cj__res ${j.last.ok ? "is-ok" : "is-bad"}">${esc(j.last.ok ? t("OK") : t("Failed"))}</span> <span class="muted">${esc(ago(j.last.at))} · ${esc(ms(j.last.ms))}</span>` : `<span class="muted">${esc(t("Never"))}</span>`;
    const busy = CRON.working === j.id;
    const open = CRON.open.has(j.id);
    const ib = (ic, title, action, extra = "") => `<button type="button" class="icon-btn" data-action="${action}" data-arg="${esc(j.id)}" title="${esc(title)}" aria-label="${esc(title)}"${extra}>${icon(ic, 16)}</button>`;
    return `<tr class="cj__row${j.enabled ? "" : " is-off"}">
      <td><div class="cell-title">${esc(j.name)}</div><div class="cj__cmd"><span class="mcp__badge">${esc(kindName(j.kind))}</span><code>${esc(j.command)}</code></div></td>
      ${showSite ? `<td><span class="mono">${esc(j.domain)}</span></td>` : ""}
      <td><div>${esc(describe(j.schedule))}</div><code class="muted">${esc(j.schedule)}</code></td>
      <td>${pill(j)}</td>
      <td>${last}</td>
      <td>${nx ? esc(clock(nx)) : `<span class="muted">—</span>`}</td>
      <td class="col-actions"><div class="cj__acts">
        <button type="button" class="cj__sw${j.enabled ? " is-on" : ""}" role="switch" aria-checked="${j.enabled}" data-action="cron-toggle" data-arg="${esc(j.id)}" title="${esc(j.enabled ? t("Pause this job") : t("Resume this job"))}"><span class="sw"></span></button>
        ${ib("play", busy || j.running ? t("Running…") : t("Run now"), "cron-run", busy || j.running || j.site_stopped || j.site_missing ? " disabled" : "")}
        ${ib("logs", t("Last output"), "cron-output")}
        ${ib("edit", t("Edit"), "cron-edit")}
        ${ib("trash", t("Delete"), "cron-delete")}
      </div></td></tr>${open ? `<tr class="cj__out"><td colspan="${cols}">${j.last ? `<pre>${esc(j.last.output || t("(no output)"))}</pre><p class="muted">${esc(t("Exit code"))}: ${esc(j.last.code ?? "—")} · ${esc(new Date(j.last.at * 1000).toLocaleString())}</p>` : `<p class="muted">${esc(t("It has not run yet."))}</p>`}</td></tr>` : ""}`;
  }).join("");
}
function jobTable(jobs, showSite) {
  const head = [t("Job"), ...(showSite ? [t("Site")] : []), t("Schedule"), t("Status"), t("Last run"), t("Next run"), ""];
  return `<div class="table-wrap"><table class="table cj__table"><thead><tr>${head.map((h) => `<th>${esc(h)}</th>`).join("")}</tr></thead><tbody>${jobRows(jobs, showSite)}</tbody></table></div>`;
}

/* ---------- Tools → Cron ---------- */
export function cronPage(pageTitle) {
  const add = Button({ label: t("Add cron job"), variant: "primary", action: "cron-add", iconName: "plus", disabled: !CRON.data });
  const head = pageTitle(t("Cron"), t("Scheduled jobs of your sites. They run while RUSTAMP is open, in the site's folder with the site's own PHP."), add);
  if (!CRON.data) return head + `<div class="table-wrap"><div class="empty-row">${esc(CRON.err || t("Loading…"))}</div></div>`;
  const all = CRON.data.jobs;
  const f = (j) => (CRON.filter === "active" ? statusOf(j) === "active" || statusOf(j) === "running" : CRON.filter === "paused" ? !j.enabled : CRON.filter === "failed" ? j.last && !j.last.ok : CRON.filter === "siteoff" ? j.site_stopped : true);
  const sitesWith = [...new Set(all.map((j) => j.domain))].sort();
  const list = all.filter((j) => f(j) && (!CRON.site || j.domain === CRON.site));
  const chips = Chips({ items: [
    { id: "all", label: t("All"), count: all.length }, { id: "active", label: t("Active"), count: all.filter((j) => ["active", "running"].includes(statusOf(j))).length },
    { id: "paused", label: t("Paused"), count: all.filter((j) => !j.enabled).length }, { id: "siteoff", label: t("Site stopped"), count: all.filter((j) => j.site_stopped).length },
    { id: "failed", label: t("Failed"), count: all.filter((j) => j.last && !j.last.ok).length },
  ], active: CRON.filter, action: "cron-filter" });
  const sel = sitesWith.length > 1 ? `<label class="sortsel"><span class="subtle">${esc(t("Site"))}</span><select id="cron-site" aria-label="${esc(t("Site"))}"><option value="">${esc(t("All sites"))}</option>${sitesWith.map((d) => `<option value="${esc(d)}"${d === CRON.site ? " selected" : ""}>${esc(d)}</option>`).join("")}</select></label>` : "";
  const body = list.length ? jobTable(list, true) : `<div class="table-wrap"><div class="empty-row">${esc(all.length ? t("No job matches this filter.") : t("No cron jobs yet. Add one for a site: WP-Cron for WordPress, the scheduler for Laravel, or any command."))}</div></div>`;
  return `<span id="cron-live" hidden></span>${head}<div class="sitebar">${chips}<div class="sitebar__tools">${sel}</div></div>${body}`;
}

/* ---------- a site's Cron tab ---------- */
export function cronSitePanel(x) {
  if (!CRON.data && !CRON.loading) queueMicrotask(loadCron);
  const mine = (CRON.data?.jobs || []).filter((j) => j.domain === x.domain);
  const tpl = Object.entries(TEMPLATES).filter(([, v]) => v.app === x.app).map(([k, v]) => `<button type="button" class="btn btn--ghost btn--sm" data-action="cron-add" data-arg="${esc(x.domain + "|" + k)}">${icon("plus", 14)}<span>${esc(v.name)}</span></button>`).join("");
  const body = !CRON.data ? `<p class="subtle">${esc(CRON.err || t("Loading…"))}</p>` : mine.length ? jobTable(mine, false) : `<p class="subtle">${esc(t("No cron jobs for this site yet."))}</p>`;
  return `<section class="spanel cj__site"><span id="cron-live" hidden></span><div class="bk__head"><h4>${icon("cron", 15)}${esc(t("Cron jobs"))}</h4><div class="bk__acts">${tpl}<button type="button" class="btn btn--primary btn--sm" data-action="cron-add" data-arg="${esc(x.domain)}">${icon("plus", 14)}<span>${esc(t("Add cron job"))}</span></button><button type="button" class="btn btn--ghost btn--sm" data-action="nav" data-arg="cron">${esc(t("All cron jobs"))}</button></div></div>${body}</section>`;
}

/* ---------- the form ---------- */
const $ = (id) => document.getElementById("cj-" + id);
let wired = false;
function wire() {
  if (wired) return;
  wired = true;
  document.addEventListener("change", (e) => {
    const id = e.target?.id || "";
    if (id === "cron-site") { CRON.site = e.target.value; ctx.rerender(true); return; }
    if (!id.startsWith("cj-")) return;
    if (id === "cj-common" && e.target.value) {
      const f = e.target.value.split(" ");
      ["min", "hour", "dom", "mon", "dow"].forEach((k, i) => { $(k).value = f[i]; });
    }
    if (id === "cj-kind") $("command").placeholder = HINT[e.target.value] || "";
    preview();
  });
  document.addEventListener("input", (e) => { if ((e.target?.id || "").startsWith("cj-") && e.target.id !== "cj-common") { const c = $("common"); if (c && ["cj-min", "cj-hour", "cj-dom", "cj-mon", "cj-dow"].includes(e.target.id)) c.value = ""; preview(); } });
}
const readSchedule = () => ["min", "hour", "dom", "mon", "dow"].map((k) => ($(k)?.value || "").trim() || "*").join(" ");
function preview() {
  const el = document.getElementById("cj-preview");
  if (!el) return;
  const s = readSchedule(), ok = parseSched(s), n = ok && nextRun(s);
  el.className = "cj__preview" + (ok ? "" : " is-bad");
  el.textContent = ok ? `${describe(s)}${n ? " · " + t("next run {t}", { t: clock(n) }) : ""}` : t("This is not a valid schedule. Minute 0-59, hour 0-23, day 1-31, month 1-12, weekday 0-6 (0 = Sunday). Use * for every, */5 for every 5, 1-5 for a range, 1,15 for a list.");
}
function form(job, tpl, locked) {
  // locked: opened from one site (or editing a job) -> the site is already known, no picker.
  const lock = !!(locked || job.id);
  let sites = (CRON.data?.sites || []).filter((s) => s.kind !== "proxy" || (job.kind || "url") === "url");
  if (lock) sites = sites.filter((s) => s.domain === job.domain).concat(sites.some((s) => s.domain === job.domain) ? [] : [{ domain: job.domain }]);
  const j = { kind: "shell", command: "", name: "", schedule: "*/5 * * * *", timeout: 300, enabled: true, domain: "", ...job, ...(tpl || {}) };
  const f = expand(j.schedule).split(/\s+/);
  const common = COMMON.some((c) => c[0] === f.join(" ")) ? f.join(" ") : "";
  const opt = (v, l, cur) => `<option value="${esc(v)}"${v === cur ? " selected" : ""}>${esc(l)}</option>`;
  const sg = !job.id ? Object.entries(TEMPLATES).map(([k, v]) => `<button type="button" class="chip" data-action="cron-template" data-arg="${k}">${esc(v.name)}</button>`).join("") : "";
  const fld = (k, label, i, ph) => `<label class="field"><span>${esc(label)}</span><input id="cj-${k}" value="${esc(f[i] || "*")}" spellcheck="false" placeholder="${ph}" autocomplete="off"></label>`;
  showModal({
    title: job.id ? t("Edit cron job") : t("Add cron job"), wide: true,
    body: `<form class="form cj__form" id="cj-form" data-id="${esc(job.id || "")}" autocomplete="off" onsubmit="return false">
      ${sg ? `<div class="cj__sugg"><span class="subtle">${esc(t("Quick start"))}</span>${sg}</div>` : ""}
      <div class="cj__two"${lock ? ' style="grid-template-columns:1fr"' : ""}><label class="field"${lock ? " hidden" : ""}><span>${esc(t("Site"))}</span><select id="cj-site">${sites.map((s) => opt(s.domain, s.domain, j.domain)).join("")}</select></label>
      <label class="field"><span>${esc(t("Type"))}</span><select id="cj-kind">${KINDS.map((k) => opt(k[0], t(k[1]), j.kind)).join("")}</select></label></div>
      <label class="field"><span>${esc(t("Command"))}</span><input id="cj-command" value="${esc(j.command)}" spellcheck="false" placeholder="${esc(HINT[j.kind] || "")}"><small>${esc(t("PHP: arguments for the site's php, run in the site folder. URL: a path on this site. Shell: any one-line command (the site's PHP is on PATH)."))}</small></label>
      <label class="field"><span>${esc(t("Name (optional)"))}</span><input id="cj-name" value="${esc(j.name)}" placeholder="${esc(t("What it does"))}"></label>
      <label class="field"><span>${esc(t("Common Settings"))}</span><select id="cj-common"><option value="">${esc(t("— Custom —"))}</option>${COMMON.map((c) => opt(c[0], `${t(c[1])} (${c[0]})`, common)).join("")}</select></label>
      <div class="cj__five">${fld("min", t("Minute"), 0, "*/5")}${fld("hour", t("Hour"), 1, "*")}${fld("dom", t("Day"), 2, "*")}${fld("mon", t("Month"), 3, "*")}${fld("dow", t("Weekday"), 4, "*")}</div>
      <p id="cj-preview" class="cj__preview"></p>
      <div class="cj__two"><label class="field"><span>${esc(t("Stop it after (seconds)"))}</span><input id="cj-timeout" type="number" min="1" max="86400" value="${esc(j.timeout)}"></label>
      <label class="check cj__en"><input type="checkbox" id="cj-enabled"${j.enabled ? " checked" : ""}> <span>${esc(t("Enabled"))}</span></label></div></form>`,
    footer: Button({ label: t("Cancel"), variant: "ghost", action: "close-modal" }) + Button({ label: job.id ? t("Save") : t("Add cron job"), variant: "primary", action: "cron-save" }),
  });
  wire();
  preview();
}

async function work(id, fn) {
  CRON.working = id; ctx.rerender(true);
  try { await fn(); } catch (e) { toast(String(e), "bad"); }
  CRON.working = "";
  await loadCron();
}
const find = (id) => (CRON.data?.jobs || []).find((j) => j.id === id);

export const CRON_ACTIONS = {
  "cron-filter": (a) => { CRON.filter = a; ctx.rerender(true); },
  "cron-add": (a) => {
    const [domain, tpl] = String(a || "").split("|");
    form({ domain: domain || CRON.site || "" }, TEMPLATES[tpl] ? { ...TEMPLATES[tpl], name: TEMPLATES[tpl].name } : null, !!domain);
  },
  "cron-template": (k) => {
    const v = TEMPLATES[k]; if (!v || !$("kind")) return;
    $("kind").value = v.kind; $("command").value = v.command; $("command").placeholder = HINT[v.kind] || ""; $("name").value = v.name;
    const f = v.schedule.split(" "); ["min", "hour", "dom", "mon", "dow"].forEach((x, i) => { $(x).value = f[i]; });
    const c = $("common"); if (c) c.value = COMMON.some((x) => x[0] === v.schedule) ? v.schedule : "";
    const mine = (ctx.state?.status?.sites || []).find((s) => s.app === v.app && [...$("site").options].some((o) => o.value === s.domain));
    if (mine) $("site").value = mine.domain;
    preview();
  },
  "cron-edit": (id) => { const j = find(id); if (j) form(j); },
  "cron-save": async () => {
    const fm = document.getElementById("cj-form"); if (!fm) return;
    const id = fm.dataset.id;
    const schedule = readSchedule();
    if (!parseSched(schedule)) { toast(t("This is not a valid schedule."), "bad"); return; }
    const body = { domain: $("site").value, kind: $("kind").value, command: $("command").value, name: $("name").value, schedule, timeout: Number($("timeout").value) || 300, enabled: $("enabled").checked };
    if (!body.command.trim()) { toast(t("Enter the command."), "bad"); return; }
    try {
      await (id ? api("PUT", `/api/cron/${id}`, body) : api("POST", "/api/cron", body));
      closeModal(); toast(id ? t("Cron job saved") : t("Cron job added"), "ok");
    } catch (e) { toast(String(e), "bad"); return; }
    await loadCron();
  },
  "cron-toggle": (id) => { const j = find(id); if (j) return work(id, async () => { await api("PUT", `/api/cron/${id}`, { enabled: !j.enabled }); toast(j.enabled ? t("Paused") : t("Resumed"), "ok"); }); },
  "cron-run": (id) => work(id, async () => {
    const r = await api("POST", `/api/cron/${id}/run`);
    CRON.open.add(id);
    toast(r.ok ? t("Finished in {t}", { t: ms(r.ms) }) : t("It failed: {e}", { e: String(r.output || "").split("\n")[0] }), r.ok ? "ok" : "bad");
  }),
  "cron-output": (id) => { CRON.open.has(id) ? CRON.open.delete(id) : CRON.open.add(id); ctx.rerender(true); },
  "cron-delete": async (id) => {
    const j = find(id); if (!j) return;
    if (!(await confirmDialog({ title: t("Delete this cron job?"), text: `${j.name} · ${j.domain}`, confirmLabel: t("Delete"), danger: true }))) return;
    return work(id, async () => { await api("DELETE", `/api/cron/${id}`); CRON.open.delete(id); });
  },
};
