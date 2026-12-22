// The top bar on a narrower window: what it shows gives way a step at a time, so nothing runs under its neighbour.
// The steps (the bar's data-tight, style.css): 1 closer together, 2 no clock, 3 no antenna, 4 no locator, 5 the bands
// scroll, 6 the bands on a row of their own. After those the radio's name is cut short.

import { useLayoutEffect, type RefObject } from 'react';

export const LAST = 6;

/** The fewest steps that make it fit (`fits` is asked with each tried), or all of them. */
export function steps(fits: (n: number) => boolean): number {
  for (let n = 0; n < LAST; n++) if (fits(n)) return n;
  return LAST;
}

const right = (e: Element) => e.getBoundingClientRect().right;

/** Is anything in the bar squeezed, or past its end? */
function tight(bar: HTMLElement, n: number): boolean {
  const end = bar.lastElementChild;
  if (end && right(end) > right(bar) - 4) return true;
  const group = bar.querySelector('.radio-group');
  if (group && [...group.children].some((e) => right(e) > right(group) + 1)) return true;
  if ([...bar.querySelectorAll('.radio-chip > .top-name')].some((e) => e.scrollWidth > e.clientWidth)) return true;
  const bands = bar.querySelector('.bands');
  return n < 5 && !!bands && bands.scrollWidth > bands.clientWidth + 1;
}

/** Keep the bar fitted: looked at again as it or anything in it changes size, or `what` it shows changes. On a phone
 * always the last step: the radio and a few buttons, and the bands on a row of their own. */
export function useTopFit(ref: RefObject<HTMLElement | null>, what: string, phone = false): void {
  useLayoutEffect(() => {
    const bar = ref.current;
    if (!bar) return;
    if (phone) {
      bar.dataset.tight = String(LAST);
      return;
    }
    const look = () => {
      const n = steps((k) => {
        bar.dataset.tight = String(k);
        return !tight(bar, k);
      });
      bar.dataset.tight = String(n);
    };
    look();
    const seen = new ResizeObserver(look);
    for (const e of [bar, ...bar.children, ...bar.querySelectorAll('.radio-chip > .top-name')]) seen.observe(e);
    return () => seen.disconnect();
  }, [ref, what, phone]);
}
