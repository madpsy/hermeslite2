// A decoder window's small waterfall canvas: lines from the decoder's audio (FtWfLines), one device pixel each,
// newest at the top, as wide as its box. The lines are kept (as many as the canvas has rows), so a resize repaints
// the history at the new width rather than starting again.

import { useEffect, useRef, useState } from 'react';
import { type FtWfLines, type Line, paint } from '../engine/ftwf';
import { txTap } from '../engine/monitor';

export interface AudioSource {
  onAudio(fn: (x: Float32Array, utcMs: number) => void): () => void;
}

/** The box (`wrapRef`, its width watched) and the canvas (`cvRef`) for a waterfall `height` CSS pixels tall, fed
 * from `src` through a new `lines()` (made again when either changes). */
export function useWaterfall(src: AudioSource | undefined, lines: () => FtWfLines, height: number, lut: Uint8Array) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const cvRef = useRef<HTMLCanvasElement>(null);
  const [width, setWidth] = useState(0);
  const hist = useRef<Line[]>([]);
  const draw = useRef<((l: Line) => void) | null>(null);
  // (lines kept: the canvas's rows at up to 4 device pixels per CSS pixel)
  const keep = height * 4;

  // The canvas as wide as the box (in the window's own document: its ResizeObserver).
  useEffect(() => {
    const el = wrapRef.current;
    const RO = el?.ownerDocument.defaultView?.ResizeObserver;
    if (!el || !RO) return;
    const ro = new RO(() => setWidth(Math.max(0, Math.floor(el.clientWidth))));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    hist.current = [];
    if (!src) return;
    const maker = lines();
    const line = (l: Line) => {
      hist.current.unshift(l);
      if (hist.current.length > keep) hist.current.length = keep;
      draw.current?.(l);
    };
    // While this station transmits, its receiver is muted (silence): the transmitted audio (the TX monitor's) is
    // drawn in its place, so the transmission shows where it goes out. Only the waterfall: the decoder still gets
    // the receiver's audio, and doesn't read its own transmission. A receiver that still hears the band (on
    // another radio, or not muted) keeps showing it.
    let txAt = -Infinity;
    let rxSilentAt = -Infinity;
    const offRx = src.onAudio((x, utc) => {
      const now = performance.now();
      // (muted: silence, or as near as a codec leaves it: far under any band's noise after the AGC)
      let silent = true;
      for (let i = 0; i < x.length && silent; i++) silent = Math.abs(x[i]!) < 3e-5;
      if (silent) rxSilentAt = now;
      if (silent && now - txAt < 300) return;
      maker.push(x, utc, line);
    });
    const offTx = txTap.on((x, utc) => {
      const now = performance.now();
      if (now - rxSilentAt > 500) return;
      txAt = now;
      maker.push(x, utc, line, true);
    });
    return () => {
      offRx();
      offTx();
    };
  }, [src, lines, keep]);

  useEffect(() => {
    const cv = cvRef.current;
    if (!cv || width <= 0) return;
    const dpr = cv.ownerDocument.defaultView?.devicePixelRatio ?? 1;
    const w = Math.max(1, Math.round(width * dpr));
    const h = Math.max(1, Math.round(height * dpr));
    cv.width = w;
    cv.height = h;
    const ctx = cv.getContext('2d');
    if (!ctx) return;
    // (the history, newest at the top; black below it)
    const img = ctx.createImageData(w, h);
    const rows = Math.min(h, hist.current.length);
    for (let y = 0; y < rows; y++) img.data.set(paint(hist.current[y]!, w, lut), y * w * 4);
    for (let i = rows * w * 4 + 3; i < img.data.length; i += 4) img.data[i] = 255;
    ctx.putImageData(img, 0, 0);
    const row = ctx.createImageData(w, 1);
    draw.current = (l) => {
      ctx.drawImage(cv, 0, 0, w, h - 1, 0, 1, w, h - 1);
      row.data.set(paint(l, w, lut));
      ctx.putImageData(row, 0, 0);
    };
    return () => {
      draw.current = null;
    };
  }, [width, height, lut]);

  return { wrapRef, cvRef, width };
}
