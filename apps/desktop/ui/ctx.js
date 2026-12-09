// Shared handles so feature modules (PHP manager, Add Site wizard) can talk to the app without importing app.js.
export const ctx = { state: null, rerender: () => {}, go: () => {}, refresh: async () => {} };
const { invoke } = window.__TAURI__.core;
/** Control API passthrough. Resolves with the JSON body, rejects with the API's error text. */
export const api = (method, path, body = null) => invoke("api_call", { method, path, body });
export { invoke };
