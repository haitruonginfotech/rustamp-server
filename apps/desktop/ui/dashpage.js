// Dashboard charts: plain inline SVG, fed by the gateway activity log and the site list.
import { esc, icon } from "./components.js";
import { api } from "./ctx.js";
import { t } from "./i18n.js";

const MIN = 30; // minutes shown in the activity chart
export const DASH = { entries: [], err: "" };

export async function loadDash() {
  try { DASH.entries = (await api("GET", "/api/logs?source=gateway&limit=3000")).entries || []; DASH.err = ""; } catch (e) { DASH.err = String(e); }
}

/** Parses "GET /path → 200 (12 ms)". */
function parse(e) {
  const m = /→ (\d{3}) \((\d+) ms\)/.exec(e.msg || "");
  return m ? { ts: e.ts, site: e.site || "?", code: +m[1], ms: +m[2] } : null;
}
const recent = () => { const from = Date.now() - MIN * 60000; return DASH.entries.map(parse).filter((r) => r && r.ts >= from); };

const COLORS = { ok: "var(--c-ok)", info: "var(--c-info)", warn: "var(--c-warn)", bad: "var(--c-bad)", accent: "var(--c-accent-text)", mute: "var(--c-border-strong)" };

function donut(parts, centre, sub) {
  const total = parts.reduce((a, p) => a + p.value, 0);
  const R = 52, C = 2 * Math.PI * R;
  let off = 0;
  const arcs = total ? parts.filter((p) => p.value > 0).map((p) => {
    const len = (p.value / total) * C;
    const s = `<circle cx="70" cy="70" r="${R}" fill="none" stroke="${p.color}" stroke-width="16" stroke-dasharray="${len} ${C - len}" stroke-dashoffset="${-off}" transform="rotate(-90 70 70)"><title>${esc(p.label)}: ${p.value}</title></circle>`;
    off += len; return s;
  }).join("") : `<circle cx="70" cy="70" r="${R}" fill="none" stroke="${COLORS.mute}" stroke-width="16" opacity=".35"/>`;
  const legend = parts.map((p) => `<li><i style="background:${p.color}"></i><span>${esc(p.label)}</span><b>${p.value}</b></li>`).join("");
  return `<div class="dch__donut"><svg viewBox="0 0 140 140" role="img"><circle cx="70" cy="70" r="${R}" fill="none" stroke="var(--c-border)" stroke-width="16" opacity=".4"/>${arcs}
    <text x="70" y="68" text-anchor="middle" class="dch__big">${esc(String(centre))}</text><text x="70" y="86" text-anchor="middle" class="dch__sub">${esc(sub)}</text></svg><ul class="dch__legend">${legend}</ul></div>`;
}

function bars(rows) {
  const w = 600, h = 150, pad = 4, gap = 3, bw = (w - pad * 2 - gap * (rows.length - 1)) / rows.length;
  const max = Math.max(1, ...rows.map((r) => r.ok + r.bad));
  const cols = rows.map((r, i) => {
    const x = pad + i * (bw + gap), hOk = (r.ok / max) * (h - 18), hBad = (r.bad / max) * (h - 18), y0 = h - 6;
    return `<g><title>${esc(r.label)}: ${r.ok + r.bad}${r.bad ? ` (${r.bad} ${t("errors")})` : ""}</title><rect x="${x}" y="${h - 6 - 120}" width="${bw}" height="120" fill="transparent"/>
      <rect x="${x}" y="${y0 - hOk}" width="${bw}" height="${Math.max(hOk, r.ok ? 2 : 0)}" rx="2" fill="${COLORS.info}" opacity=".85"/>
      <rect x="${x}" y="${y0 - hOk - hBad}" width="${bw}" height="${Math.max(hBad, r.bad ? 2 : 0)}" rx="2" fill="${COLORS.bad}"/></g>`;
  }).join("");
  return `<svg class="dch__bars" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" role="img"><line x1="0" x2="${w}" y1="${h - 6}" y2="${h - 6}" stroke="var(--c-border)"/>${cols}</svg>
    <div class="dch__axis"><span>${MIN} ${esc(t("min ago"))}</span><span>${esc(t("now"))}</span></div>`;
}

function hbars(rows, unit = "") {
  if (!rows.length) return `<p class="subtle dch__empty">${esc(t("No data yet"))}</p>`;
  const max = Math.max(...rows.map((r) => r.value), 1);
  return `<div class="dch__h">${rows.map((r) => `<div class="dch__hr" title="${esc(r.label)}: ${r.value}${unit}"><span class="dch__hl">${esc(r.label)}</span><span class="dch__ht"><i style="width:${Math.max(3, (r.value / max) * 100)}%;background:${r.color || COLORS.accent}"></i></span><b>${r.value}${unit}</b></div>`).join("")}</div>`;
}

const panel = (title, body, cls = "") => `<section class="dch ${cls}"><h4>${esc(title)}</h4>${body}</section>`;

/** Totals used by the stat cards. */
export function dashNumbers() {
  const r = recent();
  const err = r.filter((x) => x.code >= 500).length;
  const avg = r.length ? Math.round(r.reduce((a, x) => a + x.ms, 0) / r.length) : 0;
  return { req: r.length, err, avg };
}

export function dashCharts(list, typeLabel) {
  const r = recent();
  const now = Date.now();
  const rows = Array.from({ length: MIN }, (_, i) => ({ label: `-${MIN - 1 - i} ${t("min")}`, ok: 0, bad: 0 }));
  for (const x of r) { const i = MIN - 1 - Math.floor((now - x.ts) / 60000); if (i >= 0 && i < MIN) rows[i][x.code >= 400 ? "bad" : "ok"]++; }
  const codes = [["2xx", t("Success"), COLORS.ok, (c) => c < 300], ["3xx", t("Redirect"), COLORS.info, (c) => c >= 300 && c < 400], ["4xx", t("Client errors"), COLORS.warn, (c) => c >= 400 && c < 500], ["5xx", t("Server errors"), COLORS.bad, (c) => c >= 500]]
    .map(([, label, color, f]) => ({ label, color, value: r.filter((x) => f(x.code)).length }));
  const bySite = {};
  for (const x of r) bySite[x.site] = (bySite[x.site] || 0) + 1;
  const top = Object.entries(bySite).sort((a, b) => b[1] - a[1]).slice(0, 6).map(([label, value]) => ({ label, value }));
  const slow = {};
  for (const x of r) (slow[x.site] ||= []).push(x.ms);
  const slowest = Object.entries(slow).map(([label, v]) => ({ label, value: Math.round(v.reduce((a, b) => a + b, 0) / v.length), color: COLORS.warn })).sort((a, b) => b.value - a.value).slice(0, 6);
  const kinds = {};
  for (const s of list) kinds[typeLabel(s)] = (kinds[typeLabel(s)] || 0) + 1;
  const palette = [COLORS.info, COLORS.ok, COLORS.warn, COLORS.accent, COLORS.bad];
  const kindParts = Object.entries(kinds).map(([label, value], i) => ({ label, value, color: palette[i % palette.length] }));
  const run = list.filter((s) => s.running && !s.stopped).length, bad = list.filter((s) => s.error).length;
  const stateParts = [{ label: t("Running"), value: run - bad > 0 ? run - bad : 0, color: COLORS.ok }, { label: t("Stopped"), value: list.length - run - bad > 0 ? list.length - run - bad : 0, color: COLORS.mute }, { label: t("Errors"), value: bad, color: COLORS.bad }];
  const note = DASH.err ? `<p class="subtle">${esc(DASH.err)}</p>` : "";
  return `<div class="dgrid">
    ${panel(t("Requests per minute"), r.length ? bars(rows) : `<p class="subtle dch__empty">${esc(t("No requests in the last {n} minutes. Open one of your sites and it shows up here.", { n: MIN }))}</p>`, "dch--wide")}
    ${panel(t("Response codes"), donut(codes, r.length, t("requests")))}
    ${panel(t("Sites by status"), donut(stateParts, list.length, t("sites")))}
    ${panel(t("Sites by type"), donut(kindParts, list.length, t("sites")))}
    ${panel(t("Busiest sites"), hbars(top))}
    ${panel(t("Slowest sites (avg)"), hbars(slowest, " ms"))}
  </div>${note}`;
}

/** Shortcut tiles: [icon, label, hint, attrs]. */
export function quickLinks(items) {
  return `<div class="qlinks">${items.map((q) => `<button type="button" class="qlink" data-action="${esc(q.action)}"${q.arg ? ` data-arg="${esc(q.arg)}"` : ""}><span class="qlink__i">${icon(q.icon, 18)}</span><span class="qlink__t"><b>${esc(q.label)}</b><small>${esc(q.hint)}</small>${q.msg ? `<span class="msg" id="${q.msg}"></span>` : ""}</span></button>`).join("")}</div>`;
}

/* ---------- live resource monitor (CPU / RAM / GPU / VRAM used by RUSTAMP and what it started) ---------- */
export const RES = { data: null, hist: [], err: "" };
const HIST = 60;

export async function loadRes() {
  try {
    const d = await api("GET", "/api/resources");
    RES.err = "";
    if (d.ready && d.supported !== false && d.at !== RES.data?.at) {
      RES.data = d;
      RES.hist.push({ cpu: d.app.cpu, ram: d.app.ram, gpu: d.app.gpu, vram: d.app.vram });
      if (RES.hist.length > HIST) RES.hist.shift();
    } else if (d.supported === false) RES.data = d;
  } catch (e) { RES.err = String(e); }
}

const bytes = (n) => (n >= 1073741824 ? `${(n / 1073741824).toFixed(2)} GB` : `${Math.round(n / 1048576)} MB`);
const pct = (n) => `${n < 10 ? n.toFixed(1) : Math.round(n)}%`;

function spark(vals, color, max) {
  const w = 220, h = 44;
  if (vals.length < 2) return `<svg class="rm__spark" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none"></svg>`;
  const top = max || Math.max(...vals, 1);
  const pts = vals.map((v, i) => [(i / (HIST - 1)) * w, h - 3 - (Math.min(v, top) / top) * (h - 8)]);
  const line = pts.map((p, i) => `${i ? "L" : "M"}${p[0].toFixed(1)} ${p[1].toFixed(1)}`).join(" ");
  return `<svg class="rm__spark" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none"><path d="${line} L${pts[pts.length - 1][0].toFixed(1)} ${h} L${pts[0][0].toFixed(1)} ${h} Z" fill="${color}" opacity=".14"/><path d="${line}" fill="none" stroke="${color}" stroke-width="2" stroke-linejoin="round" vector-effect="non-scaling-stroke"/></svg>`;
}

function gauge(label, value, valueText, sub, color, series, seriesMax) {
  const p = Math.max(0, Math.min(100, value));
  return `<div class="rm__g"><div class="rm__top"><span>${esc(label)}</span><b>${esc(valueText)}</b></div>
    <div class="rm__bar"><i style="width:${p}%;background:${color}"></i></div>
    <div class="rm__sub">${esc(sub)}</div>${spark(series, color, seriesMax)}</div>`;
}

export function resPanel() {
  const d = RES.data;
  const head = `<div class="rm__head"><h4>${icon("dashboard", 15)}${esc(t("Resource usage"))}<span class="rm__live"><i></i>${esc(t("Live"))}</span></h4><span class="subtle">${esc(t("Only RUSTAMP Server and what it started (PHP, database, web server, apps, this window)."))}</span></div>`;
  if (d?.supported === false) return `<section class="dch dch--wide rm">${head}<p class="subtle">${esc(t("Live resource usage is available on Windows only."))}</p></section>`;
  if (!d) return `<section class="dch dch--wide rm">${head}<p class="subtle dch__empty">${esc(RES.err || t("Reading performance counters…"))}</p></section>`;
  const a = d.app, s = d.system, h = RES.hist;
  const ramPct = s.ram_total ? (a.ram / s.ram_total) * 100 : 0;
  const hasV = s.vram_total > 0;
  const vPct = hasV ? (a.vram / s.vram_total) * 100 : 0;
  const gauges = [
    gauge("CPU", a.cpu, pct(a.cpu), t("System {p} · {n} threads", { p: pct(s.cpu), n: d.cores }), COLORS.info, h.map((x) => x.cpu), 100),
    gauge("RAM", ramPct, bytes(a.ram), t("System {u} of {t}", { u: bytes(s.ram_used), t: bytes(s.ram_total) }), COLORS.ok, h.map((x) => x.ram), 0),
    gauge("GPU", a.gpu, pct(a.gpu), s.gpu_name ? t("System {p} · {g}", { p: pct(s.gpu), g: s.gpu_name }) : t("System {p}", { p: pct(s.gpu) }), COLORS.warn, h.map((x) => x.gpu), 100),
    gauge("VRAM", vPct, bytes(a.vram), hasV ? t("System {u} of {t}", { u: bytes(s.vram_used), t: bytes(s.vram_total) }) : t("System {u}", { u: bytes(s.vram_used) }), COLORS.accent, h.map((x) => x.vram), 0),
  ].join("");
  const maxRam = Math.max(...d.groups.map((g) => g.ram), 1);
  const rows = d.groups.sort((x, y) => y.ram - x.ram).map((g) => `<tr><td><b>${esc(t(g.name))}</b> <span class="subtle">×${g.procs}</span></td><td class="num">${pct(g.cpu)}</td><td class="num"><span class="rm__mini"><i style="width:${Math.max(3, (g.ram / maxRam) * 100)}%"></i></span>${bytes(g.ram)}</td><td class="num">${g.gpu ? pct(g.gpu) : "—"}</td><td class="num">${g.vram ? bytes(g.vram) : "—"}</td></tr>`).join("");
  const top = d.procs.slice(0, 8).map((p) => `<tr><td>${esc(p.name)} <span class="subtle">#${p.pid}</span></td><td class="num">${pct(p.cpu)}</td><td class="num">${bytes(p.mem)}</td></tr>`).join("");
  return `<section class="dch dch--wide rm">${head}<div class="rm__grid">${gauges}</div>
    <div class="rm__tables"><table class="rm__t"><thead><tr><th>${esc(t("Component"))}</th><th>CPU</th><th>RAM</th><th>GPU</th><th>VRAM</th></tr></thead><tbody>${rows}</tbody></table>
    <table class="rm__t"><thead><tr><th>${esc(t("Biggest processes"))}</th><th>CPU</th><th>RAM</th></tr></thead><tbody>${top}</tbody></table></div></section>`;
}

/** Compact always-visible meter for the top bar: one chip per resource, click for the details. */
export function resMeter() {
  const d = RES.data;
  if (!d || d.supported === false) return "";
  const a = d.app, s = d.system;
  const chip = (label, text, p, color, tip) => `<span class="rmeter__c" title="${esc(tip)}"><span class="rmeter__l">${label}</span><b>${esc(text)}</b><i class="rmeter__b"><u style="width:${Math.max(2, Math.min(100, p))}%;background:${color}"></u></i></span>`;
  const ramP = s.ram_total ? (a.ram / s.ram_total) * 100 : 0;
  const vP = s.vram_total ? (a.vram / s.vram_total) * 100 : 0;
  return `<button type="button" class="rmeter" data-action="res-details" aria-label="${esc(t("Resource usage"))}">
    ${chip("CPU", pct(a.cpu), a.cpu, COLORS.info, t("System {p} · {n} threads", { p: pct(s.cpu), n: d.cores }))}
    ${chip("RAM", bytes(a.ram), ramP, COLORS.ok, t("System {u} of {t}", { u: bytes(s.ram_used), t: bytes(s.ram_total) }))}
    ${chip("GPU", pct(a.gpu), a.gpu, COLORS.warn, t("System {p}", { p: pct(s.gpu) }))}
    ${chip("VRAM", bytes(a.vram), vP, COLORS.accent, t("System {u}", { u: bytes(s.vram_used) }))}</button>`;
}
