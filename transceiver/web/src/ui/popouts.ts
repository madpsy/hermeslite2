// Panes in windows of their own (engine/windows.ts): a pane (its spectrum and waterfall), bound to one receiver, with
// a compact bar of that receiver's controls. Closing it docks the pane back. Which panes are out, and where their
// windows were, is kept in the layout, as which panels are (ui/Dock.tsx): a restore opens them again, unless the
// browser won't open a window without a click (the usual case), when they stay in the main window, each with its
// pop-out button.

import { notify, useStore } from '../store';
import * as panes from '../engine/panes';
import * as windows from '../engine/windows';
import { restorePanels } from './Dock';

function setLayout(f: (l: panes.Layout) => panes.Layout): void {
  const l = f(useStore.getState().layout);
  panes.saveLayout(l);
  useStore.getState().set({ layout: l });
}

function setPop(key: number, p: { rx: number | null } | null): void {
  const pops = { ...useStore.getState().pops };
  if (p) pops[key] = p;
  else delete pops[key];
  useStore.getState().set({ pops });
}

/** The receiver a pane's window is for, if it's out. */
export function receiverOf(key: number): number | null {
  return useStore.getState().pops[key]?.rx ?? null;
}

export function bind(key: number, rx: number | null): void {
  const p = useStore.getState().pops[key];
  if (p && p.rx !== rx) setPop(key, { rx });
}

/** A pane into its own window, for receiver `rx`. False when the browser refused the window. */
export function popOut(key: number, rx: number | null): boolean {
  const id = String(key);
  if (windows.focus(id)) return true;
  const spec = useStore.getState().layout.panes.find((p) => p.key === key);
  if (!spec) return false;
  const ok = windows.open(id, {
    size: { w: 760, h: 440 },
    at: spec.win,
    onMoved: (g) => setLayout((l) => panes.setOut(l, key, true, g)),
    onClosed: () => dock(key),
  });
  if (!ok) return false;
  setPop(key, { rx });
  setLayout((l) => panes.setOut(l, key, true));
  return true;
}

/** Back into the main window (its window closes). */
export function dock(key: number): void {
  windows.close(String(key));
  setPop(key, null);
  setLayout((l) => panes.setOut(l, key, false));
}

/** The page's windows: answered from here on, and those a restore left out opened again if the browser lets it. */
export function start(): () => void {
  const end = windows.start();
  let refused = 0;
  for (const p of useStore.getState().layout.panes.filter((x) => x.out)) {
    if (!windows.available() || !popOut(p.key, null)) {
      refused++;
      setLayout((l) => panes.setOut(l, p.key, false));
    }
  }
  refused += restorePanels();
  if (refused)
    notify(
      `${refused === 1 ? 'A window is' : `${refused} windows are`} back in the main window: the browser opens windows only on a click (↗ pops it out again; allowing pop-ups for this page reopens them by themselves)`,
    );
  return end;
}
