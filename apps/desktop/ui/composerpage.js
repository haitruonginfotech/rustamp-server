// Composer as an app, like phpMyAdmin: its card shows the version, looks for a newer one on getcomposer.org and updates it.
// Running Composer commands is left to Composer itself (the Laravel installer already uses this copy).
import { esc, icon, toast, Button } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api } from "./ctx.js";

const CP = { info: null, err: "", latest: null, checking: false, busy: "" }; // busy: "" | "download" | "update"
// Which PHP runs Composer (a folder name under bin\\php); empty = the default PHP. Remembered between sessions.
let PHP = "";
try { PHP = localStorage.getItem("rustamp.composer.php") || ""; } catch { /* not remembered */ }
const q = () => (PHP ? "?php=" + encodeURIComponent(PHP) : "");
const reqBody = () => ({ php: PHP });

export async function loadComposer() {
  try { CP.info = await api("GET", "/api/composer" + q()); CP.err = ""; } catch (e) { CP.err = String(e); }
  ctx.rerender(true);
  if (CP.info?.installed && !CP.latest) checkLatest(true);
}

// Asks getcomposer.org for the newest version. `quiet` = no message when it cannot be reached (the page opening).
async function checkLatest(quiet) {
  if (CP.checking) return;
  CP.checking = true; ctx.rerender(true);
  try {
    CP.latest = await api("GET", "/api/composer/latest" + q());
    if (!CP.latest.ok && !quiet) toast(t("Cannot reach getcomposer.org to look for a newer Composer."), "bad");
  } catch (e) { CP.latest = null; if (!quiet) toast(String(e), "bad"); }
  CP.checking = false; ctx.rerender(true);
}

export function composerPage(pageTitle) {
  const head = pageTitle("Composer", t("The PHP package manager. RUSTAMP keeps its own copy, so nothing has to be installed in Windows."));
  const i = CP.info;
  if (!i) return head + `<div class="table-wrap"><div class="empty-row">${esc(CP.err || t("Loading…"))}</div></div>`;
  const L = CP.latest, busy = !!CP.busy;
  let body = "";
  if (i.has_php === false) body += `<div class="note note--bad">${esc(t("Composer needs PHP. Download a PHP version on the PHP page first."))}</div>`;
  let status = "", acts = "";
  if (!i.installed) {
    status = `<div class="note">${esc(t("Composer is not downloaded yet. RUSTAMP downloads it from getcomposer.org into {p}.", { p: i.folder }))}</div>`;
    acts = Button({ label: CP.busy === "download" ? t("Downloading…") : t("Download Composer"), variant: "primary", action: "cmp-install", iconName: "download", loading: CP.busy === "download", disabled: busy });
  } else {
    if (CP.busy === "update") status = `<div class="note note--row"><i class="spin" aria-hidden="true"></i><span>${esc(t("Updating Composer…"))}</span></div>`;
    else if (CP.checking) status = `<div class="note note--row"><i class="spin" aria-hidden="true"></i><span>${esc(t("Checking…"))}</span></div>`;
    else if (L && !L.ok) status = `<div class="note note--bad">${esc(t("Cannot reach getcomposer.org to look for a newer Composer."))}</div>`;
    else if (L?.update) status = `<div class="note note--row note--new">${icon("download", 14)}<span>${esc(t("New version {v} is available", { v: L.latest }))}</span></div>`;
    else if (L) status = `<div class="note note--row">${icon("check", 14)}<span>${esc(t("You have the newest version ({v})", { v: L.latest }))}</span></div>`;
    acts = Button({ label: CP.checking ? t("Checking…") : t("Check update"), variant: "secondary", action: "cmp-check", iconName: "refresh", loading: CP.checking, disabled: CP.checking || busy });
    if (L?.update) acts += Button({ label: t("Update to {v}", { v: L.latest }), variant: "primary", action: "cmp-update", iconName: "download", disabled: busy });
  }
  const phps = i.phps || [];
  const sel = phps.length ? `<div class="tool__meta"><div><span>${esc(t("PHP version"))}</span><select id="cmp-php" aria-label="${esc(t("PHP version"))}"${busy || CP.checking ? " disabled" : ""}>${phps.map((p) => `<option value="${esc(p.id)}"${p.id === i.php ? " selected" : ""}>PHP ${esc(p.version || p.id)}${p.is_default ? " · " + esc(t("default")) : ""}</option>`).join("")}</select></div></div>` : "";
  const ver = i.version ? `<span class="pill pill--sm pill--accent"><b>v${esc(i.version)}</b></span>` : i.installed ? `<span class="pill pill--sm"><b>${esc(t("version unknown"))}</b></span>` : "";
  body += `<div class="tools"><div class="tool">
    <div class="tool__head"><div class="tool__title"><b>Composer</b>${ver}</div>
      <button type="button" class="link" data-action="pma-open" data-arg="https://getcomposer.org/" title="${esc(t("Official website"))}">getcomposer.org${icon("external", 13)}</button></div>
    <div class="tool__meta"><div><span>${esc(t("Folder"))}</span><code>${esc(i.folder)}</code></div></div>
    ${sel}
    ${status}
    <div class="tool__actions">${acts}</div>
  </div></div>
  <p class="muted tool__foot">${esc(t("Composer runs only inside RUSTAMP. Creating a Laravel site uses this copy to download its packages; nothing is installed in Windows."))}</p>`;
  return head + body;
}

// The PHP select is a plain <select>: pick a version, then ask again which Composer that PHP runs.
document.addEventListener("change", (e) => {
  if (e.target?.id !== "cmp-php") return;
  PHP = e.target.value;
  try { localStorage.setItem("rustamp.composer.php", PHP); } catch { /* not remembered */ }
  CP.latest = null;
  loadComposer();
});

export const COMPOSER_ACTIONS = {
  "cmp-check": () => checkLatest(false),
  "cmp-install": async () => {
    CP.busy = "download"; ctx.rerender(true);
    try { CP.info = await api("POST", "/api/composer/install", reqBody()); toast(t("Composer is ready.")); CP.latest = null; checkLatest(true); } catch (e) { toast(String(e), "bad"); }
    CP.busy = ""; ctx.rerender(true);
  },
  "cmp-update": async () => {
    CP.busy = "update"; ctx.rerender(true);
    try { CP.info = await api("POST", "/api/composer/update", reqBody()); toast(t("Composer is up to date.")); CP.latest = null; await checkLatest(true); } catch (e) { toast(String(e), "bad"); }
    CP.busy = ""; ctx.rerender(true);
  },
};
