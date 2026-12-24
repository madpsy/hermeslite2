// What the bookmarks' panel and the pane's menu show: an empty list says how to begin, the menu fits what's under it,
// and a page that may only listen is offered nothing it can't do.

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});
import { create } from '@bufbuild/protobuf';
import type { ReactElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { useStore } from '../store';
import * as B from '../engine/bookmarks';
import { Mode, ReceiverParamsSchema, ReceiverStateSchema } from '../wire/gen/control_pb';
import { BookmarksPanel, MenuHead } from './Bookmarks';
import { useBm } from './bmctl';
import { addPart, partsAt, type MenuAt } from './PanMenu';
import * as notch from './notchctl';

const mk = (id: number, p: Partial<B.Bookmark>): B.Bookmark => ({ ...B.blank({ name: `b${id}`, hz: 7e6 }), id, created_ms: 1, updated_ms: 1, used_ms: 0, ...p });
// (rendered off a browser, the stores' hooks read their initial state: the state now copied there first)
const html = (e: ReactElement) => {
  Object.assign(useStore.getInitialState(), useStore.getState());
  Object.assign(useBm.getInitialState(), useBm.getState());
  return renderToStaticMarkup(e);
};
const text = (e: ReactElement) => html(e).replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');
const at = (p: Partial<MenuAt> = {}): MenuAt => ({ x: 1, y: 1, hz: 14.1e6, hzpp: 100, marks: [], spot: null, passband: null, rx: 1, touch: false, doc: {} as Document, ...p }) as MenuAt;
const mark = (b: B.Bookmark) => ({ id: b.id, name: b.name, hz: b.hz, band: null, colour: '', rank: 0, title: '' });
const labels = (m: MenuAt) => partsAt(m).flatMap((p) => p.list.map((x) => x.label));

beforeEach(() => {
  useBm.setState({ list: [], version: 1, denied: '', show: true, hidden: [] });
  const params = create(ReceiverParamsSchema, { freqMhz: 14_100_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800 });
  useStore.setState({ receivers: { 1: create(ReceiverStateSchema, { receiverId: 1, params }) }, selectedRx: 1, access: 'full', spots: [] });
});

describe('the panel', () => {
  it('empty: how to make the first, and nothing to search', () => {
    const t = text(<BookmarksPanel />);
    expect(t).toContain('+ Bookmark 14.100.00');
    expect(t).toMatch(/No bookmarks yet\. To make one, tune to it, then right-click the spectrum.*hold a finger/);
    expect(html(<BookmarksPanel />)).not.toMatch(/type="search"|Next bookmark/);
  });
  it('to a listener: the list and its tuning, nothing to change it', () => {
    useStore.setState({ access: 'listen' });
    expect(text(<BookmarksPanel />)).toContain('sign in to make one');
    useBm.setState({ list: [mk(1, { name: 'WWV', hz: 10e6 })] });
    const h = html(<BookmarksPanel />);
    expect(h).toContain('WWV');
    expect(h).not.toMatch(/bm-add|bm-edit/);
  });
  it('the one the receiver is on is marked, by its mode too', () => {
    useBm.setState({ list: [mk(1, { name: 'here', hz: 14.1e6, mode: 'USB' }), mk(2, { name: 'cw', hz: 14.1e6, mode: 'CWU' }), mk(3, { name: 'any', hz: 14.1e6 })] });
    const on = [...html(<BookmarksPanel />).matchAll(/<li class="bm-row (\w*)"/g)].map((m) => m[1]);
    expect(on.filter((x) => x === 'on')).toHaveLength(2);
  });
  it('that can’t be read says why, and offers to try again; no receiver, nothing to add', () => {
    useBm.setState({ version: 0, denied: 'the server didn’t answer' });
    expect(text(<BookmarksPanel />)).toMatch(/can’t be read: the server didn’t answer\. Try again/);
    useStore.setState({ receivers: {}, selectedRx: null });
    expect(html(<BookmarksPanel />)).toMatch(/bm-add" disabled/);
  });
});

describe('the pane’s menu', () => {
  it('on an empty place: a bookmark there, named and ready to save', () => {
    const h = html(<MenuHead at={at()} close={() => {}} />);
    expect(h).toContain('value="14.100.00 USB"');
    expect(text(<MenuHead at={at()} close={() => {}} />)).toMatch(/Bookmark 14\.100\.00 Save USB 2\.7k More options…/);
    expect(labels(at())).toEqual([]);
  });
  it('on a marker: what’s done with it, then the others there', () => {
    const [a, b] = [mk(1, { name: 'A' }), mk(2, { name: 'B' })];
    useBm.setState({ list: [a, b] });
    const m = at({ marks: [mark(a), mark(b)] });
    expect(labels(m)).toEqual(['Tune to it', 'Edit…', 'Duplicate…', 'Hide from the spectrum', 'Delete', 'Tune to B']);
    expect(text(<MenuHead at={m} close={() => {}} />)).toContain('A 7.000.00');
    // (deleted on another page just now)
    useBm.setState({ list: [] });
    expect(labels(m)).toEqual([]);
  });
  it('to a listener: tuning only, and why no more', () => {
    useStore.setState({ access: 'listen' });
    const a = mk(1, {});
    useBm.setState({ list: [a] });
    expect(labels(at({ marks: [mark(a)] }))).toEqual(['Tune to it']);
    expect(html(<MenuHead at={at()} close={() => {}} />)).toMatch(/Sign in to bookmark it/);
    expect(html(<MenuHead at={at()} close={() => {}} />)).not.toContain('<form');
  });
  it('in the passband: the notch there, put or taken away; others’ entries among them', () => {
    const add = vi.spyOn(notch, 'addAt').mockImplementation(() => undefined as never);
    const m = at({ passband: { id: 1, notch: null } });
    expect(labels(m)).toEqual(['Notch here']);
    partsAt(m).flatMap((p) => p.list)[0]!.run();
    expect(add).toHaveBeenCalledWith(1, 14.1e6);
    expect(labels(at({ passband: { id: 1, notch: 0 } }))).toEqual(['Remove this notch']);
    const off = addPart({ id: 'mine', order: 20, entries: () => [{ id: 'x', label: 'Mine', run: () => {} }] });
    expect(labels(m)).toEqual(['Mine', 'Notch here']);
    off();
    expect(labels(m)).toEqual(['Notch here']);
  });
});
