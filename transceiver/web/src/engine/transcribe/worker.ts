// The speech recogniser's worker, ported from the receiver project's speech-to-text (its wasm/worker.entry.js): its Whisper session
// (public/whisper/) and the queue in front of it. The page's side is wasm.ts.
//
// A control message purges the audio queued ahead of it (after a retune or a stop it isn't worth the work), and with
// more than MAX_BACKLOG waiting the oldest goes, back to KEEP_BACKLOG, the session told once. A decode can't be interrupted:
// while one runs no message is even delivered. So every message carries an epoch, raised by the page at each start,
// reset and stop, every line going back carries its message's, and the page drops the ones from before its latest.
//
//   in:  {type: 'init', builds: [{moduleUrl, wasmUrl, threads}], verbose}     the module's builds: the first that loads
//        {type: 'call', id, op: 'languages'} | {type: 'call', id, op: 'load', model?: ArrayBuffer, vad?: ArrayBuffer}
//        {type: 'start', epoch, json} | {type: 'audio', epoch, pcm: Int16Array, 16 kHz mono}
//        {type: 'reset', epoch} | {type: 'stop', epoch}
//   out: {type: 'reply', id, ok, value | error} | {type: 'line', epoch, line} | {type: 'note', text}
//        {type: 'failed', message}     the module couldn't be loaded
//
// A classic worker, not a module one (the recogniser's script is loaded with importScripts): so no imports or exports.

(() => {
  interface Module {
    HEAPU8: Uint8Array;
    HEAPF32: Float32Array;
    _malloc(n: number): number;
    _free(p: number): void;
    _stt_init(verbose: number): void;
    _stt_threads?(n: number): void;
    _stt_languages(): number;
    _stt_load_vad(p: number, n: number): number;
    _stt_load_model(p: number, n: number): number;
    _stt_multilingual(): number;
    _stt_audio(p: number, n: number, gap: number): void;
    _stt_interim(): void;
    _stt_reset(): void;
    _stt_stop(): void;
    ccall(name: string, ret: string, types: string[], args: unknown[]): unknown;
    UTF8ToString(p: number): string;
  }
  interface Build {
    moduleUrl: string;
    wasmUrl: string;
    threads: number;
  }
  type Msg =
    | { type: 'init'; builds: Build[]; verbose?: boolean }
    | { type: 'call'; id: number; op: string; model?: ArrayBuffer; vad?: ArrayBuffer; epoch?: number }
    | { type: 'start'; epoch: number; json: string }
    | { type: 'audio'; epoch: number; pcm: Int16Array; gap?: boolean }
    | { type: 'reset' | 'stop'; epoch: number };
  type Item = Exclude<Msg, { type: 'init' }>;
  type AudioItem = Extract<Msg, { type: 'audio' }>;
  const scope = self as unknown as {
    postMessage(m: unknown): void;
    importScripts(url: string): void;
    onmessage: ((e: { data: Msg }) => void) | null;
    WhisperStt(o: object): Promise<Module>;
  };

  const RATE = 16000;
  // (The receiver project's is 10 s, which one long utterance's last reading can take on a busy computer. An utterance is 20 s at
  // most and may take as long to read, and what waits isn't lost, only later: with this much allowed, it catches up.)
  const MAX_BACKLOG = RATE * 30;
  const KEEP_BACKLOG = RATE * 3;

  let M: Module | null = null;
  let ready: Promise<void> | null = null;
  let verbose = false;
  const q: Item[] = [];
  let queued = 0; // samples of audio in q
  let current = 0; // the epoch of the message being handled
  let session: number | null = null; // the last start's session, for the falling-behind note
  let warned = false;
  let scheduled = false;
  let heap = 0;
  let heapSamples = 0;

  const post = (m: unknown) => scope.postMessage(m);
  const says = (e: unknown) => (e as Error | null)?.message || String(e);

  // (a yield with no delay: a timer's is at least 4 ms, and between items is where the page's messages get in)
  const channel = new MessageChannel();
  channel.port1.onmessage = () => {
    scheduled = false;
    pump();
  };
  function schedule(): void {
    if (scheduled) return;
    scheduled = true;
    channel.port2.postMessage(0);
  }

  async function build(b: Build): Promise<Module> {
    scope.importScripts(b.moduleUrl);
    const mod = await scope.WhisperStt({
      // (the .wasm beside the script, at the page's version)
      locateFile: (f: string) => (f.endsWith('.wasm') ? b.wasmUrl : f),
      onLine: (line: string) => post({ type: 'line', epoch: current, line }),
      onNote: (text: string) => {
        if (verbose) post({ type: 'note', text });
      },
      backlog: () => queued,
      // (its threads' workers run the same script)
      ...(b.threads > 1 ? { sttThreads: b.threads, mainScriptUrlOrBlob: b.moduleUrl } : {}),
    });
    mod._stt_threads?.(b.threads);
    mod._stt_init(verbose ? 1 : 0);
    return mod;
  }

  function init(m: Extract<Msg, { type: 'init' }>): void {
    verbose = !!m.verbose;
    ready = (async () => {
      let why: unknown = new Error('no build of it');
      for (const b of m.builds) {
        try {
          M = await build(b);
          return;
        } catch (e) {
          why = e;
        }
      }
      throw why;
    })();
    ready.catch((e: unknown) => post({ type: 'failed', message: says(e) }));
  }

  function loadInto(mod: Module, fn: (p: number, n: number) => number, buf: ArrayBuffer): boolean {
    const bytes = new Uint8Array(buf);
    const p = mod._malloc(bytes.length);
    if (!p) return false;
    mod.HEAPU8.set(bytes, p);
    const rc = fn(p, bytes.length);
    mod._free(p);
    return rc === 0;
  }

  function call(mod: Module, m: Extract<Msg, { type: 'call' }>): unknown {
    if (m.op === 'languages') return JSON.parse(mod.UTF8ToString(mod._stt_languages()));
    if (m.op === 'load') {
      if (m.vad && !loadInto(mod, mod._stt_load_vad, m.vad)) throw new Error('The voice-activity model could not be loaded.');
      if (m.model && !loadInto(mod, mod._stt_load_model, m.model)) throw new Error('The speech model could not be loaded.');
      return { multilingual: mod._stt_multilingual() === 1 };
    }
    throw new Error(`unknown call ${m.op}`);
  }

  function purgeAudio(): void {
    for (let i = q.length - 1; i >= 0; i--) if (q[i]!.type === 'audio') q.splice(i, 1);
    queued = 0;
  }

  // Behind: the oldest audio goes, and the first left says so, so the session finishes what it was hearing rather than
  // joining it to this.
  function shed(): void {
    let dropped = 0;
    while (queued > KEEP_BACKLOG) {
      const i = q.findIndex((x) => x.type === 'audio');
      if (i < 0) break;
      const n = (q[i] as AudioItem).pcm.length;
      queued -= n;
      dropped += n;
      q.splice(i, 1);
    }
    const first = q.find((x): x is AudioItem => x.type === 'audio');
    if (first) first.gap = true;
    if (!warned && session !== null) {
      warned = true;
      post({
        type: 'line',
        epoch: current,
        line: JSON.stringify({
          type: 'error',
          session,
          code: 'falling-behind',
          message: `Transcription is falling behind the audio; ${(dropped / RATE).toFixed(1)} s of it was skipped. The Tiny model would keep up more easily.`,
          fatal: false,
        }),
      });
    }
  }

  function audio(mod: Module, item: AudioItem): void {
    const n = item.pcm.length;
    if (n > heapSamples) {
      if (heap) mod._free(heap);
      heap = mod._malloc(n * 4);
      heapSamples = n;
    }
    const f = new Float32Array(mod.HEAPF32.buffer, heap, n);
    for (let i = 0; i < n; i++) f[i] = item.pcm[i]! / 32768;
    mod._stt_audio(heap, n, item.gap ? 1 : 0);
  }

  function handle(mod: Module, item: Item): void {
    current = item.epoch ?? current;
    switch (item.type) {
      case 'start':
        try {
          session = (JSON.parse(item.json) as { session: number }).session;
        } catch {
          session = null;
        }
        warned = false;
        mod.ccall('stt_start', 'number', ['string'], [item.json]);
        break;
      case 'audio':
        audio(mod, item);
        break;
      case 'reset':
        mod._stt_reset();
        break;
      case 'stop':
        mod._stt_stop();
        break;
      case 'call':
        try {
          post({ type: 'reply', id: item.id, ok: true, value: call(mod, item) });
        } catch (e) {
          post({ type: 'reply', id: item.id, ok: false, error: says(e) });
        }
        break;
    }
  }

  function pump(): void {
    if (!M) return;
    const item = q.shift();
    if (item) {
      if (item.type === 'audio') queued -= item.pcm.length;
      handle(M, item);
    }
    if (q.length) schedule();
    // Caught up: the moment for an interim, if one is due.
    else M._stt_interim();
  }

  scope.onmessage = (e) => {
    const m = e.data;
    if (!m) return;
    if (m.type === 'init') {
      init(m);
      return;
    }
    if (m.type === 'audio') {
      if (!ArrayBuffer.isView(m.pcm) || m.pcm.BYTES_PER_ELEMENT !== 2 || !m.pcm.length) return;
      q.push(m);
      queued += m.pcm.length;
      if (queued > MAX_BACKLOG) shed();
    } else if (m.type === 'start' || m.type === 'reset' || m.type === 'stop') {
      purgeAudio();
      q.push(m);
    } else if (m.type === 'call') {
      q.push(m);
    } else {
      return;
    }
    if (ready) ready.then(schedule, () => {});
  };
})();
