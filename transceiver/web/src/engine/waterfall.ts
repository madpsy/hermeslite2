// The waterfall: a ring of past lines in a float texture, each row with its own frequency geometry and width, so
// panning, zooming and resizing redraw the history at the new geometry at once (the server's lines catch up within a
// line period). The texture is as wide as the widest line yet; when a wider one comes it grows, the history copied
// over (a copy is kept here for that), so a resize never loses it.

import { sizeOf } from './elsize';

const ROWS = 1024;

const VS = `#version 300 es
in vec2 p;
out vec2 v;
void main() { v = p * 0.5 + 0.5; gl_Position = vec4(p, 0.0, 1.0); }`;

const FS = `#version 300 es
precision highp float;
precision highp int;
in vec2 v;
out vec4 o;
uniform sampler2D lines;   // R16F, width x ROWS: dB
uniform sampler2D geom;    // RGBA32F, 2 x ROWS: first-pixel Hz (hi, lo), Hz per pixel, RBW (0: empty); the row's width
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
void main() {
  float yFromTop = (1.0 - v.y) * rowsShown;
  int age = int(floor(yFromTop));
  if (age >= rows) { o = vec4(nodata, 1.0); return; }
  int row = (head - age + ${ROWS}) % ${ROWS};
  vec4 g = texelFetch(geom, ivec2(0, row), 0);
  if (g.w <= 0.0) { o = vec4(nodata, 1.0); return; }
  float x = v.x * dispWidth - 0.5;
  float d = (dispF0.x - g.x) + (dispF0.y - g.y) + x * dispHzpp;
  float u = d / g.z;
  float rw = texelFetch(geom, ivec2(1, row), 0).x;
  if (u < -0.5 || u > rw - 0.5) { o = vec4(nodata, 1.0); return; }
  u = clamp(u, 0.0, rw - 1.0);
  float db = texture(lines, vec2((u + 0.5) / width, (float(row) + 0.5) / ${ROWS}.0)).r + 10.0 * log(rbw / g.w) / log(10.0);
  float t = clamp((db - range.x) / (range.y - range.x), 0.0, 1.0);
  o = vec4(texture(pal, vec2(t * (255.0 / 256.0) + 0.5 / 256.0, 0.5)).rgb, 1.0);
}`;

function split(f: number): [number, number] {
  const hi = Math.fround(f);
  return [hi, f - hi];
}

export class Waterfall {
  private gl: WebGL2RenderingContext;
  private prog: WebGLProgram;
  private lines: WebGLTexture;
  private geom: WebGLTexture;
  private pal: WebGLTexture;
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
    const sh = (type: number, src: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader');
      return s;
    };
    const p = gl.createProgram()!;
    gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? 'link');
    this.prog = p;
    for (const n of ['lines', 'geom', 'pal', 'head', 'rows', 'width', 'dispF0', 'dispHzpp', 'dispWidth', 'rowsShown', 'range', 'nodata', 'rbw'])
      this.u[n] = gl.getUniformLocation(p, n);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const loc = gl.getAttribLocation(p, 'p');
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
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
    this.geom = tex(gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, 2, ROWS, 0, gl.RGBA, gl.FLOAT, new Float32Array(2 * ROWS * 4));
    this.pal = tex(gl.LINEAR);
  }

  setPalette(rgba: Uint8Array): void {
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, this.pal);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
  }

  clear(): void {
    this.rows = 0;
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
    gl.bindTexture(gl.TEXTURE_2D, this.geom);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, this.head, 2, 1, gl.RGBA, gl.FLOAT, new Float32Array([hi, lo, hzPerPx, rbw, n, 0, 0, 0]));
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

  draw(
    firstPxHz: number,
    hzPerPx: number,
    cssWidth: number,
    range: [number, number],
    nodata: [number, number, number],
    rbw: number,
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
    gl.viewport(0, 0, w, h);
    gl.useProgram(this.prog);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.lines);
    gl.uniform1i(this.u.lines!, 0);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.geom);
    gl.uniform1i(this.u.geom!, 1);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, this.pal);
    gl.uniform1i(this.u.pal!, 2);
    gl.uniform1i(this.u.head!, this.head);
    gl.uniform1i(this.u.rows!, this.rows);
    gl.uniform1f(this.u.width!, this.width || 1);
    gl.uniform2fv(this.u.dispF0!, split(firstPxHz));
    gl.uniform1f(this.u.dispHzpp!, hzPerPx);
    gl.uniform1f(this.u.dispWidth!, cssWidth);
    // One row per CSS pixel.
    gl.uniform1f(this.u.rowsShown!, size.h);
    gl.uniform2f(this.u.range!, range[0], range[1]);
    gl.uniform3f(this.u.nodata!, nodata[0], nodata[1], nodata[2]);
    gl.uniform1f(this.u.rbw!, rbw);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }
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
