'use strict';
// Whether one key is down now, whichever program is in front. The state itself is read (many times a second), not the
// key's events: there's no release to miss, and no other key is ever seen. The key isn't taken from the program in
// front: it gets it too, so the choice is of keys that type nothing.

/** The keys to choose from: [macOS key code, Windows virtual key, X11 keysym], null where a system hasn't it. */
const MAC_F = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90, null, null, null, null];
const KEYS = [
  { id: 'ControlRight', name: 'Right Ctrl', codes: [62, 0xa3, 0xffe4] },
  { id: 'AltRight', name: 'Right Option', codes: [61, null, null] }, // (elsewhere AltGr, which types)
  { id: 'ShiftRight', name: 'Right Shift', codes: [60, 0xa1, 0xffe2] },
  { id: 'Pause', name: 'Pause', codes: [null, 0x13, 0xff13] },
  { id: 'ScrollLock', name: 'Scroll Lock', codes: [null, 0x91, 0xff14] },
  ...MAC_F.map((mac, i) => ({ id: `F${i + 1}`, name: `F${i + 1}`, codes: [mac, 0x70 + i, 0xffbe + i] })),
];
const COLUMN = { darwin: 0, win32: 1, linux: 2 };

const codeOf = (id, platform = process.platform) => KEYS.find((k) => k.id === id)?.codes[COLUMN[platform]] ?? null;

/** The keys this system can have. */
const keys = (platform = process.platform) => KEYS.filter((k) => codeOf(k.id, platform) !== null).map(({ id, name }) => ({ id, name }));

/** Why it can't be done here at all, or null. */
function unavailable(platform = process.platform, env = process.env) {
  if (!(platform in COLUMN)) return 'This system has no way to read a key while another program is in front.';
  if (platform === 'linux' && (env.XDG_SESSION_TYPE === 'wayland' || env.WAYLAND_DISPLAY)) return 'Wayland doesn’t let a program read a key while another is in front. Log in to an X11 (Xorg) session to use this.';
  if (platform === 'linux' && !env.DISPLAY) return 'There’s no X11 display.';
  return null;
}

/** A reader of key `id`: { down(), close() }. Throws, in words, when it can't be had. */
function open(id, platform = process.platform, env = process.env, load = () => require('koffi')) {
  const no = unavailable(platform, env);
  if (no) throw new Error(no);
  const code = codeOf(id, platform);
  if (code === null) throw new Error('This system has no such key.');
  const koffi = load();
  if (platform === 'darwin') {
    const cg = koffi.load('/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics');
    const state = cg.func('bool CGEventSourceKeyState(int32_t state, uint16_t key)');
    return { down: () => state(1, code), close() {} }; // (1: the hardware's state)
  }
  if (platform === 'win32') {
    const state = koffi.load('user32.dll').func('int16_t __stdcall GetAsyncKeyState(int key)');
    return { down: () => (state(code) & 0x8000) !== 0, close() {} };
  }
  const x = koffi.load('libX11.so.6');
  const display = x.func('void *XOpenDisplay(const char *name)')(null);
  if (!display) throw new Error('The X11 display wouldn’t open.');
  const close = x.func('int XCloseDisplay(void *display)');
  const key = x.func('uint8_t XKeysymToKeycode(void *display, unsigned long keysym)')(display, code);
  if (!key) {
    close(display);
    throw new Error('This keyboard has no such key.');
  }
  const map = Buffer.alloc(32);
  const ask = x.func('int XQueryKeymap(void *display, _Out_ uint8_t *keys)');
  return {
    down: () => {
      ask(display, map);
      return ((map[key >> 3] >> (key & 7)) & 1) === 1;
    },
    close: () => void close(display),
  };
}

module.exports = { KEYS, keys, codeOf, unavailable, open };
