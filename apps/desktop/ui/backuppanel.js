// Per-site database backups (Database tab): plain .sql files in <project>/backup/sql/.
import { esc, icon, toast, confirmDialog } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api } from "./ctx.js";

const B = { by: {}, loading: {}, busy: "" };
const url = (d, rest = "") => `/api/sites/${encodeURIComponent(d)}/backups${rest}`;
const fmtSize = (n) => (n >= 1073741824 ? (n / 1073741824).toFixed(2) + " GB" : n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : n >= 1024 ? Math.round(n / 1024) + " KB" : n + " B");
const when = (ms) => { const d = new Date(ms), p = (n) => String(n).padStart(2, "0"); return `${p(d.getDate())}/${p(d.getMonth() + 1)}/${d.getFullYear()} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`; };

export async function loadBackups(domain) {
  B.loading[domain] = true;
  try { B.by[domain] = { info: await api("GET", url(domain)), err: "" }; } catch (e) { B.by[domain] = { info: null, err: String(e) }; }
  B.loading[domain] = false;
  ctx.rerender(true);
}

export function backupsPanel(x) {
  if (!x.database) return "";
  const d = x.domain;
  if (!B.by[d] && !B.loading[d]) queueMicrotask(() => loadBackups(d));
  const s = B.by[d], info = s?.info;
  const busy = !!B.busy;
  const off = busy || (info && !info.db_running);
  const head = `<div class="bk__head"><h4>${icon("download", 15)}${esc(t("Database backups"))}</h4><div class="bk__acts">
    <button type="button" class="btn btn--primary btn--sm" data-action="backup-now" data-arg="${esc(d)}"${off ? " disabled" : ""}>${icon("plus", 14)}<span>${esc(B.busy === `${d}|now` ? t("Backing up…") : t("Backup now"))}</span></button>
    <button type="button" class="btn btn--ghost btn--sm" data-action="open-folder" data-arg="${esc(info?.dir || "")}"${info?.dir ? "" : " disabled"}>${icon("folder", 14)}<span>${esc(t("Open folder"))}</span></button></div></div>`;
  let body;
  if (!s) body = `<p class="subtle">${esc(t("Loading…"))}</p>`;
  else if (s.err) body = `<p class="warn-text">${esc(s.err)}</p>`;
  else {
    const files = info.files || [];
    const hint = !info.db_running ? `<p class="warn-text sp-note">${esc(t("The database server is not running: start it on the Databases page to back up or restore."))}</p>` : "";
    const rows = files.map((f) => {
      const safety = f.name.includes("-before-restore");
      return `<div class="bk__row"><span class="bk__n"><b>${esc(f.name)}</b>${safety ? `<span class="mcp__badge">${esc(t("before restore"))}</span>` : ""}</span><span class="subtle">${esc(when(f.mtime))}</span><span class="bk__s">${esc(fmtSize(f.size))}</span>
        <span class="bk__b"><button type="button" class="btn btn--ghost btn--sm" data-action="backup-restore" data-arg="${esc(d + "|" + f.name)}"${off ? " disabled" : ""}>${esc(B.busy === `${d}|${f.name}` ? t("Restoring…") : t("Restore"))}</button><button type="button" class="btn btn--ghost btn--sm" data-action="backup-delete" data-arg="${esc(d + "|" + f.name)}"${busy ? " disabled" : ""}>${esc(t("Delete"))}</button></span></div>`;
    }).join("");
    const mir = `<div class="bk__mirror"><label class="bk__ml" for="bk-mirror">${esc(t("Also copy each new backup to a folder"))}</label>
      <div class="bk__mrow"><input id="bk-mirror" class="input" type="text" spellcheck="false" placeholder="${esc(t("e.g. G:\\My Drive\\rustamp-backup"))}" value="${esc(info.mirror || "")}">
      <label class="bk__on"><input type="checkbox" id="bk-mirror-on"${info.mirror_enabled ? " checked" : ""}> ${esc(t("On"))}</label>
      <button type="button" class="btn btn--ghost btn--sm" data-action="backup-mirror-save" data-arg="${esc(d)}"${busy ? " disabled" : ""}>${esc(t("Save"))}</button>
      <button type="button" class="btn btn--ghost btn--sm" data-action="backup-mirror-sync" data-arg="${esc(d)}"${busy || !info.mirror ? " disabled" : ""}>${esc(B.busy === `${d}|sync` ? t("Copying…") : t("Copy existing"))}</button></div>
      <p class="subtle sp-note">${esc(t("Off by default. Point it at a Google Drive for Desktop, OneDrive or Dropbox folder and the cloud client uploads the copy. Backups contain your site data; RUSTAMP sends nothing itself."))}</p></div>`;
    body = `${hint}<p class="subtle sp-note">${esc(t("Saved as plain .sql in"))} <code>${esc(info.dir)}</code>. ${esc(t("Git ignores this folder."))}</p>
      ${rows ? `<div class="bk__list">${rows}</div>` : `<p class="subtle">${esc(t("No backups yet. Press Backup now."))}</p>`}${mir}`;
  }
  return `<section class="bk">${head}${body}</section>`;
}

async function work(key, domain, fn) {
  B.busy = key; ctx.rerender(true);
  try { await fn(); } catch (e) { toast(String(e), "bad"); }
  B.busy = "";
  await loadBackups(domain);
}

export const BACKUP_ACTIONS = {
  "backup-now": (d) => work(`${d}|now`, d, async () => {
    const r = await api("POST", url(d));
    toast(t("Backup saved: {n} ({s})", { n: r.name, s: fmtSize(r.size) }), "ok");
    if (r.mirror && !r.mirror.ok) toast(t("Saved locally, but the copy to your folder failed: {e}", { e: r.mirror.error }), "bad");
  }),
  "backup-mirror-save": (d) => work(`${d}|mirror`, d, async () => {
    const r = await api("POST", url(d, "/settings"), { mirror: document.getElementById("bk-mirror")?.value || "", enabled: !!document.getElementById("bk-mirror-on")?.checked });
    toast(r.mirror_enabled ? t("Copy to your folder is on") : t("Copy to your folder is off"), "ok");
  }),
  "backup-mirror-sync": (d) => work(`${d}|sync`, d, async () => {
    const r = await api("POST", url(d, "/sync"));
    toast(t("Copied {n} file(s)", { n: r.copied }), "ok");
  }),
  "backup-restore": async (a) => {
    const [d, name] = String(a).split("|");
    const ok = await confirmDialog({ title: t("Restore this backup?"), text: t("The database of this site is overwritten with {n}. The current state is saved first as a “before restore” file, so you can undo it.", { n: name }), confirmLabel: t("Restore"), danger: true });
    if (!ok) return;
    return work(`${d}|${name}`, d, async () => {
      const r = await api("POST", url(d, "/restore"), { file: name });
      toast(t("Restored. Previous state saved as {n}", { n: r.safety }), "ok");
    });
  },
  "backup-delete": async (a) => {
    const [d, name] = String(a).split("|");
    const ok = await confirmDialog({ title: t("Delete this backup file?"), text: name, confirmLabel: t("Delete"), danger: true });
    if (!ok) return;
    return work(`${d}|del`, d, async () => { await api("DELETE", url(d, `/${encodeURIComponent(name)}`)); });
  },
};
