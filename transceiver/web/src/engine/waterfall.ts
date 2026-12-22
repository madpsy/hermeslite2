// The waterfall: a ring of past lines in a float texture, each row with its own frequency geometry and width, so
// panning, zooming and resizing redraw the history at the new geometry at once (the server's lines catch up within a
// line period). The texture is as wide as the widest line yet; when a wider one comes it grows, the history copied
// over (a copy is kept here for that), so a resize never loses it. The same ring draws the 3D view too (wf3d.ts): each
// line a strip of ridges, placed back by its age.

import { sizeOf } from './elsize';
import * as W3 from './wf3d';

const ROWS = 1024;

/** The time between rows, ms, from the last estimate and the latest gap (and the one before): eased towards it, or
 * taken at once when two gaps in a row agree on another rate; a pause (over 1 s) isn't a rate. */
export function rowInterval(est: number, gap: number, lastGap: number): number {
  if (gap <= 0 || gap > 1000) return est;
  if (est <= 0) return gap;
  const near = (a: number, b: number) => Math.abs(a - b) <= 0.25 * Math.max(a, b);
  if (!near(gap, est) && lastGap > 0 && near(gap, lastGap)) return gap;
  return est + 0.2 * (gap - est);
}
/** A number as a GLSL float. */
const glf = (v: number) => (Number.isInteger(v) ? v.toFixed(1) : String(v));

const VS = `#version 300 es
in vec2 p;
out vec2 v;
void main() { v = p * 0.5 + 0.5; gl_Position = vec4(p, 0.0, 1.0); }`;

// (sampler2D's precision too, in every shader: its default is lowp, which a phone's GPU takes at its word. A row's Hz
// overflows then, and every row is "no data"; a desktop's GPU reads it in full whatever is asked.)
const FS = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
in vec2 v;
out vec4 o;
uniform sampler2D lines;   // R16F, width x ROWS: dB
uniform sampler2D geom;    // RGBA32F, 2 x ROWS: first-pixel Hz (hi, lo), Hz per pixel, RBW (0: empty); the row's width, when it came (s: hi, lo)
uniform sampler2D pal;     // RGBA8, 256 x 1
uniform int head;          // the newest row
uniform int rows;          // rows filled
uniform float width;       // the texture's width in pixels (each row's own may be less)
uniform vec2 dispF0;       // the display's first pixel centre, Hz (hi, lo)
uniform float dispHzpp;
uniform float dispWidth;
uniform float rowsShown;
uniform vec2 range;        // dB at the bottom and top of the palette
uniform vec3 nodata;
uniform float rbw;         // the current RBW: older rows are shifted to its noise level
uniform float lag;         // rows the picture is still above where it settles: the newest row sliding in (0..1)
uniform float pxRows;      // rows a device pixel is high
const float NONE = -1e30;
// A row's dB at display x, in the current RBW (NONE: no data there).
float rowDb(int age, float x) {
  if (age < 0 || age >= rows) return NONE;
  int row = (head - age + ${ROWS}) % ${ROWS};
  vec4 g = texelFetch(geom, ivec2(0, row), 0);
  if (g.w <= 0.0) return NONE;
  float d = (dispF0.x - g.x) + (dispF0.y - g.y) + x * dispHzpp;
  float u = d / g.z;
  float rw = texelFetch(geom, ivec2(1, row), 0).x;
  if (u < -0.5 || u > rw - 0.5) return NONE;
  u = clamp(u, 0.0, rw - 1.0);
  return texture(lines, vec2((u + 0.5) / width, (float(row) + 0.5) / ${ROWS}.0)).r + 10.0 * log(rbw / g.w) / log(10.0);
}
void main() {
  // (the pixel's span in rows, the picture slid down by 1 - lag rows as the newest comes in: each row it covers in
  // proportion, so the slide moves by less than a pixel at a time and rows are sharp at rest)
  float yc = (1.0 - v.y) * rowsShown + lag;
  float y0 = yc - 0.5 * pxRows;
  float y1 = yc + 0.5 * pxRows;
  int a = int(floor(y0));
  float x = v.x * dispWidth - 0.5;
  float db = rowDb(a, x);
  float split = float(a + 1);
  if (y1 > split + 1e-4) {
    float b = rowDb(a + 1, x);
    float w = clamp((y1 - split) / pxRows, 0.0, 1.0);
    if (db <= NONE) db = b;
    else if (b > NONE) db = mix(db, b, w);
  }
  if (db <= NONE) { o = vec4(nodata, 1.0); return; }
  float t = clamp((db - range.x) / (range.y - range.x), 0.0, 1.0);
  o = vec4(texture(pal, vec2(t * (255.0 / 256.0) + 0.5 / 256.0, 0.5)).rgb, 1.0);
}`;

// The 3D view: an instance per line (newest first), each a triangle strip of `cols` columns, crest to the nearer line's
// baseline; the depth test hides what nearer lines stand in front of. Its constants are wf3d.ts's.
const SVS = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
uniform sampler2D lines;
uniform sampler2D geom;
uniform sampler2D pal;
uniform int head;
uniform int filled;        // lines held
uniform int cols;
uniform float width;
uniform vec2 dispF0;
uniform float dispHzpp;
uniform float dispWidth;
uniform vec2 range;
uniform float rbw;
uniform vec2 now;          // the newest line's time, s (hi, lo)
uniform float spanS;       // the depth: seconds front to back
uniform float ground;      // dB at the ground
uniform float ridge;       // the tallest front ridge, a fraction of the height
uniform float hpx;         // the view's height, device pixels
uniform vec3 bg;
out vec3 col;
out float below;           // device pixels below the crest
out float ok;
const float NONE = -1e30;
const float BACK = ${glf(1 - W3.BACK_WIDTH)};
const float DEPTH = ${glf(W3.DEPTH_SPAN)};
const float SPAN_DB = ${glf(W3.HEIGHT_SPAN_DB)};
const float HAZE = ${glf(W3.HAZE)};
const float MIN_DIM = ${glf(W3.MIN_DIM)};
int rowOf(int age) { return (head - age + ${ROWS}) % ${ROWS}; }
float depthOf(int row) {
  vec4 g1 = texelFetch(geom, ivec2(1, row), 0);
  return clamp(((now.x - g1.y) + (now.y - g1.z)) / spanS, 0.0, 1.0);
}
// A line's dB at display pixel x (NONE: not there): the most over the line pixels the column covers (a carrier one
// pixel wide isn't missed between columns), at its noise level in the current RBW.
float level(int age, float x) {
  int row = rowOf(age);
  vec4 g = texelFetch(geom, ivec2(0, row), 0);
  if (g.w <= 0.0) return NONE;
  float rw = texelFetch(geom, ivec2(1, row), 0).x;
  float u = ((dispF0.x - g.x) + (dispF0.y - g.y) + x * dispHzpp) / g.z;
  if (u < -0.5 || u > rw - 0.5) return NONE;
  float step = dispWidth / float(cols - 1) * dispHzpp / g.z;
  float best;
  if (step <= 1.0) best = texture(lines, vec2((clamp(u, 0.0, rw - 1.0) + 0.5) / width, (float(row) + 0.5) / ${ROWS}.0)).r;
  else {
    int n = min(int(ceil(step)), 4);
    best = NONE;
    for (int j = 0; j < 4; j++) {
      if (j >= n) break;
      int i = clamp(int(floor(u + ((float(j) + 0.5) / float(n) - 0.5) * step + 0.5)), 0, int(rw) - 1);
      best = max(best, texelFetch(lines, ivec2(i, row), 0).r);
    }
  }
  return best + 10.0 * log(rbw / g.w) / log(10.0);
}
void main() {
  int age = gl_InstanceID;
  float d = depthOf(rowOf(age));
  int c = gl_VertexID >> 1;
  bool top = (gl_VertexID & 1) == 0;
  float u = float(c) / float(cols - 1);
  float x = u * dispWidth - 0.5;
  float v = level(age, x);
  // (a burst one line long, a crash or a click, isn't a wall across the surface: the middle of it and its neighbours;
  // the oldest line held, the less of it and the newer)
  if (age > 0 && v > NONE) {
    float a = level(age - 1, x);
    float b = age + 1 < filled ? level(age + 1, x) : a;
    if (a > NONE && b > NONE) v = max(min(v, a), min(max(v, a), b));
  }
  float sc = 1.0 - d * BACK;
  float s = v > NONE ? clamp((v - ground) / SPAN_DB, 0.0, 1.0) : 0.0;
  float y = 1.0 - d * DEPTH - s * ridge * sc;
  // (down to the nearer line's baseline: no gap between the two, and no more fill than shows)
  float yb = age > 0 ? 1.0 - depthOf(rowOf(age - 1)) * DEPTH : 1.0 - d * DEPTH;
  float yy = top ? y : max(yb, y);
  float t = clamp((v - range.x) / (range.y - range.x), 0.0, 1.0);
  vec3 c0 = texture(pal, vec2(t * (255.0 / 256.0) + 0.5 / 256.0, 0.5)).rgb;
  col = mix(c0, bg, d * HAZE) * (MIN_DIM + (1.0 - MIN_DIM) * (1.0 - d));
  ok = v > NONE ? 1.0 : 0.0;
  below = (yy - y) * hpx;
  gl_Position = vec4((0.5 + (u - 0.5) * sc) * 2.0 - 1.0, 1.0 - 2.0 * yy, d * 2.0 - 1.0, 1.0);
}`;

const SFS = `#version 300 es
precision highp float;
in vec3 col;
in float below;
in float ok;
out vec4 o;
void main() {
  if (ok < 0.5) discard;
  o = vec4(below < 1.0 ? min(col * ${glf(W3.CREST_GAIN)}, vec3(1.0)) : col, 1.0);
}`;

/** How the 3D view draws: which views, its depth (s), its tallest ridge (a fraction of its height) and the ground
 * (dB). */
export interface Surface {
  view: W3.WfView;
  depthS: number;
  ridge: number;
  ground: number;
}

function split(f: number): [number, number] {
  const hi = Math.fround(f);
  return [hi, f - hi];
}

export class Waterfall {
  private gl: WebGL2RenderingContext;
  private prog!: WebGLProgram;
  /** The 3D view's program, made the first time it's drawn, and its uniforms. */
  private surf: WebGLProgram | null = null;
  private su: Record<string, WebGLUniformLocation | null> = {};
  private quad!: WebGLVertexArrayObject;
  private none!: WebGLVertexArrayObject;
  /** The palette's bottom colour (0..1): what the 3D view's far lines fade toward. */
  private bg: [number, number, number] = [0, 0, 0];
  /** Rows slide in over the time to the next (smooth scrolling), or come at once. */
  smooth = true;
  /** The time between rows, ms, as it's turning out (0: not known yet); when the newest came, and the gap before. */
  private rowDt = 0;
  private pushedAt = 0;
  private lastGap = 0;

  /** Rows the picture is still above where it settles, now: 1 as a row comes, 0 once the next is due. */
  lag(now: number): number {
    if (!this.smooth || this.rowDt <= 0 || this.rows < 2) return 0;
    return 1 - Math.min(1, Math.max(0, (now - this.pushedAt) / this.rowDt));
  }

  /** The time between rows, ms, as it's turning out (100 till known). */
  interval(): number {
    return this.rowDt || 100;
  }

  /** Whether a row is still sliding in (to be drawn every frame till it's in). */
  moving(now: number): boolean {
    return this.lag(now) > 0;
  }

  /** When each row came (s since `t0`). */
  private at = new Float64Array(ROWS);
  private t0 = performance.now();
  private lines!: WebGLTexture;
  private geom!: WebGLTexture;
  private pal!: WebGLTexture;
  /** Each row's geometry as the geometry texture holds it (8 floats a row), and the palette: with `hist`, what a
   * lost GL context is given back once it's restored. */
  private geomHist = new Float32Array(ROWS * 8);
  private palRgba: Uint8Array | null = null;
  /** The GL context lost (a GPU reset, sleep, or too many contexts on the browser): nothing drawn till it's back. */
  private lost = false;
  /** Told when a lost context is back and the history drawn into it again (to draw the picture again). */
  onRestored: (() => void) | null = null;
  private u: Record<string, WebGLUniformLocation | null> = {};
  /** The texture's width: the widest line yet. */
  private width = 0;
  private head = ROWS - 1;
  private rows = 0;
  private half: Uint16Array = new Uint16Array(0);
  /** The texture's contents (width × ROWS), to carry the history over when it grows. */
  private hist: Uint16Array = new Uint16Array(0);

  /** Give the GL context back (browsers allow only a few at once): a closed pane's. Only once its canvas has left
   * the page: one still there is made into a waterfall again (React's development double mount, or an effect run
   * again), and a canvas's context, once lost, stays lost (getContext returns the lost one). */
  destroy(): void {
    const gl = this.gl;
    setTimeout(() => {
      if (!this.canvas.isConnected) gl.getExtension('WEBGL_lose_context')?.loseContext();
    }, 0);
  }

  constructor(private canvas: HTMLCanvasElement) {
    const gl = canvas.getContext('webgl2', { antialias: false, alpha: false, preserveDrawingBuffer: false });
    if (!gl) throw new Error('WebGL2 is not available');
    this.gl = gl;
    // A lost context (a GPU reset, sleep, or the browser's limit on contexts reached): asked back (the default lets
    // it go for good, leaving the waterfall black while the spectrum, not GL, carries on), and once it is, made
    // again with the history kept here meanwhile.
    canvas.addEventListener('webglcontextlost', (e) => {
      e.preventDefault();
      this.lost = true;
    });
    canvas.addEventListener('webglcontextrestored', () => {
      this.lost = false;
      this.setup();
      this.onRestored?.();
    });
    this.setup();
  }

  /** The programs, buffers and textures, in a new context or one restored (the history, palette and rows given back). */
  private setup(): void {
    const gl = this.gl;
    this.surf = null;
    this.su = {};
    this.u = {};
    const p = program(gl, VS, FS);
    this.prog = p;
    for (const n of ['lines', 'geom', 'pal', 'head', 'rows', 'width', 'dispF0', 'dispHzpp', 'dispWidth', 'rowsShown', 'range', 'nodata', 'rbw', 'lag', 'pxRows'])
      this.u[n] = gl.getUniformLocation(p, n);
    this.none = gl.createVertexArray()!;
    this.quad = gl.createVertexArray()!;
    gl.bindVertexArray(this.quad);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const loc = gl.getAttribLocation(p, 'p');
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);
    const tex = (filter: number) => {
      const t = gl.createTexture()!;
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      return t;
    };
    this.lines = tex(gl.LINEAR);
    if (this.width > 0) gl.texImage2D(gl.TEXTURE_2D, 0, gl.R16F, this.width, ROWS, 0, gl.RED, gl.HALF_FLOAT, this.hist);
    this.geom = tex(gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, 2, ROWS, 0, gl.RGBA, gl.FLOAT, this.geomHist);
    this.pal = tex(gl.LINEAR);
    if (this.palRgba) this.setPalette(this.palRgba);
  }

  /** The context lost and not back yet (for tests and the page: nothing it draws shows meanwhile). */
  get contextLost(): boolean {
    return this.lost;
  }

  setPalette(rgba: Uint8Array): void {
    const gl = this.gl;
    this.palRgba = rgba;
    gl.bindTexture(gl.TEXTURE_2D, this.pal);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
    this.bg = [rgba[0]! / 255, rgba[1]! / 255, rgba[2]! / 255];
  }

  clear(): void {
    this.rows = 0;
    this.pushedAt = 0;
  }

  /** Rows of history it holds (it starts again on a clear). */
  get filled(): number {
    return this.rows;
  }

  /** Add a line (dB per pixel) with its geometry. */
  push(db: Float32Array, firstPxHz: number, hzPerPx: number, rbw: number): void {
    const gl = this.gl;
    const n = db.length;
    if (n > this.width) this.grow(n);
    if (this.half.length !== n) this.half = new Uint16Array(n);
    this.head = (this.head + 1) % ROWS;
    for (let i = 0; i < n; i++) this.half[i] = toHalf(db[i]!);
    this.hist.set(this.half, this.head * this.width);
    gl.bindTexture(gl.TEXTURE_2D, this.lines);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, this.head, n, 1, gl.RED, gl.HALF_FLOAT, this.half);
    const [hi, lo] = split(firstPxHz);
    const nowMs = performance.now();
    if (this.pushedAt) {
      this.rowDt = rowInterval(this.rowDt, nowMs - this.pushedAt, this.lastGap);
      this.lastGap = nowMs - this.pushedAt;
    }
    this.pushedAt = nowMs;
    const at = (nowMs - this.t0) / 1000;
    this.at[this.head] = at;
    const [ahi, alo] = split(at);
    const row = this.geomHist.subarray(this.head * 8, this.head * 8 + 8);
    row.set([hi, lo, hzPerPx, rbw, n, ahi, alo, 0]);
    gl.bindTexture(gl.TEXTURE_2D, this.geom);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, this.head, 2, 1, gl.RGBA, gl.FLOAT, row);
    this.rows = Math.min(this.rows + 1, ROWS);
  }

  /** The texture made wide enough for lines of `n` pixels, the history kept (each row at its own width). */
  private grow(n: number): void {
    const gl = this.gl;
    const w = Math.ceil(n / 256) * 256;
    const hist = new Uint16Array(w * ROWS);
    if (this.width > 0) for (let r = 0; r < ROWS; r++) hist.set(this.hist.subarray(r * this.width, (r + 1) * this.width), r * w);
    this.width = w;
    this.hist = hist;
    gl.bindTexture(gl.TEXTURE_2D, this.lines);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R16F, w, ROWS, 0, gl.RED, gl.HALF_FLOAT, hist);
  }

  /** Draw: the heat map, the 3D view, or both (the 3D view above, the two newest lines meeting in the middle). */
  draw(
    firstPxHz: number,
    hzPerPx: number,
    cssWidth: number,
    range: [number, number],
    nodata: [number, number, number],
    rbw: number,
    surface: Surface | null = null,
  ): void {
    const gl = this.gl;
    const c = this.canvas;
    const dpr = (c.ownerDocument.defaultView ?? window).devicePixelRatio; // (the canvas's window: a pop-out may be on another screen)
    const size = sizeOf(c);
    const w = Math.max(1, Math.round(size.w * dpr));
    const h = Math.max(1, Math.round(size.h * dpr));
    if (c.width !== w || c.height !== h) {
      c.width = w;
      c.height = h;
    }
    const part = W3.wfSplit(surface?.view ?? '2d', size.h);
    const surfPx = Math.min(h, Math.round(part.surf * dpr));
    // (the frequency scale between them, or at the 3D view's foot: drawn over, on the overlay)
    const heatPx = part.heat > 0 ? Math.max(0, h - Math.min(h, Math.round((part.surf + part.ruler) * dpr))) : 0;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.lines);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.geom);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, this.pal);
    const [f0hi, f0lo] = split(firstPxHz);
    if (heatPx > 0) {
      gl.viewport(0, 0, w, heatPx);
      gl.useProgram(this.prog);
      gl.bindVertexArray(this.quad);
      gl.uniform1i(this.u.lines!, 0);
      gl.uniform1i(this.u.geom!, 1);
      gl.uniform1i(this.u.pal!, 2);
      gl.uniform1i(this.u.head!, this.head);
      gl.uniform1i(this.u.rows!, this.rows);
      gl.uniform1f(this.u.width!, this.width || 1);
      gl.uniform2f(this.u.dispF0!, f0hi, f0lo);
      gl.uniform1f(this.u.dispHzpp!, hzPerPx);
      gl.uniform1f(this.u.dispWidth!, cssWidth);
      // One row per CSS pixel.
      gl.uniform1f(this.u.rowsShown!, part.heat);
      gl.uniform1f(this.u.lag!, this.lag(performance.now()));
      gl.uniform1f(this.u.pxRows!, part.heat / heatPx);
      gl.uniform2f(this.u.range!, range[0], range[1]);
      gl.uniform3f(this.u.nodata!, nodata[0], nodata[1], nodata[2]);
      gl.uniform1f(this.u.rbw!, rbw);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }
    if (surfPx > 0 && surface) this.drawSurface(surface, w, h - surfPx, surfPx, f0hi, f0lo, hzPerPx, cssWidth, range, rbw);
    gl.bindVertexArray(null);
  }

  /** The 3D view into the rectangle from (0, y) (GL's, from the bottom) w x hpx device pixels. Its program is made the
   * first time (a view that's never 3D doesn't compile it). */
  private drawSurface(s: Surface, w: number, y: number, hpx: number, f0hi: number, f0lo: number, hzPerPx: number, cssWidth: number, range: [number, number], rbw: number): void {
    const gl = this.gl;
    if (!this.surf) {
      this.surf = program(gl, SVS, SFS);
      for (const n of ['lines', 'geom', 'pal', 'head', 'filled', 'cols', 'width', 'dispF0', 'dispHzpp', 'dispWidth', 'range', 'rbw', 'now', 'spanS', 'ground', 'ridge', 'hpx', 'bg'])
        this.su[n] = gl.getUniformLocation(this.surf, n);
    }
    const u = this.su;
    const [r, g, b] = this.bg;
    gl.viewport(0, y, w, hpx);
    gl.enable(gl.SCISSOR_TEST);
    gl.scissor(0, y, w, hpx);
    gl.clearColor(r, g, b, 1);
    gl.clearDepth(1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.disable(gl.SCISSOR_TEST);
    const at = (age: number) => this.at[(this.head - age + ROWS) % ROWS]!;
    const spanS = Math.max(W3.MIN_DEPTH_S, s.depthS);
    const n = W3.linesWithin(at, this.rows, spanS);
    if (n === 0 || !(range[1] > range[0])) return;
    gl.useProgram(this.surf);
    gl.bindVertexArray(this.none);
    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LESS);
    const cols = W3.surfaceCols(w);
    gl.uniform1i(u.lines!, 0);
    gl.uniform1i(u.geom!, 1);
    gl.uniform1i(u.pal!, 2);
    gl.uniform1i(u.head!, this.head);
    gl.uniform1i(u.filled!, this.rows);
    gl.uniform1i(u.cols!, cols);
    gl.uniform1f(u.width!, this.width || 1);
    gl.uniform2f(u.dispF0!, f0hi, f0lo);
    gl.uniform1f(u.dispHzpp!, hzPerPx);
    gl.uniform1f(u.dispWidth!, cssWidth);
    gl.uniform2f(u.range!, range[0], range[1]);
    gl.uniform1f(u.rbw!, rbw);
    gl.uniform2fv(u.now!, split(at(0)));
    gl.uniform1f(u.spanS!, spanS);
    gl.uniform1f(u.ground!, s.ground);
    gl.uniform1f(u.ridge!, s.ridge);
    gl.uniform1f(u.hpx!, hpx);
    gl.uniform3f(u.bg!, r, g, b);
    // (newest first: the nearest lines go down first and the depth test spares what they hide)
    gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 2 * cols, n);
    gl.disable(gl.DEPTH_TEST);
  }
}

function program(gl: WebGL2RenderingContext, vs: string, fs: string): WebGLProgram {
  const sh = (type: number, src: string) => {
    const s = gl.createShader(type)!;
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader');
    return s;
  };
  const p = gl.createProgram()!;
  gl.attachShader(p, sh(gl.VERTEX_SHADER, vs));
  gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs));
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? 'link');
  return p;
}

const f32 = new Float32Array(1);
const u32 = new Uint32Array(f32.buffer);
function toHalf(v: number): number {
  f32[0] = v;
  const x = u32[0]!;
  const sign = (x >>> 16) & 0x8000;
  const exp = ((x >>> 23) & 0xff) - 127 + 15;
  if (exp >= 31) return sign | 0x7bff;
  if (exp <= 0) return sign;
  return sign | (exp << 10) | ((x >>> 13) & 0x3ff);
}
