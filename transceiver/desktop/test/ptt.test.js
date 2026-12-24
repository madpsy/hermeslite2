'use strict';
// The push-to-talk key: held, pressed twice, and every way it's let go of.
const test = require('node:test');
const assert = require('node:assert/strict');
const { Ptt } = require('../lib/ptt');
const keystate = require('../lib/keystate');

function rig(toggle = false, down = false) {
  const r = { down, t: 0, sent: [], closed: 0, error: null, broken: false };
  let look;
  r.ptt = new Ptt({
    reader: { down: () => { if (r.broken) throw new Error('gone'); return r.down; }, close: () => r.closed++ },
    toggle,
    send: (w) => r.sent.push(w),
    failed: (e) => (r.error = e.message),
    now: () => r.t,
    timers: { setInterval: (f) => ((look = f), 1), clearInterval: () => (look = null) },
  });
  r.run = (ms) => { for (let i = 0; i < ms; i += 10) { r.t += 10; look?.(); } };
  r.take = () => r.sent.splice(0);
  return r;
}

test('held: said at once, again ten times a second, and let go within one look', () => {
  const r = rig();
  r.run(50);
  assert.deepEqual(r.take(), []);
  r.down = true;
  r.run(10);
  assert.deepEqual(r.take(), ['down']);
  r.run(1000);
  assert.deepEqual(r.take(), Array(10).fill('down'));
  r.down = false;
  r.run(10);
  assert.deepEqual(r.take(), ['up']);
  r.run(1000);
  assert.deepEqual(r.take(), []);
});

test('pressed once and again', () => {
  const r = rig(true);
  r.run(10);
  for (let i = 0; i < 2; i++) {
    r.down = true;
    r.run(500);
    assert.deepEqual(r.take(), ['toggle']);
    r.down = false;
    r.run(500);
    assert.deepEqual(r.take(), []);
  }
});

test('a key already down does nothing until it’s pressed afresh', () => {
  for (const toggle of [false, true]) {
    const r = rig(toggle, true);
    r.run(2000);
    assert.deepEqual(r.take(), []);
    r.down = false;
    r.run(10);
    r.down = true;
    r.run(10);
    assert.deepEqual(r.take(), [toggle ? 'toggle' : 'down']);
    // (locked, asleep, another window: let go, though it's still down)
    r.ptt.release();
    assert.deepEqual(r.take(), ['up']);
    r.run(2000);
    assert.deepEqual(r.take(), []);
  }
});

test('stopped, or its key can’t be read: let go, once, and no more', () => {
  const r = rig();
  r.run(10);
  r.down = true;
  r.run(10);
  r.broken = true;
  r.run(100);
  assert.deepEqual(r.take(), ['down', 'up']);
  assert.equal(r.error, 'gone');
  assert.equal(r.closed, 1);
  r.ptt.stop();
  assert.deepEqual(r.take(), []);
});

test('the keys each system has, and why not where there’s no way', () => {
  const names = (p) => keystate.keys(p).map((k) => k.name);
  assert.ok(names('darwin').includes('Right Option') && !names('darwin').includes('Pause') && !names('darwin').includes('F21'));
  assert.ok(names('win32').includes('F24') && names('win32').includes('Pause') && !names('win32').includes('Right Option'));
  assert.equal(keystate.codeOf('F13', 'win32'), 0x7c);
  assert.equal(keystate.codeOf('F12', 'linux'), 0xffc9);
  assert.equal(keystate.codeOf('F13', 'darwin'), 105);
  assert.equal(keystate.codeOf('Space', 'darwin'), null);
  assert.match(keystate.unavailable('linux', { XDG_SESSION_TYPE: 'wayland', DISPLAY: ':0' }), /Wayland/);
  assert.equal(keystate.unavailable('linux', { XDG_SESSION_TYPE: 'x11', DISPLAY: ':0' }), null);
  assert.throws(() => keystate.open('Pause', 'darwin', {}), /no such key/);
});

test('X11: the key’s bit in the map of keys', () => {
  let map = Buffer.alloc(32);
  const calls = [];
  const funcs = {
    XOpenDisplay: () => 'D',
    XCloseDisplay: () => calls.push('close'),
    XKeysymToKeycode: (_d, sym) => (sym === 0xffe4 ? 105 : 0),
    XQueryKeymap: (_d, out) => map.copy(out),
  };
  const load = () => ({ load: () => ({ func: (sig) => funcs[/(X\w+)\(/.exec(sig)[1]] }) });
  const env = { DISPLAY: ':0' };
  const r = keystate.open('ControlRight', 'linux', env, load);
  assert.equal(r.down(), false);
  map[13] = 0b10; // (105 = 13 × 8 + 1)
  assert.equal(r.down(), true);
  map = Buffer.alloc(32, 0xff);
  map[13] = 0b11111101;
  assert.equal(r.down(), false);
  r.close();
  assert.deepEqual(calls, ['close']);
  assert.throws(() => keystate.open('F20', 'linux', env, load), /no such key/);
});

test('here: the key asked for can be read', { skip: keystate.unavailable() ?? false }, () => {
  const r = keystate.open(process.platform === 'darwin' ? 'F19' : 'F12');
  assert.equal(r.down(), false);
  r.close();
});
