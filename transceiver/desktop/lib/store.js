'use strict';
// What the app remembers, in one JSON file in its own folder: the servers (each with the authority trusted for it and
// its windows' places) and the settings. Passwords are kept only as the system's own keystore has encrypted them.

const fs = require('node:fs');
const path = require('node:path');
const { randomUUID } = require('node:crypto');

const SETTINGS = { awake: true, screen: false, updates: true, ptt: { on: false, key: '', toggle: false } };
const str = (v, max = 2000) => (typeof v === 'string' ? v.slice(0, max) : '');
const num = (v) => (Number.isFinite(v) ? Math.round(v) : null);

function cleanBounds(b) {
  if (!b || typeof b !== 'object') return null;
  const [x, y, width, height] = [num(b.x), num(b.y), num(b.width), num(b.height)];
  if (x === null || y === null || !(width >= 300) || !(height >= 200)) return null;
  return { x, y, width, height, maximized: b.maximized === true };
}

function cleanServer(s) {
  if (!s || typeof s !== 'object' || !/^https?:\/\/[^/]+$/.test(str(s.url))) return null;
  return {
    key: str(s.key, 64) || randomUUID(),
    url: str(s.url),
    name: str(s.name, 80),
    // (the server's own: found again by it when its address changes)
    id: /^[0-9a-f]{32}$/.test(str(s.id)) ? s.id : null,
    ca: str(s.ca, 20_000) || null,
    password: str(s.password, 4000) || null,
    // (where its windows were, the first's and so on: SO2R has two)
    windows: (Array.isArray(s.windows) ? s.windows : []).slice(0, 8).map(cleanBounds),
    used: num(s.used) ?? 0,
  };
}

function cleanSettings(s) {
  const o = s && typeof s === 'object' ? s : {};
  const p = o.ptt && typeof o.ptt === 'object' ? o.ptt : {};
  const bool = (v, d) => (typeof v === 'boolean' ? v : d);
  return {
    awake: bool(o.awake, SETTINGS.awake),
    screen: bool(o.screen, SETTINGS.screen),
    updates: bool(o.updates, SETTINGS.updates),
    ptt: { on: bool(p.on, false), key: str(p.key, 40), toggle: bool(p.toggle, false) },
  };
}

class Store {
  constructor(file) {
    this.file = file;
    let j = {};
    try {
      j = JSON.parse(fs.readFileSync(file, 'utf8')) ?? {};
    } catch (e) {
      // (unreadable: put aside, not written over)
      if (e.code !== 'ENOENT') {
        try {
          fs.renameSync(file, `${file}.bad`);
        } catch {
          /* (so be it) */
        }
      }
    }
    this.servers = (Array.isArray(j.servers) ? j.servers : []).map(cleanServer).filter(Boolean);
    this.settings = cleanSettings(j.settings);
  }

  save() {
    fs.mkdirSync(path.dirname(this.file), { recursive: true });
    const tmp = `${this.file}.new`;
    fs.writeFileSync(tmp, JSON.stringify({ servers: this.servers, settings: this.settings }, null, 1), { mode: 0o600 });
    fs.renameSync(tmp, this.file);
  }

  /** The most recently used first. */
  list() {
    return [...this.servers].sort((a, b) => b.used - a.used);
  }

  get(key) {
    return this.servers.find((s) => s.key === key) ?? null;
  }

  /** The saved one that this is: by its id, else (`byUrl`) by its address, whose certificate may be another now. */
  match({ id, url }, byUrl = true) {
    return (id && this.servers.find((s) => s.id === id)) || (byUrl && this.servers.find((s) => s.url === url)) || null;
  }

  /** Adds a server, or changes the one with its key. */
  put(s) {
    const c = cleanServer(s);
    if (!c) throw new Error('not a server');
    const i = this.servers.findIndex((x) => x.key === c.key);
    if (i < 0) this.servers.push(c);
    else this.servers[i] = c;
    this.save();
    return c;
  }

  remove(key) {
    this.servers = this.servers.filter((s) => s.key !== key);
    this.save();
  }

  set(settings) {
    this.settings = cleanSettings({ ...this.settings, ...settings });
    this.save();
  }
}

module.exports = { Store, cleanServer, cleanSettings, cleanBounds };
