import { describe, expect, it } from 'vitest';
import {
  bottomShown,
  openWidget,
  overviewSet,
  putAway,
  railOf,
  sideAway,
  sideStyle,
  sizeWidget,
  up,
  widgetHover,
  widgetOpen,
  OVERVIEW_H,
  clampRect,
  collapse,
  defaults,
  dock,
  DOCK_DWELL_MS,
  DOCK_DWELL_SLOP_PX,
  dragLanding,
  dropIndex,
  float,
  inWindow,
  load,
  normalize,
  PANELS,
  placeFloat,
  raise,
  resized,
  save,
  setWindow,
  show,
  revealBy,
  sideFolded,
  sideOpen,
  sidePinned,
  sideWidth,
  title,
  SIDE_MAX,
  SIDE_MIN,
  visible,
  whereIs,
  type DockLayout,
} from './dock';

/** Every panel in exactly one place. */
function places(l: DockLayout): string[] {
  return [...l.sides.top.panels, ...l.sides.left.panels, ...l.sides.right.panels, ...l.floats.map((f) => f.id)].sort();
}
const ALL = PANELS.map((p) => p.id).sort();

class Mem {
  m = new Map<string, string>();
  getItem(k: string) {
    return this.m.get(k) ?? null;
  }
  setItem(k: string, v: string) {
    this.m.set(k, v);
  }
}

describe('dock layout', () => {
  it("starts with every over's controls across the top, the receiver left, the transmitter right, the big editors floating and hidden", () => {
    const l = defaults();
    expect(l.sides.top.panels).toEqual(['vfo', 'mode']);
    expect(l.sides.left.panels.slice(0, 3)).toEqual(['meter', 'rxdsp', 'rxaudio']);
    expect(l.sides.right.panels.slice(0, 3)).toEqual(['key', 'drive', 'profile']);
    expect(l.floats.map((f) => f.id).sort()).toEqual(['diversity', 'kiwi', 'openings', 'ps', 'rade', 'rotator', 'txaudio', 'usb']);
    expect(visible(l, 'vfo')).toBe(true);
    expect(visible(l, 'txaudio')).toBe(false);
    expect(places(l)).toEqual(ALL);
  });

  it('the KiwiSDR (Offload) window floats, hidden until asked for; a saved layout from before gains it so', () => {
    const l = defaults();
    expect(title('kiwi')).toBe('KiwiSDR (Offload)');
    expect(visible(l, 'kiwi')).toBe(false);
    expect(whereIs(l, 'kiwi')).toMatchObject({ float: { w: 820, h: 720 } });
    const before = { ...l, floats: l.floats.filter((f) => f.id !== 'kiwi'), hidden: l.hidden.filter((x) => x !== 'kiwi') };
    const n = normalize(JSON.parse(JSON.stringify(before)));
    expect(whereIs(n, 'kiwi')).toMatchObject({ float: { w: 820, h: 720 } });
    expect(visible(n, 'kiwi')).toBe(false);
    expect(visible(show(n, 'kiwi', true), 'kiwi')).toBe(true);
  });

  it('the USB SDRs window floats, hidden until asked for; a saved layout from before gains it so', () => {
    const l = defaults();
    expect(title('usb')).toBe('USB SDRs');
    expect(visible(l, 'usb')).toBe(false);
    expect(whereIs(l, 'usb')).toMatchObject({ float: { w: 780, h: 680 } });
    const before = { ...l, floats: l.floats.filter((f) => f.id !== 'usb'), hidden: l.hidden.filter((x) => x !== 'usb') };
    const n = normalize(JSON.parse(JSON.stringify(before)));
    expect(whereIs(n, 'usb')).toMatchObject({ float: { w: 780, h: 680 } });
    expect(visible(n, 'usb')).toBe(false);
    expect(visible(show(n, 'usb', true), 'usb')).toBe(true);
  });

  it('a panel new to a saved layout goes where the defaults put it: after the one it follows there', () => {
    const d = defaults();
    const before = { ...d, sides: { ...d.sides, right: { ...d.sides.right, panels: d.sides.right.panels.filter((p) => p !== 'profile') } } };
    const l = normalize(JSON.parse(JSON.stringify(before)));
    expect(l.sides.right.panels.slice(0, 4)).toEqual(['key', 'drive', 'profile', 'txmeters']);
    expect(visible(l, 'profile')).toBe(true);
    // (the one it follows moved elsewhere: last on its side)
    const moved = dock(before, 'drive', 'left', 0);
    const m = normalize(JSON.parse(JSON.stringify(moved)));
    expect(m.sides.right.panels.at(-1)).toBe('profile');
    // (one first on its side there: first here too)
    const noMeter = { ...d, sides: { ...d.sides, left: { ...d.sides.left, panels: d.sides.left.panels.filter((p) => p !== 'meter') } } };
    expect(normalize(JSON.parse(JSON.stringify(noMeter))).sides.left.panels.slice(0, 2)).toEqual(['meter', 'rxdsp']);
  });

  it('moves a panel within a side and across, never duplicating it', () => {
    let l = defaults();
    // rxdsp below rxaudio: dropped at index 3 (after rxaudio), the gap it leaves counted
    l = dock(l, 'rxdsp', 'left', 3);
    expect(l.sides.left.panels.slice(1, 3)).toEqual(['rxaudio', 'rxdsp']);
    l = dock(l, 'rxdsp', 'right', 0);
    expect(l.sides.right.panels[0]).toBe('rxdsp');
    expect(l.sides.left.panels).not.toContain('rxdsp');
    // up into the top strip, between the dial and the mode
    l = dock(l, 'txmeters', 'top', 1);
    expect(l.sides.top.panels).toEqual(['vfo', 'txmeters', 'mode']);
    expect(places(l)).toEqual(ALL);
  });

  it('floats a docked panel and docks a floating one, shown either way', () => {
    let l = show(defaults(), 'key', false);
    l = float(l, 'key', { x: 100, y: 100, w: 400, h: 300 }, 1600, 1000);
    expect(whereIs(l, 'key')).toEqual({ float: { x: 100, y: 100, w: 400, h: 300 } });
    expect(visible(l, 'key')).toBe(true);
    expect(l.floats[l.floats.length - 1]!.id).toBe('key');
    l = dock(l, 'txaudio', 'left', 0);
    expect(whereIs(l, 'txaudio')).toEqual({ side: 'left', index: 0 });
    expect(visible(l, 'txaudio')).toBe(true);
    expect(places(l)).toEqual(ALL);
  });

  it('keeps floating panels on screen and in front when used', () => {
    const r = clampRect({ x: 5000, y: -50, w: 100, h: 9000 }, 1600, 1000);
    expect(r.w).toBeGreaterThanOrEqual(220);
    expect(r.h).toBeLessThanOrEqual(1000);
    expect(r.x + r.w).toBeLessThanOrEqual(1600);
    expect(r.y).toBe(0);
    expect(clampRect({ x: NaN, y: NaN, w: NaN, h: NaN }, 1600, 1000)).toEqual({ x: 0, y: 0, w: 220, h: 80 });
    let l = defaults();
    l = placeFloat(l, 'ps', { x: 10, y: 20, w: 300, h: 200 }, 1600, 1000);
    expect(whereIs(l, 'ps')).toEqual({ float: { x: 10, y: 20, w: 300, h: 200 } });
    l = raise(l, 'txaudio');
    l = raise(l, 'ps');
    expect(l.floats[l.floats.length - 1]!.id).toBe('ps');
  });

  it('sizes, opens and collapses', () => {
    let l = sideWidth(defaults(), 'left', 10);
    expect(l.sides.left.w).toBe(SIDE_MIN);
    l = sideWidth(l, 'right', 5000);
    expect(l.sides.right.w).toBe(SIDE_MAX);
    l = sideOpen(l, 'right', false);
    // a panel shown on a closed side opens it
    l = show(show(l, 'vox', false), 'vox', true);
    expect(l.sides.right.open).toBe(true);
    l = collapse(l, 'tuning', true);
    expect(l.collapsed).toContain('tuning');
    expect(collapse(l, 'tuning', false).collapsed).not.toContain('tuning');
  });

  it('folds a side panel to a rail and back, kept as the layout is', () => {
    expect(defaults().sides.left.folded).toBe(false);
    let l = sideFolded(defaults(), 'left', true);
    expect(l.sides.left.folded).toBe(true);
    expect(normalize(JSON.parse(JSON.stringify(l))).sides.left.folded).toBe(true);
    // (the top strip doesn't fold; nonsense reads as unfolded)
    expect(sideFolded(l, 'top', true).sides.top.folded).toBe(false);
    expect(normalize({ ...l, sides: { ...l.sides, top: { ...l.sides.top, folded: true }, right: { ...l.sides.right, folded: 'yes' } } }).sides.top.folded).toBe(false);
    expect(normalize({ ...l, sides: { ...l.sides, right: { ...l.sides.right, folded: 'yes' } } }).sides.right.folded).toBe(false);
    // a panel docked or shown there unfolds it
    const p = l.sides.left.panels[0]!;
    expect(dock(l, 'vox', 'left', 0).sides.left.folded).toBe(false);
    expect(show(show(l, p, false), p, true).sides.left.folded).toBe(false);
    // expanding a closed side opens it; folding leaves it as it was
    expect(sideFolded(sideOpen(l, 'left', false), 'left', false).sides.left.open).toBe(true);
    expect(sideFolded(sideOpen(defaults(), 'left', false), 'left', true).sides.left.open).toBe(false);
    // a saved layout without a new panel's id: still folded after the new panel is put at home
    const old = JSON.parse(JSON.stringify(l));
    old.sides.left.panels = old.sides.left.panels.slice(1);
    expect(normalize(old).sides.left.folded).toBe(true);
  });

  it('works out where a drop lands among the panels of a side', () => {
    const spans = [
      { top: 0, bottom: 100 },
      { top: 100, bottom: 300 },
    ];
    expect(dropIndex(spans, 10)).toBe(0);
    expect(dropIndex(spans, 120)).toBe(1);
    expect(dropIndex(spans, 250)).toBe(2);
    expect(dropIndex([], 50)).toBe(0);
  });

  it('works out where a drop lands in the top strip, row by row', () => {
    // two rows: a b c on the first, d on the second
    const spans = [
      { top: 0, bottom: 60, left: 0, right: 300 },
      { top: 0, bottom: 60, left: 300, right: 500 },
      { top: 0, bottom: 60, left: 500, right: 900 },
      { top: 60, bottom: 120, left: 0, right: 400 },
    ];
    expect(dropIndex(spans, 30, 10)).toBe(0);
    expect(dropIndex(spans, 30, 420)).toBe(2);
    expect(dropIndex(spans, 30, 1200)).toBe(3); // past the first row's end: after c
    expect(dropIndex(spans, 90, 100)).toBe(3);
    expect(dropIndex(spans, 90, 1000)).toBe(4);
    expect(dropIndex(spans, 500, 10)).toBe(4);
  });

  it('loads what it saved, and makes damaged or old layouts whole', () => {
    const s = new Mem();
    let l = dock(defaults(), 'vfo', 'right', 1);
    l = sideWidth(l, 'left', 300);
    save(s, l);
    expect(load(s)).toEqual(l);
    // damaged
    s.setItem('hl2trx.dock', '{nope');
    expect(load(s)).toEqual(defaults());
    // an older layout: a panel it doesn't know is dropped, the ones it lacks go home, duplicates once
    const old = normalize({
      sides: { left: { w: 'x', open: false, panels: ['mode', 'gone', 'mode'] }, right: { w: 9999, panels: ['key'] } },
      floats: [
        { id: 'key', r: { x: 1, y: 1, w: 1, h: 1 } },
        { id: 'ps', r: { x: 50, y: 60, w: 500, h: 400 } },
      ],
      hidden: ['gone', 'ps'],
    });
    expect(places(old)).toEqual(ALL);
    expect(old.sides.left.panels.slice(0, 2)).toEqual(['meter', 'rxdsp']);
    expect(old.sides.left.panels).toContain('mode');
    // (a layout from before the top strip: the strip open, the panels new to it there)
    expect(old.sides.top.open).toBe(true);
    expect(old.sides.top.panels).toEqual(['vfo']);
    expect(old.sides.right.panels.slice(0, 2)).toEqual(['key', 'drive']);
    expect(old.sides.left.open).toBe(false);
    expect(old.sides.right.w).toBe(SIDE_MAX);
    expect(old.sides.left.w).toBe(defaults().sides.left.w);
    expect(whereIs(old, 'ps')).toEqual({ float: { x: 50, y: 60, w: 500, h: 400 } });
    expect(old.hidden).toEqual(expect.arrayContaining(['ps', 'vox', 'vk', 'rxtone', 'txaudio']));
    expect(old.hidden).not.toContain('gone');
    expect(visible(old, 'rxdsp')).toBe(true);
  });

  it('keeps the bottom strip shown or hidden (shown at first, and in a layout from before it could be hidden)', () => {
    const d = defaults();
    expect(d.bottom).toBe(true);
    expect(normalize(JSON.parse(JSON.stringify(bottomShown(d, false)))).bottom).toBe(false);
    const { bottom: _, ...old } = d;
    expect(normalize(old).bottom).toBe(true);
    expect(normalize({ ...d, bottom: 'no' }).bottom).toBe(true);
  });

  it('keeps the overview: on at first, its height in range, its view and display', () => {
    const d = defaults();
    expect(d.overview).toEqual({ v: 2, on: true, h: OVERVIEW_H.start, center: 15e6, span: 30e6 });
    let l = overviewSet(d, { h: 5, center: 14.1e6, span: 400e3, display: { show: 'both' } });
    expect(l.overview.h).toBe(OVERVIEW_H.min);
    expect(l.overview.span).toBe(400e3);
    l = overviewSet(l, { h: 99999, on: false });
    expect(l.overview).toEqual({ v: 2, on: false, h: OVERVIEW_H.max, center: 14.1e6, span: 400e3, display: { show: 'both' } });
    // a bad view from storage: the full band
    expect(normalize({ overview: { center: NaN, span: 1e9, h: 'x' } }).overview).toEqual(d.overview);
  });

  it('a float shrunk to a sliver opens at its home size again', () => {
    let l = placeFloat(defaults(1600, 1000), 'ps', { x: 430, y: 130, w: 220, h: 80 }, 1600, 1000);
    l = show(l, 'ps', false);
    l = show(l, 'ps', true);
    expect(whereIs(l, 'ps')).toEqual({ float: { x: 430, y: 130, w: 640, h: 460 } });
    // (one merely made smaller is left as it is)
    l = placeFloat(l, 'ps', { x: 430, y: 130, w: 500, h: 300 }, 1600, 1000);
    expect(whereIs(show(l, 'ps', true), 'ps')).toEqual({ float: { x: 430, y: 130, w: 500, h: 300 } });
  });

  it('a floating panel’s size is kept as its corner is dragged, never while it isn’t showing (no size: the radio gone)', () => {
    const r = { x: 362, y: 23, w: 1044, h: 587 };
    expect(resized(r, 900, 500)).toEqual({ x: 362, y: 23, w: 900, h: 500 });
    expect(resized(r, 1045, 586)).toBeNull();
    for (const [w, h] of [[0, 0], [0, 587], [1044, 0], [NaN, NaN]] as const) expect(resized(r, w, h)).toBeNull();
  });

  it('one already kept at the very smallest that way loads at its home size, one made small by hand as it was', () => {
    const at = (w: number, h: number) => {
      const s = new Mem();
      save(s, placeFloat(defaults(1600, 1000), 'txaudio', { x: 100, y: 23, w, h }, 1600, 1000));
      return whereIs(load(s, 1600, 1000), 'txaudio');
    };
    expect(at(220, 80)).toEqual({ float: { x: 100, y: 23, w: 980, h: 720 } });
    expect(at(260, 120)).toEqual({ float: { x: 100, y: 23, w: 260, h: 120 } });
  });

  it('pins each side’s first panel by default, keeps a side unpinned, and a layout from before pins', () => {
    const l = defaults();
    expect([l.sides.left.pinned, l.sides.right.pinned]).toEqual([true, true]);
    const m = new Mem();
    save(m, sidePinned(l, 'right', false));
    const back = load(m);
    expect([back.sides.left.pinned, back.sides.right.pinned]).toEqual([true, false]);
    // (saved before there was pinning)
    const old = JSON.parse(JSON.stringify(l));
    delete old.sides.right.pinned;
    expect(normalize(old).sides.right.pinned).toBe(true);
  });
});

describe('a page with no size yet (loaded in a tab behind)', () => {
  it('doesn’t shrink the floats kept, nor move them', () => {
    const s = new Mem();
    const l = float(defaults(), 'txaudio', { x: 300, y: 90, w: 980, h: 700 }, 1600, 1000);
    save(s, l);
    for (const [vw, vh] of [[0, -100], [0, 0], [1600, 0]] as const) {
      expect(load(s, vw, vh).floats).toEqual(l.floats);
      expect(placeFloat(l, 'txaudio', { x: 300, y: 90, w: 980, h: 700 }, vw, vh).floats).toEqual(l.floats);
    }
    expect(defaults(0, -100).floats.every((f) => Number.isFinite(f.r.x) && Number.isFinite(f.r.y) && f.r.x >= 0 && f.r.y >= 0)).toBe(true);
  });
});

describe('panels in windows of their own', () => {
  const at = { x: 100, y: 80, w: 700, h: 500 };
  const placed = (l: DockLayout) => JSON.stringify({ ...l, windows: undefined });

  it('every panel keeps its place while out, and is back in it exactly', () => {
    for (const p of PANELS) {
      const l = collapse(show(defaults(), p.id, true), p.id, typeof p.home === 'string');
      const out = setWindow(l, p.id, true, at);
      expect(inWindow(out, p.id)).toBe(true);
      expect(placed(out)).toBe(placed(l));
      const back = setWindow(out, p.id, false);
      expect(inWindow(back, p.id)).toBe(false);
      expect(placed(back), p.id).toBe(placed(l));
      // (where the window was is kept for the next time)
      expect(back.windows[p.id]).toEqual({ out: false, at });
    }
  });

  it('a hidden panel popped out is shown there, and hidden again after (however it moved); other panels moving meanwhile don’t lose it', () => {
    let l = setWindow(defaults(), 'vox', true);
    expect(visible(l, 'vox')).toBe(true);
    l = dock(l, 'key', 'left', 0);
    l = normalize(JSON.parse(JSON.stringify(setWindow(l, 'vox', true, at))));
    l = setWindow(l, 'vox', false);
    expect(visible(l, 'vox')).toBe(false);
    expect(l.windows.vox).toEqual({ out: false, at });
    expect(places(l)).toEqual(ALL);
    // (one that was showing is showing again)
    expect(visible(setWindow(setWindow(show(l, 'vox', true), 'vox', true), 'vox', false), 'vox')).toBe(true);
  });

  it('asking for a panel that is out leaves its closed side closed', () => {
    const l = sideOpen(setWindow(defaults(), 'vox', true), 'right', false);
    expect(show(l, 'vox', true).sides.right.open).toBe(false);
    expect(show(setWindow(l, 'vox', false), 'vox', true).sides.right.open).toBe(true);
  });

  it('is kept, and cleaned: unknown panels and bad places dropped', () => {
    const s = new Mem();
    const l = setWindow(setWindow(defaults(), 'txaudio', true, at), 'ps', false, { ...at, x: -1500 });
    save(s, l);
    expect(load(s).windows).toEqual(l.windows);
    const bad = normalize({ ...l, windows: { nope: { out: true }, key: { out: 'yes', at: { x: 'a' } }, cw: null, txaudio: { out: true, at } } });
    expect(bad.windows).toEqual({ key: { out: false }, txaudio: { out: true, at } });
    expect(normalize({ ...l, windows: undefined }).windows).toEqual({});
  });
});

describe('a panel named on a folded side’s rail', () => {
  const view = { top: 100, bottom: 700 };
  it('already in view, below the pinned panel: left where it is', () => {
    expect(revealBy(view, { top: 300, bottom: 400 }, 120)).toBe(0);
  });
  it('under the pinned panel stuck at the top: scrolled to just below it', () => {
    expect(revealBy(view, { top: 150, bottom: 250 }, 120)).toBe(-70);
    expect(revealBy(view, { top: -400, bottom: -300 }, 120)).toBe(-620);
    expect(revealBy(view, { top: 150, bottom: 250 }, 0)).toBe(0);
  });
  it('below the view: its bottom brought to the bottom; taller than the view: its top just below the pinned panel', () => {
    expect(revealBy(view, { top: 900, bottom: 1000 }, 120)).toBe(300);
    expect(revealBy(view, { top: 900, bottom: 1800 }, 120)).toBe(680);
  });
});

describe('the overview’s view to start with', () => {
  it('is 0–30 MHz; one of 0–38.4 kept before then is taken as the old start, once; one chosen since is kept', () => {
    expect(normalize({}).overview).toMatchObject({ center: 15e6, span: 30e6 });
    expect(normalize({ overview: { center: 19.2e6, span: 38.4e6 } }).overview).toMatchObject({ v: 2, center: 15e6, span: 30e6 });
    expect(normalize({ overview: { v: 2, center: 19.2e6, span: 38.4e6 } }).overview).toMatchObject({ center: 19.2e6, span: 38.4e6 });
    expect(normalize({ overview: { center: 7.1e6, span: 2e6 } }).overview).toMatchObject({ center: 7.1e6, span: 2e6 });
  });
});

describe('dragLanding', () => {
  const top = { side: 'top' as const, index: 1 };
  const left = { side: 'left' as const, index: 0 };

  it('docks a panel dragged out of a side wherever the pointer is, at once', () => {
    expect(dragLanding(top, false, null, 10, 10, 0)).toEqual({ to: top, dwell: null });
    expect(dragLanding('float', false, null, 10, 10, 0)).toEqual({ to: 'float', dwell: null });
  });

  it('keeps a floating panel floating while it is moved over a side', () => {
    let r = dragLanding(top, true, null, 100, 50, 1000);
    expect(r.to).toBe('float');
    expect(r.dwell).toMatchObject({ side: 'top', x: 100, y: 50, since: 1000, armed: false });
    // still moving: each move past the slop starts the rest again, however long it has been over the side
    for (let t = 1100, x = 100; t <= 3000; t += 100, x += 20) {
      r = dragLanding(top, true, r.dwell, x, 50, t);
      expect(r.to).toBe('float');
    }
  });

  it('docks a floating panel once the pointer has rested over a side long enough', () => {
    let r = dragLanding(top, true, null, 100, 50, 1000);
    r = dragLanding(top, true, r.dwell, 100 + DOCK_DWELL_SLOP_PX / 2, 50, 1000 + DOCK_DWELL_MS - 1);
    expect(r.to).toBe('float');
    r = dragLanding(top, true, r.dwell, 100, 50, 1000 + DOCK_DWELL_MS);
    expect(r.to).toEqual(top);
    expect(r.dwell?.armed).toBe(true);
    // armed: moving within the side chooses the place, still docking
    const other = { side: 'top' as const, index: 0 };
    r = dragLanding(other, true, r.dwell, 400, 50, 1000 + DOCK_DWELL_MS + 50);
    expect(r.to).toEqual(other);
  });

  it('starts again over another side, and lets go when the pointer leaves the sides', () => {
    let r = dragLanding(top, true, null, 100, 50, 0);
    r = dragLanding(top, true, r.dwell, 100, 50, DOCK_DWELL_MS);
    expect(r.to).toEqual(top);
    r = dragLanding(left, true, r.dwell, 100, 50, DOCK_DWELL_MS + 10);
    expect(r.to).toBe('float');
    expect(r.dwell).toMatchObject({ side: 'left', armed: false, since: DOCK_DWELL_MS + 10 });
    r = dragLanding('float', true, r.dwell, 500, 300, DOCK_DWELL_MS * 3);
    expect(r).toEqual({ to: 'float', dwell: null });
    r = dragLanding(top, true, r.dwell, 100, 50, DOCK_DWELL_MS * 3 + 10);
    expect(r.to).toBe('float');
  });
});

describe('a side as widgets', () => {
  const w = () => sideStyle(defaults(), 'left', 'widgets');

  it('is chosen side by side, kept, and changes nothing else', () => {
    expect(defaults().sides.left.style).toBe('panels');
    const l = w();
    expect(l.sides.left.style).toBe('widgets');
    expect(l.sides.right.style).toBe('panels');
    expect(sideStyle(l, 'left', 'panels')).toEqual(defaults());
    // (the top strip has none; a folded or closed side comes out open)
    expect(sideStyle(l, 'top', 'widgets')).toBe(l);
    expect(sideStyle(sideFolded(sideOpen(defaults(), 'left', false), 'left', true), 'left', 'widgets').sides.left).toMatchObject({ open: true, folded: false });
    const s = new Mem();
    const kept = widgetHover(sizeWidget(openWidget(l, 'meter', true), 'meter', { w: 400 }), false);
    save(s, kept);
    expect(load(s)).toEqual(kept);
  });

  it('a layout from before there were any, or a damaged one, reads as panels', () => {
    const old = JSON.parse(JSON.stringify(defaults()));
    delete old.widgets;
    for (const x of ['top', 'left', 'right']) delete old.sides[x].style;
    expect(normalize(old)).toEqual(defaults());
    const l = normalize({ ...w(), sides: { ...w().sides, top: { ...w().sides.top, style: 'widgets' }, right: { ...w().sides.right, style: 7 } }, widgets: { open: ['meter', 'nope', 'meter', 3], sizes: { meter: { w: 10, h: 'x' }, nope: { w: 300 }, drive: null }, away: 'x', hover: 'x' } });
    expect([l.sides.top.style, l.sides.left.style, l.sides.right.style]).toEqual(['panels', 'widgets', 'panels']);
    expect(l.widgets).toEqual({ open: ['meter'], sizes: { meter: { w: 240 } }, away: [], hover: true });
  });

  it('shown means its icon; open means its panel: a button asking for it opens it, closing leaves the icon', () => {
    let l = w();
    expect(railOf(l, 'meter')).toBe('left');
    expect(up(l, 'meter')).toBe(false);
    expect(up(l, 'drive')).toBe(true); // (the right is panels)
    l = show(l, 'meter', true);
    expect(widgetOpen(l, 'meter') && up(l, 'meter')).toBe(true);
    l = openWidget(l, 'meter', false);
    expect([visible(l, 'meter'), up(l, 'meter')]).toEqual([true, false]);
    // hidden: no icon, and shut; asked for: both
    l = show(openWidget(l, 'meter', true), 'meter', false);
    expect([railOf(l, 'meter'), l.widgets.open]).toEqual([null, []]);
    expect(up(show(l, 'rxtone', true), 'rxtone')).toBe(true);
    // (in a window of its own: not on the rail, and up)
    const out = setWindow(w(), 'meter', true);
    expect([railOf(out, 'meter'), up(out, 'meter')]).toEqual([null, true]);
  });

  it('dragged: from a rail to panels an open one is open there; floated it leaves the rail; dropped on a rail it’s an icon', () => {
    const l = collapse(openWidget(w(), 'meter', true), 'meter', true);
    const r = dock(l, 'meter', 'right', 0);
    expect(r.sides.right.panels[0]).toBe('meter');
    expect([r.widgets.open, r.collapsed]).toEqual([[], []]);
    const f = float(l, 'meter', { x: 10, y: 10, w: 300, h: 200 }, 1600, 1000);
    expect([railOf(f, 'meter'), f.widgets.open, up(f, 'meter')]).toEqual([null, [], true]);
    expect(widgetOpen(dock(l, 'drive', 'left', 2), 'drive')).toBe(false);
    expect(railOf(dock(l, 'drive', 'left', 2), 'drive')).toBe('left');
    // moved along its rail: open still
    expect(widgetOpen(dock(l, 'meter', 'left', 4), 'meter')).toBe(true);
    expect(places(dock(l, 'meter', 'left', 4))).toEqual(ALL);
  });

  it('put away and back: the open ones closed, then those opened again; with panels, folded', () => {
    const l = openWidget(openWidget(w(), 'meter', true), 'tuning', true);
    expect(sideAway(l, 'left')).toBe(false);
    const a = putAway(l, 'left', true);
    expect([sideAway(a, 'left'), a.widgets.open]).toEqual([true, []]);
    expect(putAway(a, 'left', true)).toBe(a); // (nothing open: what was is still remembered)
    expect(putAway(a, 'left', false).widgets).toMatchObject({ open: ['meter', 'tuning'], away: [] });
    expect(putAway(l, 'right', true).sides.right.folded).toBe(true);
    expect(sideAway(putAway(l, 'right', true), 'right')).toBe(true);
  });

  it('a panel new in this version comes as an icon, not open', () => {
    const old = JSON.parse(JSON.stringify(w()));
    old.sides.left.panels = old.sides.left.panels.filter((x: string) => x !== 'voicescan');
    const l = normalize(old);
    expect([railOf(l, 'voicescan'), l.widgets.open]).toEqual(['left', []]);
  });
});
