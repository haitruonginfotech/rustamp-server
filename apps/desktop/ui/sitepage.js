// Website list: every site is an expandable card, a small control panel of its own.
// Only real data and implemented actions are shown; nothing here is a placeholder.
import { esc, icon, StatusPill, Chips, Badge } from "./components.js";
import { t } from "./i18n.js";
import { sitePhpPane } from "./sitephp.js";
import { backupsPanel } from "./backuppanel.js";
import { cronSitePanel } from "./cronpage.js";
import { mailSitePanel } from "./mailpage.js";
import { previewPanel, phpChooser, diskChip, faviconOf } from "./sitepreview.js";

const tail = (p) => String(p || "").replace(/[\\/]+$/, "").split(/[\\/]/).pop();
export const siteStatus = (x) => (x.error ? "error" : x.running && !x.stopped ? "running" : "stopped");
const kindName = (x) => ({ php: "PHP", static: t("Static"), proxy: t("Proxy"), app: t("App") }[x.kind] || x.kind);
const APP_ICON = { wordpress: "wordpress", laravel: "laravel", codeigniter: "codeigniter", nodejs: "node", python: "terminal", php: "php", proxy: "proxy", static: "sites", app: "node", opencart: "sites" };
const APP_NAME = { wordpress: "WordPress", laravel: "Laravel", codeigniter: "CodeIgniter", nodejs: "Node.js", python: "Python", opencart: "OpenCart", php: "PHP", static: "", proxy: "", app: "" };
const siteIcon = (x) => APP_ICON[x.app || x.kind] || "sites";
export const phpVersion = (x) => (String(x.php_dir || "").match(/(\d+\.\d+(?:\.\d+)?)/) || [])[1] || "";
const techOf = (x) => (x.kind === "php" ? "php" : x.app === "nodejs" || x.kind === "app" ? "node" : x.app === "python" ? "python" : "web");
const hostOf = (x) => String(x.domain);
const serverLabel = (x) => (x.server === "apache" ? "Apache" : x.server === "nginx" ? "Nginx" : t("Built-in (FastCGI)"));

const pill = (x) => StatusPill({ tone: x.error ? "bad" : x.running && !x.stopped ? "live" : "neutral", value: x.error ? t("Error") : x.stopped ? t("Stopped") : x.running ? t("Running") : t("Stopped"), title: x.error || "" });

/** On/off switch with its state next to it. Proxy sites run nothing of ours, so they only show the state. */
const power = (x) => {
  const err = !!x.error, on = !x.stopped && (x.running || err);
  const label = err ? t("Error") : x.stopped ? t("Stopped") : x.running ? t("Running") : t("Stopped");
  if (x.kind === "proxy") return pill(x);
  return `<button type="button" class="swrow swrow--site${on ? " is-on" : ""}${err ? " is-err" : ""}" role="switch" aria-checked="${on}" data-action="site-power" data-arg="${esc(x.domain + "|" + (x.stopped ? "on" : "off"))}" title="${esc(err ? x.error : on ? t("Stop site") : t("Start site"))}"><span class="sw"></span><span class="swrow__t">${esc(label)}</span></button>`;
};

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
  ...(x.kind !== "proxy" ? [{ id: "cron", label: "Cron" }] : []),
  ...(x.kind === "php" ? [{ id: "mail", label: t("Mail") }] : []),
  { id: "ssl", label: "SSL" },
];

function toolbar(x) {
  const wp = x.app === "wordpress";
  return `<div class="stoolbar">${btn({ iconName: "external", title: t("Open Website"), action: "site-open", arg: x.url, primary: true })}
    ${wp ? btn({ iconName: "wordpress", title: "WP Admin", action: "wp-login", arg: x.domain }) : ""}
    ${x.kind !== "proxy" ? btn({ iconName: x.stopped ? "play" : "stopsq", title: x.stopped ? t("Start site") : t("Stop site"), action: "site-power", arg: x.domain + "|" + (x.stopped ? "on" : "off") }) : ""}
    ${x.root ? btn({ iconName: "folder", title: t("Open Folder"), action: "open-folder", arg: projectDir(x.root) }) : ""}</div>`;
}

/** Left column, under the preview: what kind of site this is and where it lives. */
function siteCard(x) {
  const app = x.app || x.kind;
  const name = tail(projectDir(x.root)) || hostOf(x).replace(/\.(local|test)$/, "");
  const kind = APP_NAME[x.app] && x.app !== "php" ? APP_NAME[x.app] : kindName(x);
  return `<section class="spanel sinfo">
    <div class="sinfo__head"><span class="sitecard__icon sitecard__icon--${esc(app)}">${icon(siteIcon(x), 22)}</span><div><b>${esc(name)}</b><em>${esc(kind)}</em></div></div>
    ${row(t("Domain"), copyable(hostOf(x)))}
    ${x.root ? row(t("Document root"), copyable(x.root, { mono: true })) : ""}
    ${x.root ? row(t("Project folder"), copyable(projectDir(x.root), { mono: true })) : ""}
    <div class="sfoot"><button type="button" class="linkdanger" data-action="site-remove" data-arg="${esc(x.domain)}">${esc(t("Remove this site…"))}</button></div>
  </section>`;
}

const qtile = ({ iconName, title, sub = "", action, arg = "", tech = "neutral" }) =>
  `<button type="button" class="qtile qtile--${tech}" data-action="${esc(action)}" data-arg="${esc(arg)}"><span class="qtile__ic">${icon(iconName, 20)}</span><span class="qtile__t"><b>${esc(title)}</b>${sub ? `<em>${esc(sub)}</em>` : ""}</span></button>`;

/** Right column: icon + text shortcuts. Each one opens the place where that thing is changed. */
function quickGrid(x, ui) {
  const php = x.kind === "php", web = php || x.kind === "static";
  const tab = (id) => ({ action: "site-tab", arg: x.domain + "|" + id });
  const groups = [
    { title: t("Runtime"), items: [
      ...(php ? [qtile({ iconName: "runtimes", title: t("PHP version"), sub: phpVersion(x) ? `PHP ${phpVersion(x)}` : tail(x.php_dir), tech: "php", ...tab("runtime") })] : []),
      ...(web ? [qtile({ iconName: "server", title: t("Web server"), sub: serverLabel(x), tech: "web", ...tab("runtime") })] : []),
      ...(x.kind === "proxy" || x.kind === "app" ? [qtile({ iconName: "server", title: t("App port"), sub: String(x.port), tech: "web", ...tab("runtime") })] : []),
      ...(php ? [qtile({ iconName: "code", title: t("PHP Settings"), sub: t("Extensions, memory, uploads"), tech: "php", ...tab("php") })] : []),
      qtile({ iconName: "ports", title: t("Gateway"), sub: `HTTP ${ui.http ?? "—"} / HTTPS ${ui.https ?? "—"}`, tech: "web", action: "nav", arg: "ports" }),
    ] },
    ...(php ? [{ title: t("Files & Databases"), items: [
      qtile({ iconName: "databases", title: t("Database"), sub: x.database || t("None"), tech: "db", ...tab("database") }),
      qtile({ iconName: "databases", title: "phpMyAdmin", sub: t("Browse tables"), tech: "db", action: "site-db", arg: x.domain }),
      ...(x.root ? [qtile({ iconName: "folder", title: t("Files"), sub: t("Open the project folder"), tech: "neutral", action: "open-folder", arg: projectDir(x.root) })] : []),
    ] }] : x.root ? [{ title: t("Files"), items: [qtile({ iconName: "folder", title: t("Files"), sub: t("Open the project folder"), action: "open-folder", arg: projectDir(x.root) })] }] : []),
    { title: t("Security & Tools"), items: [
      qtile({ iconName: "shield", title: "SSL / HTTPS", sub: String(x.url).startsWith("https") ? t("Enabled") : t("Off"), tech: "ssl", ...tab("ssl") }),
      ...(x.app === "wordpress" ? [qtile({ iconName: "wordpress", title: "WordPress", sub: t("Sign in to the dashboard"), tech: "wordpress", action: "wp-login", arg: x.domain })] : []),
      ...(php && !["wordpress", "laravel", "opencart", "codeigniter"].includes(x.app) ? [qtile({ iconName: "wordpress", title: t("Install WordPress"), sub: t("Into this website folder"), tech: "wordpress", action: "wp-open", arg: x.domain })] : []),
    ] },
  ].filter((g) => g.items.length);
  return `<div class="qgrid">${groups.map((g) => `<section class="qgroup"><h4>${esc(g.title)}</h4><div class="qtiles">${g.items.join("")}</div></section>`).join("")}</div>`;
}

function overviewTab(x, ui) {
  const shot = x.kind === "php" || x.kind === "static" ? previewPanel(x) : "";
  return `<div class="ovgrid"><div class="ovgrid__l">${shot}${siteCard(x)}</div><div class="ovgrid__r">${quickGrid(x, ui)}</div></div>`;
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
  return `<div class="scols"><section class="spanel"><h4>${icon("runtimes", 15)}${esc(t("Runtime"))}</h4>${rows.join("")}${php}</section>${phpChooser(x) || ""}</div>${server ? `<div class="scols">${server}</div>` : ""}`;
}

function databaseTab(x) {
  const rows = x.database
    ? [row(t("Database"), copyable(x.database)), row(t("Host"), copyable("127.0.0.1", { mono: true })), row(t("Password"), `<span class="subtle">${esc(t("Hidden. Use phpMyAdmin to sign in."))}</span>`)]
    : [`<p class="subtle">${esc(t("No database detected for this site."))}</p>`];
  return `<div class="scols"><section class="spanel"><h4>${icon("databases", 15)}${esc(t("Database"))}</h4>${rows.join("")}
    <div class="sp-actions">${btn({ iconName: "databases", title: "phpMyAdmin", action: "site-db", arg: x.domain })}${btn({ iconName: "databases", title: t("Manage Databases"), action: "nav", arg: "databases" })}</div></section>${backupsPanel(x)}</div>`;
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
  const pane = tab === "php" ? sitePhpPane(x) : tab === "runtime" ? runtimeTab(x, ui) : tab === "database" ? databaseTab(x) : tab === "cron" ? cronSitePanel(x) : tab === "mail" ? mailSitePanel(x) : tab === "ssl" ? sslTab(x) : overviewTab(x, ui);
  return `<div class="sitecard__body">${toolbar(x)}${tabs}<div class="spane" role="tabpanel">${pane}</div>${x.error ? `<p class="warn-text serr">${icon("alert", 15)} ${esc(x.error)}</p>` : ""}</div>`;
}

/** rows: sites; open: Set of expanded domains; menu(x): the "..." menu; ui: { tab(domain), http, https, view }. */
/** The project folder: a site served from `<project>\\website`, `<project>\\website\\public` or `<project>\\public` opens the project, so AI / HTML / docs next to it are in view. */
const projectDir = (root) => String(root || "").replace(/[\\/]website[\\/]public[\\/]?$/i, "").replace(/[\\/](website|public)[\\/]?$/i, "") || root;

/** The card being opened right now: only it plays the slide-in, so a refresh of an already open card does not flicker. */
export const fx = { opening: "" };

export function siteCards(rows, open, menu, ui) {
  return `<div class="sitecards sitecards--${esc(ui.view || "list")}">${rows.map((x) => {
    const on = open.has(x.domain);
    const app = x.app || x.kind;
    const ver = phpVersion(x);
    const sub = APP_NAME[x.app] && x.app !== "php" ? APP_NAME[x.app] : "";
    const fav = faviconOf(x);
    return `<article class="sitecard${on ? " is-open" : ""}${on && fx.opening === x.domain ? " is-opening" : ""} is-${siteStatus(x)}">
      <div class="sitecard__head">
        <button type="button" class="sitecard__toggle" data-action="site-expand" data-arg="${esc(x.domain)}" aria-expanded="${on}" title="${esc(on ? t("Collapse") : t("Expand"))}">
          <span class="sitecard__icon sitecard__icon--${esc(app)}${fav ? " has-fav" : ""}">${fav ? `<img src="${fav}" alt="" draggable="false">` : icon(siteIcon(x), 22)}<i class="nav__dot nav__dot--${siteStatus(x)}"></i></span>
          <span class="sitecard__name"><b title="${esc((sub ? sub + " · " : "") + x.url)}">${esc(String(x.url).replace(/^https?:\/\//, "").replace(/:\d+$/, ""))}</b></span>
        </button>
        <span class="sitecard__badges">${x.kind === "php" && ver ? Badge({ tone: "php", label: `PHP ${ver}`, title: tail(x.php_dir) }) : x.kind !== "php" ? Badge({ tone: techOf(x), label: kindName(x) }) : ""}${x.kind === "proxy" || x.kind === "app" ? "" : Badge({ tone: "web", label: x.server === "apache" ? "Apache" : x.server === "nginx" ? "Nginx" : t("Built-in"), title: t("Web server") + ": " + serverLabel(x) })}</span>
        ${diskChip(x)}
        <div class="sitecard__actions">${power(x)}<button type="button" class="icon-btn" data-action="site-open" data-arg="${esc(x.url)}" title="${esc(t("Open Website"))}" aria-label="${esc(t("Open Website"))}">${icon("external", 16)}</button><button type="button" class="icon-btn sitecard__chev" data-action="site-expand" data-arg="${esc(x.domain)}" aria-label="${esc(on ? t("Collapse") : t("Expand"))}" aria-expanded="${on}">${icon("chevron", 16)}</button></div>
      </div>${on ? body(x, ui) : ""}</article>`;
  }).join("")}</div>`;
}
