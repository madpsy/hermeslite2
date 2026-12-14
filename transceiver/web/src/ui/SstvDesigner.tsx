// The SSTV template designer (over the SSTV window): the templates kept on the server (choose, name, save, copy,
// delete), the picture at the mode's size with the template on it, objects added (text, box, ellipse, line, picture),
// picked with the mouse, moved, resized (the corner handle; a line's ends), nudged with the arrows and deleted (Del);
// the picked object's text (its variables listed, a click puts one in), font, colours, widths, opacity and layer; and
// the background: the picture chosen to send, one kept on the server (added from a file, deleted) or a colour.

import { useCallback, useEffect, useRef, useState } from 'react';
import { notify } from '../store';
import * as T from '../engine/decoders/sstvtpl';

type Drag = { mode: 'move' | 'size' | 'p0' | 'p1'; i: number; fx: number; fy: number; o: T.TObj };

const KIND_NAME: Record<T.ObjKind, string> = { text: 'Text', rect: 'Box', ellipse: 'Ellipse', line: 'Line', image: 'Picture' };
/** The handle's size on the screen (CSS px). */
const HANDLE = 9;

export function SstvDesigner({
  entries,
  setEntries,
  current,
  onChoose,
  W,
  H,
  vars,
  chosen,
  loadPic,
  backgrounds,
  setBackgrounds,
  onClose,
}: {
  entries: T.TplEntry[];
  setEntries: (e: T.TplEntry[]) => void;
  /** The template chosen to send with ('' none). */
  current: string;
  onChoose: (key: string) => void;
  W: number;
  H: number;
  vars: T.Vars;
  chosen: ImageBitmap | null;
  /** A picture a template draws, loaded (cached by the window). */
  loadPic: (src: string) => Promise<ImageBitmap | null>;
  backgrounds: T.BgInfo[];
  setBackgrounds: (b: T.BgInfo[]) => void;
  onClose: () => void;
}) {
  const [key, setKey] = useState(() => current || entries[0]?.key || '');
  const [draft, setDraft] = useState<T.Template>(() => structuredClone(entries.find((e) => e.key === (current || entries[0]?.key))?.tpl ?? T.defaults()[0]!));
  const [dirty, setDirty] = useState(false);
  const [sel, setSel] = useState(-1);
  const [sure, setSure] = useState<string | null>(null);
  const cv = useRef<HTMLCanvasElement>(null);
  const ov = useRef<HTMLCanvasElement>(null);
  const drag = useRef<Drag | null>(null);
  const textRef = useRef<HTMLInputElement>(null);
  const [pics, setPics] = useState<T.Pictures>(() => new Map());
  // (the room for the picture: it's drawn as large as fits beside the controls)
  const body = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState({ w: 640, h: 480 });
  useEffect(() => {
    const el = body.current;
    const RO = el?.ownerDocument.defaultView?.ResizeObserver;
    if (!el || !RO) return;
    const ro = new RO(([e]) => e && setRoom({ w: e.contentRect.width, h: e.contentRect.height }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const wanted = T.picturesOf(draft).join('|');
  useEffect(() => {
    let on = true;
    const need = wanted ? wanted.split('|') : [];
    void Promise.all(need.map(async (src) => [src, await loadPic(src)] as const)).then((l) => on && setPics(new Map(l)));
    return () => {
      on = false;
    };
  }, [wanted, loadPic]);

  const open = (k: string) => {
    const e = entries.find((x) => x.key === k);
    if (!e) return;
    setKey(k);
    setDraft(structuredClone(e.tpl));
    setDirty(false);
    setSel(-1);
    setSure(null);
  };
  const change = (t: T.Template) => {
    setDraft(t);
    setDirty(true);
  };
  const setObj = useCallback(
    (i: number, ch: Partial<T.TObj>) => {
      setDraft((d) => ({ ...d, objs: d.objs.map((o, j) => (j === i ? { ...o, ...ch } : o)) }));
      setDirty(true);
    },
    [setDraft],
  );

  // The picture, the template on it, and over it the picked object's box and handles (at the screen's resolution).
  useEffect(() => {
    const c = cv.current;
    const o = ov.current;
    if (!c || !o) return;
    const g = c.getContext('2d') as CanvasRenderingContext2D;
    let live = true;
    void T.loadFonts(c.ownerDocument, draft).then(() => {
      if (!live) return;
      T.drawBackground(g, draft.bg, W, H, chosen, pics);
      T.drawObjs(g, draft.objs, W, H, vars, pics);
      const r = o.getBoundingClientRect();
      const dpr = o.ownerDocument.defaultView?.devicePixelRatio ?? 1;
      o.width = Math.max(1, Math.round(r.width * dpr));
      o.height = Math.max(1, Math.round(r.height * dpr));
      const q = o.getContext('2d') as CanvasRenderingContext2D;
      q.clearRect(0, 0, o.width, o.height);
      const s = draft.objs[sel];
      if (!s) return;
      const [sx, sy] = [o.width, o.height];
      q.lineWidth = dpr;
      q.setLineDash([4 * dpr, 3 * dpr]);
      q.strokeStyle = '#5cc8e0';
      const hs = HANDLE * dpr;
      const handle = (x: number, y: number) => {
        q.setLineDash([]);
        q.fillStyle = '#5cc8e0';
        q.fillRect(x - hs / 2, y - hs / 2, hs, hs);
      };
      if (s.kind === 'line') {
        q.beginPath();
        q.moveTo(s.x * sx, s.y * sy);
        q.lineTo((s.x + s.w) * sx, (s.y + s.h) * sy);
        q.stroke();
        handle(s.x * sx, s.y * sy);
        handle((s.x + s.w) * sx, (s.y + s.h) * sy);
      } else {
        const x0 = Math.min(s.x, s.x + s.w) * sx;
        const y0 = Math.min(s.y, s.y + s.h) * sy;
        q.strokeRect(x0 - 2, y0 - 2, Math.abs(s.w) * sx + 4, Math.abs(s.h) * sy + 4);
        handle(x0 + Math.abs(s.w) * sx + 2, y0 + Math.abs(s.h) * sy + 2);
      }
    });
    return () => {
      live = false;
    };
  }, [draft, sel, W, H, vars, chosen, pics]);

  const where = (e: React.PointerEvent) => {
    const r = ov.current!.getBoundingClientRect();
    return { fx: (e.clientX - r.left) / r.width, fy: (e.clientY - r.top) / r.height, r };
  };
  const down = (e: React.PointerEvent) => {
    const { fx, fy, r } = where(e);
    const near = (x: number, y: number) => Math.abs((fx - x) * r.width) <= HANDLE && Math.abs((fy - y) * r.height) <= HANDLE;
    const s = draft.objs[sel];
    let mode: Drag['mode'] | null = null;
    let i = sel;
    if (s?.kind === 'line') mode = near(s.x, s.y) ? 'p0' : near(s.x + s.w, s.y + s.h) ? 'p1' : null;
    else if (s) mode = near(Math.max(s.x, s.x + s.w), Math.max(s.y, s.y + s.h)) ? 'size' : null;
    if (!mode) {
      i = T.hit(draft.objs, fx, fy, H / W);
      setSel(i);
      if (i < 0) return;
      mode = 'move';
    }
    try {
      (e.target as Element).setPointerCapture(e.pointerId);
    } catch {
      // (no capture: the drag still follows while the pointer is over the picture)
    }
    drag.current = { mode, i, fx, fy, o: { ...draft.objs[i]! } };
  };
  const moveTo = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const { fx, fy } = where(e);
    const [dx, dy] = [fx - d.fx, fy - d.fy];
    const o = d.o;
    if (d.mode === 'move') setObj(d.i, { x: o.x + dx, y: o.y + dy });
    else if (d.mode === 'p0') setObj(d.i, { x: o.x + dx, y: o.y + dy, w: o.w - dx, h: o.h - dy });
    else if (d.mode === 'p1') setObj(d.i, { w: o.w + dx, h: o.h + dy });
    else if (o.kind === 'text') setObj(d.i, { h: Math.max(0.02, o.h + dy) });
    else setObj(d.i, { w: Math.max(0.01, o.w + dx), h: Math.max(0.01, o.h + dy) });
  };
  const up = () => {
    drag.current = null;
  };

  // Del deletes the picked object, the arrows move it a pixel (not while typing).
  useEffect(() => {
    const doc = cv.current?.ownerDocument;
    if (!doc) return;
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (sel < 0 || (t && /^(INPUT|SELECT|TEXTAREA)$/.test(t.tagName))) return;
      const o = draft.objs[sel];
      if (!o) return;
      const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
      if (step) {
        setObj(sel, { x: o.x + step[0]! / W, y: o.y + step[1]! / H });
        e.preventDefault();
      } else if (e.key === 'Delete' || e.key === 'Backspace') {
        change({ ...draft, objs: draft.objs.filter((_, j) => j !== sel) });
        setSel(-1);
        e.preventDefault();
      }
    };
    doc.addEventListener('keydown', key);
    return () => doc.removeEventListener('keydown', key);
  });

  const add = (kind: T.ObjKind) => {
    if (draft.objs.length >= T.MAX_OBJS) return notify(`At most ${T.MAX_OBJS} objects in a template`);
    change({ ...draft, objs: [...draft.objs, T.newObj(kind)] });
    setSel(draft.objs.length);
  };
  const save = async (asNew: boolean) => {
    const name = draft.name.trim() || 'Template';
    const k = asNew || !key ? T.newKey() : key;
    const tpl = { ...draft, name: asNew && name === entries.find((e) => e.key === key)?.tpl.name ? `${name} copy` : name };
    try {
      await T.saveTemplate(k, tpl);
    } catch (e) {
      return notify(`The template couldn’t be saved: ${(e as Error).message}`);
    }
    setEntries(T.sortByName([...entries.filter((e) => e.key !== k), { key: k, tpl }]));
    setKey(k);
    setDraft(tpl);
    setDirty(false);
  };
  const remove = async () => {
    if (sure !== key) return setSure(key);
    try {
      await T.removeTemplate(key);
    } catch (e) {
      return notify(`The template couldn’t be deleted: ${(e as Error).message}`);
    }
    const rest = entries.filter((e) => e.key !== key);
    setEntries(rest);
    if (current === key) onChoose('');
    setSure(null);
    if (rest[0]) open(rest[0].key);
    else {
      setKey('');
      setDraft({ name: 'Template', bg: { kind: 'picture' }, objs: [] });
    }
  };
  const fresh = () => {
    setKey('');
    setDraft({ name: 'New template', bg: { kind: 'picture' }, objs: [T.newObj('text')] });
    setDirty(true);
    setSel(0);
  };
  const addBg = async (f: File) => {
    try {
      const b = await T.addBackground(f, f.name.replace(/\.[^.]*$/, ''));
      setBackgrounds([...backgrounds, b].sort((a, c) => a.name.localeCompare(c.name)));
      change({ ...draft, bg: { kind: 'stored', key: b.key } });
    } catch (e) {
      notify(`That picture couldn’t be kept: ${(e as Error).message}`);
    }
  };
  const removeBg = async (k: string) => {
    if (sure !== `bg:${k}`) return setSure(`bg:${k}`);
    try {
      await T.removeBackground(k);
    } catch (e) {
      return notify(`The background couldn’t be deleted: ${(e as Error).message}`);
    }
    setSure(null);
    setBackgrounds(backgrounds.filter((b) => b.key !== k));
    if (draft.bg.kind === 'stored' && draft.bg.key === k) change({ ...draft, bg: { kind: 'picture' } });
  };
  const insertVar = (v: string) => {
    const o = draft.objs[sel];
    if (!o || o.kind !== 'text') return;
    const el = textRef.current;
    const [a, b] = el ? [el.selectionStart ?? o.text.length, el.selectionEnd ?? o.text.length] : [o.text.length, o.text.length];
    setObj(sel, { text: (o.text.slice(0, a) + v + o.text.slice(b)).slice(0, 160) });
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(a + v.length, a + v.length);
    });
  };

  const o = draft.objs[sel];
  const bgKey = draft.bg.kind === 'stored' ? draft.bg.key : '';
  // (beside the controls' 250 px if there's room, else over them; never past 3×)
  const beside = room.w - 260;
  const scale = Math.max(0.5, Math.min(3, (beside >= W * 0.75 ? beside : room.w) / W, (room.h - 4) / H));
  return (
    <div className="sstv-designer" role="dialog" aria-label="SSTV templates">
      <div className="sstv-des-bar">
        <select value={key} onChange={(e) => open(e.target.value)} title="The templates kept (on the server)">
          {!key && <option value="">(not saved yet)</option>}
          {entries.map((e) => (
            <option key={e.key} value={e.key}>
              {e.tpl.name}
            </option>
          ))}
        </select>
        <input className="sstv-des-name" value={draft.name} maxLength={48} onChange={(e) => change({ ...draft, name: e.target.value })} title="Its name" />
        <button className="btn" disabled={!dirty} onClick={() => void save(false)} title="Keep it (on the server)">
          Save
        </button>
        <button className="btn" onClick={() => void save(true)} title="Keep it as a new template (a copy)">
          Save as new
        </button>
        <button className="btn" onClick={fresh} title="A new template">
          New
        </button>
        <button className={`btn ${sure === key ? 'rtty-halt' : ''}`} disabled={!key} onClick={() => void remove()} title="Delete it (from the server)">
          {sure === key ? 'Delete: sure?' : 'Delete'}
        </button>
        <span className="sstv-des-gap" />
        <button
          className="btn"
          disabled={!key}
          onClick={() => {
            onChoose(key);
            onClose();
          }}
          title="Send pictures with this template"
        >
          Use it
        </button>
        <button className="btn" onClick={onClose} title={dirty ? 'Close (the changes not saved are lost)' : 'Close'}>
          {dirty ? 'Close unsaved' : 'Close'}
        </button>
      </div>
      <div className="sstv-des-body" ref={body}>
        <div className="sstv-des-stage" style={{ width: W * scale, height: H * scale }}>
          <canvas ref={cv} width={W} height={H} style={{ width: W * scale, height: H * scale }} />
          <canvas ref={ov} className="sstv-des-over" onPointerDown={down} onPointerMove={moveTo} onPointerUp={up} onPointerCancel={up} />
        </div>
        <div className="sstv-des-side">
          <fieldset>
            <legend>Add</legend>
            {(Object.keys(KIND_NAME) as T.ObjKind[]).map((k) => (
              <button key={k} className="btn" onClick={() => add(k)}>
                {KIND_NAME[k]}
              </button>
            ))}
          </fieldset>
          {o ? (
            <fieldset className="sstv-des-obj">
              <legend>{KIND_NAME[o.kind]}</legend>
              {o.kind === 'text' && (
                <>
                  <input ref={textRef} className="sstv-des-text" value={o.text} maxLength={160} onChange={(e) => setObj(sel, { text: e.target.value })} title="The text; its variables are filled in when it's sent" />
                  <div className="sstv-des-vars">
                    {T.VARIABLES.map(([v, what]) => (
                      <button key={v} className="sstv-des-var" title={`${what}: “${T.expand(v, vars)}” now`} onClick={() => insertVar(v)}>
                        {v}
                      </button>
                    ))}
                  </div>
                  <div className="sstv-des-row">
                    <select value={o.font} onChange={(e) => setObj(sel, { font: e.target.value as T.FontId })} title="Font">
                      {T.FONTS.map((f) => (
                        <option key={f.id} value={f.id}>
                          {f.name}
                        </option>
                      ))}
                    </select>
                    <Check label="Bold" on={o.bold} set={(v) => setObj(sel, { bold: v })} />
                    <Check label="Outline" on={o.outline} set={(v) => setObj(sel, { outline: v })} />
                  </div>
                </>
              )}
              {o.kind === 'image' && (
                <select value={o.src} onChange={(e) => setObj(sel, { src: e.target.value })} title="The picture it shows">
                  <option value="their">The picture being answered</option>
                  {backgrounds.map((b) => (
                    <option key={b.key} value={`bg:${b.key}`}>
                      {b.name}
                    </option>
                  ))}
                </select>
              )}
              <div className="sstv-des-row">
                {(o.kind === 'text' || o.kind === 'rect' || o.kind === 'ellipse') && (
                  <label title={o.kind === 'text' ? 'Its colour' : 'Its fill'}>
                    {o.kind === 'text' ? 'Colour' : 'Fill'} <input type="color" value={o.fill} onChange={(e) => setObj(sel, { fill: e.target.value })} />
                  </label>
                )}
                <label title={o.kind === 'text' ? 'The outline' : o.kind === 'line' ? 'The line' : 'The border'}>
                  {o.kind === 'text' ? 'Outline' : o.kind === 'line' ? 'Line' : 'Border'} <input type="color" value={o.line} onChange={(e) => setObj(sel, { line: e.target.value })} />
                </label>
                <label title="Its width, in 256ths of the picture's height (0: none)">
                  Width <input type="number" min={0} max={40} step={0.5} value={o.lw} onChange={(e) => setObj(sel, { lw: Math.max(0, Math.min(40, Number(e.target.value) || 0)) })} />
                </label>
              </div>
              <div className="sstv-des-row">
                {(o.kind === 'rect' || o.kind === 'ellipse') && <Check label="Filled" on={o.filled} set={(v) => setObj(sel, { filled: v })} />}
                <Check label="Shadow" on={o.shadow} set={(v) => setObj(sel, { shadow: v })} />
                <label title="How opaque it is">
                  <input type="range" min={0} max={100} value={o.alpha} onChange={(e) => setObj(sel, { alpha: Number(e.target.value) })} /> {o.alpha}%
                </label>
              </div>
              <div className="sstv-des-row">
                <button className="btn" disabled={sel >= draft.objs.length - 1} onClick={() => (change({ ...draft, objs: T.moveLayer(draft.objs, sel, 1) }), setSel(sel + 1))} title="One layer up (over the next)">
                  Up
                </button>
                <button className="btn" disabled={sel <= 0} onClick={() => (change({ ...draft, objs: T.moveLayer(draft.objs, sel, -1) }), setSel(sel - 1))} title="One layer down">
                  Down
                </button>
                <button
                  className="btn"
                  disabled={draft.objs.length >= T.MAX_OBJS}
                  onClick={() => (change({ ...draft, objs: [...draft.objs, { ...o, x: o.x + 0.03, y: o.y + 0.03 }] }), setSel(draft.objs.length))}
                  title="A copy of it"
                >
                  Copy
                </button>
                <button className="btn" onClick={() => (change({ ...draft, objs: draft.objs.filter((_, j) => j !== sel) }), setSel(-1))} title="Delete it (Del)">
                  Delete
                </button>
              </div>
            </fieldset>
          ) : (
            <div className="sstv-des-hint">Click an object to change it: drag to move it, its corner to resize it (a line: its ends), the arrows move it a pixel, Del deletes it.</div>
          )}
          <fieldset className="sstv-des-bg">
            <legend>Background</legend>
            <label>
              <input type="radio" checked={draft.bg.kind === 'picture'} onChange={() => change({ ...draft, bg: { kind: 'picture' } })} /> The picture chosen to send
            </label>
            <label>
              <input type="radio" checked={draft.bg.kind === 'color'} onChange={() => change({ ...draft, bg: { kind: 'color', color: '#103060' } })} /> A colour
              {draft.bg.kind === 'color' && <input type="color" value={draft.bg.color} onChange={(e) => change({ ...draft, bg: { kind: 'color', color: e.target.value } })} />}
            </label>
            <label>
              <input type="radio" checked={draft.bg.kind === 'stored'} disabled={backgrounds.length === 0} onChange={() => backgrounds[0] && change({ ...draft, bg: { kind: 'stored', key: backgrounds[0].key } })} /> A picture kept:
            </label>
            <div className="sstv-des-bglist">
              {backgrounds.map((b) => (
                <div key={b.key} className={`sstv-des-bgitem ${bgKey === b.key ? 'on' : ''}`}>
                  <button className="sstv-des-bgname" onClick={() => change({ ...draft, bg: { kind: 'stored', key: b.key } })} title={`${b.w}×${b.h}`}>
                    {b.name}
                  </button>
                  <button className={`sstv-thumb-act ${sure === `bg:${b.key}` ? 'warn-text' : ''}`} onClick={() => void removeBg(b.key)} title="Delete it (from the server)">
                    {sure === `bg:${b.key}` ? 'sure?' : '×'}
                  </button>
                </div>
              ))}
              <label className="btn sstv-file" title="Keep a picture on the server, as a background (or for a picture object)">
                Add a picture…
                <input
                  type="file"
                  accept="image/*"
                  onChange={(e) => {
                    const f = e.target.files?.[0];
                    if (f) void addBg(f);
                    e.target.value = '';
                  }}
                />
              </label>
            </div>
          </fieldset>
        </div>
      </div>
    </div>
  );
}

function Check({ label, on, set }: { label: string; on: boolean; set: (v: boolean) => void }) {
  return (
    <label className="sstv-des-check">
      <input type="checkbox" checked={on} onChange={(e) => set(e.target.checked)} /> {label}
    </label>
  );
}
