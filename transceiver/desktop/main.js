'use strict';
// hl2trx's pages in a window of their own. The pages come from the server, always the version it runs; this finds the
// servers, remembers them and the certificate of each, signs in, and gives their pages what a browser would (the
// microphone, MIDI, USB controllers, notifications, windows) without asking each time, and some of what it couldn't:
// running at full speed while covered, the computer kept awake, a push-to-talk key that works from other programs.
//
// A page is content from a server: it runs sandboxed, with nothing of the computer's but page-preload.js's few calls.

const path = require('node:path');
const { app, BrowserWindow, Menu, dialog, ipcMain, net, powerMonitor, powerSaveBlocker, safeStorage, screen, session, shell, systemPreferences } = require('electron');
const { Store } = require('./lib/store');
const { Connector, view } = require('./lib/connect');
const { Ptt } = require('./lib/ptt');
const probe = require('./lib/probe');
const mdns = require('./lib/mdns');
const trust = require('./lib/trust');
const hid = require('./lib/hid');
const keystate = require('./lib/keystate');
const updates = require('./lib/updates');
const { place } = require('./lib/bounds');

const MAC = process.platform === 'darwin';
const SITE = 'https://hl2trx.com';
const BG = '#0b0d0f';

// (run from its source it's another app: the keychain's entry for its passwords is under this name, and is the
// installed one's alone)
if (!app.isPackaged) app.setName(`${app.name} (source)`);
// (a folder of its own, for trying things out beside the installed app)
if (process.env.HL2TRX_DESKTOP_DATA) app.setPath('userData', path.resolve(process.env.HL2TRX_DESKTOP_DATA));
app.setAppUserModelId('com.hl2trx.client'); // (Windows: whose notifications they are)
// (sound without a click first: there's no strange site here to keep quiet)
app.commandLine.appendSwitch('autoplay-policy', 'no-user-gesture-required');

if (!app.requestSingleInstanceLock()) app.exit(0);

let store;
let connector;
/** Servers heard on the network now (mdns.js), and hl2trx on this computer when it's running. */
let found = [];
let here = null;
let update = null;
/** The Intel version, on a Mac with Apple silicon. */
const slow = MAC ? updates.translated(app.runningUnderARM64Translation) : null;
let startWin = null;
let settingsWin = null;
/** The windows with a server's page: { server, n (its place among that server's), win, kids: Set of its page's own
 * windows, at (the address it's on: its session's), offline, … }. One server can have several: a session, and a radio,
 * in each, as SO2R has two. */
const open = new Set();
const windowsOf = (key) => [...open].filter((e) => e.server.key === key);
/** The one last used: the push-to-talk key is for it. */
let last = null;

// ------------------------------------------------------------------------------------------------- the app's own pages

const own = (page, opts) => {
  const w = new BrowserWindow({
    backgroundColor: BG,
    show: false,
    fullscreenable: false,
    ...opts,
    webPreferences: { preload: path.join(__dirname, 'app-preload.js'), sandbox: true, contextIsolation: true, nodeIntegration: false },
  });
  w.webContents.setWindowOpenHandler(({ url }) => (outside(url), { action: 'deny' }));
  w.webContents.on('will-navigate', (e) => e.preventDefault());
  w.once('ready-to-show', () => w.show());
  void w.loadFile(path.join(__dirname, 'pages', page));
  return w;
};

/** A link out of the page: to the browser, web pages only. */
function outside(url) {
  if (/^https?:\/\//i.test(url)) void shell.openExternal(url);
}

const tell = (w, what, v) => w && !w.isDestroyed() && w.webContents.send(what, v);

/** An ask from one of the app's own pages, in `win()`, and from nowhere else. */
const handle = (what, win, f) =>
  ipcMain.handle(what, (e, ...args) => {
    const w = BrowserWindow.fromWebContents(e.sender);
    if (!w || w !== win() || !e.senderFrame?.url.startsWith('file:')) throw new Error('not for this page');
    return f(...args);
  });

// ------------------------------------------------------------------------------------------------- the start window

let stopLooking = null;
let hereTimer = null;
/** A question about a server whose window is open (its password or certificate is another now): { n, key, r }. */
let question = null;
let questions = 0;

function startState() {
  const saved = store.list().map((s) => ({ ...view(s), online: (s.id && found.some((f) => f.id === s.id)) || found.some((f) => f.url === s.url) || here?.url === s.url, open: windowsOf(s.key).length }));
  const known = (f) => saved.some((s) => (f.id && s.id === f.id) || s.url === f.url);
  return {
    saved,
    found: [...(here ? [here] : []), ...found].filter((f) => !known(f)).map((f) => ({ name: f.name, url: f.url, id: f.id, version: f.version, host: new URL(f.url).host })),
    update,
    slow: slow !== null,
    question,
    version: app.getVersion(),
  };
}
const sayStart = () => tell(startWin, 'start:state', startState());

/** A server started here by hand isn't on the network: asked for where it would be. */
async function lookHere() {
  const was = here?.url;
  try {
    const p = await probe.probe('http://localhost:8073');
    here = { name: 'hl2trx on this computer', url: p.url, id: null, version: p.version };
  } catch {
    here = null;
  }
  if (was !== here?.url) sayStart();
}

function showStart() {
  if (startWin) {
    if (startWin.isMinimized()) startWin.restore();
    startWin.focus();
    return;
  }
  startWin = own('start.html', { width: 620, height: 640, minWidth: 460, minHeight: 420, title: app.name });
  stopLooking ??= mdns.browse((list) => {
    found = list;
    sayStart();
  });
  void lookHere();
  hereTimer = setInterval(() => void lookHere(), 5000);
  startWin.on('closed', () => {
    startWin = null;
    question = null;
    clearInterval(hereTimer);
    stopLooking?.();
    stopLooking = null;
  });
}

/** What connecting to an open window's server came to, where that's a question: asked in the start window, once. */
function askAbout(entry, r) {
  if (entry.asked === r.step || (r.step !== 'password' && r.step !== 'trust')) return;
  entry.asked = r.step;
  question = { n: ++questions, key: entry.server.key, r };
  showStart();
  sayStart();
}

// ------------------------------------------------------------------------------------------------- a server's session

/** Its own cookies and storage, its certificate checked against the authority trusted for it, and what its page may
 * have. */
function sessionFor(server) {
  const ses = session.fromPartition(`persist:server-${server.key}`);
  const host = new URL(server.url).hostname;
  ses.setCertificateVerifyProc((r, done) => done(trust.verdict(r, host.replace(/^\[|\]$/g, ''), server.ca)));
  if (ses.hl2trx) {
    ses.hl2trx.server = server;
    return ses;
  }
  // (`out`: the operator signed out in the page, so isn't signed back in)
  const it = (ses.hl2trx = { server, out: false });
  ses.webRequest.onBeforeRequest({ urls: ['https://*/api/logout', 'http://*/api/logout'] }, (_d, go) => {
    it.out = true;
    go({});
  });
  const ours = (url) => {
    try {
      return new URL(url).origin === it.server.url;
    } catch {
      return false;
    }
  };
  // (its microphone, never a camera; a MIDI controller's notes, never its system messages)
  const may = new Set(['media', 'midi', 'notifications', 'screen-wake-lock', 'clipboard-sanitized-write', 'fullscreen', 'hid', 'speaker-selection', 'window-management']);
  ses.setPermissionCheckHandler((_wc, what, origin, d) => may.has(what) && ours(origin || d?.requestingUrl) && d?.mediaType !== 'video');
  ses.setPermissionRequestHandler((_wc, what, done, d) => {
    if (!may.has(what) || !ours(d?.requestingUrl)) return done(false);
    if (what !== 'media') return done(true);
    if (d.mediaTypes?.includes('video')) return done(false);
    if (MAC) return void systemPreferences.askForMediaAccess('microphone').then(done, () => done(false));
    done(true);
  });
  ses.setDevicePermissionHandler((d) => d.deviceType === 'hid' && ours(d.origin) && hid.allowed(d.device));
  ses.on('select-hid-device', (e, d, done) => {
    e.preventDefault();
    pick(BrowserWindow.getFocusedWindow() ?? last?.win, d.deviceList, done);
  });
  ses.on('hid-device-added', (_e, d) => picking?.change((l) => [...l.filter((x) => x.deviceId !== d.device.deviceId), d.device]));
  ses.on('hid-device-removed', (_e, d) => picking?.change((l) => l.filter((x) => x.deviceId !== d.device.deviceId)));
  return ses;
}

/** Signs the server's session in: the status it gave. */
async function login(server, password) {
  const ses = sessionFor(server);
  const r = await ses.fetch(`${server.url}/api/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ token: password }),
    credentials: 'include',
    signal: AbortSignal.timeout(15_000),
  });
  if (r.ok) ses.hl2trx.out = false;
  return r.status;
}

/** Passwords, encrypted by the system's own keystore; not kept where it has none (some Linux desktops). */
const vault = {
  can: async () => (process.platform !== 'linux' || safeStorage.getSelectedStorageBackend() !== 'basic_text') && (await safeStorage.isAsyncEncryptionAvailable()),
  seal: async (text) => (await safeStorage.encryptStringAsync(text)).toString('base64'),
  open: async (sealed) => {
    try {
      return (await safeStorage.decryptStringAsync(Buffer.from(sealed, 'base64'))).result;
    } catch {
      return null;
    }
  },
};

// ------------------------------------------------------------------------------------------------- the USB picker

/** The one open now: { change(f) }. */
let picking = null;

function pick(parent, list, done) {
  if (picking || !parent) return done(null);
  let devices = list;
  let chosen = null;
  const w = own('picker.html', { parent, modal: !MAC, width: 420, height: 320, resizable: false, minimizable: false, title: 'Choose a controller' });
  w.setMenu(null);
  picking = {
    win: w,
    list: () => hid.rows(devices),
    choose: (id) => {
      chosen = hid.rows(devices).some((r) => r.id === id) ? id : null;
      w.close();
    },
    change: (f) => {
      devices = f(devices);
      tell(w, 'pick:list', hid.rows(devices));
    },
  };
  w.on('closed', () => {
    picking = null;
    done(chosen);
  });
}

// ------------------------------------------------------------------------------------------------- a server's window

/** The computer is locked or asleep: nobody sees any window. */
let away = false;

/** Whether the operator can see a window (it may be behind others: that's the point of a program beside it). */
const seen = (w) => !away && !w.isDestroyed() && w.isVisible() && !w.isMinimized();

/** Its page told whether it can be seen, when that changes. */
function watchSeen(w) {
  let was = null;
  const look = (again) => {
    if (w.isDestroyed()) return;
    const now = seen(w);
    if (now === was && again !== true) return;
    was = now;
    w.webContents.send('page:showing', now);
  };
  for (const e of ['minimize', 'restore', 'hide', 'show']) w.on(e, look);
  const iv = setInterval(look, 250);
  w.on('closed', () => clearInterval(iv));
  w.lookSeen = () => look(true);
}

/** What the page's main window and its own windows (popouts) have alike. */
function dress(entry, w) {
  const c = w.webContents;
  watchSeen(w);
  c.setWindowOpenHandler(({ url, features }) => {
    let u = null;
    try {
      u = new URL(url);
    } catch {
      /* (no address) */
    }
    if (!u || u.origin !== entry.server.url || !u.searchParams.has('popout')) {
      outside(url);
      return { action: 'deny' };
    }
    // (its size is its page's; kept on a screen that's there)
    const f = Object.fromEntries(features.split(',').map((x) => x.split('=')));
    const n = (k, d) => (Number.isFinite(Number(f[k])) ? Number(f[k]) : d);
    const at = place({ x: n('left', 80), y: n('top', 80), width: n('width', 760), height: n('height', 440) }, screens());
    return { action: 'allow', overrideBrowserWindowOptions: { ...at, useContentSize: true, minWidth: 200, minHeight: 150, backgroundColor: BG, parent: null, webPreferences: pagePrefs(entry) } };
  });
  c.on('did-create-window', (kid) => {
    entry.kids.add(kid);
    kid.on('closed', () => entry.kids.delete(kid));
    dress(entry, kid);
  });
  c.on('will-navigate', (e) => {
    if (new URL(e.url).origin === entry.server.url) return;
    e.preventDefault();
    outside(e.url);
  });
  c.on('will-attach-webview', (e) => e.preventDefault());
  c.on('context-menu', (_e, p) => textMenu(w, p));
  w.on('focus', () => use(entry));
}

const pagePrefs = (entry) => ({ session: sessionFor(entry.server), preload: path.join(__dirname, 'page-preload.js'), sandbox: true, contextIsolation: true, nodeIntegration: false, spellcheck: false });
const screens = () => {
  const main = screen.getPrimaryDisplay();
  return [main, ...screen.getAllDisplays().filter((d) => d.id !== main.id)].map((d) => d.workArea);
};

/** Cut, copy and paste where there's text for them (the page's own menus on its panes stay its own). */
function textMenu(w, p) {
  const items = [];
  if (p.isEditable) items.push({ role: 'cut', enabled: p.editFlags.canCut }, { role: 'copy', enabled: p.editFlags.canCopy }, { role: 'paste', enabled: p.editFlags.canPaste }, { type: 'separator' }, { role: 'selectAll' });
  else if (p.selectionText.trim()) items.push({ role: 'copy' });
  if (/^https?:/.test(p.linkURL)) items.push({ label: 'Copy Link', click: () => require('electron').clipboard.writeText(p.linkURL) });
  if (items.length) Menu.buildFromTemplate(items).popup({ window: w });
}

function use(entry) {
  if (last === entry) return;
  ptt?.release();
  last = entry;
}

/** A window with `server`'s page: the one there is, or `another`. */
function openServer(server, another = false) {
  const there = windowsOf(server.key);
  sessionFor(server);
  for (const e of there) {
    const moved = e.server.url !== server.url;
    e.server = server;
    if (moved || e.offline || e.asked) load(e);
    e.asked = null;
  }
  if (there.length && !another) {
    const e = there.includes(last) ? last : there[0];
    if (e.win.isMinimized()) e.win.restore();
    e.win.focus();
    return;
  }
  let n = 0;
  while (there.some((e) => e.n === n)) n++;
  const entry = { server, n, win: null, kids: new Set(), at: null, turn: '', offline: null, signed: 0, asked: null };
  // (where it was, or a little below the last one)
  const beside = there.at(-1)?.win.getNormalBounds();
  const at = server.windows[n] ?? (beside && { ...beside, x: beside.x + 32, y: beside.y + 32 });
  const w = (entry.win = new BrowserWindow({ ...place(at, screens()), minWidth: 480, minHeight: 360, backgroundColor: BG, title: server.name, show: false, webPreferences: pagePrefs(entry) }));
  open.add(entry);
  dress(entry, w);
  if (server.windows[n]?.maximized) w.maximize();
  w.once('ready-to-show', () => w.show());
  const keep = () => {
    if (w.isDestroyed() || w.isMinimized() || w.isFullScreen()) return;
    const s = store.get(server.key);
    if (!s) return;
    const windows = Array.from({ length: Math.max(s.windows.length, n + 1) }, (_, i) => s.windows[i] ?? null);
    windows[n] = { ...w.getNormalBounds(), maximized: w.isMaximized() };
    store.put({ ...s, windows });
  };
  let soon = null;
  for (const e of ['resize', 'move']) w.on(e, () => (clearTimeout(soon), (soon = setTimeout(keep, 500))));
  w.on('close', () => (clearTimeout(soon), keep()));
  w.on('closed', () => {
    open.delete(entry);
    clearInterval(entry.offline);
    for (const k of entry.kids) if (!k.isDestroyed()) k.destroy();
    if (last === entry) {
      ptt?.release();
      last = [...open].at(-1) ?? null;
    }
    running();
    sayStart();
  });
  const c = w.webContents;
  c.on('did-fail-load', (_e, code, _d, _url, main) => main && code !== -3 && offline(entry)); // (-3: given up for another)
  c.on('did-finish-load', () => void signBack(entry));
  const on = (url) => {
    if (url.startsWith(`${entry.server.url}/`)) entry.at = new URL(url).search;
  };
  c.on('did-navigate', (_e, url) => on(url));
  c.on('did-navigate-in-page', (_e, url, main) => main && on(url));
  c.on('render-process-gone', (_e, d) => {
    ptt?.release();
    if (d.reason !== 'clean-exit') offline(entry, 'The page stopped unexpectedly.');
  });
  load(entry);
  use(entry);
  running();
}

function load(entry) {
  clearInterval(entry.offline);
  entry.offline = null;
  entry.turn = '';
  void entry.win.loadURL(`${entry.server.url}/${entry.at ?? ''}`).catch(() => {}); // (did-fail-load says)
}

/** The server can't be had: said in its window, and tried until it can. */
function offline(entry, why = 'The server isn’t answering.') {
  if (entry.offline || entry.win.isDestroyed()) return;
  void entry.win.loadFile(path.join(__dirname, 'pages', 'offline.html'), { query: { name: entry.server.name, host: new URL(entry.server.url).host, why } }).catch(() => {});
  let busy = false;
  entry.offline = setInterval(async () => {
    if (busy) return;
    busy = true;
    const r = await connector.connect({ key: entry.server.key }).catch(() => ({ step: 'failed' }));
    busy = false;
    if (!entry.offline || entry.win.isDestroyed()) return;
    askAbout(entry, r);
    if (r.step === 'open') {
      sessionFor(r.server);
      for (const e of windowsOf(r.server.key)) {
        e.server = r.server;
        e.asked = null;
        if (e.offline) load(e);
      }
    }
  }, 3000);
}

/** A page that came up signed out (the server was restarted, say), its password kept here: signed in again. */
async function signBack(entry) {
  const { server } = entry;
  if (entry.offline || !server.password || sessionFor(server).hl2trx.out || Date.now() - entry.signed < 30_000) return;
  try {
    const i = await (await sessionFor(server).fetch(`${server.url}/api/info`, { cache: 'no-store', credentials: 'include', signal: AbortSignal.timeout(10_000) })).json();
    if (i.access !== 'none' || i.auth !== 'token') return;
    entry.signed = Date.now();
    const r = await connector.signIn(server);
    if (entry.win.isDestroyed()) return;
    if (r.step === 'open') entry.win.webContents.reload();
    else askAbout(entry, r);
  } catch {
    /* (the page says what's wrong) */
  }
}

/** Whose page a message came from: its entry and window, or null for one that isn't a server's own page. */
function fromPage(e) {
  const w = BrowserWindow.fromWebContents(e.sender);
  for (const entry of open) if ((entry.win === w || entry.kids.has(w)) && e.senderFrame && e.senderFrame === e.sender.mainFrame && e.senderFrame.origin === entry.server.url) return { entry, w };
  return null;
}

// ------------------------------------------------------------------------------------------------- kept running

let blocker = null;
let blocking = '';

/** While a server's window is open: the computer kept from sleeping, as the settings say, and the key watched. */
function running() {
  const { awake, screen: lit } = store.settings;
  const want = open.size === 0 || !awake ? '' : lit ? 'prevent-display-sleep' : 'prevent-app-suspension';
  if (want !== blocking) {
    if (blocker !== null) powerSaveBlocker.stop(blocker);
    blocker = want ? powerSaveBlocker.start(want) : null;
    blocking = want;
  }
  watchKey();
}

// ------------------------------------------------------------------------------------------------- push to talk

let ptt = null;
let pttFor = '';
let pttError = null;

/** The window the key is for: the one last used, or in SO2R the one of the two whose turn it is to transmit. */
const keyed = () => (last?.turn === 'other' && windowsOf(last.server.key).find((e) => e.turn === 'mine')) || last;

function watchKey() {
  const p = store.settings.ptt;
  const want = p.on && p.key && open.size > 0 ? `${p.key} ${p.toggle}` : '';
  if (want === pttFor) return;
  ptt?.stop();
  ptt = null;
  pttFor = want;
  pttError = null;
  if (!want) return;
  try {
    ptt = new Ptt({
      reader: keystate.open(p.key),
      toggle: p.toggle,
      send: (what) => {
        // (the settings window is where the key is tried: it doesn't transmit)
        const e = keyed();
        if (what !== 'up' && (settingsWin || !e || e.offline || !seen(e.win))) return;
        if (e && !e.win.isDestroyed()) e.win.webContents.send('page:ptt', what);
      },
      failed: (e) => {
        ptt = null;
        noKey(e);
      },
    });
  } catch (e) {
    noKey(e);
  }
}

/** The key can't be used: said in the settings window, which opens for it (the operator would press it for nothing). */
function noKey(e) {
  pttError = e.message;
  if (settingsWin) tell(settingsWin, 'settings:error', pttError);
  else showSettings();
}

function showSettings() {
  if (settingsWin) return settingsWin.focus();
  ptt?.release();
  settingsWin = own('settings.html', { width: 520, height: 470, useContentSize: true, resizable: false, minimizable: false, title: 'Settings' });
  settingsWin.setMenu(null);
  settingsWin.on('closed', () => {
    settingsWin = null;
    testKey(null);
    ptt?.release();
  });
}

let test = null;
/** Whether `key` is down now, for the settings window's light. */
function testKey(key) {
  if (test && test.key !== key) {
    test.reader?.close();
    test = null;
  }
  if (!key) return { down: false, error: null };
  try {
    test ??= { key, reader: keystate.open(key) };
    return { down: test.reader.down(), error: null };
  } catch (e) {
    return { down: false, error: e.message };
  }
}

// ------------------------------------------------------------------------------------------------- the menu

function menu() {
  const sep = { type: 'separator' };
  const settings = { label: 'Settings…', accelerator: 'CmdOrCtrl+,', click: showSettings };
  const another = {
    label: 'New Window',
    accelerator: 'CmdOrCtrl+N',
    click: (_i, w) => {
      const e = entryOf(w) ?? last;
      if (e) openServer(e.server, true);
      else showStart();
    },
  };
  const servers = { label: 'Servers…', accelerator: 'CmdOrCtrl+Shift+O', click: showStart };
  const newer = update ? [{ label: `Get Version ${update.version}…`, click: () => outside(update.url) }] : slow ? [{ label: 'Get the Apple Silicon Version…', click: () => outside(slow.url) }] : [];
  const entryOf = (w) => [...open].find((e) => e.win === w || e.kids.has(w));
  const reload = {
    label: 'Reload',
    accelerator: 'CmdOrCtrl+R',
    click: (_i, w) => {
      const e = entryOf(w);
      if (e) load(e);
    },
  };
  const t = [
    ...(MAC ? [{ label: app.name, submenu: [{ role: 'about' }, ...newer, sep, settings, sep, { role: 'services' }, sep, { role: 'hide' }, { role: 'hideOthers' }, { role: 'unhide' }, sep, { role: 'quit' }] }] : []),
    { label: MAC ? 'File' : '&File', submenu: MAC ? [another, servers, reload, sep, { role: 'close' }] : [another, servers, reload, settings, sep, { role: 'close' }, { role: 'quit' }] },
    { role: 'editMenu' },
    { label: MAC ? 'View' : '&View', submenu: [{ role: 'resetZoom' }, { role: 'zoomIn' }, { role: 'zoomOut' }, sep, { role: 'togglefullscreen' }, { role: 'toggleDevTools' }] },
    { role: 'windowMenu' },
    { role: 'help', submenu: [{ label: 'hl2trx.com', click: () => outside(SITE) }, ...(MAC ? [] : [...newer, { role: 'about' }])] },
  ];
  Menu.setApplicationMenu(Menu.buildFromTemplate(t));
}

async function lookForUpdate() {
  if (!store.settings.updates || !app.isPackaged) return;
  update = await updates.check(app.getVersion(), (u, o) => net.fetch(u, o), process.platform === 'linux' && !process.env.APPIMAGE, slow ? 'arm64' : process.arch);
  menu();
  sayStart();
}

// ------------------------------------------------------------------------------------------------- the start

function asks() {
  const start = () => startWin;
  handle('start:state', start, startState);
  handle('start:connect', start, async (what, answers) => {
    const w = what && typeof what === 'object' ? what : {};
    const a = answers && typeof answers === 'object' ? answers : {};
    const s = (v) => (typeof v === 'string' ? v.slice(0, 500) : undefined);
    const r = await connector.connect({ key: s(w.key), typed: s(w.typed), url: s(w.url), name: s(w.name), id: s(w.id) }, { ca: s(a.ca), password: s(a.password), remember: a.remember === true });
    if (r.step !== 'open') return r;
    openServer(r.server, w.another === true);
    startWin?.close();
    return { step: 'open' };
  });
  handle('start:remove', start, async (key) => {
    const s = store.get(key);
    if (!s || windowsOf(key).length) return startState();
    store.remove(key);
    // (its cookies and storage go too)
    await session.fromPartition(`persist:server-${key}`).clearStorageData().catch(() => {});
    return startState();
  });
  handle('open:right', start, () => slow && outside(slow.url));
  handle('open:update', start, () => update && outside(update.url));
  const set = () => settingsWin;
  const now = () => ({ ...store.settings, keys: keystate.keys(), unavailable: keystate.unavailable(), error: pttError });
  handle('settings:get', set, now);
  handle('settings:set', set, (s) => {
    store.set(s && typeof s === 'object' ? s : {});
    running();
    if (store.settings.updates && !update) void lookForUpdate();
    return now();
  });
  handle('settings:key', set, (key) => testKey(typeof key === 'string' ? key : null));
  handle('pick:list', () => picking?.win, () => picking.list());
  handle('pick:choose', () => picking?.win, (id) => picking.choose(id));

  ipcMain.on('page:ready', (e) => {
    const p = fromPage(e);
    if (!p) return;
    // It goes by what it's told of being seen, so it needn't be slowed down when covered (Chromium would then say it's
    // always visible, and an older server's page, which knows only that, would go on transmitting unseen).
    e.sender.setBackgroundThrottling(false);
    p.w.lookSeen();
  });
  ipcMain.on('page:turn', (e, turn) => {
    const p = fromPage(e);
    if (!p || p.w !== p.entry.win || p.entry.turn === turn || !['mine', 'other', ''].includes(turn)) return;
    // (the turn passes to the other radio: what the key holds here is let go of first)
    if (p.entry === keyed()) ptt?.release();
    p.entry.turn = turn;
  });
  ipcMain.on('page:focus', (e) => {
    const p = fromPage(e);
    if (!p) return;
    if (p.w.isMinimized()) p.w.restore();
    p.w.show();
    p.w.focus();
  });
}

app.on('second-instance', () => {
  const w = last?.win ?? startWin;
  if (!w) return showStart();
  if (w.isMinimized()) w.restore();
  w.focus();
});
app.on('window-all-closed', () => {
  if (!MAC) app.quit();
});
app.on('activate', () => {
  if (BrowserWindow.getAllWindows().length === 0) showStart();
});
app.on('will-quit', () => ptt?.stop());

void app.whenReady().then(() => {
  store = new Store(path.join(app.getPath('userData'), 'servers.json'));
  connector = new Connector({ store, first: probe.first, found: () => found, login, vault });
  app.setAboutPanelOptions({ applicationName: app.name, applicationVersion: app.getVersion(), version: '', copyright: '© 2026 madpsy. GPL v3 or later.', website: SITE });
  const gone = () => {
    away = true;
    ptt?.release();
  };
  for (const e of ['suspend', 'lock-screen', 'shutdown']) powerMonitor.on(e, gone);
  for (const e of ['resume', 'unlock-screen']) powerMonitor.on(e, () => (away = false));
  menu();
  asks();
  showStart();
  void lookForUpdate();
  setInterval(() => void lookForUpdate(), 24 * 3600_000);
});

process.on('uncaughtException', (e) => {
  ptt?.stop();
  console.error(e);
  dialog.showErrorBox(app.name, String(e?.stack ?? e));
  app.exit(1);
});
