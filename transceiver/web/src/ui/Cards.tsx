// Cards in columns, placed by us: in the browser's own (CSS columns), one full of meters drawn every frame sometimes
// had its contents left unpainted.

import { useLayoutEffect, useRef, type ReactNode } from 'react';
import { columnsFor, columnWidth, place } from '../engine/cards';
import { winOf } from './winof';

export function Cards({ className, children }: { className: string; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const seen = useRef<{ ro: ResizeObserver; cards: Set<Element>; lay: () => void } | null>(null);
  useLayoutEffect(() => {
    const box = ref.current!;
    const lay = () => {
      const width = box.clientWidth;
      if (!width) return; // (hidden: laid out as it shows)
      const cards = [...box.children] as HTMLElement[];
      const n = columnsFor(width);
      const w = columnWidth(width, n);
      for (const c of cards) c.style.width = `${w}px`;
      const p = place(cards.map((c) => c.offsetHeight), n, w);
      cards.forEach((c, i) => {
        c.style.left = `${p.at[i]!.x}px`;
        c.style.top = `${p.at[i]!.y}px`;
      });
      box.style.height = `${p.height}px`;
    };
    const ro = new (winOf(box).ResizeObserver)(lay);
    ro.observe(box);
    seen.current = { ro, cards: new Set(), lay };
    return () => {
      ro.disconnect();
      seen.current = null;
    };
  }, []);
  // (cards come and go with the mode)
  useLayoutEffect(() => {
    const s = seen.current;
    if (!s) return;
    const now = new Set(ref.current!.children);
    const gone = [...s.cards].filter((c) => !now.has(c));
    const added = [...now].filter((c) => !s.cards.has(c));
    if (!gone.length && !added.length) return;
    for (const c of gone) s.ro.unobserve(c);
    for (const c of added) s.ro.observe(c, { box: 'border-box' });
    s.cards = now;
    s.lay();
  });
  return (
    <div ref={ref} className={className}>
      {children}
    </div>
  );
}
