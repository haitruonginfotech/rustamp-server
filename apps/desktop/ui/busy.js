// One way to run any slow action behind the centred progress overlay (progress.js).
//   const r = await withProgress({ title, steps: [{id, label}] }, async (p) => { p.start("a"); await …; p.done("a"); return value; });
//   r = { ok, value } or { ok:false, error }. A failure leaves the overlay open with the message; success closes it
//   (or keeps it open when a step was reported with p.warn, so the warning is read).
// The overlay only appears when the action takes longer than `delay` ms, so quick actions do not flash it.
import { openProgress } from "./progress.js";

export async function withProgress({ title, subtitle = "", steps, delay = 300, minMs = 0 }, fn) {
  const log = [];            // what the caller reported so far, replayed when the overlay finally opens
  let ov = null, warned = false, active = [];
  const open = () => {
    if (ov) return;
    ov = openProgress({ title, subtitle, steps });
    for (const [m, a] of log) ov[m](...a);
  };
  const timer = setTimeout(open, delay), t0 = Date.now();
  const rec = (m) => (...a) => {
    if (m === "start") active.push(a[0]);
    if (m === "done" || m === "warn" || m === "skip") active = active.filter((x) => x !== a[0]);
    if (m === "warn") warned = true;
    log.push([m, a]); if (ov) ov[m](...a);
  };
  const p = { start: rec("start"), done: rec("done"), warn: rec("warn"), skip: rec("skip"), bytes: rec("bytes"), progress: rec("progress"), get warned() { return warned; } };
  try {
    const value = await fn(p);
    clearTimeout(timer);
    if (ov && !warned && minMs > Date.now() - t0) await new Promise((r) => setTimeout(r, minMs - (Date.now() - t0)));
    if (ov) { if (warned) ov.finish(""); else ov.close(); }
    return { ok: true, value };
  } catch (e) {
    clearTimeout(timer); open();
    ov.fail(active[0] || null, String(e?.message || e));
    return { ok: false, error: String(e?.message || e) };
  }
}
