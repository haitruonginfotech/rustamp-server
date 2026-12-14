import { t, getLang } from "./i18n.js";
// RUSTAMP Server UI components. Plain ES modules, no build step: every component returns an HTML string.
// All dynamic text goes through esc(); the CSP forbids inline scripts, so behaviour is wired by data-attributes.

export const esc = (s) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

const ICONS = {
  dashboard: '<rect x="3" y="3" width="7" height="9" rx="1.8"/><rect x="14" y="3" width="7" height="5" rx="1.8"/><rect x="14" y="12" width="7" height="9" rx="1.8"/><rect x="3" y="16" width="7" height="5" rx="1.8"/>',
  sites: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c3 3.2 3 14.8 0 18M12 3c-3 3.2-3 14.8 0 18"/>',
  ports: '<path d="M9 2v5M15 2v5M6 7h12v4a6 6 0 0 1-12 0V7zM12 17v5"/>',
  runtimes: '<rect x="5" y="5" width="14" height="14" rx="2.5"/><path d="M9 1.5V5M15 1.5V5M9 19v3.5M15 19v3.5M1.5 9H5M1.5 15H5M19 9h3.5M19 15h3.5"/>',
  databases: '<ellipse cx="12" cy="5.5" rx="8" ry="3"/><path d="M4 5.5v13c0 1.7 3.6 3 8 3s8-1.3 8-3v-13M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>',
  mcp: '<circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M8.3 11l7.4-3.7M8.3 13l7.4 3.7"/>',
  logs: '<path d="M6 3h8.5L19 7.5V21H6zM14 3v5h5M9.5 13h6M9.5 17h6"/>',
  updates: '<path d="M12 3v12M7 10.5l5 5 5-5M4.5 20h15"/>',
  settings: '<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2.2"/><circle cx="9" cy="17" r="2.2"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="m20 20-3.6-3.6"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  more: '<circle cx="5" cy="12" r="1.3" fill="currentColor"/><circle cx="12" cy="12" r="1.3" fill="currentColor"/><circle cx="19" cy="12" r="1.3" fill="currentColor"/>',
  external: '<path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/>',
  play: '<path d="M7 4.5v15l12-7.5z"/>',
  stopsq: '<rect x="6" y="6" width="12" height="12" rx="2"/>',
  refresh: '<path d="M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7"/>',
  power: '<path d="M12 3v8M7 6.6a7.5 7.5 0 1 0 10 0"/>',
  upload: '<path d="M12 16V4M7 8.5l5-5 5 5M4.5 20h15"/>',
  code: '<path d="m8 8-5 4 5 4M16 8l5 4-5 4M14 4.5l-4 15"/>',
  download: '<path d="M12 3v12M7 10.5l5 5 5-5M4.5 20h15"/>',
  shield: '<path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z"/><path d="m9 12 2.2 2.2L15.5 10"/>',
  check: '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
  alert: '<path d="M12 4 2.5 20h19zM12 10v4.5M12 17.5v.01"/>',
  cron: '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>',
  mail: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="m3.5 7 8.5 6 8.5-6"/>',
  edit: '<path d="M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4"/>',
  trash: '<path d="M5 7h14M9 7V4.5h6V7M7 7l1 13h8l1-13M10 11v5M14 11v5"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5.5M12 7.5v.01"/>',
  server: '<rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h.01M7 16.5h.01"/>',
  x: '<path d="M6 6l12 12M18 6 6 18"/>',
  node: '<path d="M12 2.5 20 7v10l-8 4.5L4 17V7z"/><path d="M9.5 9.5v5.2M9.5 9.5l5 5.2M14.5 9.5v5.2"/>',
  terminal: '<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="m7 9.5 3 2.5-3 2.5M12.5 15h4.5"/>',
  file: '<path d="M6 3h8.5L19 7.5V21H6zM14 3v5h5"/>',
  proxy: '<path d="M4 8h13M13 4l4 4-4 4M20 16H7M11 12l-4 4 4 4"/>',
  composer: '<path d="M12 3 4 7v10l8 4 8-4V7z"/><path d="m4 7 8 4 8-4M12 11v10"/>',
  stop: '<rect x="6" y="6" width="12" height="12" rx="2"/>',
  wordpress: '<circle cx="12" cy="12" r="9"/><path d="M6.5 8.5 10 18l2-5.5L14.2 18l3.3-9.5M5.5 8.5h4M13 8.5h4.5"/>',
  laravel: '<path d="m3 7 4.5 2.6v5.2L3 12.2zM7.5 9.6 12 7l4.5 2.6M7.5 14.8 12 17.4l4.5-2.6V9.6M16.5 9.6 21 7v5.2l-4.5 2.6M12 17.4V22"/>',
  chevron: '<path d="m9 6 6 6-6 6"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>',
  moon: '<path d="M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5z"/>',
  list: '<path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01"/>',
  grid: '<rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
};

// Brand logos are filled marks with their own viewBox, not stroke glyphs.
const BRANDS = {
  wordpress: { vb: "0 0 25.925 25.925", d: '<path d="M1.843,12.962c0,4.401,2.557,8.205,6.267,10.008L2.805,8.437C2.189,9.819,1.843,11.35,1.843,12.962z M20.469,12.4c0-1.374-0.493-2.326-0.917-3.066c-0.563-0.917-1.092-1.691-1.092-2.608c0-1.021,0.775-1.973,1.867-1.973c0.049,0,0.096,0.006,0.145,0.008c-1.979-1.813-4.615-2.919-7.509-2.919c-3.885,0-7.303,1.993-9.291,5.013c0.261,0.008,0.507,0.013,0.716,0.013c1.163,0,2.963-0.142,2.963-0.142c0.599-0.035,0.67,0.846,0.071,0.917c0,0-0.603,0.07-1.272,0.105l4.049,12.045l2.434-7.298l-1.732-4.747c-0.599-0.035-1.167-0.105-1.167-0.105c-0.6-0.036-0.529-0.953,0.07-0.917c0,0,1.836,0.142,2.928,0.142c1.163,0,2.964-0.142,2.964-0.142c0.6-0.035,0.67,0.846,0.071,0.917c0,0-0.604,0.07-1.272,0.105l4.018,11.953l1.11-3.706C20.187,14.55,20.469,13.353,20.469,12.4z M13.158,13.935l-3.337,9.694c0.997,0.293,2.05,0.453,3.142,0.453c1.294,0,2.537-0.224,3.693-0.63c-0.029-0.048-0.057-0.099-0.08-0.153L13.158,13.935z M22.72,7.627c0.049,0.354,0.075,0.734,0.075,1.144c0,1.128-0.212,2.396-0.846,3.982l-3.396,9.82c3.306-1.928,5.529-5.509,5.529-9.611C24.082,11.028,23.588,9.21,22.72,7.627z"/><path fill-rule="evenodd" d="M0,12.962c0,7.147,5.815,12.963,12.962,12.963c7.149,0,12.963-5.816,12.963-12.963S20.111,0,12.963,0S0,5.814,0,12.962z M0.594,12.962c0-6.819,5.548-12.368,12.368-12.368s12.369,5.549,12.369,12.368S19.782,25.33,12.963,25.33S0.594,19.781,0.594,12.962z"/>' },
  laravel: { vb: "-4 0 264 264", d: '<path fill-rule="evenodd" d="M255.855641,59.619717 C255.950565,59.9710596 256,60.3333149 256,60.6972536 L256,117.265345 C256,118.743206 255.209409,120.108149 253.927418,120.843385 L206.448786,148.178786 L206.448786,202.359798 C206.448786,203.834322 205.665123,205.195421 204.386515,205.937838 L105.27893,262.990563 C105.05208,263.119455 104.804608,263.201946 104.557135,263.289593 C104.464333,263.320527 104.376687,263.377239 104.278729,263.403017 C103.585929,263.58546 102.857701,263.58546 102.164901,263.403017 C102.051476,263.372083 101.948363,263.310215 101.840093,263.26897 C101.613244,263.186479 101.376082,263.1143 101.159544,262.990563 L2.07258227,205.937838 C0.7913718,205.201819 0,203.837372 0,202.359798 L0,32.6555248 C0,32.2843161 0.0515567729,31.9234187 0.144358964,31.5728326 C0.175293028,31.454252 0.24747251,31.3459828 0.288717928,31.2274022 C0.366053087,31.0108638 0.438232569,30.7891697 0.55165747,30.5880982 C0.628992629,30.4540506 0.742417529,30.3457814 0.83521972,30.2220451 C0.953800298,30.0570635 1.06206952,29.8869261 1.20127281,29.7425672 C1.31985339,29.6239866 1.4745237,29.5363401 1.60857131,29.4332265 C1.75808595,29.3094903 1.89213356,29.1754427 2.06227091,29.0774848 L2.06742659,29.0774848 L51.6134853,0.551122364 C52.8901903,-0.183535768 54.4613221,-0.183535768 55.7380271,0.551122364 L105.284086,29.0774848 L105.294397,29.0774848 C105.459379,29.1805983 105.598582,29.3094903 105.748097,29.4280708 C105.882144,29.5311844 106.031659,29.6239866 106.15024,29.7374115 C106.294599,29.8869261 106.397712,30.0570635 106.521448,30.2220451 C106.609095,30.3457814 106.727676,30.4540506 106.799855,30.5880982 C106.918436,30.7943253 106.985459,31.0108638 107.06795,31.2274022 C107.109196,31.3459828 107.181375,31.454252 107.212309,31.5779883 C107.307234,31.9293308 107.355765,32.2915861 107.356668,32.6555248 L107.356668,138.651094 L148.643332,114.878266 L148.643332,60.6920979 C148.643332,60.3312005 148.694889,59.9651474 148.787691,59.619717 C148.823781,59.4959808 148.890804,59.3877116 148.93205,59.269131 C149.014541,59.0525925 149.08672,58.8308984 149.200145,58.629827 C149.27748,58.4957794 149.390905,58.3875102 149.478552,58.2637739 C149.602288,58.0987922 149.705401,57.9286549 149.84976,57.7842959 C149.968341,57.6657153 150.117856,57.5780688 150.251903,57.4749553 C150.406573,57.351219 150.540621,57.2171714 150.705603,57.1192136 L150.710758,57.1192136 L200.261973,28.5928511 C201.538395,27.8571345 203.110093,27.8571345 204.386515,28.5928511 L253.932573,57.1192136 C254.107866,57.2223271 254.241914,57.351219 254.396584,57.4697996 C254.525476,57.5729132 254.674991,57.6657153 254.793572,57.7791402 C254.93793,57.9286549 255.041044,58.0987922 255.16478,58.2637739 C255.257582,58.3875102 255.371007,58.4957794 255.443187,58.629827 C255.561767,58.8308984 255.628791,59.0525925 255.711282,59.269131 C255.757683,59.3877116 255.824707,59.4959808 255.855641,59.619717 Z M247.740605,114.878266 L247.740605,67.8378666 L230.402062,77.8192579 L206.448786,91.6106946 L206.448786,138.651094 L247.745761,114.878266 L247.740605,114.878266 Z M198.194546,199.97272 L198.194546,152.901386 L174.633101,166.357704 L107.351512,204.757188 L107.351512,252.27191 L198.194546,199.97272 Z M8.25939501,39.7961379 L8.25939501,199.97272 L99.0921175,252.266755 L99.0921175,204.762344 L51.6392637,177.906421 L51.6237967,177.89611 L51.603174,177.885798 C51.443348,177.792996 51.3093004,177.658949 51.1597857,177.545524 C51.0308938,177.44241 50.8813791,177.359919 50.7679542,177.246494 L50.7576429,177.231027 C50.6235953,177.102135 50.5307931,176.942309 50.4173682,176.79795 C50.3142546,176.658747 50.1905184,176.540167 50.1080276,176.395808 L50.1028719,176.380341 C50.0100697,176.22567 49.9533572,176.040066 49.8863334,175.864773 C49.8193096,175.710103 49.7316631,175.565744 49.6904177,175.400762 L49.6904177,175.395606 C49.6388609,175.19969 49.6285496,174.993463 49.6079269,174.792392 C49.5873041,174.637722 49.5460587,174.483051 49.5460587,174.328381 L49.5460587,174.31807 L49.5460587,63.5689658 L25.5979377,49.7723734 L8.25939501,39.8012935 L8.25939501,39.7961379 Z M53.6809119,8.89300821 L12.3994039,32.6555248 L53.6706006,56.4180414 L94.9469529,32.6503692 L53.6706006,8.89300821 L53.6809119,8.89300821 Z M75.1491521,157.19091 L99.0972731,143.404629 L99.0972731,39.7961379 L81.7587304,49.7775291 L57.8054537,63.5689658 L57.8054537,167.177457 L75.1491521,157.19091 Z M202.324244,36.934737 L161.047891,60.6972536 L202.324244,84.4597702 L243.59544,60.6920979 L202.324244,36.934737 Z M198.194546,91.6106946 L174.24127,77.8192579 L156.902727,67.8378666 L156.902727,114.878266 L180.850848,128.664547 L198.194546,138.651094 L198.194546,91.6106946 Z M103.216659,197.616575 L163.759778,163.052915 L194.023603,145.781396 L152.778185,122.034346 L105.289242,149.374903 L62.0073307,174.292291 L103.216659,197.616575 Z"/>' },
  php: { vb: "0 -1 100 50", d: '<path d="m7.579 10.123 14.204 0c4.169 0.035 7.19 1.237 9.063 3.604 1.873 2.367 2.491 5.6 1.855 9.699-0.247 1.873-0.795 3.71-1.643 5.512-0.813 1.802-1.943 3.427-3.392 4.876-1.767 1.837-3.657 3.003-5.671 3.498-2.014 0.495-4.099 0.742-6.254 0.742l-6.36 0-2.014 10.07-7.367 0 7.579-38.001 0 0m6.201 6.042-3.18 15.9c0.212 0.035 0.424 0.053 0.636 0.053 0.247 0 0.495 0 0.742 0 3.392 0.035 6.219-0.3 8.48-1.007 2.261-0.742 3.781-3.321 4.558-7.738 0.636-3.71 0-5.848-1.908-6.413-1.873-0.565-4.222-0.83-7.049-0.795-0.424 0.035-0.83 0.053-1.219 0.053-0.353 0-0.724 0-1.113 0l0.053-0.053"/><path d="m41.093 0 7.314 0-2.067 10.123 6.572 0c3.604 0.071 6.289 0.813 8.056 2.226 1.802 1.413 2.332 4.099 1.59 8.056l-3.551 17.649-7.42 0 3.392-16.854c0.353-1.767 0.247-3.021-0.318-3.763-0.565-0.742-1.784-1.113-3.657-1.113l-5.883-0.053-4.346 21.783-7.314 0 7.632-38.054 0 0"/><path d="m70.412 10.123 14.204 0c4.169 0.035 7.19 1.237 9.063 3.604 1.873 2.367 2.491 5.6 1.855 9.699-0.247 1.873-0.795 3.71-1.643 5.512-0.813 1.802-1.943 3.427-3.392 4.876-1.767 1.837-3.657 3.003-5.671 3.498-2.014 0.495-4.099 0.742-6.254 0.742l-6.36 0-2.014 10.07-7.367 0 7.579-38.001 0 0m6.201 6.042-3.18 15.9c0.212 0.035 0.424 0.053 0.636 0.053 0.247 0 0.495 0 0.742 0 3.392 0.035 6.219-0.3 8.48-1.007 2.261-0.742 3.781-3.321 4.558-7.738 0.636-3.71 0-5.848-1.908-6.413-1.873-0.565-4.222-0.83-7.049-0.795-0.424 0.035-0.83 0.053-1.219 0.053-0.353 0-0.724 0-1.113 0l0.053-0.053"/>' },
  codeigniter: { vb: "0 0 32 32", d: '<path d="M15.333 1.004c1.1 1.778-0.35 4.131-1.508 5.446-1.123 1.275-2.489 2.341-3.73 3.499-1.344 1.223-2.559 2.536-3.655 3.945l-0.052 0.070c-1.75 2.074-2.814 4.776-2.814 7.727 0 0.892 0.097 1.762 0.282 2.599l-0.015-0.080c1.123 3.498 4.043 6.111 7.646 6.775l0.061 0.009c-1.922-0.827-3.285-2.62-3.485-4.751l-0.002-0.023c0.13-2.236 1.336-4.165 3.103-5.29l0.027-0.016c-0.117 0.273-0.185 0.59-0.185 0.923 0 0.48 0.141 0.928 0.384 1.303l-0.006-0.009c0.381 0.518 0.988 0.85 1.673 0.85 1.143 0 2.070-0.927 2.070-2.070 0-0.654-0.303-1.237-0.777-1.616l-0.004-0.003c-1.079-0.86-1.765-2.174-1.765-3.648 0-0.202 0.013-0.401 0.038-0.596l-0.002 0.023c0.241-0.898 0.733-1.66 1.395-2.228l0.006-0.005c-0.512 1.347 0.943 2.674 1.903 3.337 1.937 1.142 3.575 2.251 5.142 3.449l-0.123-0.090c1.567 1.206 2.567 3.083 2.567 5.194 0 0.123-0.003 0.244-0.010 0.365l0.001-0.017c-0.42 2.337-2.083 4.202-4.267 4.906l-0.045 0.012c4.526-1 9.204-4.511 9.297-9.531 0.116-3.789-2.378-7.144-6.446-9.227 0.081 0.15 0.129 0.329 0.129 0.518 0 0.238-0.075 0.459-0.204 0.64l0.002-0.003c-0.397 0.616-1.079 1.018-1.856 1.018-0.676 0-1.281-0.305-1.684-0.785l-0.003-0.003c-1.506-1.934 0.031-4.019 0.246-6.067 0.002-0.068 0.003-0.147 0.003-0.227 0-2.616-1.312-4.926-3.314-6.307l-0.026-0.017z"/>' },
};

export const icon = (name, size = 18) => {
  const b = BRANDS[name];
  return b
    ? `<svg class="ic" width="${size}" height="${size}" viewBox="${b.vb}" fill="currentColor" stroke="none" aria-hidden="true">${b.d}</svg>`
    : `<svg class="ic" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name] || ""}</svg>`;
};

// Official RUSTAMP mark (hexagon + R).
export const logoMark = (size = 30) =>
  `<svg class="logo" width="${size}" height="${Math.round(size * 570 / 606)}" viewBox="0 0 606 570" role="img" aria-label="RUSTAMP"><path fill="#ffffff" fill-rule="evenodd" d="M-0.0 285.7L-0.0 1.3L26.8 0.8C41.5 0.5 141.2 0.3 248.5 0.4L443.5 0.5L456.0 2.8C533.3 17.1 591.5 77.5 604.1 156.5C605.8 166.8 605.8 201.2 604.2 211.0C594.0 272.1 560.0 320.7 507.8 348.8C484.8 361.2 466.7 366.4 432.5 370.8L426.5 371.5L431.6 377.0C434.3 380.0 438.2 384.3 440.1 386.6C441.9 388.8 447.4 395.1 452.1 400.6C459.6 409.3 493.4 449.2 512.8 472.4C516.5 476.8 522.4 483.8 526.0 488.0C529.6 492.2 536.8 500.8 542.0 507.0C547.2 513.3 553.3 520.4 555.6 522.9C566.8 535.6 594.0 568.4 594.0 569.4C594.0 569.7 538.3 570.0 470.2 570.0L346.3 570.0L332.4 553.4C324.8 544.2 315.8 533.4 312.5 529.5C300.9 515.5 285.7 497.4 275.0 485.0C269.1 478.1 260.6 468.2 256.3 463.0C244.9 449.4 246.0 449.9 239.8 455.7C236.9 458.3 231.2 463.6 227.0 467.5C222.8 471.4 213.8 479.7 207.0 486.0C191.6 500.2 144.0 543.5 126.8 558.8L114.2 570.0L57.1 570.0L0.0 570.0L-0.0 285.7Z"/><path fill="#e6ee2a" stroke="#101419" stroke-width="26" stroke-linejoin="round" paint-order="stroke" fill-rule="evenodd" d="M115.0 568.7C115.0 567.6 157.5 481.5 191.7 413.2L225.0 347.0L179.2 347.0C154.1 347.0 132.5 346.7 131.4 346.4C129.4 345.9 130.9 343.1 148.8 314.7C159.5 297.5 173.4 275.4 179.5 265.5C185.6 255.6 191.7 245.8 193.1 243.8L195.5 240.0L241.2 240.0L286.8 240.0L290.8 232.8C293.0 228.8 299.3 217.4 304.9 207.6C310.4 197.8 315.0 189.5 315.0 189.4C315.0 189.2 244.1 189.0 157.5 189.0L0.0 189.0L0.0 156.0L0.0 123.0L208.8 123.2L417.5 123.5L422.5 125.8C431.7 130.1 481.8 181.8 486.2 191.6C490.7 202.0 489.1 218.3 482.4 229.7C475.8 240.8 430.0 283.9 326.0 376.6C297.8 401.8 265.2 431.5 254.9 441.4C248.0 448.0 235.0 460.2 225.9 468.5C216.9 476.7 206.1 486.7 202.0 490.6C192.7 499.3 155.5 533.1 136.0 550.5C128.0 557.6 120.0 564.7 118.2 566.4C116.5 568.0 115.0 569.1 115.0 568.7Z"/></svg>`;

/* ---------- atoms ---------- */

/** tone: ok | warn | bad | neutral | accent */
export function StatusPill({ tone = "neutral", label = "", value = "", dot = true, title = "", optional = false, compact = false }) {
  if (compact && !title) title = `${label}: ${value}`;
  return `<span class="pill pill--${tone}${compact ? " pill--compact" : ""}"${title ? ` title="${esc(title)}"` : ""}${optional ? " data-optional" : ""}>${dot ? '<i class="pill__dot"></i>' : ""}${label ? `<span class="pill__label">${esc(label)}</span>` : ""}<b>${esc(value)}</b></span>`;
}

/** Tinted label. tone: php | db | sec | web | node | python | wordpress | laravel | ok | info | warn | bad | neutral */
export function Badge({ tone = "neutral", label = "", title = "", iconName = "" }) {
  return `<span class="badge badge--${esc(tone)}"${title ? ` title="${esc(title)}"` : ""}>${iconName ? icon(iconName, 12) : ""}${esc(label)}</span>`;
}

/* ---------- theme: "dark" (default) or "light", remembered locally ---------- */
export const getTheme = () => document.documentElement.dataset.theme === "light" ? "light" : "dark";
export function setTheme(v) {
  if (v === "light") document.documentElement.dataset.theme = "light"; else delete document.documentElement.dataset.theme;
  try { localStorage.setItem("rustamp.theme", v === "light" ? "light" : "dark"); } catch { /* not persisted */ }
}
export function initTheme() { let v = "dark"; try { v = localStorage.getItem("rustamp.theme") || "dark"; } catch { /* default */ } setTheme(v); }

/** Keys of actions that are running right now (copy / move / ...). Buttons built with `loading` show a spinner. */
export const pending = new Set();

export function Button({ label, variant = "secondary", action = "", arg = "", iconName = "", disabled = false, soon = false, id = "", type = "button", loading = false }) {
  return `<button type="${type}" class="btn btn--${variant}${loading ? " is-loading" : ""}"${id ? ` id="${id}"` : ""}${action ? ` data-action="${esc(action)}"` : ""}${arg !== "" ? ` data-arg="${esc(arg)}"` : ""}${disabled || soon || loading ? " disabled" : ""}${loading ? ' aria-busy="true"' : ""}>${loading ? '<i class="spin" aria-hidden="true"></i>' : iconName ? icon(iconName, 16) : ""}<span>${esc(label)}</span>${soon ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`;
}

export function Chips({ items, active, action }) {
  return `<div class="chips" role="tablist">${items
    .map((i) => `<button type="button" class="chip${i.id === active ? " is-active" : ""}" data-action="${action}" data-arg="${esc(i.id)}"${i.disabled ? " disabled" : ""}>${esc(i.label)}${i.count != null ? `<span class="chip__n">${i.count}</span>` : ""}${i.disabled ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`)
    .join("")}</div>`;
}

/* ---------- cards & sections ---------- */

export function StatsCard({ label, value, hint = "", tone = "neutral", iconName = "" }) {
  return `<div class="stat stat--${tone}"><div class="stat__top"><span>${esc(label)}</span>${iconName ? icon(iconName, 16) : ""}</div><div class="stat__value">${esc(value)}</div><div class="stat__hint">${esc(hint)}</div></div>`;
}

export function PageSection({ title, subtitle = "", actions = "", body = "", tight = false }) {
  return `<section class="section${tight ? " section--tight" : ""}"><header class="section__head"><div><h2>${esc(title)}</h2>${subtitle ? `<p>${esc(subtitle)}</p>` : ""}</div><div class="section__actions">${actions}</div></header>${body}</section>`;
}

export function Card({ title = "", text = "", body = "", footer = "", iconName = "" }) {
  return `<div class="card">${title ? `<div class="card__head">${iconName ? `<span class="card__icon">${icon(iconName, 18)}</span>` : ""}<h3>${title}</h3></div>` : ""}${text ? `<p class="card__text">${text}</p>` : ""}${body}${footer ? `<div class="card__foot">${footer}</div>` : ""}</div>`;
}

/** links: [{ label, action, arg, iconName, soon }] */
export function EmptyStateCard({ iconName = "sites", title, text, primary = "", secondary = "", links = [] }) {
  return `<div class="empty"><div class="empty__art"><svg viewBox="0 0 160 160" width="120" height="120" aria-hidden="true"><path class="ea-ring" d="M80 10 140 45v70L80 150 20 115V45Z"/><path class="ea-hex" d="M80 34 118 56v48L80 126 42 104V56Z"/></svg><span class="empty__icon">${icon(iconName, 30)}</span></div><h3>${esc(title)}</h3><p>${esc(text)}</p>${primary || secondary ? `<div class="empty__cta">${primary}${secondary}</div>` : ""}${links.length ? `<div class="empty__links">${links.map((l) => `<button type="button" class="linkcard" data-action="${esc(l.action || "")}" data-arg="${esc(l.arg || "")}"${l.soon ? " disabled" : ""}>${icon(l.iconName || "plus", 16)}<span>${esc(l.label)}</span>${l.soon ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`).join("")}</div>` : ""}</div>`;
}

/** columns: [{ label, cls, render(row) }]. rowClass(row) → extra classes. */
export function DataTable({ columns, rows, rowClass = () => "", id = "" }) {
  return `<div class="table-wrap"><table class="table"${id ? ` id="${id}"` : ""}><thead><tr>${columns.map((c) => `<th class="${c.cls || ""}">${esc(c.label)}</th>`).join("")}</tr></thead><tbody>${rows
    .map((r) => `<tr class="${rowClass(r)}">${columns.map((c) => `<td class="${c.cls || ""}">${c.render(r)}</td>`).join("")}</tr>`)
    .join("")}</tbody></table></div>`;
}

/** items: [{ label, action, arg, disabled, danger, sep }] — disabled items show a "Soon" tag. */
export function ActionMenu({ items }) {
  return `<div class="menu"><button type="button" class="icon-btn" data-menu-toggle aria-haspopup="menu" aria-label="${esc(t("Actions"))}">${icon("more", 18)}</button><div class="menu__panel" role="menu" hidden>${items
    .map((i) =>
      i.sep
        ? '<hr class="menu__sep">'
        : `<button type="button" role="menuitem" class="menu__item${i.danger ? " is-danger" : ""}"${i.disabled ? " disabled" : ""} data-action="${esc(i.action || "")}" data-arg="${esc(i.arg ?? "")}"><span>${esc(i.label)}</span>${i.soon ? `<em class="tag">${t("Soon")}</em>` : ""}</button>`
    )
    .join("")}</div></div>`;
}

/* ---------- shell ---------- */

export function Sidebar({ items, active, footer = "" }) {
  const hasActive = (i) => i.id === active || (i.children || []).some(hasActive);
  const dot = (i) => (i.dot ? `<i class="nav__dot nav__dot--${esc(i.dot)}"></i>` : "");
  const leaf = (i, cls = "") => `<button type="button" class="nav${cls}${i.tech ? ` nav--t-${esc(i.tech)}` : ""}${i.id === active ? " is-active" : ""}${i.muted ? " nav--muted" : ""}" ${i.action ? `data-action="${esc(i.action)}" data-arg="${esc(i.arg ?? "")}"` : `data-nav="${esc(i.id)}"`}${i.muted ? ` title="${esc(t("Not installed yet"))}"` : ""}>${i.iconName ? icon(i.iconName, 18) : ""}${dot(i)}<span>${esc(i.label)}</span>${i.badge ? `<b class="nav__badge">${esc(i.badge)}</b>` : ""}</button>`;
  // Groups nest: Sites > one group per website > that website's tools (like Plesk's domain list).
  const group = (i, cls = "") => {
    const inside = hasActive(i);
    return `<button type="button" class="nav nav--group${cls}${i.tech ? ` nav--t-${esc(i.tech)}` : ""}${inside ? " has-active" : ""}" data-action="nav-toggle" data-arg="${esc(i.id)}" aria-expanded="${!!i.open}">${i.iconName ? icon(i.iconName, 18) : ""}${dot(i)}<span>${esc(i.label)}</span><i class="nav__caret${i.open ? " is-open" : ""}">${icon("chevron", 14)}</i></button>`
      + (i.open ? `<div class="nav__sub">${i.children.map((c) => (c.children ? group(c, " nav--child") : leaf(c, " nav--child"))).join("")}</div>` : "");
  };
  return `<nav class="sidebar" aria-label="Main">${items
    .map((i) => (i.heading ? `<div class="sidebar__heading">${esc(i.heading)}</div>` : i.children ? group(i) : leaf(i)))
    .join("")}<div class="sidebar__foot">${footer}</div></nav>`;
}

export function TopHeader({ pills, searchValue = "" }) {
  return `<div class="brand">${logoMark(30)}<div class="brand__text"><strong>RUSTAMP</strong><span>Server</span></div></div>
<label class="gsearch">${icon("search", 16)}<input id="gsearch" type="search" placeholder="${esc(t("Search sites"))}" value="${esc(searchValue)}" autocomplete="off" spellcheck="false"><kbd>Ctrl K</kbd></label>
<div class="resmeter" id="resmeter"></div>
<div class="pills">${pills.join("")}</div>
<div class="quick">${Button({ label: t("Add Site"), variant: "primary", action: "add-site", iconName: "plus" })}<button type="button" class="icon-btn icon-btn--lg" data-action="restart-all" title="${esc(t("Restart PHP, web servers and database"))}" aria-label="${esc(t("Restart everything"))}">${icon("power", 18)}</button><button type="button" class="icon-btn icon-btn--lg" data-action="refresh" title="${esc(t("Refresh"))}" aria-label="${esc(t("Refresh"))}">${icon("refresh", 18)}</button><button type="button" class="icon-btn icon-btn--lg theme-btn" data-action="theme" title="${esc(getTheme() === "light" ? t("Switch to dark theme") : t("Switch to light theme"))}" aria-label="${esc(t("Theme"))}">${icon(getTheme() === "light" ? "moon" : "sun", 18)}</button><div class="lang" role="group" aria-label="${esc(t("Language"))}">${["en", "vi"].map((l) => `<button type="button" class="${getLang() === l ? "is-active" : ""}" data-action="lang" data-arg="${l}">${l.toUpperCase()}</button>`).join("")}</div></div>`;
}

export function AppShell() {
  return `<div class="app"><header class="topbar" id="topbar"></header><aside id="sidebar"></aside><main class="main" id="main"><div class="page" id="page"></div></main></div><div id="modal-root"></div><div id="toasts" aria-live="polite"></div>`;
}

/* ---------- overlays ---------- */

export function showModal({ title, body, footer = "", wide = false }) {
  const root = document.getElementById("modal-root");
  root.innerHTML = `<div class="backdrop" data-close-modal><div class="modal${wide ? " modal--wide" : ""}" role="dialog" aria-modal="true" aria-label="${esc(title)}"><header><h3>${esc(title)}</h3><button type="button" class="icon-btn" data-close-modal aria-label="${esc(t("Close"))}">${icon("x", 18)}</button></header><div class="modal__body">${body}</div>${footer ? `<footer>${footer}</footer>` : ""}</div></div>`;
  const first = root.querySelector("input,select,button.btn--primary");
  if (first) first.focus();
  return root.firstElementChild;
}
export function closeModal() {
  document.getElementById("modal-root").innerHTML = "";
}

export function confirmDialog({ title, text, confirmLabel = t("Confirm"), danger = false }) {
  return new Promise((resolve) => {
    showModal({
      title,
      body: `<p class="modal__text">${esc(text)}</p>`,
      footer: `${Button({ label: t("Cancel"), variant: "ghost", action: "dlg-no" })}${Button({ label: confirmLabel, variant: danger ? "danger" : "primary", action: "dlg-yes" })}`,
    });
    const root = document.getElementById("modal-root");
    const done = (v) => { root.removeEventListener("click", on, true); document.removeEventListener("keydown", esc2, true); closeModal(); resolve(v); };
    // a click on the backdrop or the X cancels; a click on the text inside the dialog must not
    const closing = (e) => { const c = e.target.closest("[data-close-modal]"); return !!c && (!c.classList.contains("backdrop") || e.target === c); };
    const on = (e) => {
      const a = e.target.closest("[data-action]")?.dataset.action;
      if (a === "dlg-yes") { e.stopPropagation(); done(true); }
      else if (a === "dlg-no" || closing(e)) { e.stopPropagation(); done(false); }
    };
    const esc2 = (e) => { if (e.key === "Escape") done(false); };
    root.addEventListener("click", on, true);
    document.addEventListener("keydown", esc2, true);
  });
}

export function toast(text, tone = "ok") {
  const el = document.createElement("div");
  el.className = `toast toast--${tone}`;
  el.setAttribute("role", tone === "bad" ? "alert" : "status");
  el.innerHTML = `<span class="toast__ic">${icon(tone === "bad" || tone === "warn" ? "alert" : tone === "info" ? "info" : "check", 15)}</span><span class="toast__t">${esc(text)}</span>`;
  document.getElementById("toasts").appendChild(el);
  setTimeout(() => el.classList.add("is-out"), 4200);
  setTimeout(() => el.remove(), 4800);
}

/** Dropdown menus (fixed-positioned so tables never clip them), modal close, Escape. Call once. */
export function initOverlays() {
  const closeMenus = () => document.querySelectorAll(".menu__panel:not([hidden])").forEach((p) => (p.hidden = true));
  document.addEventListener("click", (e) => {
    const t = e.target.closest("[data-menu-toggle]");
    if (t) {
      const panel = t.parentElement.querySelector(".menu__panel");
      const wasOpen = !panel.hidden;
      closeMenus();
      if (!wasOpen) {
        panel.hidden = false;
        const r = t.getBoundingClientRect(), w = panel.offsetWidth, h = panel.offsetHeight;
        panel.style.left = Math.max(8, Math.min(window.innerWidth - w - 8, r.right - w)) + "px";
        panel.style.top = (r.bottom + h + 12 > window.innerHeight ? Math.max(8, r.top - h - 6) : r.bottom + 6) + "px";
      }
      return;
    }
    if (!e.target.closest(".menu__panel")) closeMenus();
    else if (e.target.closest(".menu__item")) closeMenus();
    const bd = e.target.closest("[data-close-modal]");
    if (bd && (bd.classList.contains("backdrop") ? e.target === bd : true)) closeModal();
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { closeMenus(); closeModal(); }
  });
  window.addEventListener("resize", closeMenus);
}
