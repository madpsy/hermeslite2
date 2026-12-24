import { describe, expect, it, vi } from 'vitest';
import type { ReactElement, ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.mock('../store', () => ({ useStore: () => null, notify: () => {}, useRadioName: () => '' }));
vi.mock('./Dock', () => ({}));
vi.mock('./decwin', () => ({}));
vi.mock('./tunectl', () => ({}));
vi.mock('./vfoctl', () => ({}));
vi.mock('./TextMode', () => ({}));
vi.mock('./FtQsos', () => ({ openQsos: () => {} }));
vi.mock('./PopoutBar', () => ({ RxTuning: () => null }));
vi.mock('./CwMemories', () => ({ CwMemories: () => null }));
import { Imd, Row, Signals } from './PskWindow';
import type { PskSignal } from '../engine/decoders/psk';

const sig = (ch: Partial<PskSignal> = {}): PskSignal => ({ id: 1, hz: 1000.4, snrDb: 5.2, state: 2, mode: 'psk31', reverse: false, imd: null, text: '', sure: '', textMs: 0, firstMs: 0, ...ch });
const html = (s: PskSignal & { gone?: boolean }, on = false) => renderToStaticMarkup(<Row s={s} me="M9ZZZ" on={on} onWork={() => {}} />);
const plain = (h: string) => h.replace(/<[^>]+>/g, '|').replace(/\|+/g, '|');

describe('the passband’s signals', () => {
  it('a row says where, how strong, who, what they’re doing and what they said', () => {
    const cq = html(sig({ text: 'CQ CQ de K1ABC K1ABC pse k\n' }));
    expect(plain(cq)).toMatch(/\|1000\|5\|.*K1ABC\|CQ\|CQ CQ de K1ABC K1ABC pse k/);
    expect(cq).toContain('aria-pressed="false"');
    // calling us: said in words, not by colour alone
    const me = html(sig({ text: 'M9ZZZ de K1ABC K1ABC k\n' }));
    expect(plain(me)).toMatch(/K1ABC\|YOU\|/);
    expect(me).toContain('tome');
    // to another: neither
    expect(plain(html(sig({ text: 'DL7ABC de K1ABC K1ABC k\n' })))).not.toMatch(/\|(CQ|YOU)\|/);
    // the mode, when it isn't PSK31; the one being read; one gone
    expect(plain(html(sig({ mode: 'psk63' })))).toContain('|63|');
    expect(plain(html(sig({ mode: 'qpsk31' })))).toContain('|Q31|');
    expect(html(sig(), true)).toContain('aria-pressed="true"');
    expect(html({ ...sig(), gone: true })).toMatch(/gone.*\(gone\)/);
  });
  it('what’s read is text, never markup', () => {
    expect(html(sig({ text: '<img src=x onerror=alert(1)> ' }))).not.toContain('<img');
  });
  it('none: says what will be there', () => {
    const el = (ready: boolean) => renderToStaticMarkup(<Signals signals={[]} me="" reads={() => false} onWork={() => {}} ready={ready} />);
    expect(el(true)).toContain('No PSK signals heard yet');
    expect(el(false)).not.toContain('No PSK signals');
  });
});

describe('how cleanly it’s sent', () => {
  const says = (db: number, best = false) => {
    const e = Imd({ imd: { db, best } }) as ReactElement<{ children: ReactNode }>;
    return renderToStaticMarkup(e).replace(/<[^>]+>/g, '');
  };
  it('in dB and in a word', () => {
    expect(says(-28.4)).toBe('IMD −28 dB: clean');
    expect(says(-20)).toBe('IMD −20 dB: fair');
    expect(says(-12)).toBe('IMD −12 dB: distorted');
    // (hidden in the noise: only what's certain)
    expect(says(-30, true)).toBe('IMD ≤−30 dB: clean');
    expect(says(-15, true)).toBe('IMD ≤−15 dB');
  });
});
