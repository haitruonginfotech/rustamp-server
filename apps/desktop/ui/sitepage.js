// Website list: every site is an expandable card, a small control panel of its own.
// Only real data and implemented actions are shown; nothing here is a placeholder.
import { esc, icon, StatusPill, Chips, Badge } from "./components.js";
import { t } from "./i18n.js";
import { sitePhpPane } from "./sitephp.js";

const tail = (p) => String(p || "").replace(/[\\/]+$/, "").split(/[\\/]/).pop();
export const siteStatus = (x) => (x.error ? "error" : x.running ? "running" : "stopped");
const kindName = (x) => ({ php: "PHP", static: t("Static"), proxy: t("Proxy"), app: t("App") }[x.kind] || x.kind);
const APP_ICON = { wordpress: "wordpress", laravel: "laravel", nodejs: "node", python: "terminal", php: "code", proxy: "proxy", static: "sites", app: "node", opencart: "sites" };
const APP_NAME = { wordpress: "WordPress", laravel: "Laravel", nodejs: "Node.js", python: "Python", opencart: "OpenCart", php: "PHP", static: "", proxy: "", app: "" };
const siteIcon = (x) => APP_ICON[x.app || x.kind] || "sites";
export const phpVersion = (x) => (String(x.php_dir || "").match(/(\d+\.\d+(?:\.\d+)?)/) || [])[1] || "";
const techOf = (x) => (x.kind === "php" ? "php" : x.app === "nodejs" || x.kind === "app" ? "node" : x.app === "python" ? "python" : "web");
const hostOf = (x) => String(x.domain);
const serverLabel = (x) => (x.server === "apache" ? "Apache" : x.server === "nginx" ? "Nginx" : t("Built-in (FastCGI)"));

const pill = (x) => StatusPill({ tone: x.error ? "bad" : x.running ? "live" : "neutral", value: x.error ? t("Error") : x.running ? t("Running") : t("Stopped"), title: x.error || "" });

/** Value with a copy button; long values truncate and keep the full text in the tooltip. */
const copyable = (text, { mono = false } = {}) =>
  `<span class="cv"><span class="cv__v${mono ? " mono" : ""}" title="${esc(text)}">${esc(text)}</span><button type="button" class="cv__b" data-action="site-copy" data-arg="${esc(text)}" title="${esc(t("Copy"))}" aria-label="${esc(t("Copy"))}">${icon("copy", 14)}</button></span>`;
const row = (k, v) => `<div class="kv2"><span>${esc(k)}</span><div>${v}</div></div>`;
const tile = ({ iconName, title, action, arg = "", tech = "neutral" }) =>
  `<button type="button" class="mtool mtool--${tech}" data-action="${esc(action)}" data-arg="${esc(arg)}">${icon(iconName, 18)}<span>${esc(title)}</span></button>`;
const btn = ({ iconName, title, action, arg = "", primary = false }) =>
  `<button type="button" class="act${primary ? " act--primary" : ""}" data-action="${esc(action)}" data-arg="${esc(arg)}">${icon(iconName, 16)}<span>${esc(title)}</span></button>`;

const TABS = (x) => [
  { id: "overview", label: t("Overview") },
  { id: "runtime", label: t("Runtime") },
  ...(x.kind === "php" ? [{ id: "php", label: "PHP" }] : []),
  ...(x.kind === "php" ? [{ id: "database", label: t("Database") }] : []),
  { id: "ssl", label: "SSL" },
];

function toolbar(x) {
  const wp = x.app === "wordpress";
  return `<div class="stoolbar">${btn({ iconName: "external", title: t("Open Website"), action: "site-open", arg: x.url, primary: true })}
    ${wp ? btn({ iconName: "wordpress", title: "WP Admin", action: "wp-login", arg: x.domain }) : ""}
    ${x.root ? btn({ iconName: "folder", title: t("Open Folder"), action: "open-folder", arg: x.root }) : ""}
    <button type="button" class="act act--danger" data-action="site-remove" data-arg="${esc(x.domain)}">${icon("x", 16)}<span>${esc(t("Remove site"))}</span></button></div>`;
}

function infoPanel(x) {
  const rows = [
    row(t("Local domain"), copyable(hostOf(x))),
    ...(x.root ? [row(t("Document root"), copyable(x.root, { mono: true }))] : []),
    row(t("Application"), esc(APP_NAME[x.app] || kindName(x))),
    row(t("Project"), esc(tail(x.root) || hostOf(x).replace(/\.(local|test)$/, ""))),
  ];
  return `<section class="spanel"><h4>${icon("sites", 15)}${esc(t("Site information"))}</h4>${rows.join("")}</section>`;
}

function envPanel(x, ui) {
  const web = x.kind === "php" || x.kind === "static";
  const rows = [
    ...(web ? [row(t("Web server"), `<span class="vtxt vtxt--web">${esc(serverLabel(x))}</span>`)] : []),
    ...(x.kind === "php" ? [row("PHP", `<span class="vtxt vtxt--php" title="${esc(tail(x.php_dir))}">${esc(phpVersion(x) || tail(x.php_dir))}</span>`)] : []),
    ...(x.database ? [row(t("Database"), `<span class="vtxt vtxt--db">${esc(x.database)}</span>`)] : []),
    row("HTTPS", String(x.url).startsWith("https") ? `<span class="vtxt vtxt--sec">${esc(t("Enabled"))}</span>` : `<span class="vtxt">${esc(t("Off"))}</span>`),
    ...(x.kind === "proxy" || x.kind === "app" ? [row(t("App port"), `<span class="mono">${esc(String(x.port))}</span>`)] : []),
    row(t("Gateway"), `<span>RUSTAMP Gateway <span class="subtle mono">· HTTP ${esc(String(ui.http ?? "—"))} / HTTPS ${esc(String(ui.https ?? "—"))}</span></span>`),
  ];
  return `<section class="spanel"><h4>${icon("server", 15)}${esc(t("Environment"))}</h4>${rows.join("")}</section>`;
}

function tools(x) {
  const php = x.kind === "php";
  const list = [
    ...(php ? [tile({ iconName: "databases", title: "phpMyAdmin", action: "site-db", arg: x.domain, tech: "db" })] : []),
    ...(php ? [tile({ iconName: "runtimes", title: t("PHP Settings"), action: "site-tab", arg: x.domain + "|php", tech: "php" })] : []),
    ...(php && x.app !== "wordpress" ? [tile({ iconName: "wordpress", title: t("Install WordPress"), action: "wp-open", arg: x.domain, tech: "wordpress" })] : []),
    tile({ iconName: "shield", title: t("SSL Certificates"), action: "nav", arg: "settings", tech: "ssl" }),
  ];
  return `<section class="smgmt"><h4>${esc(t("Management tools"))}</h4><div class="mtools">${list.join("")}</div></section>`;
}

function runtimeTab(x, ui) {
  const web = x.kind === "php" || x.kind === "static";
  const cur = x.domain + "|" + (x.server || "gateway");
  const rows = [
    ...(x.kind === "php" ? [row("PHP", `<span class="vtxt vtxt--php">${esc(phpVersion(x) || "—")}</span>`), row(t("Runtime package"), copyable(tail(x.php_dir), { mono: true }))] : [row(t("Type"), esc(kindName(x)))]),
    ...(x.kind === "proxy" || x.kind === "app" ? [row(t("App port"), `<span class="mono">${esc(String(x.port))}</span>`)] : []),
    row(t("Gateway"), `<span>RUSTAMP Gateway <span class="subtle mono">· HTTP ${esc(String(ui.http ?? "—"))} / HTTPS ${esc(String(ui.https ?? "—"))}</span></span>`),
  ];
  const server = web ? `<section class="spanel"><h4>${icon("server", 15)}${esc(t("Backend web server"))}</h4>
    <p class="subtle sp-note">${esc(t("The gateway always receives the request. It hands it to the backend you pick, or runs PHP itself in built-in mode."))}</p>
    ${Chips({ active: cur, action: "site-server", items: [{ id: x.domain + "|apache", label: "Apache" }, { id: x.domain + "|nginx", label: "Nginx" }, { id: x.domain + "|gateway", label: t("Built-in (FastCGI)") }] })}</section>` : "";
  const php = x.kind === "php" ? `<div class="sp-actions">${btn({ iconName: "runtimes", title: t("PHP Settings"), action: "site-tab", arg: x.domain + "|php" })}</div>` : "";
  return `<div class="scols"><section class="spanel"><h4>${icon("runtimes", 15)}${esc(t("Runtime"))}</h4>${rows.join("")}${php}</section>${server}</div>`;
}

function databaseTab(x) {
  const rows = x.database
    ? [row(t("Database"), copyable(x.database)), row(t("Host"), copyable("127.0.0.1", { mono: true })), row(t("Password"), `<span class="subtle">${esc(t("Hidden. Use phpMyAdmin to sign in."))}</span>`)]
    : [`<p class="subtle">${esc(t("No database detected for this site."))}</p>`];
  return `<div class="scols"><section class="spanel"><h4>${icon("databases", 15)}${esc(t("Database"))}</h4>${rows.join("")}
    <div class="sp-actions">${btn({ iconName: "databases", title: "phpMyAdmin", action: "site-db", arg: x.domain })}${btn({ iconName: "databases", title: t("Manage Databases"), action: "nav", arg: "databases" })}</div></section></div>`;
}

function sslTab(x) {
  const https = String(x.url).startsWith("https");
  return `<div class="scols"><section class="spanel"><h4>${icon("shield", 15)}SSL</h4>
    ${row("HTTPS", https ? `<span class="vtxt vtxt--sec">${esc(t("Enabled"))}</span>` : esc(t("Off")))}
    ${row(t("Issued by"), esc(t("RUSTAMP local CA")))}
    ${row(t("Valid for"), copyable(hostOf(x), { mono: true }))}
    <p class="subtle sp-note">${esc(t("Trust the RUSTAMP certificate once and every site opens without warnings."))}</p>
    <div class="sp-actions">${btn({ iconName: "shield", title: t("Certificate settings"), action: "nav", arg: "settings" })}</div></section></div>`;
}

function body(x, ui) {
  const tab = TABS(x).some((q) => q.id === ui.tab(x.domain)) ? ui.tab(x.domain) : "overview";
  const tabs = `<div class="stabs" role="tablist">${TABS(x).map((q) => `<button type="button" role="tab" aria-selected="${q.id === tab}" class="${q.id === tab ? "is-active" : ""}" data-action="site-tab" data-arg="${esc(x.domain + "|" + q.id)}">${esc(q.label)}</button>`).join("")}</div>`;
  const pane = tab === "php" ? sitePhpPane(x) : tab === "runtime" ? runtimeTab(x, ui) : tab === "database" ? databaseTab(x) : tab === "ssl" ? sslTab(x) : `<div class="scols">${infoPanel(x)}${envPanel(x, ui)}</div>${tools(x)}`;
  return `<div class="sitecard__body">${toolbar(x)}${tabs}<div class="spane" role="tabpanel">${pane}</div>${x.error ? `<p class="warn-text serr">${icon("alert", 15)} ${esc(x.error)}</p>` : ""}</div>`;
}

/** rows: sites; open: Set of expanded domains; menu(x): the "..." menu; ui: { tab(domain), http, https, view }. */
export function siteCards(rows, open, menu, ui) {
  return `<div class="sitecards sitecards--${esc(ui.view || "list")}">${rows.map((x) => {
    const on = open.has(x.domain);
    const app = x.app || x.kind;
    const ver = phpVersion(x);
    const sub = APP_NAME[x.app] && x.app !== "php" ? APP_NAME[x.app] : "";
    return `<article class="sitecard${on ? " is-open" : ""} is-${siteStatus(x)}">
      <div class="sitecard__head">
        <button type="button" class="sitecard__toggle" data-action="site-expand" data-arg="${esc(x.domain)}" aria-expanded="${on}" title="${esc(on ? t("Collapse") : t("Expand"))}">
          <span class="sitecard__icon sitecard__icon--${esc(app)}">${icon(siteIcon(x), 22)}<i class="nav__dot nav__dot--${siteStatus(x)}"></i></span>
          <span class="sitecard__name"><b title="${esc(x.domain)}">${esc(String(x.domain).replace(/\.(local|test)$/, ""))}</b>${sub ? `<em>${esc(sub)}</em>` : ""}</span>
        </button>
        <button type="button" class="sitecard__domain" data-action="site-open" data-arg="${esc(x.url)}" title="${esc(x.url)}"><span>${esc(x.url.replace(/^https?:\/\//, "").replace(/:\d+$/, ""))}</span>${icon("external", 12)}</button>
        <span class="sitecard__badges">${x.kind === "php" && ver ? Badge({ tone: "php", label: `PHP ${ver}`, title: tail(x.php_dir) }) : x.kind !== "php" ? Badge({ tone: techOf(x), label: kindName(x) }) : ""}</span>
        ${pill(x)}
        <div class="sitecard__actions"><button type="button" class="icon-btn" data-action="site-open" data-arg="${esc(x.url)}" title="${esc(t("Open Website"))}" aria-label="${esc(t("Open Website"))}">${icon("external", 16)}</button><button type="button" class="icon-btn sitecard__chev" data-action="site-expand" data-arg="${esc(x.domain)}" aria-label="${esc(on ? t("Collapse") : t("Expand"))}" aria-expanded="${on}">${icon("chevron", 16)}</button></div>
      </div>${on ? body(x, ui) : ""}</article>`;
  }).join("")}</div>`;
}
