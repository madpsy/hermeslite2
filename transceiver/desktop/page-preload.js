'use strict';
// What the server's page is given of the app (window.hl2trxDesktop; web/src/engine/desktop.ts uses it): whether its
// window can be seen, the push-to-talk key, and a way to the front. Nothing of the computer's.
const { contextBridge, ipcRenderer } = require('electron');

let showing = true;
const on = { showing: () => {}, ptt: () => {} };
ipcRenderer.on('page:showing', (_e, v) => {
  showing = v === true;
  on.showing(showing);
});
ipcRenderer.on('page:ptt', (_e, what) => on.ptt(String(what)));

// Alt alone would go to the menu bar on Windows and Linux; in the page it's fine tuning. (Alt with a menu's letter still
// opens it.)
if (process.platform !== 'darwin') {
  const not = (e) => e.key === 'Alt' && e.preventDefault();
  window.addEventListener('keydown', not, true);
  window.addEventListener('keyup', not, true);
}

contextBridge.exposeInMainWorld('hl2trxDesktop', {
  showing: () => showing,
  onShowing: (f) => void (on.showing = f),
  onPtt: (f) => void (on.ptt = f),
  /** The page goes by showing() from here on (so the app needn't slow a covered window down). */
  ready: () => ipcRenderer.send('page:ready'),
  /** SO2R: whether this window's radio is the one that may transmit ('mine', 'other'; '' when it's off). */
  turn: (v) => ipcRenderer.send('page:turn', String(v)),
  focus: () => ipcRenderer.send('page:focus'),
});
