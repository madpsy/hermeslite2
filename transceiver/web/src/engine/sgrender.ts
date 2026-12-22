// The spectrogram's heat map on the GPU: the ring (a row a second, the hour) is one 8-bit texture, the view's seconds
// and frequencies are mapped to it per pixel, and a pixel that covers several seconds reduces them as its statistic
// should (the strongest for peak, the mean power otherwise), so a burst held in one second still shows at the hour's
// view. Seconds with no data are drawn hatched, not black: a gap, not silence. Only the rows changed since the last
// frame are uploaded.

import type { Ring, View } from './spectrogram';
import { ROWS } from './spectrogram';

const VS = `#version 300 es
in vec2 p;
void main() { gl_Position = vec4(p, 0.0, 1.0); }`;

const FS = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
uniform sampler2D tex;
uniform sampler2D pal;
uniform vec2 size;
uniform float t0;      // the view's seconds, from the ring's newest (0 its newest second's start)
uniform float t1;
uniform float f0;
uniform float f1;
uniform float colF0;   // the first column's low edge, Hz, and a column's width
uniform float colHz;
uniform int cols;
uniform int nslot;     // the newest second's slot
uniform float dbMin;
uniform float dbStep;
uniform float lo;
uniform float hi;
uniform int peak;
uniform vec3 bg;
uniform float dpr;
out vec4 o;
const float LN10_10 = 0.23025851;
void main() {
  vec2 q = gl_FragCoord.xy;
  float f = mix(f0, f1, q.x / size.x);
  int col = int(floor((f - colF0) / colHz));
  float a = t0 + (q.y - 0.5) / size.y * (t1 - t0);
  float b = t0 + (q.y + 0.5) / size.y * (t1 - t0);
  int s0 = int(floor(a));
  int s1 = max(s0 + 1, int(ceil(b)));
  int n = min(s1 - s0, 48);
  float stride = float(s1 - s0) / float(n);
  float top = 0.0;
  float sum = 0.0;
  float cnt = 0.0;
  if (col >= 0 && col < cols) {
    for (int k = 0; k < 48; k++) {
      if (k >= n) break;
      int s = s0 + int(floor(float(k) * stride));
      if (s > 0 || s <= -${ROWS}) continue;
      int slot = (nslot + s + ${ROWS}) % ${ROWS};
      float c = floor(texelFetch(tex, ivec2(col, slot), 0).r * 255.0 + 0.5);
      if (c < 1.0) continue;
      top = max(top, c);
      sum += exp((c - 1.0) * dbStep * LN10_10);
      cnt += 1.0;
    }
  }
  if (cnt < 1.0) {
    // (no data: hatched, 1 px lines 6 px apart)
    float h = mod(floor((q.x + q.y) / dpr), 6.0);
    o = vec4(bg + (h < 1.0 ? vec3(0.035) : vec3(0.0)), 1.0);
    return;
  }
  float code = peak == 1 ? top : 1.0 + log(sum / cnt) / (dbStep * LN10_10);
  float db = dbMin + (code - 1.0) * dbStep;
  float t = clamp((db - lo) / max(1.0, hi - lo), 0.0, 1.0);
  o = vec4(texture(pal, vec2(t, 0.5)).rgb, 1.0);
}`;

export interface DrawParams {
  view: View;
  ring: Ring | null;
  lo: number;
  hi: number;
  /** Device pixels. */
  w: number;
  h: number;
  dpr: number;
  bg: [number, number, number];
}

export class SgRender {
  private gl: WebGL2RenderingContext;
  private prog: WebGLProgram;
  private tex: WebGLTexture;
  private pal: WebGLTexture;
  private u: Record<string, WebGLUniformLocation | null> = {};
  /** The ring the texture holds, and its width. */
  private of: Ring | null = null;
  private cols = 0;
  /** The ring's write count at the last upload. */
  private seen = 0;

  constructor(readonly canvas: HTMLCanvasElement) {
    const gl = canvas.getContext('webgl2', { antialias: false, preserveDrawingBuffer: true });
    if (!gl) throw new Error('no WebGL2');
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
    for (const n of ['tex', 'pal', 'size', 't0', 't1', 'f0', 'f1', 'colF0', 'colHz', 'cols', 'nslot', 'dbMin', 'dbStep', 'lo', 'hi', 'peak', 'bg', 'dpr']) this.u[n] = gl.getUniformLocation(p, n);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const loc = gl.getAttribLocation(p, 'p');
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
    this.tex = gl.createTexture()!;
    this.pal = gl.createTexture()!;
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  }

  setPalette(rgba: Uint8Array): void {
    const gl = this.gl;
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.pal);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  }

  /** The ring's rows changed since the last frame, into the texture (all of it for a new ring). */
  private upload(r: Ring): void {
    const gl = this.gl;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    const cols = r.geo.cols;
    const changed = r === this.of && cols === this.cols ? r.changed(this.seen) : 'all';
    this.seen = r.writes;
    if (changed === 'all') {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, cols, ROWS, 0, gl.RED, gl.UNSIGNED_BYTE, r.data);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      this.of = r;
      this.cols = cols;
      return;
    }
    // (runs of neighbouring slots in one upload each)
    const slots = changed;
    let i = 0;
    while (i < slots.length) {
      let j = i;
      while (j + 1 < slots.length && slots[j + 1] === slots[j]! + 1) j++;
      const a = slots[i]!;
      const n = slots[j]! - a + 1;
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, a, cols, n, gl.RED, gl.UNSIGNED_BYTE, r.data.subarray(a * cols, (a + n) * cols));
      i = j + 1;
    }
  }

  draw(d: DrawParams): void {
    const gl = this.gl;
    if (this.canvas.width !== d.w || this.canvas.height !== d.h) {
      this.canvas.width = d.w;
      this.canvas.height = d.h;
    }
    gl.viewport(0, 0, d.w, d.h);
    gl.useProgram(this.prog);
    const r = d.ring;
    if (r && r.newest !== null) this.upload(r);
    const newest = r?.newest ?? 0;
    const g = r?.geo;
    const u = this.u;
    gl.uniform1i(u.tex!, 0);
    gl.uniform1i(u.pal!, 1);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.pal);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.uniform2f(u.size!, d.w, d.h);
    gl.uniform1f(u.t0!, d.view.t0 - newest);
    gl.uniform1f(u.t1!, d.view.t1 - newest);
    gl.uniform1f(u.f0!, d.view.f0);
    gl.uniform1f(u.f1!, d.view.f1);
    gl.uniform1f(u.colF0!, g ? (g.firstBin - 0.5) * g.binHz : 0);
    gl.uniform1f(u.colHz!, g ? g.bpc * g.binHz : 1);
    gl.uniform1i(u.cols!, g && r?.newest !== null ? g.cols : 0);
    gl.uniform1i(u.nslot!, ((newest % ROWS) + ROWS) % ROWS);
    gl.uniform1f(u.dbMin!, g?.dbMin ?? -155);
    gl.uniform1f(u.dbStep!, g?.dbStep ?? 0.5);
    gl.uniform1f(u.lo!, d.lo);
    gl.uniform1f(u.hi!, d.hi);
    gl.uniform1i(u.peak!, g?.stat === 1 ? 1 : 0);
    gl.uniform3f(u.bg!, ...d.bg);
    gl.uniform1f(u.dpr!, d.dpr);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  dispose(): void {
    const gl = this.gl;
    gl.deleteTexture(this.tex);
    gl.deleteTexture(this.pal);
    gl.deleteProgram(this.prog);
    gl.getExtension('WEBGL_lose_context')?.loseContext();
  }
}
