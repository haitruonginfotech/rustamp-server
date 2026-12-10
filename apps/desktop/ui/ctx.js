// Shared handles so feature modules (PHP manager, Add Site wizard) can talk to the app without importing app.js.
export const ctx = { state: null, rerender: () => {}, go: () => {}, refresh: async () => {} };
const { invoke } = window.__TAURI__.core;
/** Control API passthrough. Resolves with the JSON body, rejects with the API's error text. */
export const api = (method, path, body = null) => invoke("api_call", { method, path, body });
export { invoke };
/** Make sure the hosts file lists every site. Asks Windows for administrator approval only when something is missing or stale. */
export async function syncHosts() {
  try { return { ok: true, msg: await invoke("apply_hosts", { onlyIfNeeded: true }) }; }
  catch (e) { return { ok: false, msg: String(e) }; }
}
