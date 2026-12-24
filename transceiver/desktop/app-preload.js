'use strict';
// For the app's own pages (pages/): what they ask of it, by name, and what it tells them.
const { contextBridge, ipcRenderer } = require('electron');

const ASK = ['start:state', 'start:connect', 'start:remove', 'start:cancel', 'settings:get', 'settings:set', 'settings:key', 'pick:list', 'pick:choose', 'open:update', 'open:right'];
const TOLD = ['start:state', 'pick:list', 'settings:error'];

contextBridge.exposeInMainWorld('app', {
  ask: (what, ...args) => (ASK.includes(what) ? ipcRenderer.invoke(what, ...args) : Promise.reject(new Error(what))),
  on: (what, f) => void (TOLD.includes(what) && ipcRenderer.on(what, (_e, v) => f(v))),
});
