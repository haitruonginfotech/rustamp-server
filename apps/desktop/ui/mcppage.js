// MCP page: connect AI assistants (Claude, Cursor…) to the local databases without feeding them .sql dumps.
import { esc, icon, toast, Chips } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api } from "./ctx.js";

const MCP = { info: null, err: "", client: "code", busy: false, form: null, test: {}, inst: null, working: "", note: {}, tab: "connection", tools: null, apps: null, act: null, filter: { app: "", tool: "", bad: false }, timer: 0 };
const EMPTY = { name: "", host: "", port: "3306", user: "", password: "", tls: false, write: false, editing: false };

export async function loadMcp() {
  try { MCP.info = await api("GET", "/api/mcp"); MCP.err = ""; } catch (e) { MCP.err = String(e); }
  ctx.rerender(true);
  loadInstall();
  loadLive();
  if (!MCP.timer) MCP.timer = setInterval(() => { if (ctx.state?.page !== "mcp") { clearInterval(MCP.timer); MCP.timer = 0; return; } loadLive(true); }, 5000);
}
/** Connected apps, tool switches and the activity log. Re-read every 5 s while the page is open. */
async function loadLive(quiet = false) {
  const q = new URLSearchParams({ limit: "300", client: MCP.filter.app, tool: MCP.filter.tool, errors: MCP.filter.bad ? "1" : "0" });
  try {
    const [apps, tools, act] = await Promise.all([api("GET", "/api/mcp/clients"), api("GET", "/api/mcp/tools"), api("GET", "/api/mcp/activity?" + q)]);
    MCP.apps = apps.clients; MCP.tools = tools.tools; MCP.act = act;
  } catch (e) { if (!quiet) toast(String(e), "bad"); }
  if (!(quiet && MCP.form)) ctx.rerender(true);
}
/** Which AI apps already have RUSTAMP. Slow when Claude Code is asked, so it never blocks the page. */
async function loadInstall() {
  try { MCP.inst = await api("GET", "/api/mcp/install"); } catch (e) { MCP.inst = { error: String(e) }; }
  ctx.rerender(true);
}

const TOOLS = [
  ["list_connections", "The databases it can use: this computer and the remote ones you saved below."],
  ["list_sites", "The websites RUSTAMP serves, with their folder, PHP and database."],
  ["list_databases", "Databases with table count and size."],
  ["list_tables", "Tables with engine, rows and size (optional name filter)."],
  ["describe_table", "Columns, indexes and foreign keys of one table: the schema without reading a dump."],
  ["find_in_schema", "Find tables or columns by a word, like “price” or “customer”."],
  ["query", "One SQL statement with capped results. Read-only unless you allow changes."],
  ["import_sql", "Load a .sql file straight into a database. Its text never goes through the AI. Needs “Allow changes”."],
  ["site_logs", "Recent requests, PHP errors and server events, filtered by website."],
];
const ROWS = [50, 200, 500, 1000];

function snippet(cli) {
  if (MCP.client === "code") return `claude mcp add rustamp -- "${cli}" mcp`;
  return JSON.stringify({ mcpServers: { rustamp: { command: cli, args: ["mcp"] } } }, null, 2);
}

export function mcpPage(pageTitle) {
  const i = MCP.info;
  const head = pageTitle(t("MCP"), t("Let AI assistants read your local databases and logs, without loading huge .sql files into the conversation."));
  if (!i) return head + `<div class="table-wrap"><div class="empty-row">${esc(MCP.err || t("Loading…"))}</div></div>`;
  const text = snippet(i.cli);
  const clients = Chips({ items: [{ id: "code", label: "Claude Code" }, { id: "json", label: t("Claude Desktop, Cursor and others") }], active: MCP.client, action: "mcp-client" });
  const where = MCP.client === "json" ? t("Add this to the MCP servers of your assistant (for Claude Desktop: claude_desktop_config.json), then restart it.") : t("Run this once in a terminal. It adds RUSTAMP to Claude Code.");
  const n = MCP.inst;
  const badge = (st) => !st ? `<span class="mcp__badge">${esc(t("Checking…"))}</span>` : st.installed ? `<span class="mcp__badge is-ok">${esc(st.current === false ? t("Installed (other copy)") : t("Installed"))}</span>` : `<span class="mcp__badge">${esc(t("Not installed"))}</span>`;
  const btn = (key, label, action, arg, cls = "btn--secondary") => `<button type="button" class="btn ${cls} btn--sm" data-action="${action}" data-arg="${esc(arg)}"${MCP.working ? " disabled" : ""}>${esc(MCP.working === key ? t("Working…") : label)}</button>`;
  const row = (ic, title, hint, st, buttons, key) => `<div class="mcp__inst"><span class="mcp__inst__i">${icon(ic, 18)}</span><div class="mcp__inst__t"><b>${esc(title)}</b><span class="subtle">${esc(hint)}</span>${MCP.note[key] ? `<span class="${MCP.note[key].bad ? "warn-text" : "subtle"}">${esc(MCP.note[key].msg)}</span>` : ""}</div>${st}<div class="mcp__row">${buttons}</div></div>`;
  const dsk = n?.desktop, cd = n?.code;
  const rows = [
    row("sites", "Claude Desktop", t("Adds RUSTAMP to claude_desktop_config.json (a backup is kept; your other servers stay). Restart Claude Desktop afterwards."), badge(dsk), dsk?.installed ? btn("desktop", t("Reinstall"), "mcp-inst", "desktop") + btn("desktop", t("Remove"), "mcp-inst", "desktop:remove", "btn--ghost") : btn("desktop", t("Install"), "mcp-inst", "desktop", "btn--primary"), "desktop"),
    row("terminal", "Claude Code", cd && cd.available === false ? t("The claude command was not found. Install Claude Code, or use the manual command below.") : t("Runs claude mcp add for you (all your projects). Start a new Claude Code session afterwards."), badge(cd), cd?.installed ? btn("code", t("Reinstall"), "mcp-inst", "code") + btn("code", t("Remove"), "mcp-inst", "code:remove", "btn--ghost") : btn("code", t("Install"), "mcp-inst", "code", "btn--primary"), "code"),
    row("download", t("Claude Desktop extension (.mcpb)"), t("Makes one file and opens it: Claude Desktop shows its install dialog, and RUSTAMP appears under Settings → Extensions. The file carries its own copy of rustamp.exe."), n?.bundle ? `<span class="mcp__badge is-ok">${esc(t("File ready"))}</span>` : "", btn("bundle", n?.bundle ? t("Recreate and open") : t("Create and open"), "mcp-bundle", "open", "btn--primary"), "bundle"),
  ].join("");
  const manual = `<details class="mcp__more"><summary>${esc(t("Set up by hand"))}</summary>${clients}
    <p class="subtle sp-note">${esc(where)}</p>
    <div class="mcp__code"><pre>${esc(text)}</pre><button type="button" class="cv__b" data-action="site-copy" data-arg="${esc(text)}" title="${esc(t("Copy"))}" aria-label="${esc(t("Copy"))}">${icon("copy", 14)}</button></div></details>`;
  const connect = `<section class="mcp__sec"><h4>${icon("terminal", 15)}${esc(t("Connect"))}</h4>
    <div class="mcp__insts">${rows}</div>${manual}
    ${i.cli_found ? "" : `<p class="warn-text sp-note">${esc(t("rustamp.exe was not found next to RUSTAMP Server; the path above is where it should be."))}</p>`}
    <p class="subtle sp-note">${esc(t("The assistant never sees the database password: it asks RUSTAMP Server, which runs the query."))}</p></section>`;
  const sw = (on, action, label) => `<button type="button" class="swrow swrow--site${on ? " is-on" : ""}" role="switch" aria-checked="${on}" data-action="${action}"><span class="sw"></span><span class="swrow__t">${esc(label)}</span></button>`;
  const access = `<section class="mcp__sec"><h4>${icon("shield", 15)}${esc(t("Access"))}</h4>
    <div class="mcp__opt">${sw(!!i.write, "mcp-write", i.write ? t("Changes allowed") : t("Read-only"))}
      <p class="subtle">${esc(i.write ? t("The assistant can run INSERT, UPDATE, DELETE and schema changes, and import .sql files. Switch off when you are done.") : t("The assistant can only read: SELECT, SHOW, DESCRIBE. Turn this on to let it edit data or import a .sql file."))}</p></div>
    <div class="mcp__opt"><b>${esc(t("Rows per answer"))}</b>${Chips({ items: ROWS.map((n) => ({ id: String(n), label: String(n) })), active: String(i.rows), action: "mcp-rows" })}
      <p class="subtle">${esc(t("Longer answers are cut and long cells are shortened, so one careless query cannot flood the conversation."))}</p></div>
    ${i.db_running ? "" : `<p class="warn-text sp-note">${esc(t("The database server is not running: start it on the Databases page."))}</p>`}</section>`;
  const field = (id, label, v, extra = "") => `<label class="mcp__f"><span>${esc(label)}</span><input id="mcp-${id}" value="${esc(v)}" autocomplete="off" spellcheck="false"${extra}></label>`;
  const f = MCP.form;
  const form = f ? `<div class="mcp__form">
      <div class="mcp__grid">${field("name", t("Name"), f.name, f.editing ? " readonly" : ` placeholder="hosting"`)}${field("host", t("Host"), f.host, ` placeholder="db.example.com"`)}${field("port", t("Port"), f.port)}${field("user", t("User"), f.user)}
        ${field("password", t("Password"), f.password, ` type="password" placeholder="${esc(f.editing ? t("leave empty to keep the saved one") : "")}"`)}</div>
      <label class="log__follow"><input type="checkbox" id="mcp-tls"${f.tls ? " checked" : ""}> ${esc(t("Use TLS (encrypted connection)"))}</label>
      <label class="log__follow"><input type="checkbox" id="mcp-cwrite"${f.write ? " checked" : ""}> ${esc(t("Allow changes on this database (off = read-only)"))}</label>
      <div class="mcp__row"><button type="button" class="btn btn--secondary btn--sm" data-action="mcp-conn-test-form">${esc(t("Test"))}</button><button type="button" class="btn btn--primary btn--sm" data-action="mcp-conn-save">${esc(t("Save"))}</button><button type="button" class="btn btn--ghost btn--sm" data-action="mcp-conn-cancel">${esc(t("Cancel"))}</button>
        <span class="mcp__test ${MCP.test._form?.ok === false ? "warn-text" : "subtle"}">${esc(MCP.test._form?.msg || "")}</span></div></div>` : "";
  const conns = (i.connections || []).map((c) => `<div class="mcp__conn"><div><b>${esc(c.name)}</b><span class="subtle">${esc(c.user)}@${esc(c.host)}:${c.port}${c.tls ? " · TLS" : ""}</span></div>
      <span class="mcp__badge${c.write ? " is-write" : ""}">${esc(c.write ? t("Changes allowed") : t("Read-only"))}</span>
      <span class="mcp__test ${MCP.test[c.name]?.ok === false ? "warn-text" : "subtle"}">${esc(MCP.test[c.name]?.msg || "")}</span>
      <div class="mcp__row"><button type="button" class="btn btn--ghost btn--sm" data-action="mcp-conn-test" data-arg="${esc(c.name)}">${esc(t("Test"))}</button><button type="button" class="btn btn--ghost btn--sm" data-action="mcp-conn-edit" data-arg="${esc(c.name)}">${esc(t("Edit"))}</button><button type="button" class="btn btn--ghost btn--sm" data-action="mcp-conn-del" data-arg="${esc(c.name)}">${esc(t("Delete"))}</button></div></div>`).join("");
  const remote = `<section class="mcp__sec"><h4>${icon("databases", 15)}${esc(t("Remote databases"))}</h4>
    <p class="subtle sp-note">${esc(t("MySQL/MariaDB outside this computer (hosting, VPS). Each one has its own read-only switch. Passwords are stored protected for your Windows user and never shown to the assistant."))}</p>
    <div class="mcp__conn"><div><b>local</b><span class="subtle">${esc(t("This computer: the database RUSTAMP runs"))}</span></div><span class="mcp__badge${i.write ? " is-write" : ""}">${esc(i.write ? t("Changes allowed") : t("Read-only"))}</span></div>
    ${conns}${form}
    ${f ? "" : `<div class="mcp__row"><button type="button" class="btn btn--secondary btn--sm" data-action="mcp-conn-new">${icon("plus", 14)}<span>${esc(t("Add connection"))}</span></button></div>`}</section>`;
  const tb = `<section class="mcp__sec"><h4>${icon("terminal", 15)}${esc(t("Other databases: Google MCP Toolbox"))}</h4>
    <p class="subtle sp-note">${esc(t("For databases RUSTAMP does not speak (PostgreSQL, BigQuery, Cloud SQL…), run Google's MCP Toolbox next to this server. Download toolbox.exe from github.com/googleapis/mcp-toolbox, then add it the same way (replace the path and the database type; the connection variables are listed in the project's Prebuilt Tools Reference).")) }</p>
    <div class="mcp__code"><pre>${esc(`claude mcp add toolbox -- "C:\\tools\\toolbox.exe" --prebuilt=postgres --stdio`)}</pre><button type="button" class="cv__b" data-action="site-copy" data-arg="${esc(`claude mcp add toolbox -- "C:\\tools\\toolbox.exe" --prebuilt=postgres --stdio`)}" title="${esc(t("Copy"))}" aria-label="${esc(t("Copy"))}">${icon("copy", 14)}</button></div></section>`;
  return head + tabBar() + `<div class="mcp">${MCP.tab === "tools" ? toolsTab() : MCP.tab === "activity" ? activityTab() : appsSec() + connect + access + remote + tb}</div>`;
}


const TABS = () => [["connection", t("Connection"), "link"], ["tools", t("Tools"), "runtimes"], ["activity", t("Activity"), "logs"]];
function tabBar() {
  const n = (MCP.apps || []).filter((a) => a.status === "connected").length;
  return `<div class="stabs mcp__tabs" role="tablist">${TABS().map(([id, label]) => `<button type="button" role="tab" aria-selected="${MCP.tab === id}" class="${MCP.tab === id ? "is-active" : ""}" data-action="mcp-tab" data-arg="${id}">${esc(label)}${id === "connection" && n ? `<span class="mcp__n">${n}</span>` : ""}${id === "tools" && MCP.tools ? `<span class="mcp__n mcp__n--mut">${MCP.tools.filter((x) => x.enabled).length}/${MCP.tools.length}</span>` : ""}</button>`).join("")}</div>`;
}
const when = (ms) => { try { return new Date(ms).toLocaleString(); } catch { return ""; } };
const ago = (ms) => {
  const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
  if (s < 60) return t("just now");
  if (s < 3600) return t("{n} min ago").replace("{n}", Math.round(s / 60));
  if (s < 86400) return t("{n} h ago").replace("{n}", Math.round(s / 3600));
  return t("{n} days ago").replace("{n}", Math.round(s / 86400));
};
const STATUS = { connected: ["is-ok", "Connected"], idle: ["", "Not running"], signed_out: ["is-bad", "Signed out"] };

/** "Connected apps": every AI app that started rustamp mcp, with its state. */
function appsSec() {
  const rows = MCP.apps;
  const body = !rows ? `<div class="empty-row">${esc(t("Loading…"))}</div>`
    : !rows.length ? `<div class="mcp__empty">${icon("mcp", 22)}<b>${esc(t("No app has connected yet"))}</b><span class="subtle">${esc(t("Install RUSTAMP into an app below and restart it. The app appears here as soon as it starts."))}</span></div>`
    : `<div class="table-wrap"><table class="mcp__tbl"><thead><tr><th>${esc(t("Client"))}</th><th>${esc(t("Status"))}</th><th>${esc(t("Connected as"))}</th><th>${esc(t("Access"))}</th><th>${esc(t("Registered"))}</th><th class="mcp__act">${esc(t("Actions"))}</th></tr></thead><tbody>${rows.map((a) => {
      const [cls, label] = STATUS[a.status] || STATUS.idle;
      return `<tr><td><b>${esc(a.name)}</b>${a.version ? `<span class="subtle"> ${esc(a.version)}</span>` : ""}<div class="subtle">${esc(a.calls)} ${esc(t("calls"))} · ${esc(t("last seen"))} ${esc(ago(a.last_seen))}</div></td>
        <td><span class="mcp__st ${cls}"><i></i>${esc(t(label))}</span></td>
        <td>${esc(a.user || "—")}</td>
        <td><span class="mcp__badge${a.access === "write" ? " is-write" : ""}">${esc(a.access === "write" ? t("Changes allowed") : t("Read-only"))}</span></td>
        <td title="${esc(when(a.registered))}">${esc(when(a.registered))}</td>
        <td class="mcp__act">${a.status === "signed_out" ? `<button type="button" class="btn btn--secondary btn--sm" data-action="mcp-app" data-arg="${esc(a.id)}:allow">${esc(t("Allow again"))}</button>` : `<button type="button" class="btn btn--ghost btn--sm" data-action="mcp-app" data-arg="${esc(a.id)}:signout">${esc(t("Sign out"))}</button>`}<button type="button" class="btn btn--ghost btn--sm" data-action="mcp-app" data-arg="${esc(a.id)}:remove">${esc(t("Remove"))}</button></td></tr>`;
    }).join("")}</tbody></table></div>`;
  return `<section class="mcp__sec"><h4>${icon("mcp", 15)}${esc(t("Connected apps"))}</h4>${body}
    <p class="subtle sp-note">${esc(t("Sign out stops an app from using RUSTAMP until you allow it again. Remove only forgets it here; it comes back when the app connects again."))}</p></section>`;
}

const NEEDS_WRITE = { import_sql: true };
/** Switch each function on or off. A switched-off tool vanishes from the assistant's list and is refused if called. */
function toolsTab() {
  const list = MCP.tools;
  if (!list) return `<div class="table-wrap"><div class="empty-row">${esc(t("Loading…"))}</div></div>`;
  const on = list.filter((x) => x.enabled).length;
  const desc = Object.fromEntries(TOOLS);
  const rows = list.map((x) => `<div class="mcp__trow${x.enabled ? "" : " is-off"}"><button type="button" class="swrow swrow--site${x.enabled ? " is-on" : ""}" role="switch" aria-checked="${x.enabled}" aria-label="${esc(x.name)}" data-action="mcp-tool" data-arg="${esc(x.name)}"><span class="sw"></span></button>
      <div class="mcp__tinfo"><code>${esc(x.name)}</code><span>${esc(t(desc[x.name] || ""))}</span></div>
      ${NEEDS_WRITE[x.name] ? `<span class="mcp__badge is-write">${esc(t("Needs Allow changes"))}</span>` : ""}<span class="mcp__badge${x.enabled ? " is-ok" : ""}">${esc(x.enabled ? t("On") : t("Off"))}</span></div>`).join("");
  return `<section class="mcp__sec"><h4>${icon("runtimes", 15)}${esc(t("What the assistant can do"))}<span class="subtle mcp__cnt">${on}/${list.length} ${esc(t("on"))}</span></h4>
    <div class="mcp__row"><button type="button" class="btn btn--secondary btn--sm" data-action="mcp-tools-all" data-arg="on">${esc(t("Switch all on"))}</button><button type="button" class="btn btn--ghost btn--sm" data-action="mcp-tools-all" data-arg="off">${esc(t("Switch all off"))}</button></div>
    <div class="mcp__tlist">${rows}</div>
    <p class="subtle sp-note">${esc(t("A tool you switch off is refused at once and disappears from the assistant's list the next time the app starts."))}</p></section>`;
}

/** Who used which tool, when, and whether it worked. */
function activityTab() {
  const a = MCP.act;
  if (!a) return `<div class="table-wrap"><div class="empty-row">${esc(t("Loading…"))}</div></div>`;
  const f = MCP.filter;
  const apps = [{ id: "", label: t("All apps") }, ...(a.clients || []).map((c) => ({ id: c, label: c }))];
  const tools = [{ id: "", label: t("All tools") }, ...(MCP.tools || []).map((x) => ({ id: x.name, label: x.name }))];
  const rows = a.entries || [];
  const table = !rows.length ? `<div class="mcp__empty">${icon("logs", 22)}<b>${esc(f.app || f.tool || f.bad ? t("Nothing matches these filters") : t("No tool has been used yet"))}</b><span class="subtle">${esc(t("Every call an assistant makes is listed here: time, app, tool and whether it worked. The list is kept on this computer only."))}</span></div>`
    : `<div class="table-wrap"><table class="mcp__tbl"><thead><tr><th>${esc(t("Time"))}</th><th>${esc(t("App"))}</th><th>${esc(t("Tool"))}</th><th>${esc(t("Details"))}</th><th>${esc(t("Result"))}</th><th class="num">${esc(t("Duration"))}</th></tr></thead><tbody>${rows.map((e) => `<tr>
      <td class="mcp__nowrap" title="${esc(when(e.ts))}">${esc(when(e.ts))}</td><td>${esc(e.client)}</td><td><code>${esc(e.tool)}</code></td>
      <td class="mcp__detail">${esc(e.detail || "—")}${e.ok ? "" : `<div class="warn-text">${esc(e.error || "")}</div>`}</td>
      <td><span class="mcp__st ${e.ok ? "is-ok" : "is-bad"}"><i></i>${esc(e.ok ? t("OK") : t("Error"))}</span></td><td class="num">${e.ms ? esc(e.ms) + " ms" : "—"}</td></tr>`).join("")}</tbody></table></div>`;
  return `<section class="mcp__sec"><h4>${icon("logs", 15)}${esc(t("Activity"))}<span class="subtle mcp__cnt">${esc(a.total)} ${esc(t("recorded"))}</span></h4>
    <div class="mcp__filters">${Chips({ items: apps, active: f.app, action: "mcp-fapp" })}${Chips({ items: tools, active: f.tool, action: "mcp-ftool" })}
      <div class="mcp__row"><label class="log__follow"><input type="checkbox" id="mcp-fbad"${f.bad ? " checked" : ""} data-action="mcp-fbad"> ${esc(t("Errors only"))}</label>
      <button type="button" class="btn btn--ghost btn--sm" data-action="mcp-act-refresh">${esc(t("Refresh"))}</button><button type="button" class="btn btn--ghost btn--sm" data-action="mcp-act-clear"${a.total ? "" : " disabled"}>${esc(t("Clear list"))}</button></div></div>
    ${table}</section>`;
}

async function save(patch) {
  try { MCP.info = await api("PUT", "/api/mcp", patch); } catch (e) { toast(String(e), "bad"); }
  ctx.rerender(true);
}

const val = (id) => document.getElementById("mcp-" + id)?.value ?? "";
/** Keep what is typed in the form, so a re-render does not wipe it. */
function readForm() {
  if (!MCP.form || !document.getElementById("mcp-host")) return;
  MCP.form = { ...MCP.form, name: val("name"), host: val("host"), port: val("port"), user: val("user"), password: val("password"), tls: !!document.getElementById("mcp-tls")?.checked, write: !!document.getElementById("mcp-cwrite")?.checked };
}
const body = () => ({ name: MCP.form.name, host: MCP.form.host, port: Number(MCP.form.port) || 3306, user: MCP.form.user, password: MCP.form.password, tls: MCP.form.tls, write: MCP.form.write });

async function work(key, fn) {
  MCP.working = key; MCP.note[key] = null; ctx.rerender(true);
  try { await fn(); } catch (e) { MCP.note[key] = { bad: true, msg: String(e) }; toast(String(e), "bad"); }
  MCP.working = "";
  try { MCP.inst = await api("GET", "/api/mcp/install"); } catch { /* keep the old state */ }
  ctx.rerender(true);
}

export const MCP_ACTIONS = {
  "mcp-tab": (a) => { MCP.tab = a; ctx.rerender(true); if (a !== "connection") loadLive(true); },
  "mcp-tool": async (n) => {
    const x = (MCP.tools || []).find((y) => y.name === n); if (!x) return;
    try { const r = await api("PUT", "/api/mcp/tools", { name: n, enabled: !x.enabled }); MCP.tools = r.tools; } catch (e) { toast(String(e), "bad"); }
    ctx.rerender(true);
  },
  "mcp-tools-all": async (a) => {
    try { for (const x of MCP.tools || []) if (x.enabled !== (a === "on")) { const r = await api("PUT", "/api/mcp/tools", { name: x.name, enabled: a === "on" }); MCP.tools = r.tools; } } catch (e) { toast(String(e), "bad"); }
    ctx.rerender(true);
  },
  "mcp-app": async (a) => {
    const [id, action] = String(a).split(":");
    try { await api("POST", "/api/mcp/clients/action", { id, action }); toast(action === "signout" ? t("Signed out") : action === "allow" ? t("Allowed again") : t("Removed."), "ok"); } catch (e) { toast(String(e), "bad"); }
    loadLive(true);
  },
  "mcp-fapp": (a) => { MCP.filter.app = a; loadLive(true); },
  "mcp-ftool": (a) => { MCP.filter.tool = a; loadLive(true); },
  "mcp-fbad": () => { MCP.filter.bad = !MCP.filter.bad; loadLive(true); },
  "mcp-act-refresh": () => loadLive(),
  "mcp-act-clear": async () => { try { await api("POST", "/api/mcp/activity/clear", {}); } catch (e) { toast(String(e), "bad"); } loadLive(true); },
  "mcp-inst": (a) => {
    const [client, op] = String(a).split(":");
    return work(client, async () => {
      const r = await api("POST", "/api/mcp/install", { client, remove: op === "remove" });
      MCP.note[client] = { msg: op === "remove" ? t("Removed.") : r.restart || t("Installed.") };
      toast(MCP.note[client].msg, "ok");
    });
  },
  "mcp-bundle": () => work("bundle", async () => {
    const r = await api("POST", "/api/mcp/bundle", { open: true });
    MCP.note.bundle = { msg: `${r.path} (${(r.bytes / 1048576).toFixed(1)} MB)` };
  }),
  "mcp-client": (a) => { MCP.client = a; ctx.rerender(true); },
  "mcp-write": () => save({ write: !MCP.info?.write }),
  "mcp-rows": (a) => save({ rows: Number(a) }),
  "mcp-conn-new": () => { MCP.form = { ...EMPTY }; MCP.test._form = null; ctx.rerender(true); },
  "mcp-conn-cancel": () => { MCP.form = null; ctx.rerender(true); },
  "mcp-conn-edit": (n) => { const c = MCP.info.connections.find((x) => x.name === n); if (!c) return; MCP.form = { ...EMPTY, name: c.name, host: c.host, port: String(c.port), user: c.user, tls: c.tls, write: c.write, editing: true }; MCP.test._form = null; ctx.rerender(true); },
  "mcp-conn-save": async () => {
    readForm();
    try { MCP.info = await api("POST", "/api/mcp/connections", body()); MCP.form = null; toast(t("Connection saved"), "ok"); } catch (e) { MCP.test._form = { ok: false, msg: String(e) }; }
    ctx.rerender(true);
  },
  "mcp-conn-del": async (n) => {
    try { MCP.info = await api("DELETE", `/api/mcp/connections/${encodeURIComponent(n)}`); } catch (e) { toast(String(e), "bad"); }
    ctx.rerender(true);
  },
  "mcp-conn-test": async (n) => {
    readForm(); MCP.test[n] = { msg: t("Testing…") }; ctx.rerender(true);
    try { const r = await api("POST", "/api/mcp/connections/test", { name: n }); MCP.test[n] = { ok: true, msg: `${t("Connected")}: ${r.version} (${r.ms} ms)` }; } catch (e) { MCP.test[n] = { ok: false, msg: String(e) }; }
    ctx.rerender(true);
  },
  "mcp-conn-test-form": async () => {
    readForm(); MCP.test._form = { msg: t("Testing…") }; ctx.rerender(true);
    try { const r = await api("POST", "/api/mcp/connections/test", body()); MCP.test._form = { ok: true, msg: `${t("Connected")}: ${r.version} (${r.ms} ms)` }; } catch (e) { MCP.test._form = { ok: false, msg: String(e) }; }
    ctx.rerender(true);
  },
};
