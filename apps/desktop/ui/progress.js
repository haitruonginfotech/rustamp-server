// Full-window progress overlay for long jobs (creating a site, installing WordPress…): a live step list, an optional
// download bar, then the result or the error. Nothing here talks to the daemon; the caller reports what it is doing.
import { esc, icon } from "./components.js";
import { t } from "./i18n.js";

const fmtMb = (n) => (n / 1048576).toFixed(n >= 10485760 ? 0 : 1);

/**
 * steps: [{ id, label }]. Returns { start, done, skip, progress, finish, fail, close, setTitle }.
 * onClose(phase) runs when the person dismisses it: phase is "ok" after finish(), "bad" after fail().
 */
export function openProgress({ title, subtitle = "", steps, onClose = () => {} }) {
  const st = new Map(steps.map((s) => [s.id, { ...s, state: "pending", detail: "", pct: null }]));
  let phase = "run", result = "", error = "", head = subtitle, t0 = Date.now(), timer = 0;
  const lines = []; // activity log: what the job is doing, newest last
  const stamp = () => { const s = Math.floor((Date.now() - t0) / 1000); return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`; };
  const log = (text) => { if (text && lines[lines.length - 1]?.text !== text) { lines.push({ at: stamp(), text }); if (lines.length > 200) lines.shift(); } };
  const el = document.createElement("div");
  el.className = "ov";
  el.setAttribute("role", "alertdialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", title);
  document.body.appendChild(el);

  const mark = (s) => s.state === "done" ? icon("check", 14) : s.state === "error" ? icon("x", 14) : s.state === "warn" ? icon("alert", 14) : s.state === "active" ? '<i class="spin" aria-hidden="true"></i>' : '<i class="ov__dot" aria-hidden="true"></i>';
  const visible = () => [...st.values()].filter((s) => s.state !== "skip");

  function draw() {
    const list = visible();
    const done = list.filter((s) => s.state === "done").length;
    const active = list.find((s) => s.state === "active");
    const sub = phase === "ok" ? "" : phase === "bad" ? t("Something went wrong.") : (active ? (active.note || active.label) : head);
    const badge = phase === "ok" ? icon("check", 22) : phase === "bad" ? icon("alert", 22) : '<i class="spin spin--lg" aria-hidden="true"></i>';
    const frac = active && active.pct != null ? active.pct / 100 : 0; // a running step with its own bar moves the overall bar too
    const pct = phase === "ok" ? 100 : Math.round(((done + frac) / Math.max(1, list.length)) * 100);
    el.innerHTML = `<div class="ov__card" tabindex="-1">
      <div class="ov__head"><div class="ov__badge ov__badge--${phase}">${badge}</div>
        <div class="ov__title"><h3>${esc(title)}</h3>${sub ? `<p>${esc(sub)}</p>` : ""}</div>
        ${phase === "run" ? `<span class="ov__time" id="ov-time">${Math.floor((Date.now() - t0) / 1000)}s</span>` : ""}</div>
      <div class="ov__bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct}"><i style="width:${pct}%"></i></div>
      <ol class="ov__steps">${list.map((s) => `<li class="ov__step is-${s.state}"><span class="ov__mark">${mark(s)}</span><span class="ov__label">${esc(s.label)}</span>${s.state === "active" && s.pct != null ? `<span class="ov__sub"><i style="width:${s.pct}%"></i></span>` : ""}${s.detail && s.state !== "pending" ? `<span class="ov__detail" title="${esc(s.detail)}">${esc(s.detail)}</span>` : ""}</li>`).join("")}</ol>
      ${lines.length ? `<div class="ov__log" role="log" aria-live="off" tabindex="0">${lines.slice(-60).map((l) => `<div><span>${l.at}</span> ${esc(l.text)}</div>`).join("")}</div>` : ""}
      ${error ? `<div class="note note--bad ov__err">${esc(error)}</div>` : ""}
      ${result ? `<div class="ov__result">${result}</div>` : ""}
      ${phase === "run" ? "" : `<footer class="ov__foot"><button type="button" class="btn btn--${phase === "ok" ? "secondary" : "primary"}" data-ov-close>${esc(phase === "ok" ? t("Close") : t("Back"))}</button></footer>`}
    </div>`;
    const first = el.querySelector("[data-ov-close]") || el.querySelector(".ov__card");
    const lg = el.querySelector(".ov__log"); if (lg) lg.scrollTop = lg.scrollHeight;
    if (phase !== "run" && first && !el.contains(document.activeElement)) first.focus();
  }

  const tick = () => { const n = document.getElementById("ov-time"); if (n) n.textContent = `${Math.floor((Date.now() - t0) / 1000)}s`; };
  timer = setInterval(tick, 1000);
  const dismiss = () => { clearInterval(timer); el.remove(); document.removeEventListener("keydown", onKey, true); };
  const onKey = (e) => { if (e.key === "Escape" && phase !== "run") { e.stopPropagation(); const p = phase; dismiss(); onClose(p); } };
  document.addEventListener("keydown", onKey, true);
  el.addEventListener("click", (e) => { if (e.target.closest("[data-ov-close]")) { const p = phase; dismiss(); onClose(p); } });

  const set = (id, patch) => { const s = st.get(id); if (s) { Object.assign(s, patch); draw(); } };
  draw();
  return {
    start: (id, note = "") => { log(note || st.get(id)?.label); set(id, { state: "active", note, detail: "", pct: null }); },
    done: (id, detail = "") => { log(`${st.get(id)?.label || id}: ${detail || "OK"}`); set(id, { state: "done", note: "", detail, pct: null }); },
    /** a step that failed but does not stop the rest */
    warn: (id, detail = "") => { log(`${st.get(id)?.label || id}: ${detail}`); set(id, { state: "warn", detail, pct: null }); },
    skip: (id) => set(id, { state: "skip" }),
    /** received / total bytes of a download (total 0 = unknown size). */
    bytes: (id, got, total) => set(id, total > 0 ? { pct: Math.min(100, Math.round((got / total) * 100)), detail: `${fmtMb(got)} / ${fmtMb(total)} MB` } : { detail: `${fmtMb(got)} MB` }),
    /** free progress: pct (0-100, or null for none) and a line of text beside the step. */
    progress: (id, pct, detail = "") => set(id, { pct: pct == null ? null : Math.max(0, Math.min(100, Math.round(pct))), detail }),
    finish: (html = "") => { clearInterval(timer); visible().forEach((s) => { if (s.state !== "done" && s.state !== "warn") s.state = "done"; s.pct = null; }); phase = "ok"; result = html; draw(); },
    fail: (id, message) => { clearInterval(timer); log(String(message || ""));  if (id) { const s = st.get(id); if (s) { s.state = "error"; s.pct = null; } } phase = "bad"; error = String(message || ""); draw(); },
    /** one line in the activity log (repeats of the same line are dropped). */
    log: (text) => { log(text); draw(); },
    close: () => { dismiss(); },
    get phase() { return phase; },
  };
}
