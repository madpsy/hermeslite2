// The page's side of the ELAD TM-2: its reports (from this browser's WebHID, or from the server computer where it's
// plugged in there) carried out as its settings say, and its LCD, LEDs and backlight drawn from the page's state
// (engine/tm2display.ts). The main knob goes through its binding (the frequency); E1 and E2 adjust their page's value
// (a tap steps the page; held, their hold's binding); F1–F6 and the main push do their tap's binding, or held 600 ms
// their hold's. A key bound to PTT keys through the page's own paths and guards (on the server the server keys it,
// and it never reaches here). Nothing is left keyed when the device goes, the page hides or closes, or its link
// drops. The Display test steps through the LCD's segment groups, the LEDs and the backlight's colours.

import { useStore } from '../store';
import * as F from '../engine/tm2';
import * as D from '../engine/tm2display';
import * as T from '../engine/tuning';
import * as V from '../engine/vfos';
import { MODES } from './Receiver';
import { Mode } from '../wire/gen/control_pb';
import type { Bound } from '../engine/catalogue';
import { Presser } from '../engine/press';
import { useTxNow } from '../engine/smeter';
import * as ctlstate from './ctlstate';
import * as ctltargets from './ctltargets';
import type { HidDev } from './ecoderctl';
import * as tune from './tunectl';
import * as txctl from './txctl';
import * as vfoctl from './vfoctl';

const cfg = () => useStore.getState().tm2;
export const POPUP_MS = 1500;
export const REFRESH_MS = 1000;
const TX_SHOW_MS = 2500;

export function setSettings(s: D.Settings): void {
  D.save(s);
  useStore.setState({ tm2: s });
  pressers.clear();
  pages.e1 = s.e1.includes(pages.e1) ? pages.e1 : s.e1[0]!;
  pages.e2 = s.e2.includes(pages.e2) ? pages.e2 : s.e2[0]!;
  refresh();
}

/** What the drawing shows: the buttons down, the last frame, whether one is here, the Display test's step. */
export interface View {
  buttons: number;
  frame: F.Frame;
  here: string | null;
  test: number | null;
}
let view: View = { buttons: F.BUTTONS_IDLE, frame: F.newFrame(), here: null, test: null };
const subs = new Set<() => void>();
export const getView = () => view;
export function subscribe(f: () => void): () => void {
  subs.add(f);
  return () => void subs.delete(f);
}
function setView(p: Partial<View>): void {
  view = { ...view, ...p };
  subs.forEach((f) => f());
}

// ---------------------------------------------------------------------------------------------------------------
// The controls

const pages = { e1: cfg().e1[0]!, e2: cfg().e2[0]! };
let popup: { text: string; until: number } | null = null;
const pressers = new Map<string, Presser>();
const downs = new Map<string, Bound>();
const ctx = (key: string) => ({ key: `tm2:${key}`, device: 'tm2', fine: ctltargets.fineOf('tm2') });

/** What seven segments can draw of a value: "54%" as 54, "−4.5 dB" as -4.5. */
export const segText = (s: string) => s.replace(/−/g, '-').toUpperCase().replace(/[^A-Z0-9 .+-]/g, '').replace(/ (DB|HZ|KHZ|WPM|DBFS|W)$/, '').trim();

function show(text: string): void {
  popup = { text, until: performance.now() + POPUP_MS };
  refresh();
}

function turn(knob: 'main' | 'e1' | 'e2', d: number): void {
  if (!d || useStore.getState().bound === null) return;
  const s = cfg();
  if (knob === 'main') return ctltargets.knob(s.dial, s.invert ? -d : d, ctx('main'));
  const p = D.pageOf(knob, pages[knob]);
  if (!p) return;
  const b: Bound = { fn: p.fn, map: { m: 'adjust' } };
  ctltargets.knob(b, d, { ...ctx(knob), quiet: true });
  show(D.label(p.label, segText(ctltargets.valueText(b))));
}

function press(key: string, b: Bound | null, down: boolean): void {
  if (down) {
    if (!b) return;
    downs.set(key, b);
    ctltargets.button(b, true, `tm2:${key}`, ctx(key));
  } else {
    const was = downs.get(key);
    downs.delete(key);
    if (was) ctltargets.button(was, false, `tm2:${key}`, ctx(key));
  }
}

/** What a button does: its tap and its hold (E1/E2: a tap steps the page). */
function bindingsOf(b: F.Button, s: D.Settings): { tap: Bound | null | 'page'; hold: Bound | null } {
  if (b === 'main') return { tap: s.main, hold: s.mainHold };
  if (b === 'e1') return { tap: 'page', hold: s.e1Hold };
  if (b === 'e2') return { tap: 'page', hold: s.e2Hold };
  const i = Number(b.slice(1)) - 1;
  return { tap: s.f[i] ?? null, hold: s.fHold[i] ?? null };
}

function nextPage(k: 'e1' | 'e2'): void {
  const l = cfg()[k];
  pages[k] = l[(l.indexOf(pages[k]) + 1) % l.length]!;
  const p = D.pageOf(k, pages[k]);
  if (p) show(D.label(p.label, segText(ctltargets.valueText({ fn: p.fn, map: { m: 'adjust' } }))));
}

function button(b: F.Button, down: boolean): void {
  const st = useStore.getState();
  if (down && (st.ctlOpen || st.bound === null)) return;
  const { tap, hold } = bindingsOf(b, cfg());
  // (PTT can't wait to see whether it's a hold: bound to PTT, a key keys at once)
  if (tap !== 'page' && (!hold || tap?.fn === 'tx.ptt')) return press(b, tap, down);
  let p = pressers.get(b);
  if (!p)
    pressers.set(
      b,
      (p = new Presser({ second: !!hold, double: false }, (w, d) => {
        const now = bindingsOf(b, cfg());
        if (w === 'second') {
          if (d && cfg().clickOnHold) click();
          return press(`${b}h`, d ? now.hold : null, d);
        }
        if (now.tap === 'page') {
          if (d) nextPage(b as 'e1' | 'e2');
          return;
        }
        press(b, d ? now.tap : null, d);
      })),
    );
  else p.set({ second: !!hold, double: false });
  if (down) p.down();
  else p.up();
}

let clickUntil = 0;
function click(): void {
  clickUntil = performance.now() + 120;
  refresh();
  setTimeout(refresh, 130);
}

function report(data: Uint8Array, reportId: number, was: { last: F.Input | null }): void {
  const r = F.parseInput(data, reportId);
  if (!r) return;
  if (!was.last) {
    // (the first report is where the knobs and keys are: a key held already does nothing until pressed again)
    was.last = r;
    setView({ buttons: r.buttons });
    return;
  }
  for (const e of F.events(r, was.last)) {
    if (e.c === 'turn') turn(e.knob, e.delta);
    else button(e.b, e.down);
  }
  was.last = r;
  setView({ buttons: r.buttons });
}

export function releaseAll(): void {
  for (const p of pressers.values()) p.cancel();
  for (const k of [...downs.keys()]) press(k, null, false);
  // (a PTT toggled on from here too: nothing it keyed stays keyed)
  for (const k of [...F.BUTTONS, ...F.BUTTONS.map((b) => `${b}h`)]) ctltargets.release(`tm2:${k}`);
}

// ---------------------------------------------------------------------------------------------------------------
// The display

const MODE_NAME = new Map(MODES.map(([m, n]) => [m, n]));
let txShow = 0;
let txSince = 0;

/** The transceiver's state now, as the display takes it. */
export function viewNow(): D.View {
  const st = useStore.getState();
  const sel = st.selectedRx;
  const p = sel !== null ? st.receivers[sel]?.params : undefined;
  const ids = Object.keys(st.receivers).map(Number);
  const tx = useTxNow.getState().st;
  const t = txctl.get();
  const l = ctlstate.lit();
  const mode = MODE_NAME.get(p?.mode ?? Mode.USB) ?? 'USB';
  const keyed = !!tx?.keyed || !!st.tx?.keyed;
  let txv: D.TxView | null = null;
  if (keyed) {
    const now = performance.now();
    if (!txSince) txSince = now;
    const shows: D.TxView['show'][] = ['power', 'swr', 'alc'];
    txShow = Math.floor((now - txSince) / TX_SHOW_MS) % shows.length;
    const rxHz = sel !== null ? tune.dialOf(sel) : null;
    const txHz = st.tx?.freq && rxHz !== null && Math.abs(st.tx.freq - rxHz) > 1 ? st.tx.freq : null;
    txv = {
      fwdW: tx ? tx.fwdW : null,
      swr: tx?.swr ?? null,
      alcDb: tx ? tx.alcDb : null,
      compDb: tx?.settings?.audio?.compressorOn ? tx.compressorDb : null,
      driveDb: t?.drive()?.driveDb ?? null,
      fullW: tx?.maxPowerW || 5,
      tune: !!tx?.tune || l.tuning,
      txHz,
      warn: l.fault,
      show: shows[txShow],
    };
  } else txSince = 0;
  return {
    up: l.connected,
    hz: sel !== null ? tune.dialOf(sel) : null,
    mode,
    stepHz: T.stepFor(st.steps, p?.mode),
    dbm: sel !== null && Number.isFinite(st.signal[sel]) ? st.signal[sel]! : null,
    snr: sel !== null && Number.isFinite(st.snr[sel]?.db) ? st.snr[sel]!.db : null,
    squelchOn: !!p?.squelch?.on,
    squelchOpen: sel !== null && !!st.snr[sel]?.open,
    muted: l.mute,
    locked: l.lock,
    vfo: sel !== null && ids.length ? V.letter(ids, sel) : '',
    nr: !!p?.nr?.enabled,
    nb: (p?.nb?.kind ?? 0) !== 0,
    anf: !!p?.notches?.anf,
    rit: !!p?.rit?.on,
    xit: (t?.xitHz() ?? 0) !== 0,
    split: vfoctl.splitOn(),
    tx: txv,
  };
}

/** The frame for now (the Display test's step while it runs). */
export function frameNow(): F.Frame {
  if (testStep !== null) return D.testFrame(testStep);
  const now = performance.now();
  if (popup && now >= popup.until) popup = null;
  const v = viewNow();
  return D.render(v, cfg(), {
    e1: pages.e1,
    e2: pages.e2,
    popup: popup?.text ?? (v.tx ? D.txText(v.tx) : null),
    blinkOn: Math.floor(now / 500) % 2 === 0,
    click: now < clickUntil,
  });
}

interface Sink {
  sent: F.Frame | null;
  at: number;
  busy: boolean;
  want: F.Frame | null;
  send: (f: F.Frame) => Promise<void>;
}
const sinks = new Map<string, Sink>();
let tick: ReturnType<typeof setInterval> | null = null;

async function pump(s: Sink): Promise<void> {
  if (s.busy) return;
  s.busy = true;
  try {
    while (s.want && !F.framesEqual(s.want, s.sent)) {
      const f = s.want;
      await s.send(f);
      s.sent = f;
      s.at = performance.now();
    }
  } catch {
    /* (gone: its detach follows) */
  } finally {
    s.busy = false;
  }
}

/** The frame again (a state changed, or the tick): sent where it differs, and whole at least once a second. */
export function refresh(): void {
  if (!sinks.size) return;
  const f = frameNow();
  setView({ frame: f });
  const now = performance.now();
  for (const s of sinks.values()) {
    if (now - s.at >= REFRESH_MS) s.sent = null;
    s.want = f;
    void pump(s);
  }
}
function addSink(key: string, send: (f: F.Frame) => Promise<void>): void {
  if (!sinks.has(key)) sinks.set(key, { sent: null, at: 0, busy: false, want: null, send });
  if (!tick) tick = setInterval(refresh, 100);
  refresh();
}
function dropSink(key: string): void {
  sinks.delete(key);
  if (!sinks.size) {
    if (tick) clearInterval(tick);
    tick = null;
  }
}

// The Display test: each group in turn, 1.5 s each, then the display as it was.
let testStep: number | null = null;
let testTimer: ReturnType<typeof setInterval> | null = null;
export function displayTest(on: boolean): void {
  if (testTimer) clearInterval(testTimer);
  testTimer = null;
  testStep = on ? 0 : null;
  if (on)
    testTimer = setInterval(() => {
      testStep = testStep === null || testStep + 1 >= D.TEST_GROUPS.length ? null : testStep + 1;
      if (testStep === null && testTimer) {
        clearInterval(testTimer);
        testTimer = null;
      }
      setView({ test: testStep });
      refresh();
    }, 1500);
  setView({ test: testStep });
  refresh();
}

// ---------------------------------------------------------------------------------------------------------------
// This browser's TM-2 (WebHID)

type Dev = Omit<HidDev, 'oninputreport'> & {
  oninputreport: ((e: { data: DataView; reportId?: number }) => void) | null;
  collections?: { outputReports?: { reportId?: number; items?: { reportSize?: number; reportCount?: number }[] }[] }[];
};
export const isTm2 = (d: { vendorId: number; productId: number }) => d.vendorId === F.VENDOR && d.productId === F.PRODUCT;

/** The output report the device declares: its ID and length (none: ID 0, 43 bytes, as Tmate2_C writes). */
export function outputReport(d: Pick<Dev, 'collections'>): { id: number; length: number } {
  for (const c of d.collections ?? [])
    for (const r of c.outputReports ?? []) {
      let bits = 0;
      for (const i of r.items ?? []) bits += (i.reportSize ?? 0) * (i.reportCount ?? 0);
      return { id: r.reportId ?? 0, length: Math.max(F.OUTPUT_PAYLOAD, Math.ceil(bits / 8)) };
    }
  return { id: 0, length: F.OUTPUT_PAYLOAD };
}

let here: Dev | null = null;

export async function attach(d0: HidDev): Promise<void> {
  const d = d0 as unknown as Dev;
  if (here === d) return;
  if (!d.opened) await d.open();
  here = d;
  const out = outputReport(d);
  const was = { last: null as F.Input | null };
  d.oninputreport = (e) => report(new Uint8Array(e.data.buffer, e.data.byteOffset, e.data.byteLength), e.reportId ?? 0, was);
  setView({ here: d.productName || 'TM-2' });
  addSink('browser', (f) => d.sendReport(out.id, F.payload(f, out.length)));
}

export function detach(d0: HidDev): void {
  const d = d0 as unknown as Dev;
  if (here !== d) return;
  d.oninputreport = null;
  here = null;
  releaseAll();
  dropSink('browser');
  setView({ here: null, buttons: F.BUTTONS_IDLE });
}

/** The page closing: the display blank (twice: a write can be lost), nothing keyed. */
export function stop(): void {
  releaseAll();
  if (here) {
    const out = outputReport(here);
    const blank = F.payload(F.newFrame(), out.length);
    void here
      .sendReport(out.id, blank)
      .then(() => here?.sendReport(out.id, blank))
      .catch(() => undefined);
    here.oninputreport = null;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The server computer's TM-2s

const serverWas = new Map<string, { last: F.Input | null }>();

export function serverReport(device: string, data: Uint8Array): void {
  let w = serverWas.get(device);
  if (!w) serverWas.set(device, (w = { last: null }));
  report(data, 0, w);
}

export function serverDevices(list: { id: string; kind: string; applying: boolean }[]): void {
  const mine = new Set(list.filter((d) => d.kind === 'tm2' && d.applying).map((d) => d.id));
  for (const k of [...sinks.keys()])
    if (k !== 'browser' && !mine.has(k)) {
      dropSink(k);
      serverWas.delete(k);
      releaseAll();
    }
  for (const d of mine)
    addSink(d, async (f) => {
      useStore.getState().send({ case: 'ctlOut', value: { device: d, data: F.payload(f) } } as never);
    });
}

/** The keys the server keys PTT from on its TM-2s (a tap bound to PTT). */
function ptt(): { control: string; toggle: boolean }[] {
  const s = cfg();
  const out: { control: string; toggle: boolean }[] = [];
  s.f.forEach((b, i) => b?.fn === 'tx.ptt' && out.push({ control: `tm2:f${i + 1}`, toggle: b.map.m === 'toggle' }));
  if (s.main?.fn === 'tx.ptt') out.push({ control: 'tm2:main', toggle: s.main.map.m === 'toggle' });
  return out;
}

export function start(): () => void {
  const vis = () => document.visibilityState === 'hidden' && releaseAll();
  document.addEventListener('visibilitychange', vis);
  const unsub = useStore.subscribe((s, p) => {
    if ((p.connected && !s.connected) || (p.bound !== null && s.bound === null)) releaseAll();
  });
  const unPtt = ctlstate.offerPtt(ptt);
  window.addEventListener('pagehide', stop);
  return () => {
    document.removeEventListener('visibilitychange', vis);
    window.removeEventListener('pagehide', stop);
    unsub();
    unPtt();
    stop();
  };
}

/** For tests: back to nothing held. */
export function reset(): void {
  releaseAll();
  pressers.clear();
  sinks.clear();
  serverWas.clear();
  popup = null;
  if (tick) clearInterval(tick);
  tick = null;
}
