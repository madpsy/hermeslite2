// The top bar's Colours menu: the page's theme, and the waterfalls' colours. A choice shows at once, in every window,
// and the menu stays open to try another; both are kept with the session's other settings.

import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import { gradient, palette, PALETTES } from '../engine/palette';
import { THEMES, varsOf } from '../engine/theme';

/** The menu hangs from its button's right edge; on a phone the button may be near the left: moved to stay on screen. */
const inView = (el: HTMLElement | null) => {
  const left = el?.getBoundingClientRect().left ?? 8;
  if (el && left < 8) el.style.right = `${left - 8}px`;
};

/** The chosen waterfall colours' table (the same array until another is chosen). */
export const useLut = (): Uint8Array => palette(useStore((s) => s.palette));

export function ColoursMenu() {
  const [open, setOpen] = useState(false);
  const theme = useStore((s) => s.theme);
  const pal = useStore((s) => s.palette);
  const set = useStore((s) => s.set);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const off = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    window.addEventListener('pointerdown', off);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', off);
      window.removeEventListener('keydown', esc);
    };
  }, [open]);
  const themeName = THEMES.find((t) => t.id === theme)!.name;
  const palName = PALETTES.find((p) => p.id === pal)!.name;
  return (
    <div className="monitors colours" ref={ref}>
      <button className="btn colours-btn" aria-haspopup="menu" aria-expanded={open} aria-label="Colours" title={`Colours: the page's (${themeName}) and the waterfall's (${palName})`} onClick={() => setOpen(!open)}>
        <span className="colours-strip" style={{ backgroundImage: gradient(pal) }} />
        <span className="colours-dot" />
      </button>
      {open && (
        <div className="monitors-menu" role="menu" aria-label="Colours" ref={inView}>
          <div className="colours-h">Page</div>
          <div className="colours-themes" role="group" aria-label="Page colours">
            {THEMES.map((t) => {
              const v = varsOf(t.id);
              return (
                <button key={t.id} role="menuitemradio" aria-checked={theme === t.id} className={theme === t.id ? 'on' : ''} title={t.note} onClick={() => set({ theme: t.id })}>
                  {/* (the theme's own page, accent and text) */}
                  <span className="colours-swatch" style={{ background: v['--bg-1'], borderColor: v['--line-2'] }}>
                    <i style={{ background: v['--accent'] }} />
                    <i style={{ background: v['--text-1'] }} />
                  </span>
                  {t.name}
                </button>
              );
            })}
          </div>
          <div className="colours-h">Waterfall</div>
          <div className="colours-pals" role="group" aria-label="Waterfall colours">
            {PALETTES.map((p) => (
              <button key={p.id} role="menuitemradio" aria-checked={pal === p.id} className={pal === p.id ? 'on' : ''} title={`${p.name}: ${p.note}`} onClick={() => set({ palette: p.id })}>
                <span className="colours-ramp" style={{ backgroundImage: gradient(p.id) }} />
                {p.name}
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
