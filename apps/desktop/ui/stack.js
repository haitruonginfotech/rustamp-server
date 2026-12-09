import { esc, icon, StatusPill, Button, PageSection, DataTable, EmptyStateCard, toast, confirmDialog, pending } from "./components.js";
import { t } from "./i18n.js";
import { ctx, api, invoke } from "./ctx.js";
import { busy, progress } from "./phpmgr.js";

// MySQL / Nginx / Apache builds under <root>\bin\<kind>: list, and move in from Laragon / LocalWP.
// Nginx and Node.js can also be downloaded from their publishers (nginx.org, nodejs.org). Running them comes later.

const SOURCE = { nginx: "nginx.org", nodejs: "nodejs.org", python: "nuget.org (Python Software Foundation)", mysql: "dev.mysql.com", mariadb: "downloads.mariadb.org" };
const REL = {}; // kind -> { list, err, loading }
const dl = (kind) => ctx.state.stack?.[kind]?.downloads || [];
export const stackBusy = () => Object.keys(ctx.state.stack || {}).filter((k) => dl(k).some(busy));

export async function loadStackReleases(kind, force = false) {
  const r = (REL[kind] = REL[kind] || { list: null, err: "", loading: false });
  if (r.loading || (r.list && !force)) return;
  r.loading = true; r.err = ""; ctx.rerender();
  try { r.list = (await api("GET", `/api/stack/${kind}/releases`)).releases || []; }
  catch (e) { r.err = String(e); r.list = r.list || []; }
  r.loading = false; ctx.rerender();
}

function releasesSection(kind, title) {
  const d = ctx.state.stack[kind];
  const r = REL[kind] || { list: null, err: "", loading: false };
  const src = SOURCE[kind];
  let body;
  if (r.loading && !r.list) body = `<div class="table-wrap"><div class="empty-row">${esc(t("Loading the version list from {s}…", { s: src }))}</div></div>`;
  else if (r.err && !(r.list || []).length) body = `<div class="note note--bad">${esc(t("Could not load the version list: {e}", { e: r.err }))}<br>${esc(t("You can still download a build yourself and unzip it into the folder above."))}</div>`;
  else body = DataTable({ columns: [
    { label: t("Version"), render: (x) => `<div class="cell-title">${esc(title)} ${esc(x.version)}</div><div class="cell-sub">${esc(x.channel)}</div>` },
    { label: t("Size"), render: (x) => `<span class="num">${esc(x.size || "")}</span>` },
    { label: t("Checksum"), render: (x) => `<span class="muted">${esc(x.checksum ? t("Verified against the publisher's checksum") : t("HTTPS only (no checksum published)"))}</span>` },
    { label: t("Status"), cls: "right", render: (x) => {
      const j = dl(kind).find((q) => q.id === x.id);
      if (busy(j)) return progress(j);
      if (j && j.state === "error") return `<span class="msg err" title="${esc(j.error)}">${esc(j.error)}</span> ${Button({ label: t("Retry"), variant: "secondary", action: "stack-download", arg: `${kind}|${x.id}` })}`;
      if (x.installed || d.installed.some((i) => i.id === x.id) || (j && j.state === "done")) return StatusPill({ tone: "ok", value: t("Installed") });
      return Button({ label: t("Download"), variant: "secondary", action: "stack-download", arg: `${kind}|${x.id}`, iconName: "download" });
    } },
  ], rows: r.list || [] });
  return PageSection({ title: t("Available from {s}", { s: src }), subtitle: t("Official builds for Windows x64, unpacked into your folder."), actions: Button({ label: t("Reload list"), variant: "ghost", action: "stack-reload", arg: kind, iconName: "refresh" }), body });
}

export async function loadStack(kind, manual = false) {
  // Await first, then merge: two loads in flight (Apache + Nginx, MySQL + MariaDB) must not overwrite each other.
  let d;
  try { d = await api("GET", `/api/stack/${kind}`); }
  catch (e) { if (manual) toast(String(e), "bad"); d = ctx.state.stack?.[kind] || { folder: "", installed: [], external: [], downloads: [] }; }
  ctx.state.stack = { ...(ctx.state.stack || {}), [kind]: d };
  ctx.rerender();
  if (ctx.state.stack?.[kind]?.can_download) loadStackReleases(kind);
}

export function stackSection(kind, title) {
  const d = ctx.state.stack?.[kind];
  const actions = Button({ label: t("Open folder"), variant: "ghost", action: "open-folder", arg: d?.folder || "", iconName: "folder", disabled: !d?.folder });
  if (!d) return PageSection({ title, body: `<div class="table-wrap"><div class="empty-row">${esc(t("Scanning…"))}</div></div>` });
  const installed = d.installed.length
    ? DataTable({ columns: [
        { label: t("Default"), render: (x) => `<button type="button" class="radio${x.is_default ? " is-on" : ""}" data-action="stack-default" data-arg="${esc(kind)}|${esc(x.id)}" title="${esc(x.is_default ? t("Default {n}", { n: title }) : t("Make default"))}" aria-pressed="${x.is_default}">${x.is_default ? icon("check", 14) : ""}</button>` },
        { label: t("Version"), render: (x) => `<div class="cell-title">${esc(title)} ${esc(x.version)}</div><div class="cell-sub">${esc(x.id)}</div>` },
        { label: t("Location"), render: (x) => `<span class="mono muted">${esc(x.dir)}</span>` },
      ], rows: d.installed })
    : `<div class="note">${esc(d.can_download ? t("Nothing installed yet. Download one below, copy one in from Laragon or LocalWP, or unzip one into {f}.", { f: d.folder }) : t("Nothing installed yet. Copy a build in from Laragon or LocalWP below, or unzip one into {f}.", { f: d.folder }))}</div>`;
  const ext = d.external.length
    ? `<h3 class="subhead">${esc(t("Found in Laragon / LocalWP"))}</h3>` + DataTable({ columns: [
        { label: t("Version"), render: (x) => `<div class="cell-title">${esc(title)} ${esc(x.version)}</div><div class="cell-sub">${esc(x.origin)}</div>` },
        { label: t("Location"), render: (x) => `<span class="mono muted">${esc(x.build)}</span>` },
        { label: t("Actions"), cls: "right", render: (x) => {
          const k = `${kind}|${x.build}`, copying = pending.has("copy|" + k), moving = pending.has("move|" + k), any = copying || moving;
          return `<div class="row-actions">${Button({ label: copying ? t("Copying…") : t("Copy to RUSTAMP"), variant: "secondary", action: "stack-copy", arg: k, iconName: "download", loading: copying, disabled: any })}${Button({ label: moving ? t("Moving…") : t("Move"), variant: "ghost", action: "stack-import", arg: k, loading: moving, disabled: any })}</div>`;
        } },
      ], rows: d.external })
    : "";
  const rel = d.can_download ? releasesSection(kind, title) : kind === "apache"
    ? PageSection({ title: t("Download Apache yourself"), body: `<div class="note">${esc(t("The Apache project publishes only source code, so there is no official Windows download to fetch from here. Get a Windows build from Apache Lounge (apachelounge.com), unzip it into {f}, or copy one in from Laragon or LocalWP above.", { f: d.folder }))}</div>` }) : "";
  return PageSection({ title, subtitle: t("Stored in {f}", { f: d.folder }) + (d.installed.length > 1 ? " · " + t("Tick the default build.") : ""), actions, body: installed }) + rel + (ext ? PageSection({ title: t("Found in Laragon / LocalWP"), body: ext.replace(/^<h3[^>]*>.*?<\/h3>/, "") }) : "");
}

export const STACK_ACTIONS = {
  "stack-default": async (a) => {
    const i = a.indexOf("|"), kind = a.slice(0, i), id = a.slice(i + 1);
    try { ctx.state.stack = { ...(ctx.state.stack || {}), [kind]: await api("POST", `/api/stack/${kind}/default`, { id }) }; toast(t("Default changed")); ctx.rerender(); } catch (e) { toast(String(e), "bad"); }
  },
  "stack-reload": (kind) => loadStackReleases(kind, true),
  "stack-download": async (a) => {
    const i = a.indexOf("|"), kind = a.slice(0, i), id = a.slice(i + 1);
    try { await api("POST", `/api/stack/${kind}/download`, { id }); toast(t("Download started")); await loadStack(kind); } catch (e) { toast(String(e), "bad"); }
  },
  "stack-copy": async (a) => {
    const i = a.indexOf("|"), kind = a.slice(0, i), build = a.slice(i + 1);
    const key = `copy|${kind}|${build}`;
    pending.add(key); ctx.rerender();
    try {
      const r = await api("POST", `/api/stack/${kind}/import`, { build, copy: true });
      ctx.state.stack = { ...(ctx.state.stack || {}), [kind]: r.overview };
      toast(t("Copied into RUSTAMP. The original is untouched."));
    } catch (e) { toast(String(e), "bad"); }
    finally { pending.delete(key); ctx.rerender(); }
  },
  "stack-import": async (a) => {
    const i = a.indexOf("|"), kind = a.slice(0, i), build = a.slice(i + 1);
    const to = ctx.state.stack?.[kind]?.folder || "";
    if (!(await confirmDialog({ title: t("Move this into RUSTAMP?"), text: t("The folder {f} is moved to {to}. The app it came from (Laragon or LocalWP) will no longer find it. Close that app first. Databases and site files are not touched.", { f: build, to }), confirmLabel: t("Move") }))) return;
    const key = `move|${kind}|${build}`;
    pending.add(key); ctx.rerender();
    try {
      const r = await api("POST", `/api/stack/${kind}/import`, { build });
      ctx.state.stack = { ...(ctx.state.stack || {}), [kind]: r.overview };
      toast(r.warning || t("Moved into RUSTAMP"), r.warning ? "bad" : "ok");
    } catch (e) { toast(String(e), "bad"); }
    finally { pending.delete(key); ctx.rerender(); }
  },
};
