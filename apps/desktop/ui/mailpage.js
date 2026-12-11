// Mail: Mailpit catches what the sites send, so a checkout or a password reset can be read without anything leaving the
// computer. What else happens to a site's mail (nothing / listed recipients / everyone) is chosen per site, in its Mail tab;
// this page holds the Mailpit program, the SMTP account used for real delivery, and the default new sites follow.
import { esc, icon, toast, Button, confirmDialog } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api } from "./ctx.js";

const MAIL = { data: null, err: "", view: null, mode: null, busy: "", draft: {}, testTo: "", checking: false, checked: false };

/* The inbox is Mailpit's own page shown in a frame. Redrawing the page under a frame reloads it (and loses the open message),
   so while the inbox is on screen the page is only redrawn when the frame itself would change. */
const curView = (d) => (d && d.installed && d.running && (MAIL.view || "inbox") === "inbox" ? "inbox" : "settings");
const frameKey = (d) => (d ? [d.installed, d.running, d.ui_url].join("|") : "");
function redraw(before) {
  if (ctx.state && ctx.state.page === "mail" && curView(MAIL.data) === "inbox" && before && frameKey(before) === frameKey(MAIL.data)) return;
  ctx.rerender(true);
}
export async function loadMail() {
  const before = MAIL.data;
  try { MAIL.data = await api("GET", "/api/mail"); MAIL.err = ""; } catch (e) { MAIL.err = String(e); }
  redraw(before);
  if (MAIL.data?.installed && !MAIL.checked) { MAIL.checked = true; checkNow(true); }
}
async function checkNow(silent) {
  MAIL.checking = true; if (curView(MAIL.data) !== "inbox") ctx.rerender(true);
  const before = MAIL.data;
  try { MAIL.data = await api("POST", "/api/mail/check"); } catch (e) { if (!silent) toast(String(e), "bad"); }
  MAIL.checking = false; redraw(before);
}
// download progress and the inbox counter: refresh while a Mail view is on screen, but never while something is being typed
setInterval(() => {
  if (typeof document === "undefined" || !document.getElementById?.("mail-live")) return;
  const a = document.activeElement;
  if (a && ["INPUT", "SELECT", "TEXTAREA"].includes(a.tagName)) return;
  loadMail();
}, 3000);

const $ = (id) => document.getElementById(id);
const val = (id) => ($(id) ? $(id).value : undefined);

/* ready-made settings for the usual SMTP services; picking one fills the server fields, which stay editable */
const PRESETS = [
  ["custom", "Other SMTP server", null, ""],
  ["gmail", "Gmail", { host: "smtp.gmail.com", port: "587", security: "starttls", auth: "plain" }, "Gmail: use an App Password from your Google account (2-step verification on), not your sign-in password. The user name is your full Gmail address."],
  ["brevo", "Brevo", { host: "smtp-relay.brevo.com", port: "587", security: "starttls", auth: "plain" }, "Brevo: the user name is your Brevo account email and the password is an SMTP key (Brevo → SMTP & API), not your sign-in password. The sender address must be verified in Brevo."],
  ["ses", "Amazon SES", { host: "email-smtp.us-east-1.amazonaws.com", port: "587", security: "starttls", auth: "plain" }, "Amazon SES: use the SMTP credentials made in the SES console (not an ordinary IAM access key). Change the region inside the server name if needed, e.g. email-smtp.ap-southeast-1.amazonaws.com. The sender must be verified, and a sandbox account can only send to verified addresses."],
];
const presetOf = (host) => (/(^|\.)smtp\.gmail\.com$/i.test(host || "") ? "gmail" : /(^|\.)brevo\.com$|sendinblue\.com$/i.test(host || "") ? "brevo" : /^email-smtp\.[a-z0-9-]+\.amazonaws\.com$/i.test(host || "") ? "ses" : "custom");
if (typeof document !== "undefined" && document.addEventListener) {
  document.addEventListener("change", (e) => {
    if (!e.target || e.target.id !== "ml-preset") return;
    const [, , fill, hint] = PRESETS.find((x) => x[0] === e.target.value) || PRESETS[0];
    if (fill) for (const k of ["host", "port", "security", "auth"]) { const el = $("ml-" + k); if (el) el.value = fill[k]; }
    const h = $("ml-phint"); if (h) { h.textContent = hint ? t(hint) : ""; h.hidden = !hint; }
    grab(); MAIL.draft.preset = e.target.value;
  });
}

if (typeof document !== "undefined" && document.addEventListener) {
  for (const ev of ["input", "change"]) document.addEventListener(ev, (e) => { if (e.target && typeof e.target.id === "string" && e.target.id.startsWith("ml-") && $("ml-host")) grab(); });
}

/* what is typed in the form survives a re-render (mode cards, polling) */
function grab() {
  if (!$("ml-host")) return;
  MAIL.draft = { host: val("ml-host"), port: val("ml-port"), security: val("ml-security"), auth: val("ml-auth"), user: val("ml-user"), pass: val("ml-pass"), only: val("ml-only"), preset: val("ml-preset") };
}
const dv = (k, fallback) => (MAIL.draft[k] !== undefined ? MAIL.draft[k] : fallback);
const pct = (j) => (j.total ? Math.min(100, Math.round((j.received / j.total) * 100)) : 0);
function ago(sec) {
  const m = Math.max(0, Math.round((Date.now() / 1000 - sec) / 60));
  return m < 1 ? t("just now") : m < 60 ? t("{n} min ago", { n: m }) : t("{n} h ago", { n: Math.round(m / 60) });
}

const MODES = [
  ["off", "Keep in the inbox only", "Nothing leaves your computer. Mail only appears in the inbox.", ""],
  ["matching", "Also send to listed recipients", "Mail still goes to the inbox, and mail to the addresses or domains you list is also delivered for real. Good for your own address when you test a checkout or a report.", ""],
  ["all", "Also send to everyone", "Every mail is delivered for real, to whoever it is addressed to. A copy of a live site's database can hold real customers: they would receive your test mail.", "warn"],
];
const modeName = (m) => t((MODES.find((x) => x[0] === m) || MODES[0])[1]);

/** Radio-style cards. `arg(id)` builds the action argument, `off(id)` disables a card. */
function modeCards(items, current, action, arg, off = () => false) {
  return `<div class="ml__opts" role="radiogroup">${items.map(([id, title, help, tone]) => `<button type="button" role="radio" aria-checked="${id === current}" class="ml__opt${id === current ? " is-on" : ""}${tone === "warn" ? " is-warn" : ""}" data-action="${action}" data-arg="${esc(arg(id))}"${off(id) ? " disabled" : ""}><span class="ml__dot" aria-hidden="true"></span><span class="ml__ot"><b>${esc(t(title))}</b><small>${esc(t(help))}</small></span></button>`).join("")}</div>`;
}

/* ---------------------------------------------------------------- the Mailpit program */

function programCard(d) {
  const j = d.job;
  const working = j && !["done", "error"].includes(j.state);
  const L = d.latest;
  const status = !d.installed ? `<span class="pill pill--neutral pill--sm">${esc(t("Not installed"))}</span>` : d.running ? `<span class="pill pill--ok pill--sm">${esc(t("Running"))}</span>` : `<span class="pill pill--neutral pill--sm">${esc(t("Off"))}</span>`;
  const ver = d.installed ? `<span class="pill pill--info pill--sm"><b>${d.version ? "v" + esc(d.version) : esc(t("version unknown"))}</b></span>` : "";
  let upd = "";
  if (working) {
    const what = j.state === "downloading" ? t("Downloading {v}…", { v: j.version }) : j.state === "verifying" ? t("Checking the download…") : t("Unpacking…");
    upd = `<div class="ml__upd"><div class="ml__grow"><span>${esc(what)} ${pct(j)}%</span><div class="bar" style="width:100%"><i style="width:${pct(j)}%"></i></div></div></div>`;
  } else if (d.installed && d.can_download) {
    if (L && L.newer) upd = `<div class="ml__upd is-new"><span>${icon("download", 16)} <b>${esc(t("Mailpit {v} is available", { v: "v" + L.version }))}</b> <span class="subtle">${esc(t("you have v{v}", { v: d.version }))}</span></span>${Button({ label: t("Update to v{v}", { v: L.version }), variant: "primary", action: "mail-update", iconName: "download", loading: MAIL.busy === "update" })}</div>`;
    else if (L && !L.error) upd = `<div class="ml__upd"><span>${icon("check", 16)} ${esc(t("You have the latest version"))} <span class="subtle">· ${esc(t("checked {when}", { when: ago(L.checked) }))}</span></span></div>`;
    else if (L && L.error) upd = `<div class="ml__upd is-bad"><span class="warn-text">${esc(t("Could not check for updates: {e}", { e: L.error }))}</span></div>`;
    else upd = `<div class="ml__upd"><span class="subtle">${esc(MAIL.checking ? t("Checking for updates…") : t("Updates have not been checked yet."))}</span></div>`;
  }
  let acts = "";
  if (!d.installed && !working) {
    acts = d.can_download ? Button({ label: t("Download Mailpit"), variant: "primary", action: "mail-install", iconName: "download", loading: MAIL.busy === "install" }) : `<p class="warn-text">${esc(t("Automatic download is only for Windows. Put the mailpit program into <root>/bin/mailpit."))}</p>`;
  } else if (d.installed) {
    acts = (d.running ? Button({ label: t("Turn off"), action: "mail-off", iconName: "stopsq", loading: MAIL.busy === "off" }) : Button({ label: t("Turn on"), variant: "primary", action: "mail-on", iconName: "play", loading: MAIL.busy === "on" }))
      + (d.can_download ? Button({ label: t("Check for updates"), action: "mail-check", iconName: "refresh", loading: MAIL.checking }) : "");
  }
  const note = !d.installed && !working ? `<p class="subtle">${esc(t("Mailpit is downloaded once from its official GitHub release and its checksum is verified before use. It listens on this computer only."))}</p>` : "";
  const err = j && j.state === "error" ? `<p class="warn-text">${esc(j.error || "")}</p>` : "";
  return `<section class="ml__card" aria-labelledby="ml-prog">
    <div class="ml__head"><span class="ml__logo" aria-hidden="true">${icon("mail", 22)}</span>
      <div class="ml__grow"><div class="ml__name"><b id="ml-prog">Mailpit</b>${ver}${status}</div>
        <p class="ml__by">${esc(t("Open-source mail catcher by Ralph Slooten (axllent) · MIT license"))}</p></div>
      ${Button({ label: t("Website"), action: "site-open", arg: d.home, iconName: "external" })}</div>
    ${upd}${note}${err}${acts ? `<div class="ml__acts">${acts}</div>` : ""}
    ${d.installed ? `<p class="subtle ml__fine">${esc(t("RUSTAMP Server starts Mailpit for you and points every PHP site at it. You do not need to open Mailpit's own settings."))}</p>` : ""}
  </section>`;
}

/* ---------------------------------------------------------------- the inbox */

function inboxCard(d) {
  const n = (v) => (v == null ? "–" : v);
  const ready = d.relay_ready;
  const modes = [["off", t("a site that keeps mail here")], ["matching", t("a site passing on listed recipients")], ["all", t("a site passing on everything")]];
  const test = d.running ? `<div class="ml__group"><h4>${esc(t("Try it"))}</h4>
      <div class="ml__test"><input id="ml-test" type="email" value="${esc(MAIL.testTo)}" placeholder="you@example.com" autocomplete="off" spellcheck="false" aria-label="${esc(t("Send a test mail to"))}">
        <select id="ml-testmode" aria-label="${esc(t("Send as"))}">${modes.map(([v, l]) => `<option value="${v}"${v !== "off" && !ready ? " disabled" : ""}>${esc(l)}</option>`).join("")}</select>
        ${Button({ label: t("Send test mail"), action: "mail-test", iconName: "play", loading: MAIL.busy === "test" })}</div></div>` : "";
  return `<section class="ml__card" aria-labelledby="ml-inbox"><h3 id="ml-inbox">${icon("mail", 16)}${esc(t("Inbox"))}</h3>
    <div class="ml__stats">
      <div class="ml__stat"><span>${esc(t("Messages"))}</span><b>${n(d.total)}</b></div>
      <div class="ml__stat"><span>${esc(t("Unread"))}</span><b>${n(d.unread)}</b></div>
      <div class="ml__stat"><span>${esc(t("SMTP (sites send here)"))}</span><b class="is-mono">127.0.0.1:${d.smtp_port}</b></div>
      <div class="ml__stat"><span>${esc(t("Web inbox"))}</span><b class="is-mono">127.0.0.1:${d.ui_port}</b></div></div>
    ${d.running ? "" : `<p class="subtle">${esc(t("Turn Mailpit on to receive mail from your sites."))}</p>`}
    <div class="ml__acts">${Button({ label: t("Open inbox"), variant: "primary", action: "mail-inbox", iconName: "mail", disabled: !d.running })}
      ${Button({ label: t("Empty the inbox"), action: "mail-clear", iconName: "trash", disabled: !d.running || !d.total })}</div>
    ${test}</section>`;
}

/* ---------------------------------------------------------------- real delivery: account + default */

/* "Test connection": the saved account is tried for real (connect, encryption, login) without sending a message */
const STEP = { connect: "Connect", secure: "Encryption", login: "Login" };
function connTest(d) {
  const r = d.relay, x = d.relay_test;
  const busy = MAIL.busy === "relaytest" || MAIL.busy === "save";
  let panel = "";
  if (busy) panel = `<div class="ml__conn" role="status"><p class="subtle"><i class="spin" aria-hidden="true"></i> ${esc(t("Testing the connection…"))}</p></div>`;
  else if (x) {
    const rows = x.steps.map((st) => `<li class="${st.ok ? "is-ok" : "is-bad"}"><span class="ml__ci" aria-hidden="true">${icon(st.ok ? "check" : "alert", 14)}</span><span class="ml__cs"><b>${esc(t(STEP[st.id] || st.id))}</b> <span class="ml__cd">${esc(st.detail)}</span></span><span class="ml__cm">${st.ms} ms</span></li>`).join("");
    panel = `<div class="ml__conn ${x.ok ? "is-ok" : "is-bad"}" role="status">
      <p class="ml__ct">${icon(x.ok ? "check" : "alert", 16)} <b>${esc(x.ok ? t("Connected: {h} accepted the connection and the login.", { h: x.host + ":" + x.port }) : t("The connection failed."))}</b></p>
      <ul class="ml__csteps">${rows}</ul>
      ${x.ok ? "" : `<p class="ml__chint"><b>${esc(t("What to try"))}:</b> ${esc(t(x.hint))}</p>`}
      <p class="subtle ml__cmeta">${esc(t("tested {when}", { when: ago(x.at) }))} · <button type="button" class="link" data-action="nav" data-arg="logs">${esc(t("Details are in the Logs"))}</button></p></div>`;
  }
  return `<div class="ml__group"><h4>${esc(t("Connection"))}</h4>
    <div class="ml__test">${Button({ label: t("Save and test"), variant: "primary", action: "mail-relay-test", iconName: "check", loading: busy })}
      <span class="subtle">${esc(t("Saves the account above, then tries it (connect, encryption, login) without sending a mail."))}</span></div>${panel}</div>`;
}

function deliveryCards(d) {
  const r = d.relay;
  const mode = MAIL.mode || r.mode;
  const f = (id, label, v, extra = "", type = "text") => `<label class="mcp__f"><span>${esc(label)}</span><input id="ml-${id}" type="${type}" value="${esc(v)}" autocomplete="off" spellcheck="false"${extra}></label>`;
  const sel = (id, label, opts, cur) => `<label class="mcp__f"><span>${esc(label)}</span><select id="ml-${id}">${opts.map(([v, l]) => `<option value="${v}"${v === cur ? " selected" : ""}>${esc(t(l))}</option>`).join("")}</select></label>`;
  const account = `<section class="ml__card" aria-labelledby="ml-acct"><h3 id="ml-acct">${icon("external", 16)}${esc(t("SMTP account for real delivery"))}</h3>
    <p class="subtle">${esc(t("Used by every site that is set to also send mail out. Leave it empty if nothing should ever leave this computer."))}</p>
    <div class="ml__group"><h4>${esc(t("Server"))}</h4>
      ${sel("preset", t("Service"), PRESETS.map(([id, l]) => [id, l]), dv("preset", presetOf(r.host)))}
      <p class="ml__phint subtle" id="ml-phint"${PRESETS.find((x) => x[0] === dv("preset", presetOf(r.host)))[3] ? "" : " hidden"}>${esc(t(PRESETS.find((x) => x[0] === dv("preset", presetOf(r.host)))[3]))}</p>
      <div class="ml__grid3">
      ${f("host", t("SMTP server"), dv("host", r.host), ' placeholder="smtp.gmail.com"')}
      ${f("port", t("Port"), dv("port", r.port), ' inputmode="numeric"')}
      ${sel("security", t("Security"), [["starttls", "STARTTLS (587)"], ["tls", "SSL/TLS (465)"], ["none", "None (25)"]], dv("security", r.security))}</div></div>
    <div class="ml__group"><h4>${esc(t("Login"))}</h4><div class="ml__grid3">
      ${sel("auth", t("Login type"), [["plain", "Password"], ["login", "Password (LOGIN)"], ["none", "No login"]], dv("auth", r.auth))}
      ${f("user", t("User name"), dv("user", r.user))}
      ${f("pass", t("Password"), dv("pass", ""), ` placeholder="${esc(r.has_pass ? t("(saved) leave empty to keep it") : "")}"`, "password")}</div></div>
    <div class="ml__group"><h4>${esc(t("Allowed recipients"))}</h4>
      <label class="mcp__f"><span>${esc(t("Real mail may go to"))}</span><textarea id="ml-only" rows="2" spellcheck="false" placeholder="me@gmail.com, mycompany.com">${esc(dv("only", r.only))}</textarea><small>${esc(t("Addresses or whole domains, separated by commas. Only used by sites set to “listed recipients”."))}</small></label></div>
    ${connTest(d)}
    <p class="subtle ml__fine">${esc(t("The password is stored encrypted for your Windows user and is only handed to Mailpit while it runs."))}</p></section>`;
  const def = `<section class="ml__card" aria-labelledby="ml-def"><h3 id="ml-def">${icon("sites", 16)}${esc(t("Default for new sites"))}</h3>
    <p class="subtle">${esc(t("Every PHP site follows this until you choose something else in the site's own Mail tab. Sites that need real delivery can be set one by one."))}</p>
    ${modeCards(MODES, mode, "mail-mode", (id) => id)}
    <div class="ml__savebar">${Button({ label: t("Save"), variant: "primary", action: "mail-save", iconName: "check", loading: MAIL.busy === "save" })}
      <span class="subtle">${esc(t("Saving applies to the sites that follow the default."))}</span></div></section>`;
  return `<div class="ml__top">${account}${def}</div>`;
}

export function mailPage(pageTitle) {
  const d = MAIL.data;
  const head = pageTitle(t("Mail"), t("Mail from your sites is caught here instead of being sent, so you can read it. Each site decides in its own Mail tab whether it may also send mail out."), "");
  if (!d) return head + `<div class="table-wrap"><div class="empty-row">${esc(MAIL.err || t("Loading…"))}</div></div>`;
  const view = curView(d);
  const tabs = d.installed ? `<div class="tabs ml__tabs" role="tablist">${[["inbox", t("Inbox"), !d.running], ["settings", t("Settings"), false]]
    .map(([id, l, off]) => `<button type="button" role="tab" aria-selected="${id === view}" class="${id === view ? "is-active" : ""}" data-action="mail-view" data-arg="${id}"${off ? ` disabled title="${esc(t("Turn Mailpit on to receive mail from your sites."))}"` : ""}>${id === "inbox" ? icon("mail", 14) + " " : ""}${esc(l)}</button>`).join("")}
    ${view === "inbox" ? `<span class="ml__tabacts"><button type="button" class="btn btn--ghost btn--sm" data-action="site-open" data-arg="${esc(d.ui_url)}">${icon("external", 14)} ${esc(t("Open in browser"))}</button></span>` : ""}</div>` : "";
  if (view === "inbox") return `${head}${tabs}<div class="ml__frame"><iframe src="${esc(d.ui_url)}" title="Mailpit" referrerpolicy="no-referrer"></iframe></div>`;
  return `<span id="mail-live" hidden></span>${head}${tabs}<div class="ml">
    <div class="ml__top">${programCard(d)}${d.installed ? inboxCard(d) : ""}</div>${deliveryCards(d)}</div>`;
}

/* ---------------------------------------------------------------- a site's Mail tab */

const effective = (d, own) => {
  const m = !own || own === "default" ? d.relay.mode : own;
  if (!d.relay_ready) return "off";
  if (m === "matching" && !d.matching_ready) return "off";
  return m;
};

export function mailSitePanel(x) {
  if (!MAIL.data && !MAIL.err) queueMicrotask(loadMail);
  const d = MAIL.data;
  const live = `<span id="mail-live" hidden></span>`;
  if (!d) return `<section class="spanel">${live}<p class="subtle">${esc(MAIL.err || t("Loading…"))}</p></section>`;
  const own = x.mail || "default";
  const eff = effective(d, own);
  const items = [["default", "Follow the default", t("Currently: {m}. Change it on the Mail page.", { m: modeName(d.relay.mode) }), ""], ...MODES.map(([id, ti, h, tone]) => [id, ti, h, tone])];
  const off = (id) => (id === "matching" && !d.matching_ready) || (id === "all" && !d.relay_ready);
  let warn = "";
  if (!d.installed) warn = t("Mailpit is not installed, so this site's mail is not caught. Install it on the Mail page.");
  else if (!d.enabled || !d.running) warn = t("Mailpit is off, so this site's mail is not caught. Turn it on on the Mail page.");
  else if (!d.relay_ready) warn = t("To send mail out for real, set an SMTP account on the Mail page first.");
  else if (!d.matching_ready) warn = t("To use “listed recipients”, list the allowed addresses on the Mail page first.");
  const test = d.running ? `<div class="ml__test"><input id="ml-stest" type="email" value="${esc(MAIL.testTo)}" placeholder="you@example.com" autocomplete="off" spellcheck="false" aria-label="${esc(t("Send a test mail to"))}">
      ${Button({ label: t("Send test mail"), action: "mail-site-test", arg: eff, iconName: "play", loading: MAIL.busy === "test" })}</div>` : "";
  return `<section class="spanel ml__site">${live}<div class="bk__head"><h4>${icon("mail", 15)}${esc(t("Mail sent by this site"))}</h4>
      <div class="bk__acts">${d.running ? Button({ label: t("Open inbox"), action: "mail-inbox", iconName: "mail" }) : ""}<button type="button" class="btn btn--ghost btn--sm" data-action="nav" data-arg="mail">${esc(t("Mail settings"))}</button></div></div>
    <p class="subtle">${esc(t("Mail from this site always lands in the inbox. Choose what else happens to it:"))}</p>
    ${modeCards(items, own, "mail-site", (id) => x.domain + "|" + id, off)}
    <p class="${eff === "all" ? "warn-text" : "subtle"}">${icon("info", 14)} ${esc(t("This site: {m}.", { m: modeName(eff) }))}</p>
    ${warn ? `<p class="warn-text">${icon("alert", 14)} ${esc(warn)}</p>` : ""}${test}</section>`;
}

/* ---------------------------------------------------------------- actions */

async function run(key, fn) {
  MAIL.busy = key; ctx.rerender(true);
  try { await fn(); } catch (e) { toast(String(e), "bad"); }
  MAIL.busy = "";
  await loadMail();
}

export const MAIL_ACTIONS = {
  "mail-relay-test": () => {
    grab();
    const g = MAIL.draft, r = MAIL.data.relay;
    const changed = ["host", "security", "auth", "user"].some((k) => g[k] !== undefined && String(g[k]) !== String(r[k])) || (g.port !== undefined && Number(g.port) !== r.port) || (g.only !== undefined && g.only !== r.only) || !!g.pass;
    if (!(g.host ?? r.host)) { toast(t("Enter the SMTP server first."), "bad"); return; }
    if (changed) return save(r.mode, g, true);                       // typed something: save it, which also tests it
    return run("relaytest", () => tryAccount(false));
  },
  "mail-view": (v) => { MAIL.view = v; ctx.rerender(true); },
  "mail-inbox": () => { MAIL.view = "inbox"; if (ctx.state && ctx.state.page === "mail") ctx.rerender(true); else ctx.go("mail"); },
  "mail-mode": (m) => { grab(); MAIL.mode = m; ctx.rerender(true); },
  "mail-install": () => run("install", async () => { await api("POST", "/api/mail/install"); }),
  "mail-update": () => run("update", async () => { await api("POST", "/api/mail/update"); }),
  "mail-check": () => checkNow(false),
  "mail-on": () => run("on", async () => { await api("POST", "/api/mail/start"); toast(t("Mail is on"), "ok"); }),
  "mail-off": () => run("off", async () => { await api("POST", "/api/mail/stop"); toast(t("Mail is off"), "ok"); }),
  "mail-test": () => {
    MAIL.testTo = val("ml-test") || "";
    return sendTest(val("ml-testmode") || "off");
  },
  "mail-site-test": (mode) => {
    MAIL.testTo = val("ml-stest") || "";
    return sendTest(mode || "off");
  },
  "mail-clear": async () => {
    if (!(await confirmDialog({ title: t("Empty the inbox?"), text: t("All caught messages are deleted."), confirmLabel: t("Delete"), danger: true }))) return;
    return run("clear", async () => { await api("DELETE", "/api/mail/messages"); });
  },
  "mail-save": () => {
    grab();
    const g = MAIL.draft, r = MAIL.data.relay;
    const mode = MAIL.mode || r.mode;
    if (mode === "all" && r.mode !== "all") {
      return confirmDialog({ title: t("Send everything out by default?"), text: t("New sites will deliver every mail for real. Make sure you are not working on a copy of a live site with real customers."), confirmLabel: t("Send everything out"), danger: true }).then((ok) => { if (ok) save(mode, g); });
    }
    return save(mode, g);
  },
  "mail-site": async (arg) => {
    const [domain, mode] = String(arg).split("|");
    if (mode === "all" && !(await confirmDialog({ title: t("Send everything out from this site?"), text: t("Every mail this site sends will be delivered for real, to whoever it is addressed to. A copy of a live site's database can hold real customers."), confirmLabel: t("Send everything out"), danger: true }))) return;
    return run("site", async () => {
      await api("POST", `/api/sites/${encodeURIComponent(domain)}/mail`, { mode });
      await ctx.refresh();
      toast(t("Mail setting saved for {d}", { d: domain }), "ok");
    });
  },
};

function sendTest(mode) {
  return run("test", async () => {
    const r = await api("POST", "/api/mail/test", { to: MAIL.testTo || "test@example.com", mode });
    toast(r.left_computer ? t("Test mail sent to {to}, and passed on for real", { to: r.to }) : t("Test mail kept in the inbox ({to})", { to: r.to }), "ok");
  });
}

function save(mode, g, keepDefault) {
  const relay = { mode, host: g.host ?? MAIL.data.relay.host, port: Number(g.port) || MAIL.data.relay.port || 587, security: g.security ?? MAIL.data.relay.security, auth: g.auth ?? MAIL.data.relay.auth, user: g.user ?? MAIL.data.relay.user, only: g.only === undefined ? MAIL.data.relay.only : g.only };
  if (g.pass) relay.pass = g.pass;
  return run("save", async () => {
    await api("PUT", "/api/mail/settings", { relay });
    await ctx.refresh();
    if (!keepDefault) MAIL.mode = null;
    MAIL.draft = {};
    toast(t("Mail settings saved"), "ok");
    if (relay.host) await tryAccount(true);
  });
}
/* the same call for the button and for "after Save": says what happened in one toast (the steps are shown in the card) */
async function tryAccount(afterSave) {
  try {
    const r = await api("POST", "/api/mail/relay-test");
    toast(r.ok ? t("Connected: {h} accepted the connection and the login.", { h: r.host + ":" + r.port }) : (afterSave ? t("Saved, but the connection failed: {e}", { e: r.error }) : t("The connection failed: {e}", { e: r.error })), r.ok ? "ok" : "bad");
  } catch (e) { toast(String(e), "bad"); }
}
