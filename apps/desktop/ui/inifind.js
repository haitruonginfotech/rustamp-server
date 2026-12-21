// Ctrl+F inside a php.ini editor searches that text box (a small find bar above it) instead of the window's own find box.
// Enter / F3 = next, Shift+Enter = previous, Esc = close and give the focus back to the text.
import { esc, icon } from "./components.js";
import { t } from "./i18n.js";

const isIni = (el) => el && el.tagName === "TEXTAREA" && el.classList.contains("ini");
const barOf = (ta) => (ta.previousElementSibling?.classList.contains("inifind") ? ta.previousElementSibling : null);

function hits(ta, q) {
  const out = [];
  if (!q) return out;
  const text = ta.value.toLowerCase(), needle = q.toLowerCase();
  for (let i = text.indexOf(needle); i !== -1 && out.length < 5000; i = text.indexOf(needle, i + needle.length)) out.push(i);
  return out;
}

function show(ta, bar, at, q) {
  const list = hits(ta, q), n = bar.querySelector(".inifind__n");
  if (!list.length) { n.textContent = q ? t("No match") : ""; bar.classList.toggle("is-none", !!q); return; }
  bar.classList.remove("is-none");
  const i = ((at % list.length) + list.length) % list.length;
  bar._at = i;
  n.textContent = `${i + 1} / ${list.length}`;
  const a = list[i], inp = bar.querySelector("input");
  ta.focus({ preventScroll: true });
  ta.setSelectionRange(a, a + q.length);
  const line = ta.value.slice(0, a).split("\n").length - 1;
  const lh = parseFloat(getComputedStyle(ta).lineHeight) || 19;
  ta.scrollTop = Math.max(0, line * lh - ta.clientHeight / 2);
  inp.focus({ preventScroll: true });
}

function open(ta) {
  let bar = barOf(ta);
  if (!bar) {
    bar = document.createElement("div");
    bar.className = "inifind";
    bar.innerHTML = `<span class="inifind__ic">${icon("search", 15)}</span><input type="text" placeholder="${esc(t("Find in php.ini"))}" spellcheck="false" autocomplete="off"><span class="inifind__n" aria-live="polite"></span>` +
      `<button type="button" data-f="prev" title="${esc(t("Previous"))}" aria-label="${esc(t("Previous"))}">${`<span class="inifind__up">${icon("chevron", 15)}</span>`}</button>` +
      `<button type="button" data-f="next" title="${esc(t("Next"))}" aria-label="${esc(t("Next"))}">${`<span class="inifind__dn">${icon("chevron", 15)}</span>`}</button>` +
      `<button type="button" data-f="close" title="${esc(t("Close"))}" aria-label="${esc(t("Close"))}">${icon("x", 15)}</button>`;
    ta.parentNode.insertBefore(bar, ta);
  }
  const inp = bar.querySelector("input");
  const sel = ta.value.slice(ta.selectionStart, ta.selectionEnd);
  if (sel && !sel.includes("\n") && sel.length < 80) inp.value = sel;
  inp.focus(); inp.select();
  if (inp.value) show(ta, bar, bar._at || 0, inp.value);
}

function close(ta, bar) { const a = ta.selectionStart, b = ta.selectionEnd; bar.remove(); ta.focus({ preventScroll: true }); ta.setSelectionRange(a, b); }

const taOf = (bar) => bar.nextElementSibling;

document.addEventListener("keydown", (e) => {
  const tgt = e.target;
  if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "f") {
    const ta = isIni(tgt) ? tgt : tgt.closest?.(".inifind") ? taOf(tgt.closest(".inifind")) : null;
    if (ta) { e.preventDefault(); e.stopPropagation(); open(ta); }
    return;
  }
  const bar = tgt.closest?.(".inifind");
  if (bar && isIni(taOf(bar))) {
    const ta = taOf(bar);
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(ta, bar); }
    else if (e.key === "Enter" || e.key === "F3") { e.preventDefault(); show(ta, bar, (bar._at ?? -1) + (e.shiftKey ? -1 : 1), bar.querySelector("input").value); }
  } else if (e.key === "F3" && isIni(tgt) && barOf(tgt)) {
    const b = barOf(tgt); e.preventDefault(); show(tgt, b, (b._at ?? -1) + (e.shiftKey ? -1 : 1), b.querySelector("input").value);
  }
}, true);

document.addEventListener("input", (e) => {
  const bar = e.target.closest?.(".inifind"); if (!bar || !isIni(taOf(bar))) return;
  bar._at = 0; show(taOf(bar), bar, 0, e.target.value);
});

document.addEventListener("click", (e) => {
  const b = e.target.closest?.(".inifind [data-f]"); if (!b) return;
  const bar = b.closest(".inifind"), ta = taOf(bar), f = b.dataset.f;
  if (f === "close") close(ta, bar);
  else show(ta, bar, (bar._at ?? -1) + (f === "prev" ? -1 : 1), bar.querySelector("input").value);
});
