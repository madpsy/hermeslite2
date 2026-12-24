import { PHONE } from '../engine/phone';
import { useEffect, useRef, useState, useSyncExternalStore, type CSSProperties } from 'react';
import * as D from '../engine/decoders/spec';
import { noticeOf } from '../engine/digi';
import * as N from '../engine/notify';
import { useUpdate } from '../engine/update';
import * as vfo from '../engine/vfo';
import { useStore } from '../store';
import { useShown } from './digictl';
import * as ctl from './notifyctl';

const BRIEF_MS = 5000;

/** The toasts: stacked where the notifications' settings put them (clear of the top bar, the update bar and the status
 *  bar), newest nearest the edge, at most 4 (the rest wait: "+N"); a hover or the keyboard's focus holds the
 *  timeout; Esc closes the one focused; read out politely (an alarm at once). In the main window always; in a window
 *  of our own (`own`: its element) while it's the one in use, so what's said of a click there is seen there. */
export function Toast({ own }: { own?: HTMLElement }) {
  const toasts = N.useNotify((s) => s.toasts);
  const settings = N.useNotify((s) => s.settings);
  useUpdate((s) => s.next);
  const doc = own?.ownerDocument ?? document;
  const win = doc.defaultView ?? window;
  const focused = useFocused(own ? win : null);
  const [size, setSize] = useState(0);
  useEffect(() => {
    const f = () => setSize((n) => n + 1);
    win.addEventListener('resize', f);
    return () => win.removeEventListener('resize', f);
  }, [win]);
  void size;
  const looking = useShown();
  const spec = useStore((s) => (looking === null ? undefined : s.decoders[looking]));
  const hz = useStore((s) => (looking === null ? 0 : vfo.rxHz(s.receivers[looking]?.params)));
  const seen = looking !== null && spec ? { rx: looking, mode: D.label(spec), hz } : null;
  if (own && !focused) return null;
  const { shown, waiting } = N.onScreen(toasts);
  if (!shown.length) return null;
  const rects = (sel: string) => [...doc.querySelectorAll(sel)].map((e) => e.getBoundingClientRect());
  // (in a decoder's window its sending row: Halt is never covered)
  const clear = own ? N.clearOf([], rects('.cw-send'), win.innerHeight) : N.clearOf(rects('header.top, .digi-head, .update-bar, .net-banner'), rects('footer.status, .txptt, .sheet-tabs'), win.innerHeight);
  const phone = win.matchMedia(PHONE).matches;
  const p = N.placement(settings, phone, clear);
  const style: CSSProperties = { top: p.top, bottom: p.bottom, left: p.centre ? '50%' : p.left, right: p.right, transform: p.centre ? 'translateX(-50%)' : undefined };
  // (newest nearest the edge: on top at the top, at the bottom at the bottom)
  const list = p.grow === 'down' ? shown : [...shown].reverse();
  return (
    <div className={`toasts ${p.full ? 'full' : ''} ${p.grow}`} style={style}>
      {p.grow === 'up' && waiting > 0 && <div className="toast-more">+{waiting} more</div>}
      {list.map((t) => (
        <One key={t.note.id} t={t} brief={phone && seen !== null && noticeOf(t.note.actions, seen)} />
      ))}
      {p.grow === 'down' && waiting > 0 && <div className="toast-more">+{waiting} more</div>}
    </div>
  );
}

/** Whether a window has the focus, followed. */
function useFocused(w: Window | null): boolean {
  return useSyncExternalStore(
    (f) => {
      if (!w) return () => {};
      w.addEventListener('focus', f);
      w.addEventListener('blur', f);
      return () => (w.removeEventListener('focus', f), w.removeEventListener('blur', f));
    },
    () => !w || w.document.hasFocus(),
  );
}

/** `brief`: of the decoder a phone is showing, which has it in its list: its line only, and not for long. */
function One({ t, brief = false }: { t: N.Toast; brief?: boolean }) {
  const n = t.note;
  const settings = N.useNotify((s) => s.settings);
  const ms = brief ? Math.min(N.timeoutOf(n, settings) ?? BRIEF_MS, BRIEF_MS) : N.timeoutOf(n, settings);
  const [held, setHeld] = useState(0);
  const left = useRef<number | null>(ms);
  const [now, setNow] = useState(() => Date.now());
  // (a repeat starts its time again)
  useEffect(() => {
    left.current = ms;
  }, [t.v, ms]);
  useEffect(() => {
    if (left.current === null || held > 0) return;
    const start = Date.now();
    const id = window.setTimeout(() => ctl.dismiss(n), left.current);
    return () => {
      clearTimeout(id);
      if (left.current !== null) left.current = Math.max(500, left.current - (Date.now() - start));
    };
  }, [held, t.v, n]);
  // (buttons turn off as it expires)
  useEffect(() => {
    if (!n.expires || n.expires < now) return;
    const id = window.setTimeout(() => setNow(Date.now()), n.expires - Date.now() + 50);
    return () => clearTimeout(id);
  }, [n.expires, now]);
  const gone = N.expired(n, now);
  // (expired, nothing on it can run: off the screen, unless it's being read; still in the history, unread)
  useEffect(() => {
    if (gone && held === 0) N.dismissToast(n.id);
  }, [gone, held, n.id]);
  const hold = (d: number) => setHeld((h) => Math.max(0, h + d));
  return (
    <div
      className={`toast-one lvl-${n.level} ${n.click ? 'clickable' : ''}`}
      role={n.level === 'alarm' ? 'alert' : 'status'}
      aria-live={n.level === 'alarm' ? 'assertive' : 'polite'}
      tabIndex={0}
      onMouseEnter={() => hold(1)}
      onMouseLeave={() => hold(-1)}
      onFocus={() => hold(1)}
      onBlur={() => hold(-1)}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation();
          ctl.dismiss(n);
        } else if (e.key === 'Enter' && e.target === e.currentTarget && n.click) void ctl.click(n);
      }}
      onClick={(e) => {
        if ((e.target as HTMLElement).closest('button')) return;
        if (n.click && !gone) void ctl.click(n);
        else if (n.chatter) ctl.dismiss(n);
      }}
    >
      {n.glyph && (
        <span className="toast-glyph" aria-hidden>
          {n.glyph}
        </span>
      )}
      <div className="toast-text">
        <div className="toast-title">
          {n.title}
          {n.count > 1 && <span className="toast-count"> ×{n.count}</span>}
        </div>
        {n.body && !brief && <div className="toast-body">{n.body}</div>}
        {n.actions.length > 0 && !brief && (
          <div className="toast-actions">
            {n.actions.map((a, i) => (
              <button key={i} type="button" className="btn" disabled={gone} title={gone ? 'Too late: this has expired' : a.confirm ? `${a.label} (asks first)` : undefined} onClick={() => void ctl.click(n, a)}>
                {a.label}
              </button>
            ))}
          </div>
        )}
      </div>
      <button type="button" className="btn toast-x" aria-label="Dismiss" title="Dismiss (Esc)" onClick={() => ctl.dismiss(n)}>
        ✕
      </button>
    </div>
  );
}
