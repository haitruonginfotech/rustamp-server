// Time zone picker: a text box with a searchable list of every IANA zone the system knows (Intl), grouped by region,
// each with its current UTC offset. Type a city, a zone name, a country or an offset ("+7"); arrow keys + Enter work.
// The <input name="…"> inside keeps the plain zone id, so every form that reads [name] values keeps working.
import { esc, icon } from "./components.js";
import { t } from "./i18n.js";

const FALLBACK = ["UTC", "Africa/Cairo", "Africa/Johannesburg", "Africa/Lagos", "Africa/Nairobi", "America/Anchorage", "America/Argentina/Buenos_Aires", "America/Bogota", "America/Chicago", "America/Denver", "America/Halifax", "America/Los_Angeles", "America/Mexico_City", "America/New_York", "America/Sao_Paulo", "America/Toronto", "Asia/Bangkok", "Asia/Dhaka", "Asia/Dubai", "Asia/Hong_Kong", "Asia/Ho_Chi_Minh", "Asia/Jakarta", "Asia/Karachi", "Asia/Kolkata", "Asia/Kuala_Lumpur", "Asia/Manila", "Asia/Seoul", "Asia/Shanghai", "Asia/Singapore", "Asia/Taipei", "Asia/Tehran", "Asia/Tokyo", "Atlantic/Reykjavik", "Australia/Perth", "Australia/Sydney", "Europe/Amsterdam", "Europe/Berlin", "Europe/Istanbul", "Europe/London", "Europe/Madrid", "Europe/Moscow", "Europe/Paris", "Europe/Rome", "Pacific/Auckland", "Pacific/Honolulu"];
// Extra words people search by (country, local spelling, big cities that are not zone names).
const ALIAS = {
  "Asia/Ho_Chi_Minh": "saigon sai gon hanoi ha noi hcm vietnam viet nam", "Asia/Bangkok": "thailand thai lan", "Asia/Shanghai": "china trung quoc beijing", "Asia/Kolkata": "india an do calcutta mumbai delhi",
  "Asia/Tokyo": "japan nhat ban", "Asia/Seoul": "korea han quoc", "Asia/Singapore": "singapore", "Asia/Kuala_Lumpur": "malaysia", "Asia/Jakarta": "indonesia", "Asia/Manila": "philippines",
  "Asia/Hong_Kong": "hongkong", "Asia/Taipei": "taiwan dai loan", "Asia/Dubai": "uae emirates", "Europe/London": "uk britain england anh", "Europe/Paris": "france phap", "Europe/Berlin": "germany duc",
  "America/New_York": "usa us eastern my", "America/Chicago": "usa us central", "America/Denver": "usa us mountain", "America/Los_Angeles": "usa us pacific california", "Australia/Sydney": "australia uc",
  "Pacific/Auckland": "new zealand", "UTC": "gmt utc zulu universal",
};

let LIST = null;
// Browsers list some zones under their old names (Chromium says Asia/Saigon); show the modern name people expect.
const MODERN = { "Asia/Saigon": "Asia/Ho_Chi_Minh", "Asia/Calcutta": "Asia/Kolkata", "Asia/Katmandu": "Asia/Kathmandu", "Asia/Rangoon": "Asia/Yangon", "Europe/Kiev": "Europe/Kyiv", "America/Buenos_Aires": "America/Argentina/Buenos_Aires", "America/Indianapolis": "America/Indiana/Indianapolis", "Atlantic/Faeroe": "Atlantic/Faroe", "Pacific/Truk": "Pacific/Chuuk", "Pacific/Ponape": "Pacific/Pohnpei" };
const valid = (id) => { try { new Intl.DateTimeFormat("en-US", { timeZone: id }); return true; } catch { return false; } };
const fold = (s) => String(s).toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/\u0111/g, "d").replace(/[_/]+/g, " ");

function offsetOf(id, at = new Date()) {
  try {
    const p = new Intl.DateTimeFormat("en-US", { timeZone: id, timeZoneName: "longOffset" }).formatToParts(at).find((x) => x.type === "timeZoneName")?.value || "GMT";
    const m = p.match(/([+-])(\d{1,2})(?::?(\d{2}))?/);
    if (!m) return { min: 0, label: "UTC+00:00" };
    const min = (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 60 + Number(m[3] || 0));
    return { min, label: `UTC${m[1]}${String(m[2]).padStart(2, "0")}:${m[3] || "00"}` };
  } catch { return { min: 0, label: "UTC" }; }
}

function zones() {
  if (LIST) return LIST;
  let ids = [];
  try { ids = Intl.supportedValuesOf("timeZone"); } catch { /* older engine: the short list below */ }
  if (!ids.length) ids = FALLBACK;
  ids = [...new Set(ids.map((x) => MODERN[x] || x))];
  if (!ids.includes("UTC")) ids = ["UTC", ...ids];
  LIST = ids.map((id) => {
    const parts = id.split("/"), o = offsetOf(id);
    const short = o.label.replace("UTC", ""), hrs = short.replace(/^([+-])0?(\d+):00$/, "$1$2");
    return { id, city: parts.slice(1).join(" / ").replace(/_/g, " ") || id, region: parts.length > 1 ? parts[0] : "", off: o.label, min: o.min,
      hay: fold(`${id} ${ALIAS[id] || ""} ${o.label} ${short} ${hrs} gmt${short}`) };
  }).sort((a, b) => (a.id === "UTC" ? -1 : b.id === "UTC" ? 1 : a.region.localeCompare(b.region) || a.city.localeCompare(b.city)));
  return LIST;
}
const byId = (id) => zones().find((z) => z.id === id) || (id && valid(id) ? { id, off: offsetOf(id).label } : null);   // a valid id the list does not carry still counts

function search(q) {
  const toks = fold(q).split(/\s+/).filter(Boolean);
  if (!toks.length) return zones();
  const hit = zones().filter((z) => toks.every((k) => z.hay.includes(k)));
  const f0 = toks[0];
  const rank = (z) => (fold(z.city).startsWith(f0) ? 0 : z.hay.split(" ").some((w) => w.startsWith(f0)) ? 1 : 2);
  return hit.sort((a, b) => rank(a) - rank(b) || a.min - b.min || a.id.localeCompare(b.id));
}

const badge = (id) => { const z = id && byId(id); return z ? z.off : ""; };

/** HTML for the picker. `name` is the form field name, `value` the current zone id (may be empty). */
export function tzControl(name, value = "") {
  return `<div class="tz" data-tz><span class="tz__ic" aria-hidden="true">${icon("sites", 15)}</span><input class="tz__in" name="${esc(name)}" value="${esc(value)}" data-last="${esc(value)}" placeholder="${esc(t("Search a city or time zone…"))}" autocomplete="off" spellcheck="false" role="combobox" aria-expanded="false" aria-autocomplete="list"><span class="tz__badge">${esc(badge(value))}</span></div>`;
}

/* ---- the floating list (one element, shared by every picker) ---- */
let pop = null, cur = null, items = [], act = -1, silent = false;
const popEl = () => {
  if (pop) return pop;
  pop = document.createElement("div"); pop.className = "tzpop"; pop.setAttribute("role", "listbox"); pop.hidden = true;
  document.body.appendChild(pop); return pop;
};

function place() {
  if (!cur || !pop || pop.hidden) return;
  const r = cur.getBoundingClientRect(), room = window.innerHeight - r.bottom - 12, up = room < 220 && r.top > room;
  const h = Math.max(160, Math.min(340, up ? r.top - 12 : room));
  Object.assign(pop.style, { left: `${r.left}px`, width: `${Math.max(r.width, 280)}px`, maxHeight: `${h}px`, top: up ? "auto" : `${r.bottom + 6}px`, bottom: up ? `${window.innerHeight - r.top + 6}px` : "auto" });
}

function draw(q) {
  const list = search(q), grouped = !q.trim(), now = cur?.value || "";
  items = list.slice(0, grouped ? list.length : 120);
  let last = null, html = "";
  items.forEach((z, i) => {
    if (grouped && z.region !== last) { last = z.region; html += `<div class="tzgrp" role="presentation">${esc(z.region || t("Universal"))}</div>`; }
    html += `<div class="tzopt${z.id === cur?.dataset.last ? " is-cur" : ""}" role="option" id="tzo-${i}" data-i="${i}" aria-selected="${z.id === cur?.dataset.last}"><span class="tzopt__c">${esc(z.city)}${z.region ? `<small>${esc(z.region)}</small>` : ""}</span><span class="tzopt__o">${esc(z.off)}</span></div>`;
  });
  popEl().innerHTML = items.length ? html : `<div class="tzempty">${esc(t("No time zone matches “{q}”", { q: q.trim() }))}</div>`;
  act = grouped ? items.findIndex((z) => z.id === cur?.dataset.last) : (items.length ? 0 : -1);
  mark(true); void now;
}
function mark(scroll) {
  pop.querySelectorAll(".tzopt.is-act").forEach((n) => n.classList.remove("is-act"));
  const n = act >= 0 ? pop.querySelector(`#tzo-${act}`) : null;
  if (n) { n.classList.add("is-act"); cur?.setAttribute("aria-activedescendant", n.id); if (scroll) n.scrollIntoView({ block: "center" }); else n.scrollIntoView({ block: "nearest" }); }
}
function open(input) {
  cur = input; popEl().hidden = false; cur.setAttribute("aria-expanded", "true");
  draw(""); place(); mark(true);
}
function close(revert) {
  if (!cur) return;
  const input = cur; cur = null;
  if (pop) pop.hidden = true;
  input.setAttribute("aria-expanded", "false");
  const v = input.value.trim();
  if (revert || (v && !byId(v))) input.value = input.dataset.last || "";   // only real zones stay (or empty = "not set")
  else input.dataset.last = v;
  input.closest("[data-tz]").querySelector(".tz__badge").textContent = badge(input.value.trim());
}
function pick(i) {
  const z = items[i]; if (!z || !cur) return;
  const input = cur; input.value = z.id; input.dataset.last = z.id;
  close(false);
  silent = true; input.dispatchEvent(new Event("input", { bubbles: true })); input.dispatchEvent(new Event("change", { bubbles: true })); silent = false;
}

function install() {
  if (window.__tzInstalled) return; window.__tzInstalled = true;
  document.addEventListener("focusin", (e) => { const i = e.target.closest?.(".tz__in"); if (i && cur !== i) { if (cur) close(false); open(i); i.select(); } });
  document.addEventListener("focusout", (e) => { if (e.target.closest?.(".tz__in")) setTimeout(() => { if (cur === e.target) close(false); }, 0); });
  document.addEventListener("input", (e) => { if (silent || !e.target.closest?.(".tz__in")) return; if (cur !== e.target) open(e.target); draw(e.target.value); place(); }, true);
  document.addEventListener("mousedown", (e) => { const o = e.target.closest?.(".tzopt"); if (o && pop?.contains(o)) { e.preventDefault(); pick(Number(o.dataset.i)); } else if (pop?.contains(e.target)) e.preventDefault(); });
  document.addEventListener("keydown", (e) => {
    if (!cur || e.target !== cur) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); if (!items.length) return; act = (act + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length; mark(false); }
    else if (e.key === "Enter") { e.preventDefault(); if (act >= 0) pick(act); else close(true); }
    else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); const i = cur; close(true); i.blur(); }
  }, true);
  window.addEventListener("resize", place); window.addEventListener("scroll", () => { if (cur) { if (!cur.isConnected) close(true); else place(); } }, true);
}
install();
