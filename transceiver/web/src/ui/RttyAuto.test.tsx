import { describe, expect, it, vi } from 'vitest';
import type { ReactElement, ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
vi.mock('../store', () => ({ useStore: () => null, notify: () => {} }));
import { RowView, doing } from './RttyAuto';
import type { AutoState } from '../engine/rttyauto';

const S: AutoState = { phase: 'idle', running: false, their: '', other: '', got: { rst: '', exch: '', name: '', qth: '' }, cqs: 0, tries: 0, done: 0, note: '', unconfirmed: null, cq: null };
const did: string[] = [];
const props = (p: object) => ({
  s: S,
  can: true,
  me: 'M0ABC',
  typed: '',
  keepOn: true,
  onRun: () => void did.push('run'),
  onAnswer: (c: string, hz?: number) => void did.push(`answer ${c} ${hz ?? '-'}`),
  onStop: () => void did.push('stop'),
  onSettle: (l: boolean) => void did.push(`log ${l}`),
  onKeepOn: (v: boolean) => void did.push(`keep ${v}`),
  onStation: () => void did.push('station'),
  ...p,
});
type Btn = { label: string; disabled: boolean; click: () => void };
function buttons(n: ReactNode, out: Btn[] = []): Btn[] {
  if (Array.isArray(n)) for (const x of n) buttons(x, out);
  else if (n && typeof n === 'object' && 'props' in n) {
    const e = n as ReactElement<{ children?: ReactNode; onClick?: () => void; disabled?: boolean }>;
    if (e.type === 'button') out.push({ label: [e.props.children].flat().join(''), disabled: !!e.props.disabled, click: e.props.onClick! });
    else buttons(e.props.children, out);
  }
  return out;
}
const row = (p: object) => buttons(RowView(props(p)));

describe('the RTTY window’s Run CQ and Answer', () => {
  it('at rest: Run CQ, and Answer only when there is someone to', () => {
    expect(row({}).map((b) => [b.label, b.disabled])).toEqual([['Run CQ', false], ['Answer', true]]);
    const b = row({ s: { ...S, cq: { call: 'K1ABC', hz: 1900, at: 0 } } });
    expect(b[1]!.label).toBe('Answer K1ABC');
    b[0]!.click();
    b[1]!.click();
    // (a call picked by hand first: its tones only if it's the one heard)
    row({ typed: 'N1XX', s: { ...S, cq: { call: 'K1ABC', hz: 1900, at: 0 } } })[1]!.click();
    expect(did.splice(0)).toEqual(['run', 'answer K1ABC 1900', 'answer N1XX -']);
    expect(row({ can: false }).every((x) => x.disabled)).toBe(true);
  });
  it('no callsign: the way to set it, and nothing that sends', () => {
    expect(row({ me: '' }).map((x) => x.label)).toEqual(['Set your callsign']);
  });
  it('at work: Stop alone, and what it is doing', () => {
    const s = { ...S, phase: 'cq' as const, running: true, cqs: 3, note: 'logged K1ABC 599 042' };
    expect(row({ s }).map((x) => x.label)).toEqual(['Stop']);
    expect(renderToStaticMarkup(<RowView {...props({ s })} />)).toMatch(/Calling CQ · 3 of 10.*logged K1ABC 599 042/);
    expect(doing({ ...S, phase: 'calling', their: 'K1ABC', tries: 2 })).toBe('Calling K1ABC · 2 of 5');
    expect(doing({ ...S, phase: 'busy', their: 'K1ABC', other: 'N1XX' })).toBe('K1ABC is working N1XX: waiting');
    expect(doing({ ...S, phase: 'exchange', their: 'K1ABC', got: { ...S.got, rst: '599', exch: '014' } })).toBe('Working K1ABC (599 014): waiting for TU');
  });
  it('not confirmed: asks', () => {
    const b = row({ s: { ...S, note: 'K1ABC didn’t confirm', unconfirmed: { call: 'K1ABC', got: S.got } } });
    expect(b.map((x) => x.label)).toEqual(['Run CQ', 'Answer', 'Log it', 'Don’t']);
    b[2]!.click();
    b[3]!.click();
    expect(did.splice(0)).toEqual(['log true', 'log false']);
  });
});
