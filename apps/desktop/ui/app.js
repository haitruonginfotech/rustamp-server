const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
let phpRuntimes = [];

function msg(el, text, ok) { el.textContent = text; el.className = "msg " + (ok ? "ok" : "err"); }

async function boot() {
  try {
    const r = await invoke("ensure_daemon");
    setDaemon(true, r === "started" ? "daemon started" : "daemon running");
  } catch (e) { setDaemon(false, "daemon offline"); msg($("sites-empty"), String(e), false); $("sites-empty").hidden = false; return; }
  await refresh();
  try { phpRuntimes = (await invoke("php_runtimes")).runtimes || []; } catch { phpRuntimes = []; }
  fillPhp();
  setInterval(refresh, 4000);
}

function setDaemon(ok, text) { const d = $("daemon"); d.textContent = text; d.className = "pill " + (ok ? "ok" : "bad"); }

async function refresh() {
  try {
    const s = await invoke("status");
    setDaemon(true, `daemon up · HTTPS :${s.https_port}`);
    renderSites(s);
    $("info").textContent = `version ${s.version}\ndata: ${s.data_dir}\nCA: ${s.ca_path}\nHTTP :${s.http_port}  HTTPS :${s.https_port}  control :${s.control_port}`;
  } catch (e) { setDaemon(false, "daemon offline"); }
}

function renderSites(s) {
  const tb = $("sites"); tb.innerHTML = "";
  $("sites-empty").hidden = s.sites.length > 0;
  for (const x of s.sites) {
    const src = x.kind === "proxy" ? `→ 127.0.0.1:${x.port}` : esc(x.root) + (x.php_dir ? `<br><span class="muted">PHP: ${esc(x.php_dir)}</span>` : "");
    const status = x.error ? `<span class="badge bad" title="${esc(x.error)}">error</span><br><span class="muted">${esc(x.error)}</span>`
      : x.running ? `<span class="badge ok">running</span>` : `<span class="badge warn">stopped</span>`;
    const tr = document.createElement("tr");
    tr.innerHTML = `<td>${status}</td><td><button class="link" data-open="${esc(x.url)}">${esc(x.url.replace("https://", ""))}</button></td><td>${esc(x.kind)}</td><td>${x.kind === "proxy" ? esc(src) : src}</td><td><button class="danger" data-rm="${esc(x.domain)}">Remove</button></td>`;
    tb.appendChild(tr);
  }
}

$("sites").addEventListener("click", async (e) => {
  const open = e.target.dataset.open, rm = e.target.dataset.rm;
  if (open) { try { await invoke("open_site", { url: open }); } catch (err) { alert(err); } }
  if (rm && confirm(`Remove ${rm} from RUSTAMP?\nYour files are NOT deleted.`)) {
    try { await invoke("remove_site", { domain: rm }); await refresh(); } catch (err) { alert(err); }
  }
});

document.querySelectorAll("nav button").forEach((b) => b.addEventListener("click", () => {
  document.querySelectorAll("nav button").forEach((x) => x.classList.toggle("active", x === b));
  for (const t of ["sites", "add", "doctor", "setup"]) $("tab-" + t).hidden = t !== b.dataset.tab;
  if (b.dataset.tab === "doctor") loadDoctor();
}));

function fillPhp() {
  const sel = $("f-php"); sel.innerHTML = "";
  if (!phpRuntimes.length) sel.innerHTML = `<option value="">(none found automatically)</option>`;
  for (const r of phpRuntimes) { const o = document.createElement("option"); o.value = r.dir; o.textContent = `[${r.origin}] ${r.dir}`; sel.appendChild(o); }
}

function kindUi() {
  const k = $("f-kind").value;
  $("row-root").hidden = k === "proxy"; $("row-php").hidden = k !== "php"; $("row-port").hidden = k !== "proxy";
}
$("f-kind").addEventListener("change", kindUi); kindUi();
$("f-name").addEventListener("input", () => { $("f-preview").textContent = ($("f-name").value || "name").toLowerCase().replace(/\.test$/, ""); });

$("add-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const kind = $("f-kind").value;
  const args = { domain: $("f-name").value, kind, root: null, phpDir: null, port: null };
  if (kind !== "proxy") args.root = $("f-root").value.trim();
  if (kind === "php") args.phpDir = $("f-php-custom").value.trim() || $("f-php").value || null;
  if (kind === "proxy") args.port = parseInt($("f-port").value, 10) || null;
  try {
    await invoke("add_site", args);
    msg($("add-msg"), "Added. Run Setup once (certificate + hosts) if you have not already.", true);
    $("f-name").value = ""; await refresh();
  } catch (err) { msg($("add-msg"), String(err), false); }
});

async function loadDoctor() {
  try {
    const d = await invoke("doctor"); const tb = $("doctor"); tb.innerHTML = "";
    for (const p of d.ports) {
      const cls = p.status === "free" ? "ok" : p.status === "rustamp" ? "ok" : "warn";
      const who = p.holders.map((h) => `${esc(h.process)} (PID ${esc(h.pid)}, ${esc(h.addr)})`).join("<br>");
      const tr = document.createElement("tr");
      tr.innerHTML = `<td>${p.port}</td><td>${esc(p.role)}</td><td><span class="badge ${cls}">${esc(p.status)}</span></td><td>${who}</td>`;
      tb.appendChild(tr);
    }
  } catch (e) { $("doctor").innerHTML = `<tr><td colspan="4" class="msg err">${esc(e)}</td></tr>`; }
}
$("doctor-refresh").addEventListener("click", loadDoctor);

$("btn-trust").addEventListener("click", async () => { try { msg($("msg-trust"), await invoke("trust_ca"), true); } catch (e) { msg($("msg-trust"), String(e), false); } });
$("btn-hosts").addEventListener("click", async () => { try { msg($("msg-hosts"), await invoke("apply_hosts"), true); } catch (e) { msg($("msg-hosts"), String(e), false); } });

let pendingUpdate = null;
async function loadVersion() { try { $("app-version").textContent = await invoke("app_version"); } catch {} }

$("btn-check").addEventListener("click", async () => {
  const m = $("msg-update"); $("btn-install").hidden = true; pendingUpdate = null; $("update-notes").textContent = "";
  try {
    const updater = window.__TAURI__.updater;
    if (!updater) throw new Error("updater not available in this build");
    const u = await updater.check();
    if (!u) { msg(m, "You are on the latest version.", true); return; }
    pendingUpdate = u; $("btn-install").hidden = false;
    msg(m, `Version ${u.version} is available.`, true);
    $("update-notes").textContent = u.body || "";
  } catch (e) { msg(m, "Could not check for updates: " + e, false); }
});

$("btn-install").addEventListener("click", async () => {
  if (!pendingUpdate) return;
  const m = $("msg-update");
  if (!confirm("RUSTAMP will stop your local sites, install the update and restart. Continue?")) return;
  try {
    msg(m, "Stopping daemon…", true); await invoke("stop_daemon");
    msg(m, "Downloading and installing…", true);
    await pendingUpdate.downloadAndInstall();
    await window.__TAURI__.process.relaunch();
  } catch (e) {
    msg(m, "Update failed: " + e, false);
    try { await invoke("ensure_daemon"); } catch {}   // bring the sites back up
  }
});

loadVersion();
boot();
