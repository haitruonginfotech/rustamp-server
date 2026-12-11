// "Remove site" dialog: what goes away is the person's choice, and the destructive choices need the domain typed back.
import { esc, Button, showModal, closeModal } from "./components.js";
import { t } from "./i18n.js";

/** plan: GET /api/sites/<d>/remove-plan. Resolves with { files, database } or null when cancelled. */
export function removeSiteDialog(domain, plan) {
  return new Promise((resolve) => {
    const hasDb = !!plan.database;
    const body = `<p class="modal__text">${esc(t("Choose what to remove. Anything you leave unticked stays on your disk."))}</p>
      <div class="rmopt rmopt--fixed"><span class="rmopt__box" aria-hidden="true">✓</span><div><b>${esc(t("Remove the site from RUSTAMP"))}</b><span>${esc(t("It stops running and disappears from the list. Its hosts line is cleaned up."))}</span></div></div>
      <label class="rmopt${plan.deletable ? "" : " is-off"}"><input type="checkbox" id="rm-files"${plan.deletable ? "" : " disabled"}><div><b>${esc(t("Also delete the project folder"))}</b>${plan.project ? `<code>${esc(plan.project)}</code>` : ""}<span>${esc(plan.deletable ? t("Every file inside it, including your own folders such as AI or HTML.") : plan.project ? t("RUSTAMP only deletes folders inside its own www folder. This one is outside it: delete it yourself if you want it gone.") : t("This site has no folder."))}</span></div></label>
      <label class="rmopt${hasDb ? "" : " is-off"}"><input type="checkbox" id="rm-db"${hasDb ? "" : " disabled"}><div><b>${esc(t("Also delete the database"))}</b>${hasDb ? `<code>${esc(plan.database)}</code>` : ""}<span>${esc(hasDb ? (plan.db_running ? t("All its tables and data are dropped.") : t("The database server is not running, so it will be kept unless you start it first.")) : t("No database was found for this site."))}</span></div></label>
      <div id="rm-confirm" hidden><div class="note note--bad">${esc(t("This cannot be undone."))}</div><label class="rmtype">${esc(t("Type {d} to confirm", { d: domain }))}<input id="rm-type" type="text" autocomplete="off" spellcheck="false" placeholder="${esc(domain)}"></label></div>`;
    showModal({ title: t("Remove {d}?", { d: domain }), body, footer: `${Button({ label: t("Cancel"), variant: "ghost", action: "rm-no" })}${Button({ label: t("Remove site"), variant: "danger", action: "rm-yes" })}` });
    const root = document.getElementById("modal-root");
    const q = (id) => document.getElementById(id);
    const yes = () => root.querySelector('[data-action="rm-yes"]');
    const danger = () => !!(q("rm-files")?.checked || q("rm-db")?.checked);
    const sync = () => { q("rm-confirm").hidden = !danger(); yes().disabled = danger() && q("rm-type").value.trim().toLowerCase() !== domain.toLowerCase(); };
    const done = (v) => { root.removeEventListener("click", on, true); root.removeEventListener("input", sync, true); document.removeEventListener("keydown", onEsc, true); closeModal(); resolve(v); };
    const closing = (e) => { const c = e.target.closest("[data-close-modal]"); return !!c && (!c.classList.contains("backdrop") || e.target === c); };
    const onEsc = (e) => { if (e.key === "Escape") done(null); };
    const on = (e) => {
      const a = e.target.closest("[data-action]")?.dataset.action;
      if (a === "rm-yes") { e.stopPropagation(); if (!yes().disabled) done({ files: !!q("rm-files")?.checked, database: !!q("rm-db")?.checked }); }
      else if (a === "rm-no" || closing(e)) { e.stopPropagation(); done(null); }
      else if (e.target.closest("#rm-files, #rm-db")) setTimeout(sync, 0);
    };
    root.addEventListener("click", on, true);
    root.addEventListener("input", sync, true);
    document.addEventListener("keydown", onEsc, true);
    sync();
  });
}
