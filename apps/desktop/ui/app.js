import {
  esc, icon, StatusPill, Button, Chips, StatsCard, PageSection, Card, EmptyStateCard, DataTable, ActionMenu,
  Sidebar, TopHeader, AppShell, showModal, closeModal, confirmDialog, toast, initOverlays, initTheme, setTheme, getTheme,
} from "./components.js";
import { t, getLang, setLang } from "./i18n.js";
import { ctx, api, invoke as tauriInvoke, syncHosts } from "./ctx.js";
import { phpPage, PHP_ACTIONS, loadPhp, loadReleases, phpBusy, phpInput } from "./phpmgr.js";
import { SITEPHP_ACTIONS, loadSitePhp, sitePhpInput } from "./sitephp.js";
import { loadStack, stackSection, stackBusy, STACK_ACTIONS } from "./stack.js";
import { loadDb, dbServerSection, databasesPage, appsNav, appPage, DB_ACTIONS } from "./dbpage.js";
import { WIZ_ACTIONS, wizInput, wizSubmitEvent } from "./wizard.js";
import { siteCards, fx as siteFx } from "./sitepage.js";
import { PREVIEW_ACTIONS } from "./sitepreview.js";
import { mcpPage, MCP_ACTIONS, loadMcp } from "./mcppage.js";
import { composerPage, COMPOSER_ACTIONS, loadComposer } from "./composerpage.js";
import { BACKUP_ACTIONS } from "./backuppanel.js";
import { cronPage, CRON_ACTIONS, loadCron } from "./cronpage.js";
import { mailPage, MAIL_ACTIONS, loadMail } from "./mailpage.js";
import { dashNumbers, dashCharts, quickLinks, loadDash, loadRes, resPanel, resMeter } from "./dashpage.js";
import { logsPage, LOGS_ACTIONS, logsInput, logsAfterRender, startLogs, stopLogs } from "./logspage.js";
import { removeSiteDialog } from "./removesite.js";
import { withProgress } from "./busy.js";
import "./inifind.js";

const invoke = tauriInvoke;
const $ = (id) => document.getElementById(id);

const NAV = [
  { id: "dashboard", label: "Dashboard", iconName: "dashboard" },
  { id: "sites", label: "Sites", iconName: "sites" },
  { heading: "Stack" },
  { id: "server", label: "Server", iconName: "server", tech: "web" },
  { id: "php", label: "PHP", iconName: "runtimes", tech: "php" },
  { id: "databases", label: "Databases", iconName: "databases", tech: "db", children: [
    { id: "databases", label: "Manage Databases" },
    { id: "mysql", label: "MySQL" },
    { id: "mariadb", label: "MariaDB" },
  ] },
  { id: "node", label: "Node.js", iconName: "node", tech: "node" },
  { id: "python", label: "Python", iconName: "terminal", tech: "python" },
  { id: "apps", label: "Apps", iconName: "folder", tech: "neutral", apps: true }, // dropdown: phpMyAdmin, Adminer, AdminNeo... whatever sits in <root>\apps
  { heading: "Tools" },
  { id: "logs", label: "Logs", iconName: "logs", tech: "neutral" },
  { id: "cron", label: "Cron", iconName: "cron", tech: "neutral" },
  { id: "mail", label: "Mail", iconName: "mail", tech: "neutral" },
  { id: "mcp", label: "MCP", iconName: "mcp", tech: "neutral" },
  { heading: "System" },
  { id: "settings", label: "Settings", iconName: "settings", tech: "neutral" },
  { id: "ports", label: "Port Manager", iconName: "ports", tech: "ports" },
  { id: "updates", label: "Updates", iconName: "updates", tech: "updates" },
];

const state = {
  page: "dashboard",
  daemon: "starting", // starting | up | down
  daemonMsg: "",
  status: null,
  ports: null, // [{...}] from /api/ports
  doctor: null, // [{port, role, status}] from /api/doctor
  stack: {}, // { mysql|nginx|apache: /api/stack/<kind> }
  php: null, // /api/php overview: { root, www, folder, installed[], external[], downloads[] }
  version: "",
  update: { state: "unchecked", version: "", notes: "", msg: "" },
  query: "",
  siteFilter: "all",
  openSites: new Set(), // expanded website cards
  portFilter: "all",
  portQuery: "",
  pending: null, // update handle
  navOpen: new Set(["databases"]), // expanded sidebar groups
  siteTabs: {}, // domain -> overview | runtime | database | ssl
  siteSort: "name", // name | status
  siteView: "list", // list | grid
};
try { const u = JSON.parse(localStorage.getItem("rustamp.sites.ui") || "{}"); if (u.sort) state.siteSort = u.sort; if (u.view) state.siteView = u.view; if (Array.isArray(u.open)) state.openSites = new Set(u.open); } catch { /* defaults */ }
const saveSitesUi = () => { try { localStorage.setItem("rustamp.sites.ui", JSON.stringify({ sort: state.siteSort, view: state.siteView, open: [...state.openSites] })); } catch { /* not persisted */ } };

/* ---------- helpers ---------- */
/** The Apps entry of the Stack menu: a dropdown (like Databases) listing what is installed in <root>\\apps. Hidden until the list is known. */
const appsGroup = (n) => {
  const children = [...appsNav(), { id: "composer", label: "Composer", iconName: "composer" }]; // Composer lives in <root>\\apps\\composer too
  return children.length ? [{ ...n, label: t(n.label), children, open: state.navOpen.has("apps") }] : [];
};
const tail = (p) => String(p || "").replace(/[\\/]+$/, "").split(/[\\/]/).pop();
const siteState = (x) => (x.error ? "error" : x.running && !x.stopped ? "running" : "stopped");
const sites = () => state.status?.sites || [];

function sitePill(x) {
  const s = siteState(x);
  return StatusPill({ tone: s === "running" ? "live" : s === "error" ? "bad" : "neutral", value: s === "running" ? t("Running") : s === "error" ? t("Error") : t("Stopped"), title: x.error || "" });
}

/* ---------- shell ---------- */
function renderChrome() {
  const st = state.status;
  const up = state.daemon === "up" && !state.status?.starting;
  const u = state.update;
  // Two pills instead of five: one for the services, one for the ports; the update pill only shows when there is something to do.
  const down = state.daemon === "down";
  const pills = [
    StatusPill({ tone: up ? "live" : down ? "bad" : "info", label: "", value: up ? t("Online") : down ? t("Offline") : t("Starting…"), title: up ? `${t("Daemon")}: ${t("Running")} · ${t("Gateway")}: ${t("Active")}` : state.daemonMsg }),
    StatusPill({ tone: "neutral", dot: false, label: "", value: st ? `:${st.http_port} · :${st.https_port}` : "—", title: st ? `HTTP :${st.http_port} · HTTPS :${st.https_port}` : "" }),
    ...(u.state === "available" ? [StatusPill({ tone: "warn", label: t("Update"), value: `v${u.version}`, title: t("v{v} available", { v: u.version }) })] : []),
  ];
  // The search box lives in the header; build it once so typing never loses focus, then only swap the pills.
  if (!$("gsearch")) $("topbar").innerHTML = TopHeader({ pills, searchValue: state.query });
  else document.querySelector(".pills").innerHTML = pills.join("");
  const running = sites().filter((s) => s.running && !s.stopped).length;
  $("sidebar").innerHTML = Sidebar({
    items: NAV.flatMap((n) => (n.heading ? [{ heading: t(n.heading) }] : n.apps ? appsGroup(n) : [{ ...n, label: t(n.label), children: n.children?.map((c) => ({ ...c, label: t(c.label) })), open: state.navOpen.has(n.id), badge: n.id === "sites" && sites().length ? String(sites().length) : "" }])),
    active: state.page,
    footer: `<span>${esc(t("Version {v}", { v: state.version || "…" }))}</span><span>${esc(t("{r} of {n} sites running", { r: running, n: sites().length }))}</span>`,
  });
}

function pageTitle(title, sub, actions = "") {
  return `<div class="page-title"><div><h1>${esc(title)}</h1><p>${esc(sub)}</p></div><div class="section__actions">${actions}</div></div>`;
}

let lastPageHtml = "";
function renderPage(force = false) {
  if (!force && document.querySelector(".menu__panel:not([hidden])")) return; // don't yank an open menu
  const html = state.page.startsWith("app:") ? appPage(state.page, pageTitle) : PAGES[state.page]();
  if (!force && html === lastPageHtml) return;
  lastPageHtml = html;
  const a = document.activeElement, id = a && a.id, pos = a && a.selectionStart;
  $("page").innerHTML = html;
  if (id && $(id)) { $(id).focus(); try { $(id).setSelectionRange(pos, pos); } catch { /* not a text input */ } }
  if (state.page === "logs") logsAfterRender();
}
function render(force = false) { renderChrome(); renderPage(force); }

/* ---------- Dashboard ---------- */
function dashboard() {
  const st = state.status;
  const list = sites();
  const running = list.filter((s) => s.running && !s.stopped).length;
  const errors = list.filter((s) => s.error).length;
  const n = dashNumbers();
  const stats = [
    StatsCard({ label: t("Sites"), value: list.length, hint: list.length ? t("{n} running", { n: running }) : t("None yet"), iconName: "sites" }),
    StatsCard({ label: t("Requests (30 min)"), value: n.req, hint: n.err ? t("{n} server errors", { n: n.err }) : t("No server errors"), tone: n.err ? "bad" : "info", iconName: "ports" }),
    StatsCard({ label: t("Avg response"), value: n.req ? `${n.avg} ms` : "—", hint: n.req ? (n.avg > 800 ? t("Slow") : t("Fast")) : t("No data yet"), tone: n.avg > 800 ? "warn" : "live", iconName: "server" }),
    StatsCard({ label: t("Gateway"), value: st ? `:${st.https_port}` : "—", hint: st ? `HTTP :${st.http_port} · HTTPS :${st.https_port}` : t("Waiting for daemon"), iconName: "updates" }),
  ].join("");
  const quick = quickLinks([
    { icon: "plus", label: t("Add Site"), hint: t("PHP, static or proxy"), action: "add-site" },
    { icon: "wordpress", label: t("New WordPress"), hint: t("Fresh install"), action: "add-site", arg: "wordpress" },
    { icon: "shield", label: t("Trust certificate"), hint: t("https://*.local without warnings"), action: "trust-ca", msg: "msg-trust" },
    { icon: "server", label: t("Update hosts file"), hint: t("Make *.local resolve"), action: "apply-hosts", msg: "msg-hosts" },
    { icon: "sites", label: t("Sites"), hint: t("{n} running", { n: running }), action: "nav", arg: "sites" },
    { icon: "databases", label: t("Databases"), hint: t("MySQL / MariaDB"), action: "nav", arg: "databases" },
    { icon: "logs", label: t("Logs"), hint: t("Apps and websites"), action: "nav", arg: "logs" },
    { icon: "mcp", label: t("MCP"), hint: t("Let an AI read your database"), action: "nav", arg: "mcp" },
  ]);
  return pageTitle(t("Dashboard"), t("Your local development environment at a glance.")) +
    quick + `<div class="stats">${stats}</div>` + dashCharts(list, typeLabel);
}

const typeLabel = (x) => ({ php: t("PHP"), static: t("Static"), proxy: t("Proxy"), app: t("App") }[x.kind] || x.kind);

/* ---------- Sites ---------- */
function filteredSites() {
  const q = state.query.trim().toLowerCase();
  const ord = { error: 0, running: 1, stopped: 2 };
  const list = sites().filter((x) => (state.siteFilter === "all" || siteState(x) === state.siteFilter) && (!q || `${x.domain} ${x.kind} ${x.root || ""} ${x.php_dir || ""}`.toLowerCase().includes(q)));
  return list.sort((a, b) => (state.siteSort === "status" ? ord[siteState(a)] - ord[siteState(b)] : 0) || String(a.domain).localeCompare(String(b.domain)));
}


function sitesTable(rows) {
  const https = state.status?.https_port;
  return DataTable({
    columns: [
      { label: t("Status"), render: (x) => sitePill(x) + (x.error ? `<div class="cell-sub" title="${esc(x.error)}">${esc(x.error)}</div>` : "") },
      { label: t("Site"), render: (x) => `<div class="cell-title">${esc(x.domain.replace(/\.(local|test)$/, ""))}</div><div class="cell-sub">${esc(x.kind === "proxy" ? t("Proxy to 127.0.0.1:{p}", { p: x.port }) : x.root)}</div>` },
      { label: t("Type"), render: (x) => esc(typeLabel(x)) },
      { label: t("Runtime"), render: (x) => (x.kind === "php" ? `PHP<div class="cell-sub" title="${esc(x.php_dir)}">${esc(tail(x.php_dir))}</div>` : `<span class="subtle">${x.kind === "proxy" ? t("External app") : "—"}</span>`) },
      { label: t("Domain"), render: (x) => `<button class="link" data-action="site-open" data-arg="${esc(x.url)}">${esc(x.domain)}${icon("external", 14)}</button>` },
      { label: t("Ports"), render: (x) => `<span class="num">${x.kind === "proxy" ? `→ :${x.port}` : `HTTPS :${https}`}</span>` },
      { label: t("Source"), render: () => `<span class="muted">${esc(t("Manual"))}</span>` },
    ],
    rows,
  });
}

function sitesPage() {
  const all = sites();
  const add = Button({ label: t("Add Site"), variant: "primary", action: "add-site", iconName: "plus" });
  if (!all.length) {
    return pageTitle(t("Sites"), t("Every local project RUSTAMP serves.")) + EmptyStateCard({
      iconName: "sites",
      title: t("No sites yet"),
      text: t("Create your first local site or import an existing project from Laragon or LocalWP."),
      primary: add,
      secondary: Button({ label: t("Import Existing Site"), variant: "secondary", soon: true, iconName: "download" }),
      links: [
        { label: t("Create WordPress site"), iconName: "wordpress", action: "add-site", arg: "wordpress" },
        { label: t("Create PHP site"), iconName: "code", action: "add-site", arg: "php" },
        { label: t("Import from Laragon"), iconName: "download", soon: true },
        { label: t("Import from LocalWP"), iconName: "download", soon: true },
      ],
    });
  }
  const count = (f) => all.filter((x) => f === "all" || siteState(x) === f).length;
  const rows = filteredSites();
  const pill = (f, label, tone) => `<button type="button" class="fpill fpill--${tone}${state.siteFilter === f ? " is-on" : ""}" data-action="site-filter" data-arg="${f}" aria-pressed="${state.siteFilter === f}"><i class="fpill__dot"></i><span>${esc(label)}</span><b>${count(f)}</b></button>`;
  const stats = `<div class="fpills" role="group">${pill("all", t("Total sites"), "all")}${pill("running", t("Running"), "live")}${pill("stopped", t("Stopped"), "idle")}${pill("error", t("Errors"), count("error") ? "bad" : "idle")}</div>`;
  const allOpen = rows.length && rows.every((x) => state.openSites.has(x.domain));
  const toolbar = `<div class="toolbar"><label class="search">${icon("search", 16)}<input id="site-q" placeholder="${esc(t("Filter sites"))}" value="${esc(state.query)}" autocomplete="off" spellcheck="false"></label>
    <div class="section__actions"><label class="sortsel"><span class="subtle">${esc(t("Sort"))}</span><select id="site-sort" aria-label="${esc(t("Sort"))}"><option value="name"${state.siteSort === "name" ? " selected" : ""}>${esc(t("Name"))}</option><option value="status"${state.siteSort === "status" ? " selected" : ""}>${esc(t("Status"))}</option></select></label>
    ${rows.length > 1 ? `<button type="button" class="btn btn--ghost btn--sm" data-action="${allOpen ? "site-collapse-all" : "site-expand-all"}">${esc(allOpen ? t("Collapse all") : t("Expand all"))}</button>` : ""}
    <div class="seg" role="group" aria-label="${esc(t("View"))}"><button type="button" class="${state.siteView === "list" ? "is-active" : ""}" data-action="site-view" data-arg="list" title="${esc(t("List"))}" aria-label="${esc(t("List"))}">${icon("list", 16)}</button><button type="button" class="${state.siteView === "grid" ? "is-active" : ""}" data-action="site-view" data-arg="grid" title="${esc(t("Grid"))}" aria-label="${esc(t("Grid"))}">${icon("grid", 16)}</button></div></div></div>`;
  const ui = { tab: (d) => state.siteTabs[d] || "overview", http: state.status?.http_port, https: state.status?.https_port, view: state.siteView };
  return pageTitle(t("Sites"), t("Manage your local development sites."), add) + `<div class="sitebar">${stats}${toolbar}</div>` +
    (rows.length ? siteCards(rows, state.openSites, () => "", ui) : `<div class="table-wrap"><div class="empty-row">${esc(t("No sites match this filter."))}</div></div>`);
}

/* ---------- Port Manager ---------- */
function portMatches(r) {
  const f = state.portFilter, q = state.portQuery.trim().toLowerCase();
  const ok = f === "all" || (f === "rustamp" && r.owner === "rustamp") || (f === "external" && r.owner === "external") || (f === "conflicts" && r.conflict) || (f === "tcp" && r.protocol === "TCP");
  return ok && (!q || `${r.port} ${r.process} ${r.pid ?? ""} ${r.role ?? ""} ${r.addr}`.toLowerCase().includes(q));
}

function portMenu(r) {
  return ActionMenu({
    items: [
      { label: t("Inspect"), action: "port-inspect", arg: `${r.port}:${r.pid ?? ""}` },
      { label: t("Diagnose"), action: "port-diagnose", arg: `${r.port}:${r.pid ?? ""}` },
      { sep: true },
      { label: t("Open config"), action: "x", disabled: true, soon: true },
      { label: t("Change port"), action: "x", disabled: true, soon: true },
      { label: t("Restart service"), action: "x", disabled: true, soon: true },
    ],
  });
}

function portsPage() {
  const refresh = Button({ label: t("Refresh"), variant: "secondary", action: "ports-refresh", iconName: "refresh" });
  if (!state.ports) return pageTitle(t("Port Manager"), t("See who holds every listening port and resolve conflicts. Read-only: RUSTAMP never stops other programs."), refresh) + `<div class="table-wrap"><div class="empty-row">${esc(state.daemon === "down" ? t("The daemon is offline.") : t("Scanning ports…"))}</div></div>`;
  const rows = state.ports;
  const watched = state.doctor || [];
  const free = watched.filter((p) => p.status === "free").length;
  const conflicts = rows.filter((r) => r.conflict).length;
  const stats = [
    StatsCard({ label: t("Ports in use"), value: rows.length, hint: t("Listening on TCP"), iconName: "ports" }),
    StatsCard({ label: t("RUSTAMP-managed"), value: rows.filter((r) => r.owner === "rustamp").length, hint: t("Gateway, control API, PHP pool"), tone: "accent", iconName: "server" }),
    StatsCard({ label: t("External conflicts"), value: conflicts, hint: conflicts ? t("Needs attention") : t("No conflicts"), tone: conflicts ? "bad" : "neutral", iconName: "alert" }),
    StatsCard({ label: t("Available ports"), value: free, hint: t("of {n} watched", { n: watched.length }), iconName: "check" }),
  ].join("");
  const count = (f) => rows.filter((r) => f === "all" || (f === "rustamp" && r.owner === "rustamp") || (f === "external" && r.owner === "external") || (f === "conflicts" && r.conflict) || (f === "tcp" && r.protocol === "TCP")).length;
  const shown = rows.filter(portMatches);
  const toolbar = `<div class="toolbar">${Chips({ active: state.portFilter, action: "port-filter", items: [
    { id: "all", label: t("All"), count: count("all") }, { id: "rustamp", label: "RUSTAMP", count: count("rustamp") },
    { id: "external", label: t("External"), count: count("external") }, { id: "conflicts", label: t("Conflicts"), count: count("conflicts") },
    { id: "tcp", label: "TCP", count: count("tcp") }, { id: "udp", label: "UDP", disabled: true },
  ] })}<label class="search">${icon("search", 16)}<input id="port-q" placeholder="${esc(t("Search port, process, PID"))}" value="${esc(state.portQuery)}" autocomplete="off" spellcheck="false"></label></div>`;
  const table = DataTable({
    rowClass: (r) => (r.conflict ? "is-conflict" : ""),
    columns: [
      { label: t("Port"), render: (r) => `<span class="port-num">${r.port}</span>` },
      { label: t("Protocol"), render: (r) => r.protocol },
      { label: t("State"), render: (r) => (r.conflict ? StatusPill({ tone: "bad", value: t("Conflict") }) : StatusPill({ tone: r.owner === "rustamp" ? "ok" : "neutral", value: t("Listening") })) },
      { label: t("Process"), render: (r) => `<div class="cell-title">${esc(r.process)}</div><div class="cell-sub">${esc(r.addr)}</div>` },
      { label: "PID", render: (r) => `<span class="num">${r.pid ?? "—"}</span>` },
      { label: t("Owner"), render: (r) => StatusPill({ tone: r.owner === "rustamp" ? "accent" : "neutral", dot: false, value: r.owner === "rustamp" ? "RUSTAMP" : t("External") }) },
      { label: t("Source"), render: (r) => (r.role ? esc(t(r.role)) : '<span class="subtle">—</span>') },
      { label: t("Actions"), cls: "right", render: portMenu },
    ],
    rows: shown,
  });
  return pageTitle(t("Port Manager"), t("See who holds every listening port and resolve conflicts. Read-only: RUSTAMP never stops other programs."), refresh) +
    `<div class="stats">${stats}</div>` + toolbar +
    (shown.length ? table : `<div class="table-wrap"><div class="empty-row">${esc(t("No ports match this filter."))}</div></div>`);
}

function findPort(arg) {
  const [port, pid] = String(arg).split(":");
  return (state.ports || []).find((r) => String(r.port) === port && String(r.pid ?? "") === pid);
}

function diagnose(r) {
  if (r.conflict) return { bad: true, text: t("{proc} (PID {pid}) is listening on {addr}:{port}, a port RUSTAMP needs for {role}. Stop that program, or change RUSTAMP's port. RUSTAMP never stops other programs by itself.", { proc: r.process, pid: r.pid ?? "?", addr: r.addr, port: r.port, role: t(r.role) }) };
  if (r.owner === "rustamp") return { bad: false, text: r.role ? t("Held by RUSTAMP ({role}). Nothing to fix.", { role: t(r.role) }) : t("Held by RUSTAMP. Nothing to fix.") };
  if (r.role === "Standard HTTP" || r.role === "Standard HTTPS") return { bad: false, text: t("Held by {proc}. RUSTAMP currently serves on {h}/{s}, so this is fine. It matters when you move the gateway to {port}: stop or remove {proc} first.", { proc: r.process, h: state.status?.http_port, s: state.status?.https_port, port: r.port }) };
  if (r.role === "MySQL") return { bad: false, text: t("{proc} is your MySQL server. RUSTAMP does not manage databases yet, so it simply stays out of the way.", { proc: r.process }) };
  return { bad: false, text: t("Held by {proc}, which RUSTAMP does not use. No action needed.", { proc: r.process }) };
}

function inspectPort(r) {
  showModal({
    title: t("Port {p}", { p: r.port }), wide: true,
    body: `<dl class="kv"><dt>${esc(t("Port"))}</dt><dd class="num">${r.port}</dd><dt>${esc(t("Protocol"))}</dt><dd>${r.protocol}</dd><dt>${esc(t("State"))}</dt><dd>${esc(t("Listening"))}</dd><dt>${esc(t("Address"))}</dt><dd class="mono">${esc(r.addr)}</dd><dt>${esc(t("Process"))}</dt><dd>${esc(r.process)}</dd><dt>PID</dt><dd class="num">${r.pid ?? "—"}</dd><dt>${esc(t("Owner"))}</dt><dd>${r.owner === "rustamp" ? "RUSTAMP" : esc(t("External"))}</dd><dt>${esc(t("Source"))}</dt><dd>${esc(r.role ? t(r.role) : "—")}</dd></dl>`,
    footer: Button({ label: t("Close"), variant: "secondary", action: "close-modal" }),
  });
}

function diagnosePort(r) {
  const d = diagnose(r);
  showModal({
    title: t("Diagnose port {p}", { p: r.port }),
    body: `<div class="note${d.bad ? " note--bad" : ""}">${esc(d.text)}</div>`,
    footer: Button({ label: t("Close"), variant: "secondary", action: "close-modal" }),
  });
}

/* ---------- Stack pages: Server / PHP / MySQL / Node.js / Python ---------- */
const sepOf = (p) => (String(p).includes("\\") ? "\\" : "/");
const binPath = (name) => (state.php?.root ? `${state.php.root}${sepOf(state.php.root)}bin${sepOf(state.php.root)}${name}` : "");
const comingCard = ({ iconName, title, text, foot = "" }) => Card({ iconName, title: `${esc(title)} <em class="tag">${esc(t("Soon"))}</em>`, text: esc(text), footer: foot });

/** The "run a site on Apache / Nginx" box: a plan for a later release, plus what is installed for it today. */
function altCard() {
  const line = (kind, name) => {
    const d = state.stack?.[kind];
    const n = d ? d.installed.length : null;
    const txt = n === null ? t("Scanning…") : n ? t("{n} installed: {v}", { n, v: d.installed.slice(0, 3).map((i) => i.version).join(", ") }) : t("None installed yet");
    return `<div class="kvrow"><span>${esc(name)}</span><b>${esc(txt)}</b></div>`;
  };
  return Card({ iconName: "server", title: esc(t("Run on Apache / Nginx")),
    text: esc(t("Serve a PHP or static site with Apache or Nginx behind the RUSTAMP gateway (the gateway keeps HTTPS and the ports). Pick it per site: Sites → ⋯ → Serve with. RUSTAMP writes the config for you.")),
    body: `<div class="kvlist">${line("apache", "Apache")}${line("nginx", "Nginx")}</div><p class="hint" style="margin-top:12px">${esc(t("Builds you add below show up here. The default build of each is the one used."))}</p>` });
}

function serverPage() {
  const st = state.status;
  const gw = Card({ iconName: "server", title: "RUSTAMP gateway", text: esc(t("The built-in web server: HTTPS with a local certificate, PHP over FastCGI, static files and proxying. It is always on and is the default front door for every site.")),
    body: `<div>${StatusPill({ tone: st ? "live" : "info", value: st ? t("Running") : t("Starting…") })}</div>${st ? `<pre class="info" style="margin-top:12px">HTTP   :${st.http_port}\nHTTPS  :${st.https_port}\ncontrol :${st.control_port}</pre>` : ""}`,
    footer: Button({ label: t("Open Port Manager"), variant: "secondary", action: "nav", arg: "ports" }) });
  return pageTitle(t("Server"), t("Web servers and the database server behind your sites. The RUSTAMP gateway is the default; Apache and Nginx are optional backends.")) +
    `<div class="grid-3">${gw}
      ${altCard()}
    </div>` + dbServerSection() + stackSection("apache", "Apache") + stackSection("nginx", "Nginx");
}

function dbEnginePage(kind, title, text) {
  // Only warn about another program on 3306 when it is not RUSTAMP's own server.
  const other = (state.ports || []).find((r) => r.port === 3306 && r.owner !== "rustamp");
  const note = other ? `<div class="note note--row" style="margin-bottom:16px">${icon("alert", 14)}<span>${esc(t("Another program holds port 3306 ({proc}, PID {pid}). RUSTAMP moves its database to 3307 by itself.", { proc: other.process, pid: other.pid ?? "?" }))}</span></div>` : "";
  return pageTitle(title, text) + note + stackSection(kind, title);
}
const mysqlPage = () => dbEnginePage("mysql", "MySQL", t("Download and choose MySQL versions. The one marked default is what the database server starts."));
const mariadbPage = () => dbEnginePage("mariadb", "MariaDB", t("Download and choose MariaDB versions. MariaDB is a drop-in alternative to MySQL."));

function runtimePage(title, kind, text) {
  return pageTitle(title, text) + stackSection(kind, title) +
    `<div class="grid-2">${comingCard({ iconName: kind === "nodejs" ? "node" : "terminal", title: t("{n} management is coming", { n: title }), text: t("Download and switch {n} versions the same way as PHP, and pick one per site.", { n: title }) })}</div>`;
}
const nodePage = () => runtimePage("Node.js", "nodejs", t("Node.js versions for your sites and tooling."));
const pythonPage = () => runtimePage("Python", "python", t("Python versions for your sites and tooling."));

/* ---------- Updates / Settings ---------- */
function updatesPage() {
  const u = state.update;
  const status = u.state === "available" ? StatusPill({ tone: "warn", value: t("Version {v} available", { v: u.version }) }) : u.state === "uptodate" ? StatusPill({ tone: "ok", value: t("Up to date") }) : u.state === "checking" ? StatusPill({ tone: "info", value: t("Checking…") }) : u.state === "installing" ? StatusPill({ tone: "info", value: t("Installing…") }) : StatusPill({ tone: "neutral", value: t("Not checked") });
  const body = Card({
    iconName: "updates", title: "RUSTAMP Server",
    text: t("Installed version <b>{v}</b>", { v: esc(state.version || "…") }),
    body: `<div>${status}</div>${u.msg ? `<p class="msg ${u.state === "error" ? "err" : "ok"}">${esc(u.msg)}</p>` : ""}${u.notes ? `<div class="note">${esc(u.notes)}</div>` : ""}`,
    footer: Button({ label: t("Check for updates"), variant: "secondary", action: "check-update", iconName: "refresh", disabled: u.state === "checking" || u.state === "installing" }) +
      (u.state === "available" ? Button({ label: t("Install update & restart"), variant: "primary", action: "install-update", iconName: "download" }) : ""),
  });
  return pageTitle(t("Updates"), t("RUSTAMP updates itself from GitHub Releases. Updates are signed and verified before they are installed.")) + `<div class="grid-2">${body}${Card({ title: t("How updating works"), iconName: "shield", text: t("Installing stops your local sites, replaces the app and restarts it. Your sites, certificates and settings are kept.") })}</div>`;
}

function settingsPage() {
  const st = state.status;
  const info = st ? `${t("Version {v}", { v: st.version })}\ndata   ${st.data_dir}\nCA     ${st.ca_path}\nHTTP   :${st.http_port}\nHTTPS  :${st.https_port}\ncontrol :${st.control_port}` : t("Daemon is not running.");
  return pageTitle(t("Settings"), t("One-time setup and environment details.")) +
    `<div class="grid-2">
      ${Card({ iconName: "shield", title: t("Trust the certificate"), text: t("Lets your browser open <code>https://*.local</code> without warnings. The CA is limited to <code>.local</code> names and goes in your user store only."), footer: Button({ label: t("Trust RUSTAMP CA"), variant: "secondary", action: "trust-ca" }) + '<span class="msg" id="msg-trust"></span>' })}
      ${Card({ iconName: "server", title: t("Make *.local resolve"), text: t("Writes one managed block to the Windows hosts file (a backup is made first). Windows will ask for administrator approval."), footer: Button({ label: t("Update hosts file"), variant: "secondary", action: "apply-hosts" }) + '<span class="msg" id="msg-hosts"></span>' })}
    </div>` +
    PageSection({ title: t("Data folder"), subtitle: t("Where RUSTAMP keeps PHP, Node.js, Python and your sites (bin and www)."), body: Card({
      body: `<div class="pick"><input id="root-input" value="${esc(state.php?.root || "")}" spellcheck="false" autocomplete="off">${Button({ label: t("Browse…"), variant: "secondary", action: "root-browse", iconName: "folder" })}${Button({ label: t("Save"), variant: "primary", action: "root-save" })}</div><p class="msg" id="msg-root"></p>`,
      text: esc(t("Moving this does not move existing files. Builds already installed stay where they are until you copy them.")) }) }) +
    PageSection({ title: t("Ports"), subtitle: t("The ports RUSTAMP's web gateway listens on. 80 and 443 give clean addresses like https://site.local, but only if no other program (LocalWP, IIS, Skype…) is using them."), body: Card({
      body: `<div class="ports-form"><label class="field"><span>HTTP</span><input id="port-http" type="number" min="1" max="65535" value="${esc(st?.http_port ?? "")}"></label>
        <label class="field"><span>HTTPS</span><input id="port-https" type="number" min="1" max="65535" value="${esc(st?.https_port ?? "")}"></label>
        <label class="field"><span>${esc(t("Database (MySQL/MariaDB)"))}</span><input id="port-db" type="number" min="1" max="65535" value="${esc(state.dbPort ?? 3306)}"></label></div>
        <div class="ports-form__acts">${Button({ label: t("Use 80 / 443"), variant: "secondary", action: "ports-preset", arg: "80,443" })}${Button({ label: t("Use 8081 / 8444"), variant: "secondary", action: "ports-preset", arg: "8081,8444" })}${Button({ label: t("Database 3306"), variant: "secondary", action: "ports-db", arg: "3306" })}${Button({ label: t("Check"), variant: "secondary", action: "ports-check", iconName: "search", id: "ports-check-btn" })}${Button({ label: t("Save"), variant: "primary", action: "ports-save", id: "ports-save-btn" })}</div><p class="msg" id="msg-ports"></p>`,
      text: esc(t("Applied right away, no restart. Your sites' addresses change with the ports (https://site.local:8444 becomes https://site.local on 443).")) }) }) +
    PageSection({ title: t("Environment"), body: Card({ body: `<pre class="info">${esc(info)}</pre>` }) }) +
    PageSection({ title: t("Tray"), body: Card({ text: t("Closing the window keeps RUSTAMP running in the system tray so your sites stay up. Right-click the tray icon to quit for real.") }) });
}

const PAGES = { dashboard, sites: sitesPage, ports: portsPage, server: serverPage, php: () => phpPage(pageTitle), databases: () => databasesPage(pageTitle), mysql: mysqlPage, mariadb: mariadbPage, node: nodePage, python: pythonPage, logs: () => logsPage(pageTitle, sites()), cron: () => cronPage(pageTitle), composer: () => composerPage(pageTitle), mail: () => mailPage(pageTitle), mcp: () => mcpPage(pageTitle), updates: updatesPage, settings: settingsPage };

/* ---------- actions ---------- */
// Spinner on a button without re-rendering the page (the inputs keep what was typed). Returns the undo function.
function busyBtn(id) {
  const b = $(id); if (!b) return () => {};
  const html = b.innerHTML; b.disabled = true; b.classList.add("is-loading"); b.insertAdjacentHTML("afterbegin", '<i class="spin" aria-hidden="true"></i>');
  return () => { const x = $(id); if (x) { x.disabled = false; x.classList.remove("is-loading"); x.innerHTML = html; } };
}

async function checkPorts(show) {
  const out = [];
  const done = busyBtn("ports-check-btn");
  try {
    for (const [label, id] of [["HTTP", "port-http"], ["HTTPS", "port-https"], [t("Database"), "port-db"]]) {
      const port = Number($(id).value);
      if (!(port >= 1 && port <= 65535)) { out.push(t("{l}: not a valid port", { l: label })); continue; }
      const r = await api("POST", "/api/settings/port-check", { port });
      out.push(r.free ? t("{l} {p}: free", { l: label, p: port }) : t("{l} {p}: in use by {w}", { l: label, p: port, w: (r.holders || []).join(", ") || t("another program") }));
    }
  } catch (e) { out.push(String(e)); }
  done();
  setMsg("msg-ports", out.join("  ·  "), !out.some((x) => /in use|not a valid/.test(x)));
}

function setMsg(id, text, ok) { const el = $(id); if (el) { el.textContent = text; el.className = "msg " + (ok ? "ok" : "err"); } }

const ACTIONS = {
  "res-details": () => showModal({ title: t("Resource usage"), body: resPanel(), wide: true }),
  nav: (a) => go(a),
  "nav-toggle": (a) => { state.navOpen.has(a) ? state.navOpen.delete(a) : state.navOpen.add(a); renderChrome(); },
  refresh: () => refresh(true),
  "close-modal": () => closeModal(),
  "site-expand": (a) => { const open = !state.openSites.has(a); open ? state.openSites.add(a) : state.openSites.delete(a); saveSitesUi(); siteFx.opening = open ? a : ""; renderPage(true); siteFx.opening = ""; },
  "site-expand-all": () => { filteredSites().forEach((x) => state.openSites.add(x.domain)); saveSitesUi(); renderPage(true); },
  "site-collapse-all": () => { filteredSites().forEach((x) => state.openSites.delete(x.domain)); saveSitesUi(); renderPage(true); },
  "site-tab": (a) => { const i = a.lastIndexOf("|"); state.siteTabs[a.slice(0, i)] = a.slice(i + 1); state.openSites.add(a.slice(0, i)); renderPage(true); if (a.slice(i + 1) === "php") { const x = sites().find((s) => s.domain === a.slice(0, i)); if (x) loadSitePhp(x); } },
  "site-view": (a) => { state.siteView = a === "grid" ? "grid" : "list"; saveSitesUi(); renderPage(true); },
  "site-copy": async (a) => { try { await navigator.clipboard.writeText(a); toast(t("Copied")); } catch { toast(t("Could not copy"), "bad"); } },
  theme: () => { setTheme(getTheme() === "light" ? "dark" : "light"); $("topbar").innerHTML = ""; render(true); },
  "site-filter": (a) => { state.siteFilter = a; renderPage(true); },
  "port-filter": (a) => { state.portFilter = a; renderPage(true); },
  "site-open": async (a) => { try { await invoke("open_site", { url: a }); } catch (e) { toast(String(e), "bad"); } },
  "site-server": async (a) => {
    const i = a.indexOf("|"), domain = a.slice(0, i), server = a.slice(i + 1);
    const name = server === "gateway" ? "RUSTAMP gateway" : server === "nginx" ? "Nginx" : "Apache";
    const r = await withProgress({ title: t("Switching {d} to {s}", { d: domain, s: name }), steps: [{ id: "sw", label: t("Switch the web server") }, { id: "ld", label: t("Reload the site list") }] }, async (p) => {
      p.start("sw"); await api("POST", `/api/sites/${domain}/server`, { server }); p.done("sw");
      p.start("ld"); await refresh(true); p.done("ld");
    });
    if (r.ok) toast(t("{d} now uses {s}", { d: domain, s: name }));
  },
  "site-remove": async (a) => {
    let plan;
    try { plan = await api("GET", `/api/sites/${a}/remove-plan`); } catch (e) { toast(String(e), "bad"); return; }
    const choice = await removeSiteDialog(a, plan);
    if (!choice) return;
    const steps = [{ id: "site", label: t("Remove the site from RUSTAMP") }];
    if (choice.files) steps.push({ id: "files", label: t("Delete the project folder") });
    if (choice.database) steps.push({ id: "db", label: t("Delete the database") });
    steps.push({ id: "hosts", label: t("Clean up the hosts file") }, { id: "list", label: t("Refresh the site list") });
    const res = await withProgress({ title: t("Removing {d}", { d: a }), steps, delay: 0 }, async (p) => {
      // one request does all of these, so they are all "in progress" until it answers
      for (const s of steps.slice(0, steps.length - 2)) p.start(s.id);
      const r = await api("POST", `/api/sites/${a}/remove`, choice);
      p.done("site");
      if (choice.files) { r.removed_files ? p.done("files") : p.warn("files", t("not deleted")); }
      if (choice.database) { r.dropped_database ? p.done("db", r.dropped_database) : p.warn("db", t("not deleted")); }
      (r.warnings || []).forEach((w) => toast(w, "warn"));
      p.start("hosts");
      const h = await syncHosts();
      if (h.ok) p.done("hosts"); else p.warn("hosts", t("The hosts file was not updated: {e}", { e: h.msg }));
      p.start("list"); await refresh(true); p.done("list");
      return r;
    });
    if (res.ok) {
      const r = res.value, parts = [t("{d} removed", { d: a })];
      if (r.removed_files) parts.push(t("project folder deleted"));
      if (r.dropped_database) parts.push(t("database {n} deleted", { n: r.dropped_database }));
      toast(parts.join(" · "));
    }
  },
  "ports-refresh": () => loadPorts(true),
  "port-inspect": (a) => { const r = findPort(a); if (r) inspectPort(r); },
  "port-diagnose": (a) => { const r = findPort(a); if (r) diagnosePort(r); },
  "trust-ca": async () => {
    const r = await withProgress({ title: t("Trusting the RUSTAMP certificate"), subtitle: t("Windows may ask you to confirm."), steps: [{ id: "ca", label: t("Add the RUSTAMP CA to Windows") }] }, async (p) => { p.start("ca"); const m = await invoke("trust_ca"); p.done("ca"); return m; });
    if (r.ok) { setMsg("msg-trust", r.value, true); toast(r.value); } else setMsg("msg-trust", r.error, false);
  },
  "apply-hosts": async () => {
    const r = await withProgress({ title: t("Updating the hosts file"), subtitle: t("Windows may ask you to confirm."), steps: [{ id: "h", label: t("Write the site names to the hosts file") }] }, async (p) => { p.start("h"); const m = await invoke("apply_hosts"); p.done("h"); return m; });
    if (r.ok) { setMsg("msg-hosts", r.value, true); toast(r.value); } else setMsg("msg-hosts", r.error, false);
  },
  "restart-all": async () => {
    const r = await withProgress({ title: t("Restarting everything"), subtitle: t("PHP, the web servers and the database server start again. Running sites come back in a few seconds."), steps: [{ id: "r", label: t("Restart PHP, web servers and database") }] }, async (p) => { p.start("r"); const v = await api("POST", "/api/services/restart"); p.done("r"); return v; });
    if (r.ok) { toast(r.value?.database === "failed" ? t("Restarted, but the database server did not start: see Logs") : t("Everything restarted"), r.value?.database === "failed" ? "warn" : "ok"); await refresh(true); }
  },
  "check-update": () => checkUpdate(false),
  "install-update": () => installUpdate(),
  lang: (a) => { setLang(a); $("topbar").innerHTML = ""; render(true); },
  "root-browse": async () => { try { const p = await invoke("pick_folder"); if (p) $("root-input").value = p; } catch (e) { toast(String(e), "bad"); } },
  "root-save": async () => {
    const r = await withProgress({ title: t("Changing the data folder"), steps: [{ id: "s", label: t("Save and restart the services") }, { id: "p", label: t("Reload PHP versions") }] }, async (p) => {
      p.start("s"); await api("PUT", "/api/settings", { data_root: $("root-input").value.trim() }); p.done("s");
      p.start("p"); await loadPhp(); p.done("p");
    });
    if (r.ok) { setMsg("msg-root", t("Saved."), true); toast(t("Data folder saved")); } else setMsg("msg-root", r.error, false);
  },
  "ports-preset": (a) => { const [h, s] = a.split(","); $("port-http").value = h; $("port-https").value = s; setMsg("msg-ports", "", true); },
  "ports-db": (a) => { $("port-db").value = a; setMsg("msg-ports", "", true); },
  "ports-check": async () => { await checkPorts(true); },
  "ports-save": async () => {
    const http = Number($("port-http").value), https = Number($("port-https").value);
    const db = Number($("port-db").value);
    const res = await withProgress({ title: t("Saving the ports"), steps: [{ id: "s", label: t("Apply the new ports and restart the services") }, { id: "l", label: t("Reload the site list") }] }, async (p) => {
      p.start("s"); const r = await api("PUT", "/api/settings", { http_port: http, https_port: https, db_port: db }); state.dbPort = r.db_port; p.done("s");
      p.start("l"); await refresh(true); loadDb(); p.done("l");
      return r;
    });
    if (res.ok) { toast(t("Ports saved: HTTP {h}, HTTPS {s}, database {d}", { h: http, s: https, d: res.value.db_port })); setMsg("msg-ports", t("Saved."), true); }
    else setMsg("msg-ports", res.error, false);
  },
  x: () => {},
  ...PHP_ACTIONS,
  ...SITEPHP_ACTIONS,
  ...PREVIEW_ACTIONS,
  ...LOGS_ACTIONS,
  ...MCP_ACTIONS, ...BACKUP_ACTIONS, ...CRON_ACTIONS, ...MAIL_ACTIONS, ...COMPOSER_ACTIONS,
  ...STACK_ACTIONS,
  ...WIZ_ACTIONS,
  ...DB_ACTIONS,
};

document.addEventListener("click", (e) => {
  const nav = e.target.closest("[data-nav]");
  if (nav) { go(nav.dataset.nav); return; }
  const el = e.target.closest("[data-action]");
  if (el && !el.disabled) { const f = ACTIONS[el.dataset.action]; if (f) f(el.dataset.arg ?? ""); }
});

document.addEventListener("input", (e) => {
  const id = e.target.id;
  if (id === "gsearch") { state.query = e.target.value; if (state.page !== "sites") { go("sites", false); } else renderPage(true); }
  else if (id === "site-sort") { state.siteSort = e.target.value; saveSitesUi(); renderPage(true); }
  else if (id === "site-q") { state.query = e.target.value; $("gsearch").value = state.query; renderPage(true); }
  else if (id === "port-q") { state.portQuery = e.target.value; renderPage(true); }
  else if (logsInput(e)) { /* handled */ }
  else if (wizInput(e)) { /* handled */ }
  else if (phpInput(e) || sitePhpInput(e)) { /* handled */ }
});
document.addEventListener("submit", (e) => { wizSubmitEvent(e); });
document.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { e.preventDefault(); $("gsearch")?.focus(); }
});

function go(page, focusPage = true) {
  if (state.page === "logs" && page !== "logs") stopLogs();
  state.page = page;
  if (page === "logs") startLogs();
  if (page === "mcp") loadMcp();
  if (page === "cron") loadCron();
  if (page === "composer") { loadComposer(); if (!appsNav().length) loadDb(); }
  if (page === "mail") loadMail();
  if (page === "dashboard") loadDash().then(() => renderPage(false));
  for (const n of NAV) if (n.children?.some((c) => c.id === page)) state.navOpen.add(n.id);
  if (String(page).startsWith("app:") || page === "composer") state.navOpen.add("apps"); // open the group that holds the page
  render(true);
  if (page === "ports") loadPorts();
  if (page === "php") { loadPhp(); loadReleases(); }
  if (["node", "python", "settings", "server", "mysql", "mariadb"].includes(page)) loadPhp();
  if (page === "server") { loadStack("apache"); loadStack("nginx"); loadDb(); }
  if (page === "databases") loadDb();
  if (page === "sites") loadPhp();
  if (page.startsWith("app:")) { loadDb(); loadPhp(); }
  if (page === "settings") api("GET", "/api/settings").then((r) => { state.dbPort = r.db_port; renderPage(false); }).catch(() => {});
  if (page === "mysql") { loadStack("mysql"); loadDb(); }
  if (page === "mariadb") { loadStack("mariadb"); loadDb(); }
  if (page === "node") loadStack("nodejs");
  if (page === "python") loadStack("python");
  if (["mysql", "mariadb"].includes(page) && !state.ports) loadPorts();
  if (focusPage) $("main").scrollTop = 0;
}

/* ---------- data ---------- */
async function loadPorts(manual = true) {
  try {
    const [p, d] = await Promise.all([invoke("ports"), invoke("doctor")]);
    state.ports = p.ports || []; state.doctor = d.ports || [];
  } catch (e) { state.ports = state.ports || []; if (manual) toast(String(e), "bad"); }
  if (["ports", "mysql", "mariadb"].includes(state.page)) renderPage(manual); // polling never replaces an open menu
}
// Like Laragon: while the daemon is still bringing up the database and mail, nothing else can be used. A blocking card
// says so, and the status is polled faster until everything is up.
let bootTimer = null;
function syncBootGate() {
  const on = state.daemon === "up" && !!state.status?.starting;
  let el = $("boot-gate");
  if (on && !el) {
    el = document.createElement("div");
    el.id = "boot-gate";
    el.className = "ov";
    el.setAttribute("role", "alertdialog");
    el.setAttribute("aria-live", "polite");
    el.setAttribute("aria-label", t("Starting services…"));
    el.innerHTML = `<div class="ov__card"><div class="ov__head"><div class="ov__badge"><span class="spin" aria-hidden="true"></span></div><div><h2 class="ov__title">${esc(t("Starting services…"))}</h2><p class="subtle">${esc(t("The web server, PHP and the database are starting. You can use RUSTAMP in a few seconds."))}</p></div></div></div>`;
    document.body.appendChild(el);
  } else if (!on && el) el.remove();
  if (on && !bootTimer) bootTimer = setInterval(() => refresh(false), 1200);
  else if (!on && bootTimer) { clearInterval(bootTimer); bootTimer = null; loadDb(); }
}
async function refresh(force = false) {
  try {
    state.status = await invoke("status");
    state.daemon = "up";
  } catch (e) { state.daemon = "down"; state.daemonMsg = String(e); }
  syncBootGate();
  render(force);
  if (state.page === "ports" && !force) loadPorts(false);
  if (state.page === "php" && (!force || phpBusy())) loadPhp(false);
}

async function boot() {
  initTheme();
  $("app").innerHTML = AppShell();
  initOverlays();
  render(true);
  try { state.version = await invoke("app_version"); } catch { /* shown as … */ }
  try {
    const r = await invoke("ensure_daemon");
    state.daemonMsg = r === "started" ? t("Daemon started") : t("Daemon running");
  } catch (e) { state.daemon = "down"; state.daemonMsg = String(e); toast(String(e), "bad"); }
  await refresh(true);
  // The CA that signs the sites must be trusted by Windows or every https://*.local page shows a certificate error.
  // Check at every start (a new CA, or a new PC user, needs it again) and install it when missing: no button to hunt for.
  if (state.daemon !== "down") invoke("ensure_trust").then((r) => { if (r === "added") toast(t("Certificate trusted: https sites open without warnings. Restart your browser if it still complains.")); }).catch((e) => toast(t("Could not trust the certificate: {e}", { e: String(e) }), "bad"));
  loadPhp();
  loadDb(); // also fills the Apps menu
  setInterval(() => refresh(false), 4000);
  setInterval(() => { if (state.daemon === "up") loadRes().then(() => { const m = $("resmeter"); if (m) m.innerHTML = resMeter(); }); }, 2000);
  setInterval(() => { if (state.page === "dashboard") loadDash().then(() => renderPage(false)); }, 5000);
  setInterval(() => { if (state.page === "php" && phpBusy()) loadPhp(false); }, 1000);
  setInterval(() => { if (["server", "node", "python", "mysql", "mariadb"].includes(state.page)) stackBusy().forEach((k) => loadStack(k)); }, 1000);
  setTimeout(() => checkUpdate(true), 2500);
}

/* ---------- updates ---------- */
async function checkUpdate(silent) {
  const u = state.update;
  if (u.state === "installing") return;
  u.state = "checking"; u.msg = ""; if (!silent) renderPage(true);
  try {
    const updater = window.__TAURI__.updater;
    if (!updater) throw new Error("updater not available in this build");
    const r = await updater.check();
    if (!r) { Object.assign(u, { state: "uptodate", msg: silent ? "" : t("You are on the latest version.") }); state.pending = null; }
    else { state.pending = r; Object.assign(u, { state: "available", version: r.version, notes: r.body || "", msg: t("Version {v} is available.", { v: r.version }) }); }
  } catch (e) { Object.assign(u, { state: silent ? "unchecked" : "error", msg: silent ? "" : t("Could not check for updates: {e}", { e: String(e) }) }); }
  render(true);
}

async function installUpdate() {
  if (!state.pending) return;
  if (!(await confirmDialog({ title: t("Install update?"), text: t("RUSTAMP will stop your local sites, install the update and restart. Continue?"), confirmLabel: t("Install & restart") }))) return;
  const u = state.update;
  try {
    Object.assign(u, { state: "installing", msg: t("Stopping the daemon…") }); renderPage(true);
    await invoke("stop_daemon");
    u.msg = t("Downloading and installing…"); renderPage(true);
    await state.pending.downloadAndInstall();
    await window.__TAURI__.process.relaunch();
  } catch (e) {
    Object.assign(u, { state: "error", msg: t("Update failed: {e}", { e: String(e) }) }); render(true);
    try { await invoke("ensure_daemon"); } catch { /* sites stay down until the app is reopened */ }
  }
}

ctx.state = state;
ctx.rerender = () => renderPage(true);
ctx.go = (p) => go(p);
ctx.chrome = () => renderChrome();
ctx.refresh = (force) => refresh(force);

boot();
