// Every setting is remembered: this test fails when one isn't, including ones added later.
//
//  1. Each module that keeps settings round-trips a value with every field away from its default.
//  2. No code keeps anything in storage except those modules (a new setting kept some other way fails here).
//  3. Every piece of component state (useState in ui/) and every field of the store is accounted for: kept (and
//     loaded from where it's kept), or not a setting, with the reason. Something new fails until it's one of those.
// The single-value settings are tested in engine/prefs.test.ts, the receivers in engine/kept.test.ts and the
// transmitter in engine/txkept.test.ts, each by enumerating what they hold.

import { beforeEach, describe, expect, it, vi } from 'vitest';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
  clear: () => mem.clear(),
  key: (i: number) => [...mem.keys()][i] ?? null,
  get length() {
    return mem.size;
  },
});
beforeEach(() => mem.clear());

/** The source, as text, by path from src/ (e.g. "ui/App.tsx"). */
const FILES: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>(['./**/*.ts', './**/*.tsx'], { query: '?raw', import: 'default', eager: true })).map(([k, v]) => [k.slice(2), v]),
);
const read = (f: string) => {
  const s = FILES[f];
  if (s === undefined) throw new Error(`no such file: ${f}`);
  return s;
};

/** A value with every field different from the defaults, and the defaults: each field is checked to differ. */
function allDiffer(sample: object, defaults: object, what: string) {
  for (const k of Object.keys(defaults)) {
    expect((sample as Record<string, unknown>)[k], `${what}.${k}: the sample must differ from the default`).not.toEqual((defaults as Record<string, unknown>)[k]);
  }
}

// 1. The modules that keep a structure of settings, each round-tripped here or in its own tests (named).
// (`test`: its own test file, which must call these to save and load)
const MODULES: Record<string, { test: string; calls: string[] } | { roundTrip: () => Promise<void> }> = {
  'engine/prefs.ts': { test: 'engine/prefs.test.ts', calls: ['P.put(', 'P.get('] },
  'engine/rade/heard.ts': { test: 'engine/rade/heard.test.ts', calls: ['H.saveHeard(', 'H.loadHeard('] },
  'engine/kept.ts': { test: 'engine/kept.test.ts', calls: ['S.save(', 'S.load('] },
  'engine/txkept.ts': { test: 'engine/txkept.test.ts', calls: ['K.save(', 'K.load('] },
  'engine/bandplan.ts': { test: 'engine/bandplan.test.ts', calls: ['bp.save(', 'bp.load('] },
  'engine/keys.ts': { test: 'engine/keys.test.ts', calls: ['K.save(', 'K.load('] },
  'engine/panes.ts': { test: 'engine/panes.test.ts', calls: ['panes.saveLayout(', 'panes.loadLayout('] },
  'engine/repeater.ts': { test: 'engine/repeater.test.ts', calls: ['R.save(', 'R.load('] },
  'engine/txprofiles.ts': { test: 'engine/txprofiles.test.ts', calls: ['P.save(', 'P.load('] },
  'engine/driveband.ts': { test: 'engine/driveband.test.ts', calls: ['DB.save(', 'DB.load('] },
  'engine/dock.ts': { test: 'engine/dock.test.ts', calls: ['save(s, l)', 'load(s)'] },
  'engine/monitors.ts': { test: 'engine/monitors.test.ts', calls: ['mon.save(', 'mon.load('] },
  'engine/skim/settings.ts': { test: 'engine/skim/skim.test.ts', calls: ['S.save(', 'S.load('] },
  'engine/skim/stats.ts': { test: 'engine/skim/skim.test.ts', calls: ['F.save(', 'F.load('] },
  'engine/memories.ts': { test: 'engine/memories.test.ts', calls: ['save(s, ', 'load(s)'] },
  'engine/nets.ts': { test: 'engine/nets.test.ts', calls: ['N.save(s, ', 'N.load(s)'] },
  'engine/candidates.ts': { test: 'engine/candidates.test.ts', calls: ['C.reload(', 'C.sentOver('] },
  'engine/bandstack.ts': {
    roundTrip: async () => {
      const B = await import('./engine/bandstack');
      expect(B.load()).toEqual({});
      const s = {
        '20m': {
          regs: [
            { hz: 14_025_000, mode: 3, lowHz: -250, highHz: 250 },
            { hz: 14_230_000, mode: 2, lowHz: 100, highHz: 2800 },
          ],
          i: 1,
        },
      };
      B.save(s);
      expect(B.load()).toEqual(s);
    },
  },
  'engine/controllers.ts': {
    roundTrip: async () => {
      const C = await import('./engine/controllers');
      const d = C.load();
      const s = {
        midi: true,
        bindings: [{ input: 'midi:dev:cc7', name: 'Knob 7', kind: 'knob', fn: 'audio.volume', map: { m: 'adjust', step: 0.05 }, layer: 1, led: { when: 'value' } }],
        meters: [{ to: 'midi:dev:cc20', name: 'VU', what: 'smeter', segments: 8 }],
      } as unknown as ReturnType<typeof C.load>;
      allDiffer(s, d, 'controllers');
      C.save(s);
      expect(C.load()).toEqual(s);
    },
  },
  'engine/ecoder.ts': { test: 'engine/ecoder.test.ts', calls: ['E.save(', 'E.load('] },
  'engine/rc28.ts': {
    roundTrip: async () => {
      const R = await import('./engine/rc28');
      const d = R.load();
      const s = { ...d, dial: { fn: 'rx.rit', map: { m: 'adjust' } }, invert: true, ptt: 'toggle', f1: null, f1Hold: { fn: 'mute', map: { m: 'toggle' } }, f2: { fn: 'nr', map: { m: 'toggle' } }, f2Hold: null, f1Led: 'tx', f2Led: 'vox', link: 'on', holdFlash: false } as ReturnType<typeof R.load>;
      allDiffer(s, d, 'rc28');
      R.save(s);
      expect(R.load()).toEqual(s);
    },
  },
  'engine/tm2display.ts': {
    roundTrip: async () => {
      const D = await import('./engine/tm2display');
      const d = D.load();
      const s: ReturnType<typeof D.load> = {
        rx: 'cyan',
        tx: 'magenta',
        warn: 'red',
        tune: 'white',
        contrast: 40,
        readout: 'snr',
        swrWarn: 3,
        dimWhenDown: false,
        accel: 'strong',
        clickOnHold: false,
        e1: ['drv'],
        e2: ['wpm', 'vox'],
        dial: { fn: 'rx.rit', map: { m: 'adjust' } },
        invert: true,
        main: null,
        mainHold: { fn: 'mute', map: { m: 'toggle' } },
        f: [null, null, null, null, null, { fn: 'tx.ptt', map: { m: 'hold' } }],
        fHold: [{ fn: 'nr', map: { m: 'toggle' } }, null, null, null, null, null],
        e1Hold: null,
        e2Hold: { fn: 'split', map: { m: 'toggle' } },
      };
      allDiffer(s, d, 'tm2');
      D.save(s);
      expect(D.load()).toEqual(s);
    },
  },
  'engine/cwmem.ts': {
    roundTrip: async () => {
      const M = await import('./engine/cwmem');
      const d = M.load();
      const s = { list: d.list.map((m, i) => ({ label: `L${i}`, text: `TEXT ${i}`, key: `F${i + 1}` })), nr: 42, rst: '579', cut: !d.cut };
      allDiffer(s, d, 'cwmem');
      M.save(s);
      expect(M.load()).toEqual(s);
    },
  },
  'engine/ftqso.ts': {
    roundTrip: async () => {
      const F = await import('./engine/ftqso');
      const d = F.loadSettings();
      const s: typeof d = {
        seq: {
          autoSeq: !d.seq.autoSeq,
          respondCQ: 'CQ: Min dB',
          quickCall: !d.seq.quickCall,
          disableTxOn73: !d.seq.disableTxOn73,
          forceCallFirst: !d.seq.forceCallFirst,
          promptToLog: !d.seq.promptToLog,
          autoLog: !d.seq.autoLog,
          contestingOnly: !d.seq.contestingOnly,
          clearDXcall: !d.seq.clearDXcall,
          clearDXgrid: !d.seq.clearDXgrid,
          watchdogMin: 15,
          operatorMin: 60,
          maxCalls: 8,
          afterMaxCalls: 'stop',
      answerOthers: false,
      afterQso: 'stop',
      logOnRrr: !d.seq.logOnRrr,
      skip73: true,
      hunt: false,
      dxCalls: 8,
      huntAgainMin: 30,
      skipHome: false,
      huntBy: 'only',
      huntNeed: 'dxcc',
      huntCountries: 'Japan|Brazil',
      huntContinents: 'AS',
      huntWho: 'free',
      huntCalls: 4,
      flip: 'every',
      flipAfter: 10,
      flipStay: 8,
      huntPriority: 'grid,cont',
      qrzGrids: false,
      ignoreAfter: 5,
      ignoreWithinMin: 180,
      ignoreForMin: 360,
          holdTxFreq: !d.seq.holdTxFreq,
          waitFeatures: !d.seq.waitFeatures,
          specOp: 'FIELD_DAY',
          tx1Enabled: !d.seq.tx1Enabled,
          sendRR73: !d.seq.sendRR73,
          alternateBindings: !d.seq.alternateBindings,
          fdExchange: '2B WMA',
          rttyExchange: 'NY',
          serial: 7,
          myGrid6: 'EN37ab',
        },
        txFreq: 1234,
        rxFreq: 987,
        txFirst: !d.txFirst,
        levelDb: -6,
        clearTx: !d.clearTx,
      };
      allDiffer(s, d, 'ftTx');
      allDiffer(s.seq, d.seq, 'ftTx.seq');
      F.saveSettings(s);
      expect(F.loadSettings()).toEqual(s);
    },
  },
  'engine/wsprtx.ts': {
    roundTrip: async () => {
      const W = await import('./engine/wsprtx');
      const d = W.loadSettings();
      const table = d.hopTable.map((r, i) => r.map((_, j) => (i + j) % 3 === 0));
      const s: typeof d = {
        txPct: 33,
        txFreq: 1420,
        dbm: 23,
        autoPower: !d.autoPower,
        measured: { '20 m': { w: 0.99, at: 1765390000000, db: -6 }, '40 m': { w: 4.2, at: 1765390120000 } },
        preferType1: !d.preferType1,
        levelDb: -4,
        hopping: !d.hopping,
        hopTable: table,
        grayMin: 45,
      };
      allDiffer(s, d, 'wsprTx');
      W.saveSettings(s);
      expect(W.loadSettings()).toEqual(s);
    },
  },
  'engine/qsolog.ts': { test: 'engine/qsolog.test.ts', calls: ['L.loadOld(', 'L.clearOld('] },
  'engine/devices.ts': {
    roundTrip: async () => {
      const D = await import('./engine/devices');
      const d = D.load();
      const s = { input: 'mic-2', output: 'speaker-3' };
      allDiffer(s, d, 'devices');
      D.save(s);
      expect(D.load()).toEqual(s);
    },
  },
  'engine/keyer.ts': {
    roundTrip: async () => {
      const K = await import('./engine/keyer');
      const d = K.loadSettings();
      const s = { mode: d.mode === 'iambicA' ? 'iambicB' : 'iambicA', weight: d.weight === 60 ? 40 : 60, reverse: !d.reverse, autoSpace: !d.autoSpace, ctrlPaddles: !d.ctrlPaddles } as typeof d;
      allDiffer(s, d, 'keyer');
      K.saveSettings(s);
      expect(K.loadSettings()).toEqual(s);
    },
  },
  'engine/spots.ts': {
    roundTrip: async () => {
      const S = await import('./engine/spots');
      const d = S.loadCfg();
      const s = {
        cluster: !d.cluster,
        host: 'dx.example.net:7300',
        pota: !d.pota,
        psk: !d.psk,
        tci: !d.tci,
        labels: !d.labels,
        rbn: !d.rbn,
        rbnHost: 'rbn.example.net:7000',
        rbnRate: 25,
        clusterStartup: 'set/name Ann',
        rbnStartup: 'set/skimmer',
        worked: !d.worked,
        workedColours: { dxcc: '#010203', band: '#040506', mode: '#070809', worked: '#0a0b0c' },
        eibi: !d.eibi,
        freedv: !d.freedv,
        voice: !d.voice,
        sig: { qrm: true, lifetimeS: 120, voiceLifetimeS: 240, qrmGateS: 10, minSnrDb: 12, phoneOnly: false, colours: { voice: '#112233', qrm: '#445566' }, snap: true, smart: true, smartOpacity: 50, smartDelayS: 5, smartMatchHz: 2000 },
      };
      allDiffer(s, d, 'spot settings');
      S.saveCfg(s);
      expect(S.loadCfg()).toEqual(s);
    },
  },
  'engine/tuning.ts': {
    roundTrip: async () => {
      const T = await import('./engine/tuning');
      const d = T.loadSteps();
      const pick = (v: number) => T.STEPS.find((x) => x !== v)!;
      const s = Object.fromEntries(Object.entries(d).map(([k, v]) => [k, pick(v)])) as typeof d;
      allDiffer(s, d, 'tuning steps');
      T.saveSteps(s);
      expect(T.loadSteps()).toEqual(s);
    },
  },
  'engine/station.ts': {
    roundTrip: async () => {
      const S = await import('./engine/station');
      const d = S.loadStation();
      const s = { call: 'M9PSY/P', locator: 'IO75tv' };
      allDiffer(s, d, 'station');
      S.saveStation(s);
      expect(S.loadStation()).toEqual(s);
    },
  },
  'engine/reporting.ts': {
    roundTrip: async () => {
      const R = await import('./engine/reporting');
      const d = R.loadSettings();
      const s = { psk: false, wsprnet: false, freedv: false };
      allDiffer(s, d, 'reporting');
      R.saveSettings(s);
      expect(R.loadSettings()).toEqual(s);
    },
  },
};

/** Storage that isn't a setting. */
const NOT_SETTINGS: Record<string, string> = {
  'wire/socket.ts': 'the session id the server gave this browser',
};

function sources(): string[] {
  return Object.keys(FILES).filter((f) => !/\.test\.tsx?$/.test(f) && !f.startsWith('test/') && !f.includes('/gen/'));
}

describe('every setting is remembered', () => {
  it.each(Object.entries(MODULES))('%s keeps what it is given', async (file, how) => {
    if ('test' in how) {
      const t = read(how.test);
      for (const c of how.calls) expect(t, `${how.test} must save and load what ${file} keeps (${c})`).toContain(c);
    } else await how.roundTrip();
  });

  it('nothing is kept in storage except by those modules', () => {
    const direct = sources().filter((f) => /localStorage\.(getItem|setItem|removeItem)\(/.test(read(f)));
    for (const f of direct) {
      expect(f in MODULES || f in NOT_SETTINGS, `${f} keeps something in storage itself: use engine/prefs.ts (a single value), or a module listed in persist.test.ts with a round-trip test`).toBe(
        true,
      );
    }
  });

  // 3. Component state: kept (and loaded from there), or not a setting.
  const STATE: Record<string, string> = {
    'Qrz.tsx:map': 'prefs:qrzMap',
    'AmpPanel.tsx:askOff': 'runtime: the Power off question open, for now',
    'AmpPanel.tsx:clearing': 'runtime: Clear pressed, waiting to see whether the fault stays',
    'Uploads.tsx:askDelete': 'runtime: the Delete account question open, for now',
    'Uploads.tsx:ask': 'runtime: the clear-the-changed-mark question open, for now',
    'VoiceScan.tsx:': 'runtime: a tick every 5 s, so the ages move on between reports',
    'VoiceScan.tsx:dwell': 'prefs:voiceScanDwell',
    'Spectrogram.tsx:': 'runtime: a redraw when the settings or the rows change',
    'Spectrogram.tsx:st': "runtime: the radio's spectrogram state, as the server last said",
    'Spectrogram.tsx:size': 'runtime: the map measured',
    'Spectrogram.tsx:glError': "runtime: why it can't draw, if it can't",
    'Spectrogram.tsx:view': 'runtime: the zoom (a reload follows now again, the whole band)',
    'Spectrogram.tsx:hover': 'runtime: where the pointer is',
    'Spectrogram.tsx:box': 'runtime: a box being dragged',
    'Spectrogram.tsx:clearing': 'runtime: the Clear question open',
    'Spectrogram.tsx:roomy': 'runtime: the panel big enough for the full viewer',
    'Spectrogram.tsx:docked': 'runtime: the panel in a side',
    'Spectrogram.tsx:open': 'runtime: the zoom dialog open',
    'VoiceScan.tsx:scanning': 'runtime: Scan on, for now (it stops on its own, and a reload is a new start)',
    'VoiceScan.tsx:curId': 'runtime: the station Scan is on',
    'VoiceScan.tsx:stopped': 'runtime: why Scan last stopped, shown for a moment',
    'Dxpeditions.tsx:ctyIn': 'runtime: whether the country table is in yet',
    'Dxpeditions.tsx:now': 'runtime: the time the relative dates are counted from',
    'Dxpeditions.tsx:all': "kept: the 'Show all' switch (prefs dxpedAll)",
    'Dxpeditions.tsx:shown': 'runtime: how many rows "Show more" has opened',
    'HttpsBar.tsx:port': "runtime: the server's https port, as /api/info says",
    'HttpsBar.tsx:later': 'runtime: the http note put away until the page is next opened',
    'RefInput.tsx:offer': "runtime: the references offered for what's typed, as the server's list has them",
    'Backup.tsx:pass': 'runtime: a backup passphrase being typed (never kept)',
    'Backup.tsx:again': 'runtime: the backup passphrase typed again (never kept)',
    'Backup.tsx:busy': 'runtime: a backup or restore under way',
    'Backup.tsx:made': 'runtime: how the last backup went',
    'Backup.tsx:file': 'runtime: the backup file chosen to restore',
    'Backup.tsx:rpass': "runtime: the backup's passphrase being typed (never kept)",
    'Backup.tsx:inside': 'runtime: what the backup chosen holds, as the server read it',
    'Backup.tsx:typed': 'runtime: the word typed to confirm a restore',
    'Backup.tsx:rerr': 'runtime: why a restore failed',
    'Radios.tsx:gain': "runtime: the amplifier gain being typed (the radio's, kept by the server)",
    'Radios.tsx:rated': "runtime: the amplifier's rated output being typed (the radio's, kept by the server)",
    'Radios.tsx:mode': "runtime: the amplifier kind chosen before it's saved (none, gain, a family with a link: the server keeps the radio's)",
    'Radios.tsx:families': 'runtime: the amplifier families the server has drivers for, read when the Radios window opens',
    'Radios.tsx:ports': "runtime: the server computer's serial ports, read when an amplifier's link settings open",
    'Radios.tsx:portsErr': 'runtime: why the serial ports could not be read',
    'Radios.tsx:port': "runtime: an amplifier's serial port being chosen or typed (the server keeps the radio's)",
    'Radios.tsx:typing': 'runtime: typing a serial port name the list does not have',
    'Radios.tsx:test': "runtime: a serial port's test, running or its answer",
    'CwMemories.tsx:direct': 'prefs:keyerLogDirect',
    'CwMemories.tsx:rcv': 'runtime: the report received being typed, for this QSO',
    'CwMemories.tsx:srx': 'runtime: the exchange received being typed, for this QSO',
    'Logbook.tsx:uploadsOpen': 'runtime: the Uploads window open, for now',
    'MeterPanel.tsx:more': "runtime: the meter's options shown, for now (the options themselves: prefs:smeter, in the store)",
    'TxPassband.tsx:w': 'runtime: the graph’s width, measured',
    'TxPassband.tsx:live': 'runtime: the values while a line is dragged (sent to the server when it is let go)',
    'TxPassband.tsx:drag': 'runtime: the line being dragged',
    'TxPassband.tsx:curve': 'runtime: the curve, from the server (the chain’s own filters)',
    'Gateware.tsx:list': 'runtime: the newest release, as the server lists it (read when the panel opens)',
    'Gateware.tsx:loading': 'runtime: the list being read',
    'Gateware.tsx:choice': 'runtime: the image chosen, for now (the recommended one when it opens)',
    'Gateware.tsx:file': "runtime: a file of the user's, for this flash only",
    'Gateware.tsx:sure': 'runtime: the first of the two clicks, for a few seconds',
    'Gateware.tsx:err': 'runtime: why a flash could not start',
    'Gateware.tsx:job': 'runtime: the update running or last run, polled from the server (kept there)',
    'Radios.tsx:open': "runtime: whether a radio's gateware panel is open (opens by itself when it needs flashing)",
    'Radios.tsx:l': 'runtime: the newest release, shared with the gateware panels (for the version lines; the server keeps it)',
    'Uploads.tsx:view': "runtime: the logbook's upload settings as the server has them (read when it opens)",
    'Uploads.tsx:err': 'runtime: why they could not be read',
    'Uploads.tsx:cfg': "runtime: the logbook's settings being edited, until saved to the server (kept there)",
    'Uploads.tsx:editing': 'runtime: the account shown for editing, for now',
    'Uploads.tsx:call': "runtime: an account's callsign being typed (saved to the server)",
    'Uploads.tsx:label': "runtime: an account's name being typed (saved to the server)",
    'Uploads.tsx:fields': "runtime: an account's settings being typed (saved to the server)",
    'Uploads.tsx:sec': 'runtime: secrets being typed, sent on Save (the server keeps them; never stored in the page)',
    'Uploads.tsx:file': 'runtime: a LoTW certificate file chosen, sent to the server on Add (kept there)',
    'Uploads.tsx:password': "runtime: the certificate's password being typed, sent with it (never stored)",
    'Uploads.tsx:remove': 'runtime: the Remove certificate question open, for now',
    'Uploads.tsx:input': 'runtime: the file box emptied after a certificate is added',
    'Uploads.tsx:forget': 'runtime: secrets to forget on Save',
    'Uploads.tsx:msg': 'runtime: how the last save or test went',
    'Uploads.tsx:busy': 'runtime: a save or test under way',
    'Uploads.tsx:mine': 'prefs:logUploadsOff',
    'Logbook.tsx:booksOpen': 'runtime: the logbooks dialog open, for now',
    'Logbook.tsx:others': 'runtime: the other fields shown, for this entry',
    'Logbook.tsx:freqText': 'runtime: the frequency being typed (the entry, kept in the log store)',
    'Logbook.tsx:nowMs': 'runtime: the clock',
    'Logbook.tsx:view': 'prefs:logView',
    'LogStats.tsx:rows': 'runtime: the QSOs read from the server',
    'LogStats.tsx:loaded': 'runtime: how many read so far',
    'LogStats.tsx:err': 'runtime: the last read failure',
    'LogStats.tsx:tab': 'prefs:statsTab',
    'LogStats.tsx:period': 'prefs:statsPeriod',
    'LogStats.tsx:stepPick': 'prefs:statsStep',
    'LogStats.tsx:split': 'prefs:statsSplit',
    'LogStats.tsx:band': 'runtime: a band picked to look at, for now',
    'LogStats.tsx:mode': 'runtime: a mode picked to look at, for now',
    'LogStats.tsx:custom': 'runtime: the dates typed, for now',
    'LogStats.tsx:reload': 'runtime: a reload asked for',
    'LogStats.tsx:rough': 'runtime: the directions of QSOs without a square too, for now',
    'LogStats.tsx:gap': 'runtime: the break length, for now',
    'LogCharts.tsx:asTable': 'runtime: a chart shown as its table, for now',
    'LogCharts.tsx:sort': 'runtime: a table’s sort, for now',
    'LogCharts.tsx:w': 'runtime: the chart’s width, measured',
    'LogCharts.tsx:at': 'runtime: the tooltip, where the pointer is',
    'LogCharts.tsx:hot': 'runtime: the mark under the pointer',
    'LogCharts.tsx:n': 'runtime: a redraw asked for',
    'Logbook.tsx:name': 'runtime: a field name being typed to add',
    'Logbook.tsx:sure': 'runtime: a delete being confirmed',
    'Logbook.tsx:search': 'runtime: the search being typed',
    'Logbook.tsx:rows': 'runtime: the QSOs read from the server',
    'Logbook.tsx:more': 'runtime: whether the server has more',
    'Logbook.tsx:err': 'runtime: the last read failure',
    'Logbook.tsx:form': 'runtime: a logbook being made or changed',
    'Logbook.tsx:deleting': 'runtime: a logbook being deleted (its name to type)',
    'Logbook.tsx:typed': 'runtime: the name typed to delete a logbook (never kept)',
    'Logbook.tsx:cabrillo': 'runtime: the logbook whose Cabrillo log is being made, for now',
    'Cabrillo.tsx:contests': "runtime: the logbook's contests, as the server has them (read when it opens)",
    'Cabrillo.tsx:err': 'runtime: why they could not be read, or the choices kept',
    'Cabrillo.tsx:year': "runtime: the contest's year chosen (the logbook's own contest's latest first)",
    'Cabrillo.tsx:contest': "runtime: the contest chosen (the logbook's own first)",
    'Cabrillo.tsx:from': "runtime: the first day chosen (the contest's first by default)",
    'Cabrillo.tsx:to': "runtime: the last day chosen (the contest's last by default)",
    'Cabrillo.tsx:head': "runtime: the categories and details being chosen; kept with the logbook (its settings) when the log is downloaded",
    'Uploads.tsx:dl': "runtime: the account's confirmation downloads as the server has them (read every few seconds)",
    'Uploads.tsx:since': 'runtime: the date a download now is asked from (a one-off)',
    'Logbook.tsx:msg': 'runtime: the last thing done',
    'Logbook.tsx:busy': 'runtime: a request under way',
    'Qrz.tsx:typed': 'runtime: the call being typed into the lookup window',
    'Qrz.tsx:big': 'runtime: the picture shown large, for now',
    'Qrz.tsx:': 'runtime: a redraw when the country table arrives',
    'Qrz.tsx:user': 'runtime: the QRZ.com user name being edited (the server keeps the account)',
    'Qrz.tsx:pw': 'runtime: a QRZ.com password being typed (the server keeps it, never sent back)',
    'Qrz.tsx:show': 'runtime: the password shown while typed',
    'Qrz.tsx:result': 'runtime: what saving or testing the account said',
    'Qrz.tsx:busy': 'runtime: a test running',
    'controls.tsx:text': "runtime: a number box's text while it is being typed (the value is the caller's)",
    // kept: "prefs:<name>" (loaded with P.get), "module:<what>" (loaded by its module)
    'App.tsx:tab': 'prefs:sheetTab',
    'CwMemories.tsx:mem': 'module:cwmem',
    'Monitors.tsx:list': 'module:monitors',
    'Receiver.tsx:list': 'module:memories',
    'Mqtt.tsx:cfg': "runtime: MQTT's settings, read from the server as the window opens and saved there (Apply)",
    'Mqtt.tsx:pw': 'runtime: a new broker password being typed (sent to the server on Apply, never kept in the page)',
    'Mqtt.tsx:err': "runtime: why MQTT's settings couldn't be read or saved",
    'Mqtt.tsx:tab': 'runtime: the MQTT window tab shown',
    'Rotator.tsx:cfg': "runtime: the rotator's settings, read from the server as the window opens and saved there",
    'Rotator.tsx:cfgErr': "runtime: why the rotator's settings couldn't be read or saved",
    'Rotator.tsx:ctyTick': 'runtime: the CTY table come in (redraws the lists)',
    'Rotator.tsx:now': 'runtime: the clock, for the retry countdown and the spots’ ages',
    'Rotator.tsx:mv': 'runtime: the turning rate and arrival, from the readings',
    'Rotator.tsx:long': 'runtime: short or long path, the short path each time the window opens (the operator asked for that default)',
    'Rotator.tsx:text': 'runtime: the Turn-to being typed',
    'Rotator.tsx:found': 'runtime: where the Turn-to leads',
    'Rotator.tsx:finding': 'runtime: a Turn-to being looked up (QRZ.com)',
    'Rotator.tsx:findErr': 'runtime: why a Turn-to found nothing',
    'Rotator.tsx:tab': 'runtime: countries or spots in the beam, for now',
    'Rotator.tsx:hoverDeg': 'runtime: a row hovered, previewed on the map',
    'Rotator.tsx:v': 'runtime: the beamwidth being typed (saved with the rotator settings on the server)',
    'Rotator.tsx:test': 'runtime: what the Test button found',
    'Rotator.tsx:park': 'runtime: the park heading being typed (saved with the rotator settings on the server)',
    'GcMap.tsx:size': 'runtime: the map’s size, from its window',
    'GcMap.tsx:zoom': 'runtime: the map zoomed, for now (the whole world each time it opens)',
    'GcMap.tsx:countries': 'runtime: the world map, loaded once',
    'GcMap.tsx:now': 'runtime: the clock, for the night side and the sun',
    'GcMap.tsx:hover': 'runtime: where the mouse is on the map',
    'Ubersdr.tsx:tab': 'prefs:ubersdrTab',
    'Ubersdr.tsx:sort': 'prefs:ubersdrSort',
    'Ubersdr.tsx:addr': 'runtime: an address being typed (or handed from a list to type its password)',
    'Ubersdr.tsx:edit': 'runtime: the saved instance being edited',
    'Ubersdr.tsx:name': 'runtime: a name being typed (saved on the server)',
    'Ubersdr.tsx:pw': 'runtime: a password being typed (sent to the server, never kept in the page)',
    'Ubersdr.tsx:busy': 'runtime: a check or save under way',
    'Ubersdr.tsx:err': "runtime: why a save didn't go",
    'Ubersdr.tsx:sure': 'runtime: the second click a removal needs',
    'Ubersdr.tsx:open': "runtime: a row's password field open",
    'Ubersdr.tsx:view': 'prefs:ubersdrPublicView',
    'Ubersdr.tsx:pick': 'runtime: the instance clicked on the map',
    'Ubersdr.tsx:f': 'runtime: the public list filtered for now (a fresh look each time it opens)',
    'Ubersdr.tsx:now': 'runtime: the clock its times are shown against',
    'Ubersdr.tsx:res': 'runtime: the last check of an address',
    'Ubersdr.tsx:opts': "runtime: the receiver's UberSDR settings shown (the settings themselves are the receiver's)",
    'Kiwi.tsx:edit': 'runtime: the saved box being edited',
    'Kiwi.tsx:name': "runtime: a name being typed (saved on the server)",
    'Kiwi.tsx:cal': "runtime: a calibration being typed (saved on the server, with the box)",
    'Kiwi.tsx:busy': 'runtime: a check or save under way',
    'Kiwi.tsx:err': "runtime: why a save didn't go",
    'Kiwi.tsx:deleting': "runtime: a box's removal asked for, its name to be typed",
    'Kiwi.tsx:typed': 'runtime: the name typed to confirm a removal',
    'Kiwi.tsx:addr': 'runtime: an address being typed',
    'Kiwi.tsx:res': 'runtime: the last check of an address',
    'Kiwi.tsx:now': 'runtime: the clock its countdowns are shown against',
    'Kiwi.tsx:opts': "runtime: the receiver's box details shown",
    'Usb.tsx:busy': 'runtime: a listing, check or save under way',
    'Usb.tsx:err': "runtime: why a listing or save didn't go",
    'Usb.tsx:edit': 'runtime: the device whose settings are shown',
    'Usb.tsx:name': 'runtime: a name being typed (saved on the server)',
    'Usb.tsx:cal': 'runtime: a calibration being typed (saved on the server, with the device)',
    'Usb.tsx:values': "runtime: a device's controls being set (saved on the server)",
    'Usb.tsx:done': 'runtime: a save just done, said',
    'Usb.tsx:forgetting': "runtime: a device's forgetting asked for, to be confirmed",
    'Usb.tsx:now': 'runtime: the clock its countdowns are shown against',
    'Usb.tsx:opts': "runtime: the receiver's device details shown",
    'Hl2Rx.tsx:opts': "runtime: the receiver's radio details shown",
    'Notifications.tsx:tab': 'runtime: the tab shown in the notifications window',
    'Notifications.tsx:now': 'runtime: the time, for buttons that expire',
    'Notifications.tsx:clearing': 'runtime: the Clear question open',
    'Notifications.tsx:perm': "runtime: the browser's permission, as it says",
    'Watching.tsx:tick': 'runtime: a count, to look again at what runs as the decoders and the skimmer change',
    'Watching.tsx:words': 'runtime: the watchlist as being typed (kept, cleaned, when the box is left: prefs:watch)',
    'Watching.tsx:text': 'runtime: an entity being typed into the picker',
    'Toast.tsx:size': 'runtime: bumped as the window resizes (to place the toasts again)',
    'Toast.tsx:held': 'runtime: hovered or focused (its timeout held)',
    'Toast.tsx:now': 'runtime: the time, for buttons that expire',
    'So2r.tsx:cfg': "runtime: SO2R's settings, read from the server as the window opens and saved there",
    'So2r.tsx:err': "runtime: why SO2R's settings couldn't be read or saved",
    'Nets.tsx:sel': 'runtime: the net selected in the list',
    'Nets.tsx:editing': 'runtime: the net being added or edited (saved by module:nets on OK)',
    'Nets.tsx:askRemove': 'runtime: the Remove question open',
    'Nets.tsx:importing': 'runtime: imported nets waiting for the Skip / Overwrite / Import as new answer',
    'Nets.tsx:errors': "runtime: why the file chosen wasn't imported",
    'Nets.tsx:now': 'runtime: the clock the Next column is worked out from',
    'Nets.tsx:n': 'runtime: the net being edited (module:nets on OK)',
    'Nets.tsx:repeat': 'runtime: the net being edited (module:nets on OK)',
    'Nets.tsx:interval': 'runtime: the net being edited (module:nets on OK)',
    'Nets.tsx:days': 'runtime: the net being edited (module:nets on OK)',
    'Nets.tsx:ordinal': 'runtime: the net being edited (module:nets on OK)',
    'Nets.tsx:weekday': 'runtime: the net being edited (module:nets on OK)',
    'Nets.tsx:freqText': 'runtime: the frequency being typed (module:nets on OK)',
    'Recordings.tsx:withTx': 'prefs:recTx',
    'Recordings.tsx:auto': 'prefs:recAuto',
    'Recordings.tsx:idle': 'prefs:recIdleS',
    'Spots.tsx:scope': 'prefs:spotScope',
    'Transmit.tsx:flash': 'runtime: a tune’s end shown on the ATU button, for a few seconds',
    'VoiceMatch.tsx:wait': 'runtime: the voice measurement this page started, until its result is set',
    'Transmit.tsx:codec': 'prefs:micCodec',
    'Transmit.tsx:keyerSet': 'module:keyer',
    'Transmit.tsx:lockOn': 'prefs:pttLock',
    'Transmit.tsx:lockS': 'prefs:pttLockS',
    'Transmit.tsx:monDb': 'prefs:monitorDb',
    'Transmit.tsx:monOn': 'prefs:monitorOn',
    'Transmit.tsx:profiles': 'module:txprofiles',
    'Transmit.tsx:bandsTick': 'runtime: a redraw when the drive per band changes (kept by driveband)',
    'Transmit.tsx:psAuto': 'prefs:psAuto',
    'Transmit.tsx:psCorrect': 'prefs:psCorrect',
    'Transmit.tsx:psOn': 'prefs:psOn',
    'Transmit.tsx:shift': 'module:repeater',
    'Transmit.tsx:sidetoneDb': 'prefs:sidetoneDb',
    'Transmit.tsx:sidetoneOn': 'prefs:sidetoneOn',
    'Transmit.tsx:splitUp': 'prefs:splitUpKhz',
    'Transmit.tsx:vox': 'prefs:vox',
    'Transmit.tsx:xit': 'prefs:xit',
    'Transmit.tsx:profile': 'module:txkept (with each kind of mode)',
    'Transmit.tsx:named': 'module:txkept (with each kind of mode)',
    'VoiceKeyer.tsx:opts': 'prefs:voiceKeyer',
    'VoiceKeyer.tsx:msgs': 'module:voicekeyer (the recordings, in the browser’s database)',
    // not settings
    'App.tsx:geom': 'runtime: the pane’s view as drawn (kept in the layout by panes)',
    'App.tsx:menu': 'runtime: a menu open',
    'DecodeButton.tsx:menu': 'runtime: a menu open',
    'TranscribeWindow.tsx:': 'runtime: a redraw when transcriptions come or go, and the "last heard" clock',
    'TranscribeWindow.tsx:copied': 'runtime: "Copied" for a moment',
    'TranscribeWindow.tsx:voices': 'runtime: the voices the browser has',
    'TranscribeWindow.tsx:saving': 'runtime: a save on its way to the server, or why it failed',
    'TranscribeWindow.tsx:browse': 'runtime: the saved transcripts open over the window',
    'Transcripts.tsx:search': 'runtime: what is being looked for',
    'Transcripts.tsx:page': 'runtime: the list, as the server has it',
    'Transcripts.tsx:offset': 'runtime: the list\'s page',
    'Transcripts.tsx:version': 'runtime: the list read again after a delete',
    'Transcripts.tsx:one': 'runtime: the transcript being read',
    'Transcripts.tsx:err': 'runtime: the last error',
    'Transcripts.tsx:sure': 'runtime: a Delete clicked once',
    'Transcripts.tsx:copied': 'runtime: "Copied" for a moment',
    'DecoderWindow.tsx:ctyIn': 'runtime: whether the country table is in yet',
    'MultiPick.tsx:open': 'runtime: whether the dropdown is open',
    'FtQsos.tsx:view': 'prefs:ftQsoView',
    'BandPick.tsx:band': 'runtime: a view of what was heard (as the decoder windows\' filters)',
    'WsprMap.tsx:view': 'prefs:wsprMapView',
    'HostStats.tsx:open': 'runtime: whether the panel is open',
    'HostStats.tsx:kept': 'runtime: whether a click keeps it open',
    'HostStats.tsx:past': 'runtime: the figures\' past, as the server has it',
    'HostStats.tsx:err': 'runtime: the last error',
    'HostStats.tsx:span': 'prefs:hostSpan',
    'HostStats.tsx:at': 'runtime: the moment under the pointer',
    'HostStats.tsx:dx': 'runtime: the panel kept on the screen',
    'SkimMap.tsx:view': 'prefs:skimMapView',
    'SkimMap.tsx:span': 'prefs:skimMapSpan',
    'SkimMap.tsx:not': 'prefs:skimMapNot',
    'SkimMap.tsx:seen': 'runtime: a redraw when stations are heard',
    'Skimmer.tsx:over': 'runtime: the band a dragged one is over',
    'Skimmer.tsx:drag': 'runtime: the band being dragged',
    'WsprMap.tsx:place': 'runtime: a view of the stations heard (as the decoder windows\' filters)',
    'FtQsos.tsx:place': 'runtime: a view of the QSOs and stations (as the decoder windows\' filters)',
    'PlaceFilters.tsx:ctyIn': 'runtime: whether the country table is in yet',
    'WsprMap.tsx:span': 'prefs:wsprMapSpan',
    'WsprMap.tsx:labels': 'prefs:wsprMapLabels',
    'WsprMap.tsx:now': 'runtime: the clock, for the time span',
    'WsprMap.tsx:tick': 'runtime: a redraw when decodes come',
    'FtQsos.tsx:span': 'prefs:ftQsoSpan',
    'FtQsos.tsx:whose': 'prefs:ftQsoWhose',
    'FtQsos.tsx:rows': 'runtime: the logbook\'s QSOs, read again as it changes',
    'FtQsos.tsx:n': 'runtime: a count of the sequencers\' changes',
    'FtQsos.tsx:got': 'runtime: a count of QRZ.com grids come in',
    'FtQsos.tsx:done': 'prefs:ftQsoDone',
    'FtQsos.tsx:labels': 'prefs:ftQsoLabels',
    'FtQsos.tsx:hearBand': 'prefs:hearBand',
    'FtQsos.tsx:hearColour': 'prefs:hearColour',
    'FtQsos.tsx:hearPaths': 'prefs:hearPaths',
    'HearingMap.tsx:fitNow': 'runtime: a count of Fit presses',
    'HearingMap.tsx:sel': 'runtime: the receiver picked on the map or in the list',
    'HearingMap.tsx:sort': 'prefs:hearSort',
    'HearingMap.tsx:panelList': 'prefs:hearPanels',
    'HearingMap.tsx:boardOn': 'prefs:hearBoard',
    'HeardBoard.tsx:on': 'prefs:heardBoard',
    'HearingMap.tsx:choosing': 'runtime: the board\'s panel choice open',
    'FtQsos.tsx:now': 'runtime: the clock, for the time span',
    'FtQsos.tsx:tick': 'runtime: a redraw when decodes come',
    'FtQsos.tsx:fitNow': 'runtime: the map fitted to what is shown, on asking',
    'FtQsos.tsx:wModes': 'prefs:ftWorkedModes',
    'FtQsos.tsx:wCq': 'prefs:ftWorkedCq',
    'FtQsos.tsx:mapAnim': 'prefs:ftMapAnim',
    'FtQsos.tsx:look': 'prefs:ftMapLook',
    'WorkedMap.tsx:answered': 'runtime: the station last answered, flashed',
    'WorkedMap.tsx:sel': 'runtime: the station last clicked, marked',
    'WorkedMap.tsx:fitNow': 'runtime: the map fitted to what is shown, on asking',
    'MultiPick.tsx:search': 'runtime: a search in the dropdown',
    'DecoderWindow.tsx:follow': 'runtime: whether the list is scrolled back',
    'DecoderWindow.tsx:candOpen': 'runtime: whether the candidates are shown',
    'Candidates.tsx:': 'runtime: a tick as decoders come and go',
    'Candidates.tsx:hearsOnly': 'runtime: the candidates narrowed for a look',
    'RunWindow.tsx:now': 'runtime: the clock, for the countdown and the numbers',
    'RunWindow.tsx:tab': 'runtime: the pane shown',
    'RunWindow.tsx:hearsOnly': 'runtime: the candidates narrowed for a look',
    'RunWindow.tsx:picked': 'runtime: the ignored stations picked to remove',
    'DecoderWindow.tsx:now': 'runtime: the clock, for the period’s progress',
    'DecoderWindow.tsx:picked': 'runtime: the decode last clicked (marked in both panes)',
    'DecoderWindow.tsx:': 'runtime: a redraw when decoders come or go',
    'App.tsx:ovH': 'runtime: the overview’s height while its edge is dragged (kept by dock on release)',
    'App.tsx:phone': 'runtime: the screen’s size',
    'BandPlan.tsx:draft': 'runtime: the editor’s unsaved edits (saved by bandplan)',
    'BandPlan.tsx:error': 'runtime: a message',
    'Controllers.tsx:err': 'runtime: a message',
    'Controllers.tsx:layer': 'runtime: the layer bindings are being made in',
    'Controllers.tsx:more': 'runtime: whether a binding’s other settings are shown',
    'Controllers.tsx:msg': 'runtime: a message',
    'HidSections.tsx:err': 'runtime: a message',
    'Readout.tsx:': 'runtime: a redraw when the readout’s time is up',
    'TargetPicker.tsx:open': 'runtime: the list open',
    'TargetPicker.tsx:q': 'runtime: what is being looked for',
    'EcoderSection.tsx:sel': 'runtime: the part of the drawing picked',
    'EcoderSection.tsx:err': 'runtime: a message',
    'EcoderPanel.tsx:': 'runtime: a redraw when the last move’s figure goes',
    'CwMemories.tsx:': 'runtime: a tick a second, to show the report heard',
    'CwMemories.tsx:rec': 'runtime: the memory whose key is being set',
    'CwMemories.tsx:editing': 'runtime: the editor open',
    'FtTx.tsx:opts': 'runtime: the options box open',
    'FtTx.tsx:v': 'runtime: the log dialog being edited',
    'WsprWindow.tsx:filter': 'runtime: a search in the decodes',
    'WsprWindow.tsx:follow': 'runtime: whether the list is scrolled back',
    'WsprWindow.tsx:now': 'runtime: the clock, for the period’s progress',
    'WsprWindow.tsx:': 'runtime: a redraw when decoders come or go',
    'WsprWindow.tsx:hover': 'runtime: the frequency under the pointer',
    'WsprWindow.tsx:sched': 'runtime: whether the hopping schedule is shown',
    'CwWindow.tsx:': 'runtime: a redraw when decoders come or go, or the country table arrives',
    'CwWindow.tsx:hover': 'runtime: the note under the pointer',
    'CwWindow.tsx:follow': 'runtime: whether the text is scrolled back',
    'CwWindow.tsx:copied': 'runtime: "Copied" for a moment',
    'CwWindow.tsx:msg': 'runtime: the message being typed',
    'CwWindow.tsx:match': 'prefs:cwMatch',
    'CwWindow.tsx:wpm': "runtime: the transmitter's speed, as the server has it (kept with the transmitter)",
    'JttyWindow.tsx:': 'runtime: a redraw when decoders come or go',
    'JttyWindow.tsx:zoom': 'prefs:jttyZoom',
    'JttyWindow.tsx:profile': 'prefs:jttyProfile',
    'JttyWindow.tsx:fd': 'prefs:jttyFdExch',
    'JttyWindow.tsx:rtty': 'prefs:jttyRttyExch',
    'JttyWindow.tsx:hover': 'runtime: the frequency under the pointer',
    'JttyWindow.tsx:follow': 'runtime: whether a pane is scrolled back',
    'JttyWindow.tsx:level': 'prefs:jttyLevel',
    'JttyWindow.tsx:sets': 'prefs:jttyMacroSets',
    'JttyWindow.tsx:setName': 'prefs:jttyMacroSet',
    'JttyWindow.tsx:enterSends': 'prefs:jttyEnterSends',
    'JttyWindow.tsx:prefix': 'prefs:jttyMyCallPrefix',
    'JttyWindow.tsx:serial': 'prefs:jttySerial',
    'JttyWindow.tsx:editing': 'runtime: the macro editor open',
    'JttyWindow.tsx:v': 'runtime: the QSO being logged, as edited in its dialog',
    'JttyWindow.tsx:i': 'runtime: the set the macro editor shows',
    'JttyWindow.tsx:draft': 'runtime: the macro editor’s sets until OK',
    'JttyWindow.tsx:name': 'runtime: the set’s name as it’s typed',
    'RttyWindow.tsx:': 'runtime: a redraw when decoders come or go, or the country table arrives',
    'RttyWindow.tsx:hover': 'runtime: the frequency under the pointer',
    'RttyWindow.tsx:follow': 'runtime: whether the text is scrolled back',
    'RttyWindow.tsx:copied': 'runtime: "Copied" for a moment',
    'RttyWindow.tsx:msg': 'runtime: the message being typed',
    'RttyWindow.tsx:level': 'prefs:rttyLevel',
    'RttyWindow.tsx:hold': 'prefs:rttyHold',
    'SstvWindow.tsx:': 'runtime: a redraw when decoders come or go',
    'SstvWindow.tsx:picked': 'runtime: the gallery picture shown in place of the one coming in',
    'SstvWindow.tsx:level': 'prefs:sstvLevel',
    'SstvWindow.tsx:file': 'runtime: the picture chosen to send (a file of this browser)',
    'SstvWindow.tsx:shown': 'runtime: that picture as it will go',
    'SstvWindow.tsx:now': 'runtime: the clock, for how far a picture being sent has got',
    'SstvWindow.tsx:url': 'runtime: a kept picture’s address, once fetched',
    'SstvWindow.tsx:entries': 'server: the SSTV templates (blob store sstvtpl)',
    'SstvWindow.tsx:backgrounds': 'server: the SSTV background pictures (blob store sstvbg)',
    'SstvWindow.tsx:qso': 'runtime: the QSO a picture is sent in (the other call, the report, the picture answered)',
    'SstvWindow.tsx:chosen': 'runtime: the picture chosen, opened',
    'SstvWindow.tsx:pics': 'runtime: the pictures a template draws, loaded',
    'SstvWindow.tsx:designing': 'runtime: the template designer open',
    'SstvWindow.tsx:minute': 'runtime: the clock, for a template’s time',
    'SstvDesigner.tsx:key': 'runtime: the template being edited (the one chosen to send with is kept with the decoder)',
    'SstvDesigner.tsx:draft': 'server: the template being edited, until saved (blob store sstvtpl)',
    'SstvDesigner.tsx:dirty': 'runtime: changed since saved',
    'SstvDesigner.tsx:sel': 'runtime: the object picked',
    'SstvDesigner.tsx:sure': 'runtime: a delete asked once, to be clicked again',
    'SstvDesigner.tsx:pics': 'runtime: the pictures the template being edited draws, loaded',
    'SstvDesigner.tsx:room': 'runtime: the room for the picture (the window’s size)',
    'FtWaterfall.tsx:hover': 'runtime: the frequency under the pointer',
    'RxFilter.tsx:view': 'prefs:rxFilterView',
    'RxFilter.tsx:preview': 'runtime: the filter under the pointer',
    'Devices.tsx:err': 'runtime: a message',
    'Devices.tsx:l': 'runtime: the devices there are',
    'Devices.tsx:open': 'runtime: the dialog open',
    'Clock.tsx:now': 'runtime: the time',
    'Colours.tsx:open': 'runtime: the Colours menu open',
    'Dock.tsx:open': 'runtime: the menu open',
    'Dock.tsx:w': 'runtime: a side’s width while dragged (kept by dock on release)',
    'Dock.tsx:peek': 'runtime: a folded side’s panels shown while the pointer is on it (folded is kept by dock)',
    'Dock.tsx:filled': 'runtime: the folded side’s panels with something in them, read from the page',
    'EqEditor.tsx:sel': 'runtime: the band being edited',
    'EqEditor.tsx:text': 'runtime: a value being typed',
    'Gain.tsx:drag': 'runtime: the slider while dragged (the gain is kept with the station)',
    'Gain.tsx:lit': 'runtime: a flash',
    'Keys.tsx:rec': 'runtime: waiting for a key',
    'Keys.tsx:draft': 'runtime: a new shortcut being made (kept once it has its key)',
    'Monitors.tsx:name': 'runtime: a name being typed',
    'Monitors.tsx:open': 'runtime: the menu open',
    'Monitors.tsx:armed': 'runtime: the reset waiting for its second click',
    'Offset.tsx:': 'runtime: a redraw',
    'PureSignal.tsx:': 'runtime: the history graph scrolling',
    'Offset.tsx:edit': 'runtime: a value being typed',
    'Radios.tsx:asking': 'runtime: clearing receive only waiting for its second click (the mark is kept on the server)',
    'Radios.tsx:edit': 'runtime: a name being typed (kept on the server)',
    'Radios.tsx:v': 'runtime: transmit limits being edited (saved to the server)',
    'Radios.tsx:addr': 'runtime: an address being typed',
    'Radios.tsx:pw': 'runtime: whether the server has a remote-access password (asked of it)',
    'Radios.tsx:next': 'runtime: a password being typed (never kept here)',
    'PasswordField.tsx:show': 'runtime: showing the password being typed or generated',
    'PasswordField.tsx:copied': 'runtime: just copied (or the browser refused)',
    'Radios.tsx:sure': 'runtime: a steal waiting for its second click',
    'Radios.tsx:gen': 'runtime: the calibration generator’s level, for this run',
    'Radios.tsx:list': 'runtime: the transverter editor’s rows (saved to the server’s config)',
    'Radios.tsx:meter': 'runtime: a reading being typed',
    'Radios.tsx:note': 'runtime: a message',
    'Radios.tsx:ppb': 'runtime: a value being typed (saved to the server’s config)',
    'Radios.tsx:run': 'runtime: a calibration running',
    'Radios.tsx:trim': 'runtime: a value being typed (saved to the server’s config)',
    'Receiver.tsx:': 'runtime: a redraw',
    'Receiver.tsx:edit': 'runtime: a frequency being typed',
    'Receiver.tsx:adfOpen': 'runtime: a menu open',
    'Receiver.tsx:naming': 'runtime: a memory being named',
    'Recordings.tsx:err': 'runtime: a message',
    'Devices.tsx:dx': 'runtime: where the popup sits, from the window’s size',
    'SwrSweep.tsx:w': 'runtime: a chart’s width',
    'SwrSweep.tsx:at': 'runtime: the point under the pointer',
    'SwrSweep.tsx:table': 'runtime: a band’s table open',
    'SwrSweep.tsx:text': 'runtime: the limit as it is typed',
    'SwrSweep.tsx:sure': 'runtime: a Delete clicked once',
    'SwrSweep.tsx:naming': 'runtime: a name being typed',
    'SwrSweep.tsx:fine': 'prefs:swrFine',
    'SwrSweep.tsx:max': 'prefs:swrMax',
    'SwrSweep.tsx:chosen': 'runtime: the bands to sweep (it opens on the current one)',
    'SwrSweep.tsx:list': 'runtime: the sweeps kept, as the server has them',
    'SwrSweep.tsx:browse': 'runtime: the list of them open',
    'SwrSweep.tsx:past': 'runtime: the one shown',
    'SwrSweep.tsx:under': 'runtime: the one compared',
    'SwrSweep.tsx:big': 'runtime: the band enlarged',
    'SwrSweep.tsx:shoot': 'runtime: a picture being made',
    'SwrSweep.tsx:err': 'runtime: the last error',
    'TxLog.tsx:page': 'runtime: the page of the TX log shown (it starts at the newest)',
    'TxLog.tsx:list': 'runtime: the TX log as the server has it',
    'TxLog.tsx:f': 'runtime: the history window’s filters (it opens on the whole log)',
    'TxLog.tsx:search': 'runtime: what is typed in the history window’s search',
    'TxLog.tsx:sort': 'runtime: the history window’s sorting (it opens newest first)',
    'TxLog.tsx:size': 'runtime: the history window’s page size',
    'TxLog.tsx:offset': 'runtime: where in the TX log the history window is',
    'TxLog.tsx:err': 'runtime: a message',
    'TxLog.tsx:busy': 'runtime: a request in hand',
    'TxLog.tsx:confirmAll': 'runtime: a confirmation in hand',
    'TxLog.tsx:confirm': 'runtime: a confirmation in hand',
    'TxLog.tsx:o': 'runtime: the over shown, from the server',
    'TxCharts.tsx:size': 'runtime: the chart’s size on screen',
    'TxCharts.tsx:hover': 'runtime: the pointer',
    'Recordings.tsx:list': 'runtime: the recordings there are',
    'Recordings.tsx:now': 'runtime: the clock',
    'Recordings.tsx:playing': 'runtime: playback',
    'Recordings.tsx:paused': 'runtime: playback',
    'Recordings.tsx:air': 'runtime: off each time the window opens, so playing never keys the transmitter by surprise',
    'Recordings.tsx:onAir': 'runtime: keyed now',
    'Recordings.tsx:at': 'runtime: the playing position',
    'Recordings.tsx:len': "runtime: the playing recording's length",
    'AccessLog.tsx:log': 'runtime: the access log, the server’s',
    'AccessLog.tsx:error': 'runtime: a message',
    'AccessLog.tsx:asking': 'runtime: a block waiting to be confirmed',
    'AccessLog.tsx:busy': 'runtime: a change under way',
    'Start.tsx:log': 'runtime: the access log shown in place of the sessions',
    'Internet.tsx:st': 'runtime: how the internet link is (the server keeps whether it’s on)',
    'Internet.tsx:busy': 'runtime: a change under way',
    'Internet.tsx:error': 'runtime: a message',
    'Internet.tsx:leaving': 'runtime: turning it off waiting to be confirmed',
    'Internet.tsx:gone': 'runtime: this page was cut off by turning it off',
    'Internet.tsx:password': 'runtime: the password being typed (never kept here)',
    'Internet.tsx:copied': 'runtime: just copied',
    'Start.tsx:busy': 'runtime: signing in, or opening a session',
    'Start.tsx:error': 'runtime: a message',
    'Start.tsx:failed': 'runtime: a message',
    'Start.tsx:info': 'runtime: the server’s answer',
    'Start.tsx:token': 'runtime: the password being typed (never kept)',
    'Start.tsx:list': 'runtime: the saved sessions, from the server',
    'Start.tsx:name': 'runtime: a new session’s name being typed',
    'Start.tsx:call': 'runtime: a new session’s callsign being typed (kept in the session it makes)',
    'Start.tsx:locator': 'runtime: a new session’s locator being typed (kept in the session it makes)',
    'Station.tsx:call': 'runtime: the callsign being edited (kept on Save: module:station)',
    'Station.tsx:loc': 'runtime: the locator being edited (kept on Save: module:station)',
    'Station.tsx:psk': 'runtime: PSK Reporter on or off, being edited (kept on Save: module:reporting)',
    'Station.tsx:wsprnet': 'runtime: WSPRnet on or off, being edited (kept on Save: module:reporting)',
    'Station.tsx:freedv': 'runtime: FreeDV Reporter on or off, being edited (kept on Save: module:reporting)',
    'Station.tsx:st': 'runtime: how reporting is going (asked of the server)',
    'Station.tsx:udpWas': "runtime: the session's WSJT-X UDP setting as the server keeps it (the server's, asked of it)",
    'Station.tsx:udp': 'runtime: the WSJT-X UDP setting being edited (kept on Save, by the server)',
    'Station.tsx:udpStatus': 'runtime: how WSJT-X UDP is going (asked of the server)',
    'Station.tsx:udpError': "runtime: why the WSJT-X UDP setting wasn't saved (the server's answer)",
    'Station.tsx:saving': 'runtime: a save under way',
    'Start.tsx:old': 'runtime: the settings this browser kept before the server kept them (brought into a session)',
    'Start.tsx:bringOld': 'runtime: whether a new session starts from them',
    'Start.tsx:renaming': 'runtime: a session being edited (its name and station are kept on the server)',
    'Start.tsx:deleting': 'runtime: removing a session waiting for its second click',
    'Propagation.tsx:solar': 'runtime: what the server fetched',
    'Propagation.tsx:err': 'runtime',
    'Spots.tsx:host': 'runtime: the cluster address being typed (kept by spots when applied)',
    'Spots.tsx:rbnHost': 'runtime: the RBN address being typed (kept by spots when applied)',
    'Spots.tsx:which': 'runtime: the console shown (the cluster first each time)',
    'Spots.tsx:open': 'runtime: the console open',
    'Spots.tsx:cmd': 'runtime: the command being typed',
    'Spots.tsx:editing': 'runtime: the startup commands being edited (kept by spots when saved)',
    'Spots.tsx:post': 'runtime: the spot being posted',
    'Spots.tsx:now': 'runtime: the clock',
    'Transmit.tsx:catKey': 'runtime: a program keying',
    'Transmit.tsx:connected': 'runtime: the connection',
    'Transmit.tsx:cwDown': 'runtime: the key down',
    'Transmit.tsx:cwText': 'runtime: text being typed to send',
    'Transmit.tsx:data': 'runtime: follows the profile',
    'Transmit.tsx:error': 'runtime: a message',
    'Transmit.tsx:ampErr': 'runtime: why an amplifier command was refused',
    'Transmit.tsx:hold': 'runtime: PTT held',
    'Transmit.tsx:latchUntil': 'runtime: a latched over’s end',
    'Transmit.tsx:lockCustom': 'runtime: the lock time’s editor open',
    'Transmit.tsx:micLevel': 'runtime: the meter',
    'Transmit.tsx:micOn': 'runtime: the microphone open now (whether it opens with the page: prefs:micOn)',
    'Transmit.tsx:mox': 'runtime: transmitting (never on by itself)',
    'Transmit.tsx:nowMs': 'runtime: the clock',
    'Transmit.tsx:paddles': 'runtime: the paddles pressed',
    'Transmit.tsx:profName': 'runtime: a profile name being typed',
    'Transmit.tsx:ps': 'runtime: PureSignal’s measurement',
    'Transmit.tsx:rehearse': 'runtime: a rehearsal (never on by itself)',
    'Transmit.tsx:rehTone': 'runtime: the rehearsal tone',
    'Transmit.tsx:status': 'runtime: the server’s report',
    'Transmit.tsx:tones': 'runtime: transmitting the test signal (never on by itself)',
    'Transmit.tsx:tune': 'runtime: tuning (never on by itself)',
    'Transmit.tsx:vkKeyed': 'runtime: the voice keyer transmitting',
    'Transmit.tsx:airKeyed': 'runtime: a recording transmitting',
    'Transmit.tsx:vkSlot': 'runtime: where the voice keyer’s panel goes',
    'Transmit.tsx:voxKeyed': 'runtime: VOX keyed',
    'Transmit.tsx:gateLocal': "runtime: the page's gate detector, for the meter",
    'VoiceKeyer.tsx:playing': 'runtime: playback',
    'Rade.tsx:radeOnly': 'prefs:radeOnly',
    'CallFlag.tsx:': 'runtime: redraws once the country table is in',
    'Rade.tsx:reach': 'prefs:radeReach',
    'Rade.tsx:place': 'prefs:radePlace',
    'Rade.tsx:bands': 'prefs:radeBands',
    'Rade.tsx:modes': 'prefs:radeModes',
    'Rade.tsx:pulsing': 'runtime: the V1/V2 choice pulsing for a moment after going to a station changed it',
    'Rade.tsx:search': 'runtime: a search typed, for now',
    'VoiceKeyer.tsx:recording': 'runtime: a recording being made',
    'DivWiring.tsx:partner': 'runtime: the partner radio chosen in the wiring dialog, until confirmed (the pair is the server’s)',
    'DivWiring.tsx:choice': 'runtime: the wiring chosen, until confirmed (the pair is the server’s)',
    'DivWiring.tsx:setClocks': 'runtime: whether the clock settings are set as the radios are paired, for this dialog',
    'DivView.tsx:w': 'runtime: the panel’s width, measured (narrow or wide follows it)',
    'DivView.tsx:text': 'runtime: a number being typed (sent when settled; the receiver’s settings are the server’s)',
    'DivView.tsx:open': 'prefs:divOpen',
    'DivView.tsx:edit': 'runtime: B’s gain and phase while they’re being set (the receiver’s settings are the server’s)',
    'DivView.tsx:pressed': 'runtime: Null, Peak or Reset pressed while A + B waits to start (said until it does)',
    'DivView.tsx:drag': 'runtime: the weight while the point is dragged',
    'DivView.tsx:wideView': 'prefs:divSliceWide',
    'DivView.tsx:sel': 'runtime: the band being dragged across the slice',
  };

  it('every piece of component state is kept, or says why it isn’t', () => {
    const found = new Map<string, string>();
    for (const p of Object.keys(FILES).filter((x) => /^ui\/[^/]+\.tsx$/.test(x))) {
      const f = p.slice(3);
      const s = read(p);
      for (const m of s.matchAll(/const \[(\w*)(?:, \w+)?\] = useState\b[^(]*\(([^;]*)/g)) found.set(`${f}:${m[1]}`, m[2]!);
    }
    for (const [k, init] of found) {
      const how = STATE[k];
      expect(how, `${k}: is it a setting? Keep it (engine/prefs.ts, loaded with P.get) and list it here as "prefs:<name>", or list it here as "runtime: <why it isn't kept>"`).toBeDefined();
      if (how!.startsWith('prefs:')) {
        const n = how!.slice(6);
        expect(init, `${k} must be loaded with P.get('${n}')`).toContain(`P.get('${n}')`);
        expect(read(`ui/${k.split(':')[0]}`), `${k} must be saved when it changes, with P.put('${n}', …)`).toContain(`P.put('${n}'`);
      }
    }
    for (const k of Object.keys(STATE)) expect(found.has(k), `${k} is listed here but no longer exists: remove it`).toBe(true);
  });

  it('every field of the store is kept, or says why it isn’t', async () => {
    const { useStore, STORE_PREFS } = await import('./store');
    const STORE: Record<string, string> = {
      volume: 'prefs',
      hear: 'prefs',
      lineRate: 'prefs',
      codec: 'prefs',
      meterStyle: 'prefs',
      smeter: 'prefs',
      barMeter: 'prefs',
      barTxMeter: 'prefs',
      clock: 'prefs',
      theme: 'prefs',
      palette: 'prefs',
      wheel: 'prefs',
      catOn: 'prefs',
      xvtr: 'prefs',
      receivers: 'kept with the station (engine/kept.ts): every receiver setting',
      mix: 'kept with the station',
      locked: 'kept with the station',
      selectedRx: 'kept with the station',
      txRx: 'kept with the station',
      track: 'kept with the station',
      rxGain: 'kept with the station (the radio’s RF gain)',
      rxGains: 'kept by the server with each radio (the RF gain of HL2s held beside this one)',
      bandPlan: 'kept by bandplan',
      layout: 'kept by panes',
      steps: 'kept by tuning',
      keymap: 'kept by keys',
      keyExtra: 'kept by keys (hl2trx.keys.extra)',
      spotCfg: 'kept by spots',
      devices: 'kept by devices',
      ctl: 'kept by controllers',
      connected: 'runtime',
      welcome: 'runtime',
      radios: 'runtime: the server’s list',
      divPairs: "runtime: the server’s list (the pairs are the server’s)",
      scanning: 'runtime',
      bound: 'runtime: the radio held (the last one is a pref, lastRadio)',
      pickerOpen: 'runtime',
      status: 'runtime',
      bandPlanOpen: 'runtime',
      streams: 'runtime',
      signal: 'runtime',
      nrLoad: 'runtime',
      snr: 'runtime',
      audioOn: 'runtime: browsers need a click first',
      buffered: 'runtime',
      send: 'runtime',
      rxAudio: 'runtime',
      access: 'runtime',
      auth: 'runtime',
      savedSession: 'runtime: the saved session chosen on the start page (it holds every setting)',
      savedError: 'runtime: a message',
      windows: 'runtime',
      view: 'runtime',
      linkKbps: 'runtime',
      latency: 'runtime',
      desyncs: 'runtime',
      error: 'runtime',
      taken: 'runtime: who stole the radio (it is forgotten as lastRadio, so not taken back by itself)',
      notice: 'runtime: the last passing message (shown as a toast by engine/notify.ts)',
      keysOpen: 'runtime',
      carrier: 'runtime',
      cwText: 'runtime: decoded text',
      adaptive: 'runtime: the server says',
      othr: 'runtime: the server says',
      scan: 'runtime: the server says',
      eibiInfo: 'runtime: the server says',
      spots: 'runtime: spots heard',
      rbnStatus: 'runtime',
      clusterLines: 'runtime: what the clusters sent',
      clusterStatus: 'runtime',
      tci: "runtime: the session's radio's TCI, from the server",
      hpsdr: "runtime: the HPSDR server as it concerns the session's radio, from the server",
      cat: "runtime: the session's radio's CAT ports, from the server",
      pops: 'runtime: the windows open now (which panes are out, and where, is kept in the layout)',
      decoders: 'engine/kept.ts: with each receiver (hl2trx.rxs.<mac>), restored with it',
      transcribe: 'engine/kept.ts: with each receiver (hl2trx.rxs.<mac>), restored with it',
      spotErr: 'runtime',
      spotsOpen: 'runtime',
      propOpen: 'runtime',
      netsOpen: 'runtime',
      rotatorOpen: 'runtime',
      ubersdrOpen: 'runtime',
      ubersdrInstances: "runtime: the server says (the saved instances are the server's)",
      ubersdrFound: 'runtime: what the server found when the window looked',
      kiwiOpen: 'runtime',
      kiwiBoxes: "runtime: the server says (the saved boxes are the server's)",
      kiwiFound: 'runtime: what the server found when the window looked',
      kiwiDemod: 'prefs',
      usbOpen: 'runtime',
      usbDevices: "runtime: the server says (the saved devices are the server's)",
      usbChecks: 'runtime: the last checks asked for',
      addRxOpen: 'runtime',
      addRxKind: 'prefs',
      paneSources: 'runtime: what each pane draws, from its receivers',
      so2rOpen: 'runtime',
      notifyOpen: 'runtime',
      so2r: "runtime: the server says (its settings are the server's)",
      mqttOpen: 'runtime',
      mqtt: "runtime: the server says (its settings are the server's)",
      rotator: 'runtime: the server says (its settings are the server\'s)',
      nets: 'module:nets (ui/netsctl.ts loads them)',
      netReminder: 'runtime: the reminder shown, until Tune now or Dismiss',
      ctlLast: 'runtime',
      ctlDevices: 'runtime',
      ctlOpen: 'runtime',
      ecoder: 'kept by ecoder',
      ecoderHere: 'runtime: the E-Coder open in this browser',
      rc28: 'kept by rc28',
      tm2: 'kept by tm2display',
      ctlServer: "runtime: the server's list",
      stationOpen: 'runtime',
      recording: 'runtime',
      recOpen: 'runtime',
      transcriptsOpen: 'runtime',
      recListVersion: 'runtime',
      ocNow: 'runtime: the radio’s pins now',
      tx: 'runtime: the transmitter now',
      txEdge: 'runtime',
      set: 'runtime',
    };
    const fields = Object.keys(useStore.getState());
    for (const f of fields) expect(STORE[f], `the store's ${f}: is it a setting? Keep it and say how here, or "runtime"`).toBeDefined();
    for (const f of Object.keys(STORE)) expect(fields, `${f} is listed here but no longer in the store`).toContain(f);
    for (const f of fields.filter((x) => STORE[x] === 'prefs')) expect(STORE_PREFS as readonly string[], `${f} must be in STORE_PREFS`).toContain(f);
    // and kept as it changes
    const { get } = await import('./engine/prefs');
    useStore.getState().set({ lineRate: 25, volume: 0.35, codec: 'pcm24', meterStyle: 'analog', theme: 'night', palette: 'classic', wheel: 'tune', catOn: true, xvtr: '2m', kiwiDemod: { '#3': 'box' }, addRxKind: 'kiwi' });
    for (const f of STORE_PREFS) expect(get(f), `${f} wasn't kept when it changed`).toEqual(useStore.getState()[f]);
  });
});
