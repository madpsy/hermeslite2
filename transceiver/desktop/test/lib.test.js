'use strict';
// Addresses, settings, window places, versions, the controllers let through.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { candidates, isLoopback } = require('../lib/address');
const { Store } = require('../lib/store');
const { place } = require('../lib/bounds');
const { newer, asset, check, translated } = require('../lib/updates');
const hid = require('../lib/hid');

test('an address as typed: what’s tried, https first', () => {
  assert.deepEqual(candidates(' hl2trx.local '), ['https://hl2trx.local', 'https://hl2trx.local:8443', 'http://hl2trx.local', 'http://hl2trx.local:8073']);
  assert.deepEqual(candidates('192.168.1.20:8443'), ['https://192.168.1.20:8443', 'http://192.168.1.20:8443']);
  assert.deepEqual(candidates('pi:443'), ['https://pi', 'http://pi:443']);
  assert.deepEqual(candidates('https://a.example/x?s=1#y'), ['https://a.example']);
  assert.deepEqual(candidates('HTTP://Pi:8073/'), ['http://pi:8073']);
  assert.deepEqual(candidates('pi.local/?s=abc')[0], 'https://pi.local');
  assert.deepEqual(candidates('fe80::1')[0], 'https://[fe80::1]');
  assert.deepEqual(candidates('[fe80::1]:8443'), ['https://[fe80::1]:8443', 'http://[fe80::1]:8443']);
  // (this computer: as it's started by hand, plain http)
  assert.equal(candidates('localhost')[0], 'http://localhost:8073');
  assert.deepEqual(candidates('127.0.0.1:9000'), ['http://127.0.0.1:9000', 'https://127.0.0.1:9000']);
  for (const bad of ['', '  ', 'ftp://x', 'file:///etc/passwd', 'javascript://x', 'a b', 'user:pw@host', 'http://', undefined]) assert.throws(() => candidates(bad), Error, String(bad));
  for (const h of ['localhost', '127.0.0.1', '::1', '[::1]', 'a.localhost']) assert.ok(isLoopback(h), h);
  for (const h of ['localhost.example.com', '128.0.0.1', '127.example.com']) assert.ok(!isLoopback(h), h);
});

const tmp = (t) => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'hl2trx-desktop-'));
  t.after(() => fs.rmSync(d, { recursive: true, force: true }));
  return path.join(d, 'sub', 'servers.json');
};
const ID = 'ab'.repeat(16);

test('servers and settings are kept, and only as they should be', (t) => {
  const f = tmp(t);
  const s = new Store(f);
  assert.deepEqual(s.settings, { awake: true, screen: false, updates: true, ptt: { on: false, key: '', toggle: false } });
  const a = s.put({ url: 'https://pi', name: 'Shack', id: ID, windows: [{ x: -5.4, y: 2, width: 900, height: 700 }, 'no'], used: 1, extra: 'no' });
  const b = s.put({ url: 'https://two', name: 'Two', used: 2 });
  s.set({ awake: false, ptt: { on: true, key: 'F13', toggle: 'yes' } });
  const r = new Store(f);
  assert.deepEqual(r.list().map((x) => x.name), ['Two', 'Shack']);
  assert.deepEqual(r.get(a.key), { key: a.key, url: 'https://pi', name: 'Shack', id: ID, ca: null, password: null, windows: [{ x: -5, y: 2, width: 900, height: 700, maximized: false }, null], used: 1 });
  assert.deepEqual(r.settings, { awake: false, screen: false, updates: true, ptt: { on: true, key: 'F13', toggle: false } });
  if (process.platform !== 'win32') assert.equal(fs.statSync(f).mode & 0o777, 0o600);
  // (found again by its id wherever it is; by its address only where that's asked)
  assert.equal(r.match({ id: ID, url: 'https://new' }).key, a.key);
  assert.equal(r.match({ id: null, url: 'https://two' }).key, b.key);
  assert.equal(r.match({ id: 'cd'.repeat(16), url: 'https://pi' }, false), null);
  r.remove(a.key);
  assert.equal(new Store(f).servers.length, 1);
  assert.throws(() => r.put({ url: 'file:///x' }));
});

test('a file that can’t be read is put aside, and nonsense in it left out', (t) => {
  const f = tmp(t);
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, '{"servers": [');
  assert.deepEqual(new Store(f).servers, []);
  assert.ok(fs.existsSync(`${f}.bad`));
  fs.writeFileSync(f, JSON.stringify({ servers: [null, 5, { url: 'nope' }, { url: 'https://ok', id: 'x', windows: { x: 1 } }], settings: 7 }));
  const s = new Store(f);
  assert.deepEqual(s.servers.map((x) => [x.url, x.id, x.windows]), [['https://ok', null, []]]);
});

test('a window goes where it was, if there’s still a screen there', () => {
  const one = { x: 0, y: 25, width: 1440, height: 875 };
  const two = { x: 1440, y: 0, width: 1920, height: 1080 };
  const at = { x: 1600, y: 100, width: 1000, height: 700 };
  assert.deepEqual(place(at, [one, two]), at);
  assert.deepEqual(place(at, [one]), { width: 1000, height: 700 });
  assert.deepEqual(place(null, [{ x: 0, y: 0, width: 1024, height: 700 }]), { width: 1024, height: 700 });
  assert.deepEqual(place({ x: 0, y: 25, width: 3000, height: 2000 }, [one]), { x: 0, y: 25, width: 1440, height: 875 });
  assert.equal(place({ x: 1400, y: 100, width: 800, height: 600 }, [one]).x, undefined);
  assert.equal(place({ x: 10, y: -400, width: 800, height: 600 }, [one]).x, undefined);
});

test('a newer version', async () => {
  assert.ok(newer('1.10.0', '1.9.9') && newer('v2.0.0', '1.9.9') && newer('1.0.1', '1.0.0'));
  for (const [a, b] of [['1.0.0', '1.0.0'], ['0.9.9', '1.0.0'], ['', '1.0.0'], ['x', '1.0.0'], [null, '1.0.0'], ['1.0', '0.9.0']]) assert.ok(!newer(a, b), `${a} ${b}`);
  assert.equal(asset('darwin', 'arm64'), 'hl2trx-client-macos-arm64.dmg');
  assert.equal(asset('darwin', 'x64'), 'hl2trx-client-macos-x86_64.dmg');
  assert.equal(asset('win32', 'x64'), 'hl2trx-client-windows-x86_64.exe');
  assert.equal(asset('linux', 'arm64', true), 'hl2trx-client-linux-arm64.deb');
  assert.equal(asset('linux', 'x64'), 'hl2trx-client-linux-x86_64.AppImage');
  assert.equal(asset('freebsd', 'x64'), null);
  const say = (v, ok = true) => async () => ({ ok, json: async () => ({ version: v }) });
  assert.equal((await check('1.0.0', say('1.0.1'))).version, '1.0.1');
  // the Intel version translated on Apple silicon: told of the right one, for an update too
  assert.equal(translated(false), null);
  assert.match(translated(true).url, /\/hl2trx-client-macos-arm64\.dmg$/);
  if (process.platform === 'darwin') assert.match((await check('1.0.0', say('1.0.1'), false, 'arm64')).url, /-macos-arm64\.dmg$/);
  assert.equal(await check('1.0.1', say('1.0.1')), null);
  assert.equal(await check('1.0.0', say('9.9.9', false)), null);
  assert.equal(await check('1.0.0', async () => { throw new Error('offline'); }), null);
});

test('only the controllers the page knows are offered', () => {
  const list = [
    { deviceId: 'a', vendorId: 0x0b33, productId: 0x20, name: '' },
    { deviceId: 'b', vendorId: 0x1fc9, productId: 3, name: 'E-Coder', serialNumber: '7' },
    { deviceId: 'c', vendorId: 0x1fc9, productId: 4, name: 'Other' },
    { deviceId: 'd', vendorId: 0x046d, productId: 0xc31c, name: 'Keyboard' },
  ];
  assert.deepEqual(hid.rows(list), [{ id: 'a', name: 'Contour Shuttle', serial: '' }, { id: 'b', name: 'E-Coder', serial: '7' }]);
  assert.ok(!hid.allowed(null) && !hid.allowed({}));
  // (every one the page opens by, from its own code)
  const src = ['controllers', 'ecoder', 'rc28', 'tm2'].map((f) => fs.readFileSync(path.join(__dirname, `../../web/src/engine/${f}.ts`), 'utf8')).join('\n');
  for (const d of hid.DEVICES) assert.match(src, new RegExp(`0x${d.vendor.toString(16).padStart(4, '0')}`, 'i'), d.name);
});
