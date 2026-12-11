import { t, getLang } from "./i18n.js";
// RUSTAMP Server UI components. Plain ES modules, no build step: every component returns an HTML string.
// All dynamic text goes through esc(); the CSP forbids inline scripts, so behaviour is wired by data-attributes.

export const esc = (s) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

const ICONS = {
  dashboard: '<rect x="3" y="3" width="7" height="9" rx="1.8"/><rect x="14" y="3" width="7" height="5" rx="1.8"/><rect x="14" y="12" width="7" height="9" rx="1.8"/><rect x="3" y="16" width="7" height="5" rx="1.8"/>',
  sites: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c3 3.2 3 14.8 0 18M12 3c-3 3.2-3 14.8 0 18"/>',
  ports: '<path d="M9 2v5M15 2v5M6 7h12v4a6 6 0 0 1-12 0V7zM12 17v5"/>',
  runtimes: '<rect x="5" y="5" width="14" height="14" rx="2.5"/><path d="M9 1.5V5M15 1.5V5M9 19v3.5M15 19v3.5M1.5 9H5M1.5 15H5M19 9h3.5M19 15h3.5"/>',
  databases: '<ellipse cx="12" cy="5.5" rx="8" ry="3"/><path d="M4 5.5v13c0 1.7 3.6 3 8 3s8-1.3 8-3v-13M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>',
  mcp: '<circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M8.3 11l7.4-3.7M8.3 13l7.4 3.7"/>',
  logs: '<path d="M6 3h8.5L19 7.5V21H6zM14 3v5h5M9.5 13h6M9.5 17h6"/>',
  updates: '<path d="M12 3v12M7 10.5l5 5 5-5M4.5 20h15"/>',
  settings: '<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2.2"/><circle cx="9" cy="17" r="2.2"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="m20 20-3.6-3.6"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  more: '<circle cx="5" cy="12" r="1.3" fill="currentColor"/><circle cx="12" cy="12" r="1.3" fill="currentColor"/><circle cx="19" cy="12" r="1.3" fill="currentColor"/>',
  external: '<path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/>',
  play: '<path d="M7 4.5v15l12-7.5z"/>',
  stopsq: '<rect x="6" y="6" width="12" height="12" rx="2"/>',
  refresh: '<path d="M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7"/>',
  code: '<path d="m8 8-5 4 5 4M16 8l5 4-5 4M14 4.5l-4 15"/>',
  download: '<path d="M12 3v12M7 10.5l5 5 5-5M4.5 20h15"/>',
  shield: '<path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z"/><path d="m9 12 2.2 2.2L15.5 10"/>',
  check: '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
  alert: '<path d="M12 4 2.5 20h19zM12 10v4.5M12 17.5v.01"/>',
  cron: '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>',
  mail: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="m3.5 7 8.5 6 8.5-6"/>',
  edit: '<path d="M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4"/>',
  trash: '<path d="M5 7h14M9 7V4.5h6V7M7 7l1 13h8l1-13M10 11v5M14 11v5"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5.5M12 7.5v.01"/>',
  server: '<rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h.01M7 16.5h.01"/>',
  x: '<path d="M6 6l12 12M18 6 6 18"/>',
  node: '<path d="M12 2.5 20 7v10l-8 4.5L4 17V7z"/><path d="M9.5 9.5v5.2M9.5 9.5l5 5.2M14.5 9.5v5.2"/>',
  terminal: '<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="m7 9.5 3 2.5-3 2.5M12.5 15h4.5"/>',
  file: '<path d="M6 3h8.5L19 7.5V21H6zM14 3v5h5"/>',
  proxy: '<path d="M4 8h13M13 4l4 4-4 4M20 16H7M11 12l-4 4 4 4"/>',
  wordpress: '<circle cx="12" cy="12" r="9"/><path d="M6.5 8.5 10 18l2-5.5L14.2 18l3.3-9.5M5.5 8.5h4M13 8.5h4.5"/>',
  laravel: '<path d="m3 7 4.5 2.6v5.2L3 12.2zM7.5 9.6 12 7l4.5 2.6M7.5 14.8 12 17.4l4.5-2.6V9.6M16.5 9.6 21 7v5.2l-4.5 2.6M12 17.4V22"/>',
  chevron: '<path d="m9 6 6 6-6 6"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>',
  moon: '<path d="M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5z"/>',
  list: '<path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01"/>',
  grid: '<rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
};

export const icon = (name, size = 18) =>
  `<svg class="ic" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name] || ""}</svg>`;

// Official RUSTAMP mark (hexagon + R).
export const logoMark = (size = 30) =>
  `<svg class="logo" width="${size}" height="${Math.round(size * 570 / 606)}" viewBox="0 0 606 570" role="img" aria-label="RUSTAMP"><path fill="#ffffff" fill-rule="evenodd" d="M-0.0 285.7L-0.0 1.3L26.8 0.8C41.5 0.5 141.2 0.3 248.5 0.4L443.5 0.5L456.0 2.8C533.3 17.1 591.5 77.5 604.1 156.5C605.8 166.8 605.8 201.2 604.2 211.0C594.0 272.1 560.0 320.7 507.8 348.8C484.8 361.2 466.7 366.4 432.5 370.8L426.5 371.5L431.6 377.0C434.3 380.0 438.2 384.3 440.1 386.6C441.9 388.8 447.4 395.1 452.1 400.6C459.6 409.3 493.4 449.2 512.8 472.4C516.5 476.8 522.4 483.8 526.0 488.0C529.6 492.2 536.8 500.8 542.0 507.0C547.2 513.3 553.3 520.4 555.6 522.9C566.8 535.6 594.0 568.4 594.0 569.4C594.0 569.7 538.3 570.0 470.2 570.0L346.3 570.0L332.4 553.4C324.8 544.2 315.8 533.4 312.5 529.5C300.9 515.5 285.7 497.4 275.0 485.0C269.1 478.1 260.6 468.2 256.3 463.0C244.9 449.4 246.0 449.9 239.8 455.7C236.9 458.3 231.2 463.6 227.0 467.5C222.8 471.4 213.8 479.7 207.0 486.0C191.6 500.2 144.0 543.5 126.8 558.8L114.2 570.0L57.1 570.0L0.0 570.0L-0.0 285.7Z"/><path fill="#e6ee2a" stroke="#101419" stroke-width="26" stroke-linejoin="round" paint-order="stroke" fill-rule="evenodd" d="M115.0 568.7C115.0 567.6 157.5 481.5 191.7 413.2L225.0 347.0L179.2 347.0C154.1 347.0 132.5 346.7 131.4 346.4C129.4 345.9 130.9 343.1 148.8 314.7C159.5 297.5 173.4 275.4 179.5 265.5C185.6 255.6 191.7 245.8 193.1 243.8L195.5 240.0L241.2 240.0L286.8 240.0L290.8 232.8C293.0 228.8 299.3 217.4 304.9 207.6C310.4 197.8 315.0 189.5 315.0 189.4C315.0 189.2 244.1 189.0 157.5 189.0L0.0 189.0L0.0 156.0L0.0 123.0L208.8 123.2L417.5 123.5L422.5 125.8C431.7 130.1 481.8 181.8 486.2 191.6C490.7 202.0 489.1 218.3 482.4 229.7C475.8 240.8 430.0 283.9 326.0 376.6C297.8 401.8 265.2 431.5 254.9 441.4C248.0 448.0 235.0 460.2 225.9 468.5C216.9 476.7 206.1 486.7 202.0 490.6C192.7 499.3 155.5 533.1 136.0 550.5C128.0 557.6 120.0 564.7 118.2 566.4C116.5 568.0 115.0 569.1 115.0 568.7Z"/></svg>`;

/* ---------- atoms ---------- */

/** tone: ok | warn | bad | neutral | accent */
export function StatusPill({ tone = "neutral", label = "", value = "", dot = true, title = "", optional = false, compact = false }) {
  if (compact && !title) title = `${label}: ${value}`;
  return `<span class="pill pill--${tone}${compact ? " pill--compact" : ""}"${title ? ` title="${esc(title)}"` : ""}${optional ? " data-optional" : ""}>${dot ? '<i class="pill__dot"></i>' : ""}${label ? `<span class="pill__label">${esc(label)}</span>` : ""}<b>${esc(value)}</b></span>`;
}

/** Tinted label. tone: php | db | sec | web | node | python | wordpress | laravel | ok | info | warn | bad | neutral */
export function Badge({ tone = "neutral", label = "", title = "", iconName = "" }) {
  return `<span class="badge badge--${esc(tone)}"${title ? ` title="${esc(title)}"` : ""}>${iconName ? icon(iconName, 12) : ""}${esc(label)}</span>`;
}

/* ---------- theme: "dark" (default) or "light", remembered locally ---------- */
export const getTheme = () => document.documentElement.dataset.theme === "light" ? "light" : "dark";
export function setTheme(v) {
  if (v === "light") document.documentElement.dataset.theme = "light"; else delete document.documentElement.dataset.theme;
  try { localStorage.setItem("rustamp.theme", v === "light" ? "light" : "dark"); } catch { /* not persisted */ }
}
export function initTheme() { let v = "dark"; try { v = localStorage.getItem("rustamp.theme") || "dark"; } catch { /* default */ } setTheme(v); }

/** Keys of actions that are running right now (copy / move / ...). Buttons built with `loading` show a spinner. */
export const pending = new Set();

export function Button({ label, variant = "secondary", action = "", arg = "", iconName = "", disabled = false, soon = false, id = "", type = "button", loading = false }) {
  return `<button type="${type}" class="btn btn--${variant}${loading ? " is-loading" : ""}"${id ? ` id="${id}"` : ""}${action ? ` data-action="${esc(action)}"` : ""}${arg !== "" ? ` data-arg="${esc(arg)}"` : ""}${disabled || soon || loading ? " disabled" : ""}${loading ? ' aria-busy="true"' : ""}>${loading ? '<i class="spin" aria-hidden="true"></i>' : iconName ? icon(iconName, 16) : ""}<span>${esc(label)}</span>${soon ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`;
}

export function Chips({ items, active, action }) {
  return `<div class="chips" role="tablist">${items
    .map((i) => `<button type="button" class="chip${i.id === active ? " is-active" : ""}" data-action="${action}" data-arg="${esc(i.id)}"${i.disabled ? " disabled" : ""}>${esc(i.label)}${i.count != null ? `<span class="chip__n">${i.count}</span>` : ""}${i.disabled ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`)
    .join("")}</div>`;
}

/* ---------- cards & sections ---------- */

export function StatsCard({ label, value, hint = "", tone = "neutral", iconName = "" }) {
  return `<div class="stat stat--${tone}"><div class="stat__top"><span>${esc(label)}</span>${iconName ? icon(iconName, 16) : ""}</div><div class="stat__value">${esc(value)}</div><div class="stat__hint">${esc(hint)}</div></div>`;
}

export function PageSection({ title, subtitle = "", actions = "", body = "", tight = false }) {
  return `<section class="section${tight ? " section--tight" : ""}"><header class="section__head"><div><h2>${esc(title)}</h2>${subtitle ? `<p>${esc(subtitle)}</p>` : ""}</div><div class="section__actions">${actions}</div></header>${body}</section>`;
}

export function Card({ title = "", text = "", body = "", footer = "", iconName = "" }) {
  return `<div class="card">${title ? `<div class="card__head">${iconName ? `<span class="card__icon">${icon(iconName, 18)}</span>` : ""}<h3>${title}</h3></div>` : ""}${text ? `<p class="card__text">${text}</p>` : ""}${body}${footer ? `<div class="card__foot">${footer}</div>` : ""}</div>`;
}

/** links: [{ label, action, arg, iconName, soon }] */
export function EmptyStateCard({ iconName = "sites", title, text, primary = "", secondary = "", links = [] }) {
  return `<div class="empty"><div class="empty__art"><svg viewBox="0 0 160 160" width="120" height="120" aria-hidden="true"><path class="ea-ring" d="M80 10 140 45v70L80 150 20 115V45Z"/><path class="ea-hex" d="M80 34 118 56v48L80 126 42 104V56Z"/></svg><span class="empty__icon">${icon(iconName, 30)}</span></div><h3>${esc(title)}</h3><p>${esc(text)}</p>${primary || secondary ? `<div class="empty__cta">${primary}${secondary}</div>` : ""}${links.length ? `<div class="empty__links">${links.map((l) => `<button type="button" class="linkcard" data-action="${esc(l.action || "")}" data-arg="${esc(l.arg || "")}"${l.soon ? " disabled" : ""}>${icon(l.iconName || "plus", 16)}<span>${esc(l.label)}</span>${l.soon ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`).join("")}</div>` : ""}</div>`;
}

/** columns: [{ label, cls, render(row) }]. rowClass(row) → extra classes. */
export function DataTable({ columns, rows, rowClass = () => "", id = "" }) {
  return `<div class="table-wrap"><table class="table"${id ? ` id="${id}"` : ""}><thead><tr>${columns.map((c) => `<th class="${c.cls || ""}">${esc(c.label)}</th>`).join("")}</tr></thead><tbody>${rows
    .map((r) => `<tr class="${rowClass(r)}">${columns.map((c) => `<td class="${c.cls || ""}">${c.render(r)}</td>`).join("")}</tr>`)
    .join("")}</tbody></table></div>`;
}

/** items: [{ label, action, arg, disabled, danger, sep }] — disabled items show a "Soon" tag. */
export function ActionMenu({ items }) {
  return `<div class="menu"><button type="button" class="icon-btn" data-menu-toggle aria-haspopup="menu" aria-label="${esc(t("Actions"))}">${icon("more", 18)}</button><div class="menu__panel" role="menu" hidden>${items
    .map((i) =>
      i.sep
        ? '<hr class="menu__sep">'
        : `<button type="button" role="menuitem" class="menu__item${i.danger ? " is-danger" : ""}"${i.disabled ? " disabled" : ""} data-action="${esc(i.action || "")}" data-arg="${esc(i.arg ?? "")}"><span>${esc(i.label)}</span>${i.soon ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`
    )
    .join("")}</div></div>`;
}

/* ---------- shell ---------- */

export function Sidebar({ items, active, footer = "" }) {
  const hasActive = (i) => i.id === active || (i.children || []).some(hasActive);
  const dot = (i) => (i.dot ? `<i class="nav__dot nav__dot--${esc(i.dot)}"></i>` : "");
  const leaf = (i, cls = "") => `<button type="button" class="nav${cls}${i.tech ? ` nav--t-${esc(i.tech)}` : ""}${i.id === active ? " is-active" : ""}${i.muted ? " nav--muted" : ""}" ${i.action ? `data-action="${esc(i.action)}" data-arg="${esc(i.arg ?? "")}"` : `data-nav="${esc(i.id)}"`}${i.muted ? ` title="${esc(t("Not installed yet"))}"` : ""}>${i.iconName ? icon(i.iconName, 18) : ""}${dot(i)}<span>${esc(i.label)}</span>${i.badge ? `<b class="nav__badge">${esc(i.badge)}</b>` : ""}</button>`;
  // Groups nest: Sites > one group per website > that website's tools (like Plesk's domain list).
  const group = (i, cls = "") => {
    const inside = hasActive(i);
    return `<button type="button" class="nav nav--group${cls}${i.tech ? ` nav--t-${esc(i.tech)}` : ""}${inside ? " has-active" : ""}" data-action="nav-toggle" data-arg="${esc(i.id)}" aria-expanded="${!!i.open}">${i.iconName ? icon(i.iconName, 18) : ""}${dot(i)}<span>${esc(i.label)}</span><i class="nav__caret${i.open ? " is-open" : ""}">${icon("chevron", 14)}</i></button>`
      + (i.open ? `<div class="nav__sub">${i.children.map((c) => (c.children ? group(c, " nav--child") : leaf(c, " nav--child"))).join("")}</div>` : "");
  };
  return `<nav class="sidebar" aria-label="Main">${items
    .map((i) => (i.heading ? `<div class="sidebar__heading">${esc(i.heading)}</div>` : i.children ? group(i) : leaf(i)))
    .join("")}<div class="sidebar__foot">${footer}</div></nav>`;
}

export function TopHeader({ pills, searchValue = "" }) {
  return `<div class="brand">${logoMark(30)}<div class="brand__text"><strong>RUSTAMP</strong><span>Server</span></div></div>
<label class="gsearch">${icon("search", 16)}<input id="gsearch" type="search" placeholder="${esc(t("Search sites"))}" value="${esc(searchValue)}" autocomplete="off" spellcheck="false"><kbd>Ctrl K</kbd></label>
<div class="resmeter" id="resmeter"></div>
<div class="pills">${pills.join("")}</div>
<div class="quick">${Button({ label: t("Add Site"), variant: "primary", action: "add-site", iconName: "plus" })}<button type="button" class="icon-btn icon-btn--lg" data-action="refresh" title="${esc(t("Refresh"))}" aria-label="${esc(t("Refresh"))}">${icon("refresh", 18)}</button><button type="button" class="icon-btn icon-btn--lg theme-btn" data-action="theme" title="${esc(getTheme() === "light" ? t("Switch to dark theme") : t("Switch to light theme"))}" aria-label="${esc(t("Theme"))}">${icon(getTheme() === "light" ? "moon" : "sun", 18)}</button><div class="lang" role="group" aria-label="${esc(t("Language"))}">${["en", "vi"].map((l) => `<button type="button" class="${getLang() === l ? "is-active" : ""}" data-action="lang" data-arg="${l}">${l.toUpperCase()}</button>`).join("")}</div></div>`;
}

export function AppShell() {
  return `<div class="app"><header class="topbar" id="topbar"></header><aside id="sidebar"></aside><main class="main" id="main"><div class="page" id="page"></div></main></div><div id="modal-root"></div><div id="toasts" aria-live="polite"></div>`;
}

/* ---------- overlays ---------- */

export function showModal({ title, body, footer = "", wide = false }) {
  const root = document.getElementById("modal-root");
  root.innerHTML = `<div class="backdrop" data-close-modal><div class="modal${wide ? " modal--wide" : ""}" role="dialog" aria-modal="true" aria-label="${esc(title)}"><header><h3>${esc(title)}</h3><button type="button" class="icon-btn" data-close-modal aria-label="${esc(t("Close"))}">${icon("x", 18)}</button></header><div class="modal__body">${body}</div>${footer ? `<footer>${footer}</footer>` : ""}</div></div>`;
  const first = root.querySelector("input,select,button.btn--primary");
  if (first) first.focus();
  return root.firstElementChild;
}
export function closeModal() {
  document.getElementById("modal-root").innerHTML = "";
}

export function confirmDialog({ title, text, confirmLabel = t("Confirm"), danger = false }) {
  return new Promise((resolve) => {
    showModal({
      title,
      body: `<p class="modal__text">${esc(text)}</p>`,
      footer: `${Button({ label: t("Cancel"), variant: "ghost", action: "dlg-no" })}${Button({ label: confirmLabel, variant: danger ? "danger" : "primary", action: "dlg-yes" })}`,
    });
    const root = document.getElementById("modal-root");
    const done = (v) => { root.removeEventListener("click", on, true); document.removeEventListener("keydown", esc2, true); closeModal(); resolve(v); };
    // a click on the backdrop or the X cancels; a click on the text inside the dialog must not
    const closing = (e) => { const c = e.target.closest("[data-close-modal]"); return !!c && (!c.classList.contains("backdrop") || e.target === c); };
    const on = (e) => {
      const a = e.target.closest("[data-action]")?.dataset.action;
      if (a === "dlg-yes") { e.stopPropagation(); done(true); }
      else if (a === "dlg-no" || closing(e)) { e.stopPropagation(); done(false); }
    };
    const esc2 = (e) => { if (e.key === "Escape") done(false); };
    root.addEventListener("click", on, true);
    document.addEventListener("keydown", esc2, true);
  });
}

export function toast(text, tone = "ok") {
  const el = document.createElement("div");
  el.className = `toast toast--${tone}`;
  el.setAttribute("role", tone === "bad" ? "alert" : "status");
  el.innerHTML = `<span class="toast__ic">${icon(tone === "bad" || tone === "warn" ? "alert" : tone === "info" ? "info" : "check", 15)}</span><span class="toast__t">${esc(text)}</span>`;
  document.getElementById("toasts").appendChild(el);
  setTimeout(() => el.classList.add("is-out"), 4200);
  setTimeout(() => el.remove(), 4800);
}

/** Dropdown menus (fixed-positioned so tables never clip them), modal close, Escape. Call once. */
export function initOverlays() {
  const closeMenus = () => document.querySelectorAll(".menu__panel:not([hidden])").forEach((p) => (p.hidden = true));
  document.addEventListener("click", (e) => {
    const t = e.target.closest("[data-menu-toggle]");
    if (t) {
      const panel = t.parentElement.querySelector(".menu__panel");
      const wasOpen = !panel.hidden;
      closeMenus();
      if (!wasOpen) {
        panel.hidden = false;
        const r = t.getBoundingClientRect(), w = panel.offsetWidth, h = panel.offsetHeight;
        panel.style.left = Math.max(8, Math.min(window.innerWidth - w - 8, r.right - w)) + "px";
        panel.style.top = (r.bottom + h + 12 > window.innerHeight ? Math.max(8, r.top - h - 6) : r.bottom + 6) + "px";
      }
      return;
    }
    if (!e.target.closest(".menu__panel")) closeMenus();
    else if (e.target.closest(".menu__item")) closeMenus();
    const bd = e.target.closest("[data-close-modal]");
    if (bd && (bd.classList.contains("backdrop") ? e.target === bd : true)) closeModal();
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { closeMenus(); closeModal(); }
  });
  window.addEventListener("resize", closeMenus);
}
