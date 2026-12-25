import { beforeEach, describe, expect, it, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';

const s = vi.hoisted(() => ({ store: {} as Record<string, unknown>, said: [] as string[] }));
vi.mock('../store', () => ({ useStore: (f: (x: unknown) => unknown) => f(s.store), notify: (t: string) => void s.said.push(t) }));
vi.mock('./SignIn', () => ({}));
vi.mock('./Gain', () => ({}));
vi.mock('./Devices', () => ({}));
vi.mock('./Recordings', () => ({}));
vi.mock('./HostStats', () => ({}));
import type { Kiss } from '../engine/packet';
import { KissSwitch } from './StatusBar';

const kiss = (ch: Partial<Kiss> = {}): Kiss => ({ available: true, on: false, listening: false, address: '0.0.0.0:8100', programs: 0, error: '', clients: [], transmit: false, modem: '', receiverId: null, timing: null, ...ch });
let sent: unknown[];
beforeEach(() => {
  sent = [];
  s.said = [];
  s.store = { kiss: kiss(), cat: null, access: 'full', send: (m: unknown) => sent.push(m) };
});
const html = () => renderToStaticMarkup(<KissSwitch />);
const words = () => html().replace(/<[^>]+>/g, '|').replace(/\|+/g, '|');
const press = () => (KissSwitch() as { props: { onClick: () => void } }).props.onClick();

describe('KISS in the status bar', () => {
  it('off: its port; pressed, it goes on and programs still may only listen', () => {
    expect(words()).toBe('|KISS|8100|');
    expect(html()).toContain('aria-pressed="false"');
    expect(html()).toContain('Programs will only listen');
    press();
    expect(sent).toEqual([{ case: 'kissSet', value: { on: true, transmit: false } }]);
    // (nothing to hear with yet: said)
    expect(s.said.join()).toContain('until a packet decoder is set to transmit');
  });
  it('on: lit, with the programs on it, and off again by a press', () => {
    s.store.kiss = kiss({ on: true, listening: true, programs: 2, clients: ['192.0.2.9:50123', '192.0.2.10:50124'], modem: 'Packet on B', receiverId: 2 });
    expect(words()).toBe('|KISS|8100|2|');
    expect(html()).toMatch(/class="btn kissbtn on linked/);
    expect(html()).toContain('192.0.2.9:50123, 192.0.2.10:50124');
    expect(html()).toContain('Programs only listen.');
    expect(html()).toContain('through Packet on B.');
    press();
    expect(sent).toEqual([{ case: 'kissSet', value: { on: false, transmit: false } }]);
    expect(s.said).toEqual([]);
  });
  it('programs allowed to transmit: said on it while it’s on, and in words before it is turned on; a press leaves that as it is', () => {
    s.store.kiss = kiss({ on: true, listening: true, transmit: true });
    expect(words()).toBe('|KISS|8100|TX|');
    expect(html()).toContain('programs may transmit');
    press();
    s.store.kiss = kiss({ transmit: true });
    expect(words()).toBe('|KISS|8100|');
    expect(html()).toContain('left allowed to transmit');
    press();
    expect(sent).toEqual([{ case: 'kissSet', value: { on: false, transmit: true } }, { case: 'kissSet', value: { on: true, transmit: true } }]);
  });
  it('no packet decoder transmitting: said, as programs then hear nothing', () => {
    s.store.kiss = kiss({ on: true, listening: true });
    expect(html()).toContain('No packet decoder is set to transmit');
    s.store.kiss = kiss({ modem: 'Packet on A' });
    press();
    expect(s.said).toEqual([]);
  });
  it('a port that couldn’t be opened, none to open, and one that isn’t ours to switch', () => {
    s.store.kiss = kiss({ on: true, error: 'the port is in use' });
    expect(html()).toContain('warn-text');
    expect(html()).toContain('the port is in use');
    s.store.kiss = kiss({ available: false, address: '' });
    expect(html()).toContain('disabled');
    expect(html()).toContain('take a radio first');
    s.store = { ...s.store, kiss: kiss(), access: 'listen' };
    expect(html()).toContain('disabled');
    expect(html()).toContain('Sign in to switch it');
    s.store.kiss = null;
    expect(html()).toBe('');
  });
});
