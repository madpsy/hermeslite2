// A menu that opens from a button, placed inside its window: under the button (above it when there's no room
// below), its left edge at the button's (or its right edge at the button's), moved in as far as it has to go to fit,
// and never wider than the window. Positioned fixed, so a side panel's scrolling area doesn't cut it off either.

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** Where a `w`×`h` menu goes for an anchor `a` in a `vw`×`vh` window: 8 px clear of its edges, 4 px from the anchor. */
export function popupAt(a: Box, w: number, h: number, vw: number, vh: number, align: 'left' | 'right' = 'left'): { left: number; top: number } {
  const want = align === 'left' ? a.left : a.right - w;
  const left = Math.max(8, Math.min(want, vw - w - 8));
  const below = a.bottom + 4 + h <= vh - 8;
  const top = below ? a.bottom + 4 : Math.max(8, a.top - 4 - h);
  return { left, top };
}

/** Places `menu` (shown hidden first) for the button `anchor`, in whichever window they're in. */
export function placePopup(anchor: HTMLElement, menu: HTMLElement, align: 'left' | 'right' = 'left'): void {
  const win = anchor.ownerDocument.defaultView ?? window;
  menu.style.position = 'fixed';
  menu.style.maxWidth = `${win.innerWidth - 16}px`;
  menu.style.maxHeight = `${win.innerHeight - 16}px`;
  const m = menu.getBoundingClientRect();
  const p = popupAt(anchor.getBoundingClientRect(), m.width, m.height, win.innerWidth, win.innerHeight, align);
  menu.style.left = `${p.left}px`;
  menu.style.top = `${p.top}px`;
  menu.style.visibility = 'visible';
}
