import { serverClock } from './Clock';
import { PHONE, STATUS } from '../engine/phone';
import { PhonePanel, PhoneTabs } from './Phone';
import { PhoneDigital } from './Digital';
import { PhoneScreens } from './PhoneScreens';
import { DockSide, edit as dockEdit, FloatLayer, InPanel, PanelWindows, useDock, Workspace } from './Dock';
import { InWindow } from './InWindow';
import * as windows from '../engine/windows';
import * as wide from '../engine/wide';
import { Latency, PING_MS } from '../engine/latency';
import { useWindows } from '../engine/windows';
import { QrzNeed, QrzWindow } from './Qrz';
import { ScoreHost } from './Contest';
import { LogWindow } from './Logbook';
import * as LB from '../engine/logbook';
import * as cty from '../engine/cty';
import * as Q from '../engine/qrz';
import * as report from '../engine/report';
import { PaneDecode } from './DecodeButton';
import * as themes from '../engine/theme';
import { PaneTx } from './PaneTx';
import * as P from '../engine/prefs';
import * as D from '../engine/dock';
import * as station from '../engine/kept';
import * as XV from '../engine/xvtr';
import * as xvtrctl from './xvtrctl';
import * as catctl from './catctl';
import * as spotsctl from './spotsctl';
import * as bmctl from './bmctl';
import { BookmarkDialogs, BookmarksPanel } from './Bookmarks';
import { openPanMenu, PanMenuHost } from './PanMenu';
import * as SG from '../engine/sigscan';
import { VoiceScanPanel } from './VoiceScan';
import { SpectrogramPanel } from './Spectrogram';
import * as sgctl from './sgctl';
import * as spotsE from '../engine/spots';
import * as vfoctl from './vfoctl';
import * as actctl from './actctl';
import { SpotsDialog } from './Spots';
import * as recctl from './recctl';
import { PropagationDialog, PropagationPanel } from './Propagation';
import { DxpedDialog, DxpedPanel } from './Dxpeditions';
import { NetBanner, NetsDialog } from './Nets';
import { OpeningsHost } from './Openings';
import { RotatorHost } from './Rotator';
import { UbersdrDialog } from './Ubersdr';
import { AddRxDialog } from './AddRx';
import { PaneSource } from './SourceLogo';
import { KiwiHost } from './Kiwi';
import * as kiwictl from './kiwictl';
import { UsbHost } from './Usb';
import * as usbctl from './usbctl';
import * as hl2ctl from './hl2ctl';
import * as uberctl from './uberctl';
import { So2rDialog } from './So2r';
import { NotifyDialog } from './Notifications';
import * as notifyctl from './notifyctl';
import * as watchctl from './watchctl';
import * as qsonotify from './qsonotify';
import { MqttDialog, MqttDisplays } from './Mqtt';
import * as netsctl from './netsctl';
import { ControllersDialog } from './Controllers';
import { RecordingsDialog } from './Recordings';
import { SwrSweepWindow } from './SwrSweep';
import { TxHistoryWindow } from './TxLog';
import * as ctlctl from './ctlctl';
import type { PeakMode } from '../engine/peakhold';
import * as W3 from '../engine/wf3d';
import * as zb from './zbctl';
import { useEffect, useMemo, useRef, useState } from 'react';
import * as popouts from './popouts';
import * as hearrun from '../engine/hearrun';
import { PopoutBar } from './PopoutBar';
import { notify, useRadioName, useStore } from '../store';
import * as notch from './notchctl';
import { fromWire as notchState } from '../engine/notches';
import { Toast } from './Toast';
import { Readout } from './Readout';
import * as vfo from '../engine/vfo';
import { applied, dragEdge } from '../engine/passband';
import { RxSocket, saveSession } from '../wire/socket';
import * as mixer from '../engine/mixer';
import * as so2r from '../engine/so2r';
import * as desktop from '../engine/desktop';
import type { Monitor } from '../engine/monitors';
import { Panadapter, type Geometry, type Grab, type Region } from '../engine/panadapter';
import { AudioOut } from '../engine/audio';
import { MODES, ReceiverStrip, codecSub, defaultMode, defaultWidth, passbandFor } from './Receiver';
import { Num } from './controls';
import { GainMode, Mode, ReceiverStatus, type ViewState } from '../wire/gen/control_pb';
import { Source } from '../wire/spectrum';
import { StationRequired } from './Station';
import { TopBar } from './TopBar';
import { UpdateBar } from './UpdateBar';
import { HttpsBar } from './HttpsBar';
import { audioProblem } from '../engine/secure';
import { StatusBar, skimOnly } from './StatusBar';
import { RadioPicker } from './Radios';
import { TransmitPanel } from './Transmit';
import { BandPlanEditor } from './BandPlan';
import * as bandplan from '../engine/bandplan';
import * as T from '../engine/tuning';
import { Settle } from '../engine/settle';
import * as panes from '../engine/panes';
import * as bandstack from '../engine/bandstack';
import * as V from '../engine/vfos';
import * as tune from './tunectl';
import * as decwin from './decwin';
import * as decoders from '../engine/decoders/host';
import { onNotice as onDecoderNotice } from '../engine/decoders/host';
import * as sttruns from '../engine/transcribe/runs';
import * as raderuns from '../engine/rade/runs';
import { SpeechUpload } from '../engine/rade/upload';
import * as fdvctl from './fdvctl';
import * as radeside from '../engine/rade/sideband';
import * as radesql from '../engine/rade/sql';
import * as sttwin from './sttwin';
import * as divctl from './divctl';
import { DivHost } from './Diversity';
import { TranscribeWindow } from './TranscribeWindow';
import { TranscriptsDialog } from './Transcripts';
import type { SttSpec } from '../engine/transcribe/spec';
import * as ftcalls from '../engine/ftcalls';
import { QSO_WIN, QsoWindow } from './FtQsos';
import { NeededDialog, NeededPanel } from './Needed';
import { RUN_WIN, RunWindow } from './RunWindow';
import { WSPR_WIN, WsprMapWindow } from './WsprMap';
import { SKIM_WIN, SkimMapWindow } from './SkimMap';
import { onNotice as onSkimNotice, skimmer } from '../engine/skim/skimmer';
import * as ftfilter from '../engine/ftfilter';
import { loadStation } from '../engine/station';
import * as hoststats from '../engine/hoststats';
import * as DS from '../engine/decoders/spec';
import * as Dev from '../engine/devices';
import { FilterTag } from './FilterTag';
import { AudioStart } from './AudioStart';
import { DecoderWindow } from './DecoderWindow';
import { KeysDialog, Shortcuts } from './Keys';
import type { ActionContext } from './actions';
import * as radiomac from '../engine/radiomac';
import { kv } from '../engine/kv';
import * as ftfiles from '../engine/ftfiles';
import * as steal from '../engine/steal';
import * as hostaudio from '../engine/hostaudio';
import * as rxheard from '../engine/rxheard';
import * as rxtap from '../engine/rxtap';
import * as reporting from '../engine/reporting';
import * as packet from '../engine/packet';
import * as digilink from '../engine/digilink';
import * as wsprtx from '../engine/wsprtx';

const macKey = station.macKey;
/** CAT: the meters (S-meter, power, SWR) told the server at most this often; everything else at once. */
const CAT_METER_MS = 100;
/** CAT: how often to look for what the store doesn't hold (the transmitter panel's own) and a meter held back. */
const CAT_POLL_MS = 50;

/** A pane at run time: its panadapter and the server's view behind it. */
interface PaneRt {
  pan: Panadapter;
  viewId: number | null;
  timer: number | null;
  paused: boolean;
  views: ViewState | null;
  /** What the view draws (panes.sourceOf): an UberSDR receiver's instance, a KiwiSDR (Offload) box, another HL2 or
   * a USB SDR by its first receiver here, or 0: the radio's. */
  src: number;
  /** Its view requests so far (panes.viewRef): a view of an earlier one, when it speaks, is deleted. */
  gen: number;
}

/** What the panes need from the app: set up in the app's effect, used by each pane as it comes and goes. */
interface Ctl {
  sock: RxSocket;
  /** Each pane's source again (after its view moved: the receiver it shows may be another). */
  syncSources: () => void;
  audio: AudioOut;
  panes: Map<number, PaneRt>;
  /** Make the server view for a pane (once bound). */
  createView: (key: number) => void;
  click: (key: number, hz: number) => void;
  syncMarks: (pan: Panadapter) => void;
  /** The receiver a click there would tune, or null (one is made). */
  rxFor: (key: number, hz: number) => number | null;
  /** Another receiver for a pane showing `view`: tuned as the selected one if that's in it, else in the middle of it;
   * selected when it comes. */
  anotherRx: (view: Geometry) => void;
}

const ctlRef: { current: Ctl | null } = { current: null };

/** A new receiver on the radio, at the focused pane's centre (the audio started, as a click on the spectrum does). */
function createRx(): void {
  const c = ctlRef.current;
  if (!c) return;
  void c.audio.start().then(() => useStore.getState().set({ audioOn: true }), (e: Error) => notify(audioProblem(e)));
  const st = useStore.getState();
  const g = c.panes.get(st.layout.focus)?.pan.geom ?? { center: 14.2e6, span: 0 };
  c.sock.send({
    case: 'receiverCreate',
    value: {
      clientRef: 2n,
      params: { freqMhz: BigInt(Math.round(g.center / 10) * 10 * 1000), mode: defaultMode(g.center) },
      audio: codecSub(st.codec),
    },
  } as never);
}
/** Panes that mounted before the app's socket existed: registered when it does. */
const early = new Map<number, Panadapter>();

function geometrySaver() {
  let t: number | null = null;
  return (key: number, g: Geometry) => {
    if (t !== null) window.clearTimeout(t);
    t = window.setTimeout(() => {
      t = null;
      const st = useStore.getState();
      const layout = panes.setPaneGeometry(st.layout, key, g);
      panes.saveLayout(layout);
      st.set({ layout });
    }, 600);
  };
}
const saveGeometry = geometrySaver();

function paneLabel(plan: bandplan.BandPlan, g: Geometry): string {
  const b = bandplan.at(plan, g.center).band;
  if (g.span >= 30e6) return 'Full band';
  if (b) return `${b.name} m`;
  return `${(g.center / 1e6).toFixed(3)} MHz`;
}

/** One band pane: a spectrum and waterfall of its own, backed by its own server view (and DDC when zoomed). */
/** The overview's pane key (not one of the layout's panes). */
const OVERVIEW = 0;
let ovSaveT: number | null = null;

/** Between the corner's box and the first row of labels, px. */
const MARK_GAP = 3;

function Pane({ spec, focused, many, overview = false, popped = false }: { spec: panes.PaneSpec; focused: boolean; many: boolean; overview?: boolean; popped?: boolean }) {
  const traceRef = useRef<HTMLCanvasElement>(null);
  const scaleRef = useRef<HTMLCanvasElement>(null);
  const wfRef = useRef<HTMLCanvasElement>(null);
  const ovRef = useRef<HTMLCanvasElement>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const tagRef = useRef<HTMLDivElement>(null);
  const panRef = useRef<Panadapter | null>(null);
  // The labels over the spectrum start under the corner's box, however tall it is (a finger's size on a phone).
  useEffect(() => {
    const tag = tagRef.current;
    if (!tag) return;
    const seen = new ResizeObserver(() => {
      const pan = panRef.current;
      if (pan && tag.offsetHeight) pan.setMarkTop(tag.offsetTop + tag.offsetHeight + MARK_GAP);
    });
    seen.observe(tag);
    return () => seen.disconnect();
  }, []);
  const plan = useStore((s) => s.bandPlan);
  const [menu, setMenu] = useState(false);
  const display = spec.display ?? panes.DEFAULT_DISPLAY;
  const set = useStore((s) => s.set);
  const [geom, setGeom] = useState<Geometry>({ center: spec.center, span: spec.span });

  useEffect(() => {
    let labelTimer: number | null = null;
    const pan = new Panadapter(
      traceRef.current!,
      scaleRef.current!,
      wfRef.current!,
      (g) => {
        const c = ctlRef.current;
        const rt = c?.panes.get(spec.key);
        if (rt && c && rt.timer === null) {
          rt.timer = window.setTimeout(() => {
            rt.timer = null;
            if (rt.viewId === null) return;
            c.sock.send({
              case: 'viewUpdate',
              value: { viewId: rt.viewId, params: { centerHz: pan.geom.center, spanHz: pan.geom.span, widthPx: pan.width } },
            } as never);
            // (another receiver in view: maybe another source)
            c.syncSources();
          }, 40);
        }
        if (overview) {
          if (ovSaveT !== null) window.clearTimeout(ovSaveT);
          ovSaveT = window.setTimeout(() => {
            ovSaveT = null;
            dockEdit((l) => D.overviewSet(l, { center: pan.geom.center, span: pan.geom.span }));
          }, 600);
        } else saveGeometry(spec.key, g);
        if (labelTimer === null)
          labelTimer = window.setTimeout(() => {
            labelTimer = null;
            setGeom({ ...pan.geom });
          }, 150);
      },
      ovRef.current,
      tipRef.current,
    );
    panRef.current = pan;
    pan.setPalette(useStore.getState().palette);
    pan.spec = { ...display.spec };
    pan.wfLevels = { ...display.wf };
    pan.setGeometry({ center: spec.center, span: spec.span });
    pan.onClick = (hz) => ctlRef.current?.click(spec.key, hz);
    pan.onGrab = (g, hz) => grabbed(g, hz);
    wireNotches(pan);
    // Spots: labelled while labels are on; a click tunes the selected receiver to one.
    pan.onSpot = (s) => (s.source === 'voice' || s.source === 'qrm' ? spotsctl.tuneSelected(SG.tuneHz(s.hz, useStore.getState().spotCfg.sig, spotsctl.stepNow()), s.mode) : spotsctl.tuneTo(s));
    // (coloured by what the logbook has worked, when that's on; Voice spots and QRM markers in their settings' colours)
    // (a FreeDV Reporter station transmitting keeps its own colour)
    pan.spotColour = (s) => SG.markColour(s, useStore.getState().spotCfg.sig) ?? (s.source === 'eibi' || (s.source === 'freedv' && s.argb) ? null : spotsctl.workedColour(s));
    // (smart spot filtering: voice spots with no voice found near them dimmed)
    pan.spotAlpha = (s) => spotsctl.smartAlpha(s);
    // (a station's spot with voice found on it carries the voice mark, rather than a Voice spot beside it)
    let voiced = new Set<object>();
    pan.spotMark = (s) => (voiced.has(s) ? useStore.getState().spotCfg.sig.colours.voice : null);
    pan.spotTitle = (s) => spotsE.spotTitle(s, useStore.getState().spotCfg.split);
    // Bookmarks: marked over the spectrum, a click tunes to one; a right-click (or a finger held) opens the pane's menu.
    pan.onMark = (m) => bmctl.recallId(m.id, ctlRef.current?.rxFor(spec.key, m.hz) ?? null);
    pan.onMenu = (at) => openPanMenu({ ...at, hz: Math.max(0, Math.min(T.F_MAX, at.hz)), rx: ctlRef.current?.rxFor(spec.key, at.hz) ?? null });
    const offMarks = bmctl.watchMarks((marks) => {
      pan.marks = marks;
      pan.invalidate();
    });
    pan.offsetAt = xvtrctl.offsetAt;
    pan.spotAt = xvtrctl.spotAt;
    // The overview: the other panes' spans shaded, receivers as flags.
    if (overview) {
      pan.overview = true;
      pan.regionsOf = () => {
        const c = ctlRef.current;
        if (!c) return [];
        const st = useStore.getState();
        const out: Region[] = [];
        for (const [k, rt] of c.panes) {
          const g = rt.pan.geom;
          if (k === OVERVIEW || g.span >= 30e6) continue;
          out.push({ lo: g.center - g.span / 2, hi: g.center + g.span / 2, label: paneLabel(st.bandPlan, g), focused: k === st.layout.focus });
        }
        return out;
      };
    }
    const showSpots = () => {
      const st = useStore.getState();
      // (the radio's signal scan with the spots: Voice spots and QRM markers)
      // (those the filters leave, as the list has them)
      const spots = spotsctl.shown();
      const marks = SG.toSpots(st.scan, st.spotCfg.voice, st.spotCfg.sig, st.bandPlan, spots, Date.now());
      voiced = SG.voiceOnSpots(st.scan, st.spotCfg.voice, st.spotCfg.sig, st.bandPlan, spots);
      pan.spots = st.spotCfg.labels && !overview ? (marks.length ? [...spots, ...marks] : spots) : [];
      pan.invalidate();
    };
    showSpots();
    const unsubSpots = useStore.subscribe((s, prev) => {
      if (s.spots !== prev.spots || s.spotCfg !== prev.spotCfg || s.scan !== prev.scan || s.bandPlan !== prev.bandPlan) showSpots();
    });
    // (the worked colours follow the logbook, and the country table once it's in)
    const offLogSpots = LB.useLog.subscribe((l, was) => (l.lookup !== was.lookup || l.books !== was.books) && showSpots());
    const offCtySpots = cty.onReady(showSpots);
    // FT decodes: their senders labelled on the waterfall in their slots; a click answers one (its decoder's
    // double-click: the other cycle, Enable Tx on), the decoder's window brought forward to follow the QSO.
    pan.onFtCall = (c) => {
      const q = decwin.ftQsoOf(c.rx);
      if (!q) return;
      void q.doubleClick(c.decode, []);
      decwin.show(c.rx);
    };
    let ftOffs: (() => void)[] = [];
    const showFt = () => {
      const me = loadStation().call;
      const now = Date.now();
      pan.ftCalls = overview || !ftcalls.shownOn('pan') ? [] : decoders.ftInstances().flatMap(([rx, inst]) => ftfilter.callsPassing(ftcalls.callsOf(rx, inst.get().decodes, me, now), ftfilter.filterOf(rx)));
      pan.invalidate();
    };
    const watchFt = () => {
      for (const f of ftOffs) f();
      ftOffs = decoders.ftInstances().map(([, inst]) => inst.subscribe(showFt));
      showFt();
    };
    watchFt();
    const offDecoders = decoders.onChange(watchFt);
    const offShown = ftcalls.onShown(showFt);
    const offFilter = ftfilter.onFilter(showFt);
    const unwatchFt = () => {
      offDecoders();
      offShown();
      offFilter();
    };
    const c = ctlRef.current;
    if (c) {
      c.panes.set(spec.key, { pan, viewId: null, timer: null, paused: false, views: null, src: 0, gen: 0 });
      c.syncMarks(pan);
      c.createView(spec.key);
    } else early.set(spec.key, pan);
    // (the pane's own window's observer: one from another window doesn't see it resize)
    const win = (wfRef.current!.ownerDocument.defaultView ?? window) as Window & typeof globalThis;
    const ro = new win.ResizeObserver(() => {
      pan.invalidate();
      const rt = ctlRef.current?.panes.get(spec.key);
      if (rt?.viewId != null) ctlRef.current!.sock.send({ case: 'viewUpdate', value: { viewId: rt.viewId, params: { widthPx: pan.width } } } as never);
    });
    ro.observe(wfRef.current!);
    return () => {
      ro.disconnect();
      unsubSpots();
      offMarks();
      offLogSpots();
      offCtySpots();
      unwatchFt();
      for (const f of ftOffs) f();
      if (labelTimer !== null) window.clearTimeout(labelTimer);
      early.delete(spec.key);
      const c2 = ctlRef.current;
      const rt = c2?.panes.get(spec.key);
      if (c2 && rt) {
        if (rt.viewId !== null) {
          c2.sock.send({ case: 'viewDelete', value: { viewId: rt.viewId } } as never);
          wide.gone(rt.viewId);
        }
        c2.panes.delete(spec.key);
      }
      pan.destroy();
    };
    // The pane's panadapter lives as long as the pane.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // A band button (or the layout) moved this pane.
  useEffect(() => {
    const rt = ctlRef.current?.panes.get(spec.key) ?? null;
    const pan = rt?.pan ?? early.get(spec.key);
    if (pan && (Math.abs(pan.geom.center - spec.center) > 1 || Math.abs(pan.geom.span - spec.span) > 1)) pan.setGeometry({ center: spec.center, span: spec.span });
  }, [spec.center, spec.span, spec.key]);

  // The display settings: the views shown and the levels.
  useEffect(() => {
    const pan = ctlRef.current?.panes.get(spec.key)?.pan ?? early.get(spec.key);
    if (!pan) return;
    pan.spec = { ...display.spec };
    pan.wfLevels = { ...display.wf };
    if (pan.peak.mode !== display.peak) pan.peak.clear();
    pan.peak.mode = display.peak;
    pan.timeMarks = display.times;
    if (pan.smooth !== display.smooth) pan.smooth = display.smooth;
    pan.wfView = display.show === 'spectrum' ? '2d' : display.wfView;
    pan.depthS = display.wfDepth;
    pan.height = display.wfHeight;
    pan.invalidate();
  }, [display, spec.key]);
  const peakClear = () => {
    const pan = ctlRef.current?.panes.get(spec.key)?.pan ?? early.get(spec.key);
    pan?.peak.clear();
    pan?.invalidate();
  };
  const setDisplay = (d: Partial<panes.Display>) => {
    if (overview) return dockEdit((l) => D.overviewSet(l, { display: panes.cleanDisplay({ ...display, ...d }) }));
    const l = panes.setPaneDisplay(useStore.getState().layout, spec.key, { ...display, ...d });
    panes.saveLayout(l);
    set({ layout: l });
  };
  /** Auto to manual starts from what auto shows now. */
  const levelsToggle = (which: 'spec' | 'wf') => {
    const pan = ctlRef.current?.panes.get(spec.key)?.pan ?? early.get(spec.key);
    const cur = display[which];
    if (cur.auto && pan) {
      const a = which === 'spec' ? pan.autoSpec : pan.autoWf;
      setDisplay({ [which]: { auto: false, lo: Math.round(a.lo), hi: Math.round(a.hi) } });
    } else setDisplay({ [which]: { ...cur, auto: !cur.auto } });
  };

  const focus = () => {
    if (!focused && !overview) set({ layout: { ...useStore.getState().layout, focus: spec.key } });
  };
  return (
    <section
      className={`pane pan ${focused ? 'focus' : ''} ${many ? 'many' : ''} ${overview ? 'overview-pane' : ''}`}
      data-show={display.show}
      style={{ ['--split' as string]: display.split }}
      onPointerDownCapture={focus}
      aria-label={paneLabel(plan, geom)}
    >
      <canvas ref={traceRef} className="pan-trace" />
      <canvas ref={scaleRef} className="pan-scale" />
      <canvas ref={wfRef} className="pan-wf" />
      <canvas ref={ovRef} className="pan-ov" aria-hidden />
      <div ref={tipRef} className="pan-tip" aria-hidden hidden />
      <div className="pane-tag" ref={tagRef}>
        {overview && <FilterTag />}
        <PaneSource paneKey={spec.key} />
        {overview && <span>Overview{geom.span < 30e6 ? ` · ${paneLabel(plan, geom)}` : ''}</span>}
        {overview && geom.span < 30e6 && (
          <button title="Back to HF, 0–30 MHz (zoom out for the rest, to 38.4)" onClick={() => ctlRef.current?.panes.get(OVERVIEW)?.pan.setGeometry(D.OVERVIEW_VIEW)}>
            Full
          </button>
        )}
        {/* (its band, one pane or several; off any band, its frequency only where several need telling apart) */}
        {!overview && (many || (geom.span < 30e6 && bandplan.at(plan, geom.center).band)) && <span>{paneLabel(plan, geom)}</span>}
        {!overview && !popped && <PaneTx view={geom} paneKey={spec.key} />}
        {!overview && !popped && <PaneDecode view={geom} paneKey={spec.key} />}
        <button className={menu ? 'on' : ''} aria-expanded={menu} aria-label="Display settings" title="Views (spectrum, waterfall: 2D or 3D) and levels" onClick={() => setMenu(!menu)}>
          ◧
        </button>
        {!overview && !popped && windows.available() && (
          <button
            aria-label="Pop out"
            title="Pop this pane's receiver out into a window of its own (the active receiver if it's here)"
            onClick={(e) => {
              e.stopPropagation();
              const st = useStore.getState();
              const g = ctlRef.current?.panes.get(spec.key)?.pan.geom ?? spec;
              const src = st.paneSources[spec.key] ?? 0;
              const list = Object.values(st.receivers)
                .filter((r) => panes.sourceOf(r.receiverId, st.receivers) === src)
                .map((r) => ({ id: r.receiverId, freq: Number(r.params?.freqMhz ?? 0n) / 1000 }));
              const rx = panes.paneReceiver(list, st.selectedRx, g);
              if (rx === null) return notify('No receiver in this pane to pop out: tune one in it first');
              if (!popouts.popOut(spec.key, rx)) notify('The browser didn’t open the window: pop-ups are blocked for this page');
            }}
          >
            ↗
          </button>
        )}
        {many && !overview && (
          <button
            aria-label="Close this pane"
            title="Close this pane (its receivers keep running)"
            onClick={(e) => {
              e.stopPropagation();
              const l = panes.removePane(useStore.getState().layout, spec.key);
              panes.saveLayout(l);
              set({ layout: l });
            }}
          >
            ✕
          </button>
        )}
      </div>
      {menu && (
        <div className="pane-menu" onPointerDown={(e) => e.stopPropagation()}>
          <div className="seg" role="radiogroup" aria-label="Views">
            {(
              [
                ['both', 'Both'],
                ['spectrum', 'Spectrum'],
                ['waterfall', 'Waterfall'],
              ] as [panes.Show, string][]
            ).map(([v, n]) => (
              <button key={v} role="radio" aria-checked={display.show === v} className={display.show === v ? 'on' : ''} onClick={() => setDisplay({ show: v })}>
                {n}
              </button>
            ))}
          </div>
          {display.show === 'both' && (
            <Num label="Split" value={Math.round(display.split * 100)} min={15} max={85} step={1} unit="%" title="The spectrum's share of the height" onChange={(v) => setDisplay({ split: v / 100 })} />
          )}
          {display.show !== 'waterfall' && (
            <fieldset>
              <legend>
                Spectrum{' '}
                <button className={`btn ${display.spec.auto ? 'on' : ''}`} aria-pressed={display.spec.auto} title="Follow the noise floor and the strongest signals" onClick={() => levelsToggle('spec')}>
                  Auto
                </button>
              </legend>
              <Num label="Top" value={display.spec.hi} min={-120} max={0} step={1} unit="dB" disabled={display.spec.auto} onChange={(v) => setDisplay({ spec: { ...display.spec, hi: Math.max(v, display.spec.lo + 10) } })} />
              <Num label="Bottom" value={display.spec.lo} min={-180} max={-40} step={1} unit="dB" disabled={display.spec.auto} onChange={(v) => setDisplay({ spec: { ...display.spec, lo: Math.min(v, display.spec.hi - 10) } })} />
              <div className="pane-row">
                <span className="st-l">Peak</span>
                <span className="seg" role="radiogroup" aria-label="Peak hold">
                  {(
                    [
                      ['off', 'Off', 'No peak trace'],
                      ['hold', 'Hold', 'The highest level each frequency has reached, until cleared'],
                      ['decay', 'Decay', 'The peaks, falling 6 dB a second'],
                    ] as [PeakMode, string, string][]
                  ).map(([v, n, t]) => (
                    <button key={v} role="radio" aria-checked={display.peak === v} className={display.peak === v ? 'on' : ''} title={t} onClick={() => setDisplay({ peak: v })}>
                      {n}
                    </button>
                  ))}
                </span>
                {display.peak !== 'off' && (
                  <button className="btn" title="Start the peaks again" onClick={peakClear}>
                    Clear
                  </button>
                )}
              </div>
            </fieldset>
          )}
          {display.show !== 'spectrum' && (
            <fieldset>
              <legend>
                Waterfall{' '}
                <button className={`btn ${display.wf.auto ? 'on' : ''}`} aria-pressed={display.wf.auto} title="Black at the noise floor, ~40 dB of colour above it" onClick={() => levelsToggle('wf')}>
                  Auto
                </button>
              </legend>
              <div className="pane-row">
                <span className="st-l">View</span>
                <span className="seg" role="radiogroup" aria-label="Waterfall view">
                  {(
                    [
                      ['2d', '2D', 'A heat map: the classic waterfall'],
                      ['3d', '3D', 'A perspective surface: recent lines receding into the distance'],
                      ['both', '2D+3D', 'Both: the 3D view above the heat map, the newest lines meeting in the middle'],
                    ] as [W3.WfView, string, string][]
                  ).map(([v, n, t]) => (
                    <button key={v} role="radio" aria-checked={display.wfView === v} className={display.wfView === v ? 'on' : ''} title={t} onClick={() => setDisplay({ wfView: v })}>
                      {n}
                    </button>
                  ))}
                </span>
              </div>
              {display.wfView !== '2d' && (
                <>
                  <Num label="Depth" value={display.wfDepth} min={W3.MIN_DEPTH_S} max={W3.MAX_DEPTH_S} step={1} unit="s" title="The 3D view's history, front to back" onChange={(v) => setDisplay({ wfDepth: v })} />
                  <Num label="Height" value={display.wfHeight} min={W3.MIN_HEIGHT} max={W3.MAX_HEIGHT} step={5} unit="%" title="The 3D view's ridges: how tall a strong signal stands" onChange={(v) => setDisplay({ wfHeight: v })} />
                </>
              )}
              <Num label="Floor" value={display.wf.lo} min={-180} max={-40} step={1} unit="dB" disabled={display.wf.auto} title="The level shown black" onChange={(v) => setDisplay({ wf: { ...display.wf, lo: Math.min(v, display.wf.hi - 5) } })} />
              <Num label="Ceiling" value={display.wf.hi} min={-150} max={0} step={1} unit="dB" disabled={display.wf.auto} title="The level shown white" onChange={(v) => setDisplay({ wf: { ...display.wf, hi: Math.max(v, display.wf.lo + 5) } })} />
              <div className="pane-row">
                <button className={`btn ${display.times ? 'on' : ''}`} aria-pressed={display.times} title="Local time marks down the waterfall's right edge" onClick={() => setDisplay({ times: !display.times })}>
                  Time marks
                </button>
                <button
                  className={`btn ${display.smooth ? 'on' : ''}`}
                  aria-pressed={display.smooth}
                  title="Smooth: each line slides into the waterfall, and the spectrum eases to it, over the time to the next (off: each line at once, less drawing)"
                  onClick={() => setDisplay({ smooth: !display.smooth })}
                >
                  Smooth
                </button>
              </div>
            </fieldset>
          )}
        </div>
      )}
    </section>
  );
}

/** The panadapter's notch gestures (placing selects the receiver it is placed in, as a drag does). */
function wireNotches(pan: Panadapter): void {
  pan.onNotchAdd = (id, hz) => {
    useStore.setState({ selectedRx: id });
    notch.addAt(id, hz);
  };
  pan.onNotchRemove = (id, i) => notch.removeAt(id, i);
  pan.onNotchWidth = (id, i, dir) => notch.widthStep(id, i, dir);
  pan.onTuneSteps = (id, n) => tune.tuneSteps(id, n);
  // A click on another receiver selects it (and, like any click, starts the audio: browsers need a gesture).
  pan.onSelect = (id) => {
    void ctlRef.current?.audio.start().then(() => useStore.setState({ audioOn: true }), () => {});
    if (useStore.getState().selectedRx !== id) useStore.setState({ selectedRx: id });
  };
  pan.wheelMode = () => useStore.getState().wheel;
}

/** Receivers being created for a recalled layout, by client ref: their place in the mix. */
const pendingStrips = new Map<bigint, mixer.Strip>();
/** Receivers being restored (by their clientRef): their roles. Saving waits until they're all back. */
const restoring = new Map<bigint, { i: number; selected: boolean; tx: boolean; locked: boolean; decoder?: DS.DecoderSpec; stt?: SttSpec }>();
/** The restore's receivers as they come back (index → id), and the dual watch to set once they all have. */
let restoredIds: number[] = [];
let pendingTrack: station.Saved['track'] = null;
// The station saved as it changes, for the radio it's on: within a moment of a change, by content (the RF gain
// and the receivers' reports come as new copies of the same, and must not put the save off).
const stationSave = new Settle(400);
useStore.subscribe((s, p) => {
  if (s.receivers === p.receivers && s.mix === p.mix && s.locked === p.locked && s.selectedRx === p.selectedRx && s.txRx === p.txRx && s.track === p.track && s.rxGain === p.rxGain && s.decoders === p.decoders && s.transcribe === p.transcribe) return;
  if (s.bound === null || restoring.size > 0 || Object.keys(s.receivers).length === 0) return;
  const r = s.radios.find((x) => x.radioId === s.bound);
  if (!r) return;
  const mac = macKey(r.mac);
  const snap = station.snapshot(s, 0);
  stationSave.offer(`${mac}|${JSON.stringify(snap)}`, () => {
    if (restoring.size > 0) return;
    station.save(localStorage, mac, { ...snap, at: Date.now() });
  });
});

// The decoders running: one per receiver that has one, fed its audio, window or no window.
useStore.subscribe((s, p) => {
  if (s.decoders === p.decoders) return;
  decoders.sync(s.decoders, (rx) => vfo.rxHz(useStore.getState().receivers[rx]?.params));
  // (a WSPR or FST4W decoder's transmitting runs beside it, window or not: band hopping goes on with the window closed)
  for (const [rx, d] of Object.entries(s.decoders)) {
    if (d.kind === 'wspr') decwin.wsprDriver(Number(rx));
    if (d.kind === 'fst4w') decwin.fst4wDriver(Number(rx));
  }
});

// The transcriptions running, the same way; and their receivers' dials (a retune starts the transcript afresh).
useStore.subscribe((s, p) => {
  if (s.transcribe !== p.transcribe) sttruns.sync(s.transcribe, sttwin.env);
  if (s.receivers !== p.receivers || s.selectedRx !== p.selectedRx || s.txRx !== p.txRx || (s.tx === null) !== (p.tx === null)) sttruns.transmits(sttwin.transmitsOn);
  if (s.receivers !== p.receivers) sttruns.tuned((rx) => vfo.rxHz(useStore.getState().receivers[rx]?.params));
});

// RADE: each receiver in RADE decodes here (its speech played in place of its own audio: applyMix); one switched into
// it opens the RADE panel (not one that comes back in RADE: a restore, a reconnect).
useStore.subscribe((s, p) => {
  if (s.receivers === p.receivers) return;
  const rade = Object.entries(s.receivers)
    .filter(([, r]) => r.params?.mode === Mode.RADE)
    .map(([id]) => Number(id));
  raderuns.sync(rade, (rx) => vfo.rxHz(useStore.getState().receivers[rx]?.params));
  // (SQL switched on a receiver in RADE, here or by another page: next time it goes into RADE, the same)
  for (const id of rade) {
    const c = radesql.chosen(s.receivers[id]?.params, p.receivers[id]?.params);
    if (c !== undefined) P.put('radeSql', c);
  }
  if (rade.some((id) => p.receivers[id] && p.receivers[id].params?.mode !== Mode.RADE) && !windows.focus('p-rade')) dockEdit((l) => D.show(l, 'rade', true));
  reside(rade);
});
const resided = new Set<string>();
/** A receiver in RADE on the wrong sideband for its dial (as one restored or made elsewhere may be, or the version
 *  changed): its passband sent, which the socket puts on its side; once for each passband. */
function reside(rade: number[]): void {
  const s = useStore.getState();
  const v = raderuns.useRade.getState().version;
  for (const id of rade) {
    const q = s.receivers[id]?.params;
    if (!q) continue;
    const lsb = radeside.lsbFor(id, xvtrctl.shown(Number(q.freqMhz ?? 0n) / 1000), v, raderuns.useRade.getState().side);
    const key = `${id}:${q.lowHz}:${q.highHz}:${lsb}`;
    if ((q.highHz ?? 0) <= 0 === lsb || resided.has(key)) continue;
    resided.add(key);
    s.send({ case: 'receiverUpdate', value: { receiverId: id, params: { lowHz: q.lowHz, highHz: q.highHz } } } as never);
  }
}

ftfiles.setSession(() => kv.session?.id ?? null);

raderuns.useRade.subscribe((n, o) => {
  if (n.version === o.version && n.side === o.side) return;
  const st = useStore.getState();
  reside(Object.keys(st.receivers).map(Number).filter((id) => st.receivers[id]?.params?.mode === Mode.RADE));
});

fdvctl.start();

// (decoding both versions, a signal locked to in one: the transmitter answers in it, the V1/V2 choice pulsing. Only
// the receiver the station reports; its side kept while it stays there, whatever the new version's rule says)
raderuns.onHeardIn((rx, v) => {
  if (fdvctl.radeReceiver() !== rx || v === raderuns.useRade.getState().version) return;
  const q = useStore.getState().receivers[rx]?.params;
  if (!q) return;
  radeside.follow(rx, xvtrctl.shown(Number(q.freqMhz ?? 0n) / 1000), (q.highHz ?? 1) <= 0 ? 'LSB' : 'USB');
  raderuns.setVersion(v, true);
});

let recallRef = 1000n;
let bandStacks: bandstack.Stacks = bandstack.load();

/** A dragged passband edge or passband (from a pane): the receiver's new edges or frequency, or the transmitter's
 * edges. Sent at most once a frame. */
let grabPending: { g: Grab; hz: number } | null = null;
function grabbed(g: Grab, hz: number): void {
  if (grabPending === null) requestAnimationFrame(sendGrab);
  grabPending = { g, hz };
}
function sendGrab(): void {
  const p = grabPending;
  grabPending = null;
  if (!p) return;
  const st = useStore.getState();
  const { g, hz } = p;
  if (!('id' in g)) {
    st.txEdge?.(g.kind === 'txLo' ? 'lo' : 'hi', hz);
    return;
  }
  if (g.kind === 'notch') {
    notch.moveTo(g.id, g.index, hz);
    return;
  }
  const r = st.receivers[g.id];
  if (!r?.params) return;
  if (g.id !== st.selectedRx) useStore.setState({ selectedRx: g.id });
  // (Where it listens: the dial plus RIT. A dragged passband moves the dial, the RIT staying as it is.)
  const f = vfo.rxHz(r.params);
  const rit = vfo.ritHz(r.params);
  const m = r.params.mode;
  const send = (params: object) => st.send({ case: 'receiverUpdate', value: { receiverId: g.id, params } } as never);
  if (g.kind === 'rxBody') {
    const step = m === Mode.AM || m === Mode.SAM || m === Mode.FM ? 100 : 10;
    tune.tuneTo(g.id, Math.round((hz - rit) / step) * step, {}, false);
    return;
  }
  // (edges are offsets from the carrier: CW, AM, SAM and FM centred on it, SSB on its side; engine/passband.ts)
  // (from the passband as drawn: the adaptive filter's while it runs, which the drag then turns off)
  const [pl, ph] = applied(r, st.adaptive[g.id]);
  const [lowHz, highHz] = dragEdge(m, pl, ph, g.kind === 'rxLo' ? 'lo' : 'hi', hz - f);
  if (lowHz !== r.params.lowHz || highHz !== r.params.highHz) send({ lowHz, highHz });
}

export function App() {
  // The page's title: the session, and the radio it's connected to.
  const radio = useRadioName();
  const session = useStore((s) => s.savedSession?.name);
  useEffect(() => {
    document.title = session ? `${session} · ${radio}` : radio;
  }, [session, radio]);
  const lineRate = useStore((s) => s.lineRate);
  const layout = useStore((s) => s.layout);
  const plan = useStore((s) => s.bandPlan);
  const set = useStore((s) => s.set);
  const [phone, setPhone] = useState(() => matchMedia(PHONE).matches);
  // The overview over the panes (desktop): its settings, and its height while its edge is dragged.
  const ov = useDock((s) => s.layout.overview);
  const bottomOn = useDock((s) => s.layout.bottom);
  const [ovH, setOvH] = useState<number | null>(null);
  const ovDrag = useRef<{ y: number; h: number } | null>(null);
  const keyed = useStore((s) => !!s.tx?.keyed);
  // Panes in windows of their own (not drawn here); opening the ones a restore left out.
  const pops = useStore((s) => s.pops);
  const decoders = useStore((s) => s.decoders);
  const transcribe = useStore((s) => s.transcribe);
  const transcriptsOpen = useStore((s) => s.transcriptsOpen);
  // the logbooks: read, and followed as any page changes them
  useEffect(() => LB.start(), []);
  useEffect(() => popouts.start(), []);
  useEffect(() => hearrun.start(), []);

  useEffect(() => {
    const mq = matchMedia(PHONE);
    const on = () => setPhone(mq.matches);
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  }, []);

  useEffect(() => {
    const set = useStore.getState().set;
    let db = new Float32Array(0);
    let autoTake = false;
    /** Each radio's MAC address as last listed on this connection: one changed takes what's kept for it along. */
    const macs = new Map<number, string>();
    /** A receiver this client asked for: select it when it arrives. */
    let selectNew = false;
    const paneRts = new Map<number, PaneRt>();
    const latency = new Latency();
    /** The radio's state gone from the page (unbound, or the socket closed): its views, receivers and decoders. */
    const dropRadio = () => {
      for (const rt of paneRts.values()) {
        rt.viewId = null;
        rt.views = null;
        rt.pan.clear();
      }
      wide.onBound(false);
      skimmer().setRadio(null);
      const st = useStore.getState();
      for (const rt of paneRts.values()) rt.src = 0;
      // (receivers on UberSDR instances, KiwiSDR (Offload) boxes and USB SDRs need no radio: they stay while the
      // connection does)
      const stays = (id: number) => st.connected && panes.offRadio(st.receivers[id]);
      const gone = Object.keys(st.receivers).map(Number).filter((id) => !stays(id));
      for (const id of gone) audio.remove(id);
      const receivers = Object.fromEntries(Object.entries(st.receivers).filter(([id]) => stays(Number(id))));
      const streams = Object.fromEntries(Object.entries(st.streams).filter(([id]) => stays(Number(id))));
      const left = Object.keys(receivers).map(Number);
      const selectedRx = st.selectedRx !== null && stays(st.selectedRx) ? st.selectedRx : (left[0] ?? null);
      set({ bound: null, view: null, status: null, windows: null, rxGain: null, rxGains: {}, receivers, streams, selectedRx });
      // (after the receivers: the station kept for the radio keeps its decoders, to come back with them)
      for (const id of Object.keys(st.decoders).map(Number)) if (!stays(id)) decwin.gone(id);
      for (const id of Object.keys(st.transcribe).map(Number)) if (!stays(id)) sttwin.gone(id);
      // (diversity is the radio's: every receiver's state and window goes with it)
      divctl.reset();
      // (the server's views went with the radio: the UberSDR receiver's or the box's, again)
      syncSources();
    };
    // A receiver tuned from anywhere but the pane itself (the readout, keys, the wheel's steps, CAT, a memory): the
    // panes that were showing it keep it in view (the overview too), but not one that is another receiver's as well,
    // nor by a band button any but the focused one: panes.goesAlong.
    tune.follow.fn = (id, from, to, band) => {
      const st = useStore.getState();
      const focus = st.layout.focus;
      const fp = paneRts.get(focus);
      const focusHas = !!fp && panes.shows(fp.pan.geom, from);
      const src = srcOfRx(id);
      const others = Object.keys(st.receivers).map(Number).filter((x) => x !== id && srcOfRx(x) === src).map(tune.dialOf);
      for (const [key, rt] of paneRts) {
        // (only panes drawing its spectrum)
        if (srcOf(key) !== src) continue;
        const p = { focused: key === focus, own: popouts.receiverOf(key) === id, others: others.some((hz) => panes.shows(rt.pan.geom, hz)) };
        if (key !== OVERVIEW && !panes.goesAlong(p, band, focusHas)) continue;
        const g = panes.followTune(rt.pan.geom, from, to);
        if (g) rt.pan.setGeometry(g);
      }
    };
    const audio = new AudioOut();
    audio.onStats = (st) => set({ buffered: st.length ? Math.max(...st.map((x) => x.buffered)) : 0 });
    const focusedView = () => {
      const st = useStore.getState();
      set({ view: paneRts.get(st.layout.focus)?.views ?? null });
    };
    const applyMix = () => {
      const st = useStore.getState();
      const ids = Object.keys(st.receivers).map(Number);
      // (the selected one only: with the one it's watched with, the dual watch's or the A/B pair's in stereo)
      const o = V.order(ids);
      const pair: [number, number][] = [];
      if (st.track) pair.push([st.track.a, st.track.b]);
      if (o.length > 1 && V.isStereo(st.mix, o[0]!, o[1]!)) pair.push([o[0]!, o[1]!]);
      const only = st.hear === 'sel' ? mixer.heardOnly(ids, st.selectedRx, pair) : undefined;
      // (a receiver played on the server computer's device: not here, though still heard; the server given the same
      // gain and pan to play it at)
      const out = hostaudio.useHost.getState().out;
      hostaudio.prune(ids);
      heardGains.clear();
      for (const [id, mixed] of mixer.gains(st.mix, ids, st.volume, only, sttruns.ducked())) {
        // (SO2R: this window's radio muted or put in one ear by the RX focus, over the mix)
        const g = so2r.place(mixed, st.so2r);
        const device = hostaudio.outOf(V.letter(ids, id), out);
        // (RADE: the speech decoded here at the receiver's gain, its own audio (the modem's) silent meanwhile; out of
        // sync the band is heard, unless its squelch is on. On the server computer's device, the speech is sent up
        // and played there in place of the receiver's own.)
        const rade = raderuns.running(id);
        const sync = rade && raderuns.inSync(id);
        const own = rade && (sync || st.receivers[id]?.params?.squelch?.on) ? 0 : g.gain;
        audio.setGain(id, own, g.pan, !!device);
        if (rade) {
          audio.setGain(raderuns.speechId(id), g.gain, g.pan, !!device);
          speech.add(id);
        }
        hostaudio.route(id, { device, gain: sync ? g.gain : own, pan: g.pan, pageAudio: sync }, (m) => st.send(m as never));
        // (played here only once the browser lets audio start)
        heardGains.set(id, { gain: device || st.audioOn ? g.gain : 0 });
      }
      // (receivers out of RADE, or gone: their speech's stream and upload too)
      for (const id of [...speech]) {
        if (raderuns.running(id)) continue;
        speech.delete(id);
        audio.remove(raderuns.speechId(id));
        uploads.get(id)?.close();
        uploads.delete(id);
      }
      syncHeard();
    };
    const speech = new Set<number>();
    const uploads = new Map<number, SpeechUpload>();
    const offRadeSync = raderuns.onSync(applyMix);
    // (a RADE receiver's squelch: what's heard out of sync)
    const radeSq = (s: ReturnType<typeof useStore.getState>) =>
      Object.entries(s.receivers)
        .filter(([, r]) => r.params?.mode === Mode.RADE)
        .map(([id, r]) => `${id}:${r.params?.squelch?.on ? 1 : 0}`)
        .join();
    const offRadeSq = useStore.subscribe((s, p) => s.receivers !== p.receivers && radeSq(s) !== radeSq(p) && applyMix());
    // The receivers whose audio is used (heard as mixed, or decoded or transcribed here), for the server: their NR
    // runs, the others' rests.
    const heardGains = new Map<number, { gain: number }>();
    const syncHeard = () => {
      const st = useStore.getState();
      if (!st.connected) return;
      const ids = Object.keys(st.receivers).map(Number);
      rxheard.sync(ids, rxheard.used(ids, heardGains), (m) => st.send(m as never));
    };
    const offTapChange = rxtap.onChange(syncHeard);
    const offHostOut = hostaudio.useHost.subscribe((s, p) => s.out !== p.out && applyMix());
    const offDuck = sttruns.onDuck(applyMix);
    const syncMarks = (pan: Panadapter) => {
      const st = useStore.getState();
      const many = Object.keys(st.receivers).length > 1;
      // (the pane's own: its source's receivers, lettered among them all)
      const key = [...paneRts].find(([, rt]) => rt.pan === pan)?.[0];
      pan.rxs = Object.values(st.receivers).flatMap((r, i) => {
        if (key !== undefined && !ownsRx(key, r.receiverId)) return [];
        const f = vfo.rxHz(r.params);
        // (SAM on one sideband: that side, and the carrier for its lock.)
        const side = r.params?.mode === Mode.SAM ? (r.params?.samSideband ?? 0) : 0;
        // (the adaptive filter's passband while it runs: what is heard)
        const [pl, ph] = applied(r, st.adaptive[r.receiverId]);
        const lo = side === 2 ? Math.max(pl, -150) : pl;
        const hi = side === 1 ? Math.min(ph, 150) : ph;
        const bw = ph - pl;
        const auto = st.adaptive[r.receiverId]?.active ? ' AUTO' : '';
        const mode = (MODES.find(([m]) => m === r.params?.mode)?.[1] ?? '') + (side === 1 ? '-L' : side === 2 ? '-U' : '');
        const rit = vfo.ritHz(r.params);
        const label = `${many ? `${String.fromCharCode(65 + i)} ` : ''}${mode} ${bw >= 1000 ? `${+(bw / 1000).toFixed(2)}k` : bw}${auto}${rit ? ` RIT ${vfo.fmtOffset(rit)}` : ''}`;
        const ns = notchState(r.params?.notches);
        const zero = r.params?.mode === Mode.CWU || r.params?.mode === Mode.CWL;
        return [{ id: r.receiverId, freq: f, lo: f + lo, hi: f + hi, selected: r.receiverId === st.selectedRx, label, notches: ns.list, notchesOn: ns.on, zero }];
      });
      pan.tx = st.tx;
      pan.txEdges = st.txEdge !== null;
      pan.segments = st.bandPlan.bands.flatMap((b) => b.segments);
      const radio = st.radios.find((x) => x.radioId === st.bound);
      pan.txBands = radio && radio.capabilities & 1 ? radio.txBands.map((b) => [b.lowHz, b.highHz] as [number, number]) : [];
      pan.ddc = (st.windows?.windows ?? [])
        // (not the skimmer's own: nothing here is drawn from them)
        .filter((w) => w.state !== 1 && !skimOnly(w))
        .map((w) => ({ index: w.index, lo: w.flatLowHz, hi: w.flatHighHz, active: w.state === 3 }));
      pan.invalidate();
    };
    // The selected receiver always in a pane: selected, tuned or restored where no pane shows it (the overview
    // isn't one), the focused pane goes to it, its span kept. Only then: a pane dragged away from it stays.
    const shown = { sel: null as number | null, hz: NaN };
    const keepShown = () => {
      const was = useStore.getState();
      const sel = was.selectedRx;
      const hz = sel !== null && was.receivers[sel] ? tune.dialOf(sel) : NaN;
      if (sel === shown.sel && hz === shown.hz) return;
      // (the layout's panes not all up yet: later, when they are)
      if (paneRts.size - (paneRts.has(OVERVIEW) ? 1 : 0) < was.layout.panes.length) return;
      // (in a pane drawing its source: placed there first, which may move the focus)
      placeSelected();
      const st = useStore.getState();
      const views = [...paneRts].filter(([k]) => k !== OVERVIEW && (sel === null || !st.receivers[sel] || ownsRx(k, sel))).map(([k, rt]) => [k, rt.pan.geom] as [number, Geometry]);
      shown.sel = sel;
      shown.hz = hz;
      if (sel === null) return;
      const m = panes.bringIntoView(views, st.layout.focus, hz);
      if (!m) return;
      paneRts.get(m.key)!.pan.setGeometry(m.g);
      const layout = panes.setPaneGeometry(st.layout, m.key, m.g);
      panes.saveLayout(layout);
      set({ layout });
    };
    // The radio's signal scan: asked for while anything uses it (Voice spots, QRM markers, smart filtering, the Voice
    // scan panel open), again on each radio taken (the server's is that radio's); its report dropped when off.
    // Voice is looked for only within the band plan's amateur bands (sent with it, again when they change).
    let scanSent: { on: boolean; bound: number | null; bands: string } | null = null;
    const sendScan = () => {
      const st = useStore.getState();
      const on = st.bound !== null && SG.wanted(st.spotCfg.voice, st.spotCfg.sig, !!useDock.getState().slots.voicescan || !useDock.getState().docked);
      const bands = SG.scanBands(st.bandPlan);
      const bk = JSON.stringify(bands);
      if (scanSent && scanSent.on === on && scanSent.bound === st.bound && (!on || scanSent.bands === bk)) return;
      const was = scanSent;
      scanSent = { on, bound: st.bound, bands: bk };
      if (st.bound !== null && (on || was?.on)) sock.send({ case: 'scanSet', value: { on, bands } } as never);
      if (!on && st.scan) set({ scan: null });
    };
    const offScanDock = useDock.subscribe((s, p) => {
      if (s.slots.voicescan !== p.slots.voicescan || s.docked !== p.docked) sendScan();
    });
    const offMarks = useStore.subscribe((s, p) => {
      if (s.spotCfg !== p.spotCfg || s.bound !== p.bound || s.bandPlan !== p.bandPlan) sendScan();
      if (s.spotCfg.sig.smart && !p.spotCfg.sig.smart) spotsctl.smartOn();
    });
    // What each pane draws (panes.sourceOf): the radio's spectrum, one UberSDR receiver's, a KiwiSDR (Offload) box's,
    // a USB SDR's or another HL2's beside the radio (by its first receiver here). Kept until a selection moves it
    // (panes.placeSelection); its receiver gone, the radio's again (no radio: the selected receiver's source, or
    // any's). A pane in a window of its own: its receiver's. The overview: the radio's, or with none, an UberSDR
    // receiver's, a box's or a USB SDR's.
    const isRemote = (id: number | null | undefined) => id != null && panes.offRadio(useStore.getState().receivers[id]);
    const hasOwn = (id: number | null | undefined) => id != null && panes.ownSource(useStore.getState().receivers[id]);
    const srcOfRx = (id: number) => panes.sourceOf(id, useStore.getState().receivers);
    const srcOf = (key: number) => {
      const st = useStore.getState();
      const anyRemote = () => (isRemote(st.selectedRx) ? srcOfRx(st.selectedRx!) : srcOfRx(Object.values(st.receivers).find((r) => panes.offRadio(r))?.receiverId ?? 0));
      if (key === OVERVIEW) return st.bound === null ? anyRemote() : 0;
      const pop = popouts.receiverOf(key);
      if (pop !== null && st.receivers[pop]) return srcOfRx(pop);
      // (the source a selection gave it: the layout's, kept)
      const c = st.layout.panes.find((p) => p.key === key)?.src ?? 0;
      return hasOwn(c) ? srcOfRx(c) : st.bound === null ? anyRemote() : 0;
    };
    /** A view's source as its parameters say it: an UberSDR receiver's, a box's, or another HL2's (all three sent:
     * one replaces the others). */
    const viewSrc = (src: number) => panes.viewSource(src, useStore.getState().receivers);
    /** The selection last placed in a pane. */
    let placed: number | null = null;
    // A receiver selected: in the focused pane if it draws the receiver's source, else in one that does and shows
    // it (focused), else the focused pane draws its source from now on. Once each time the selection changes.
    const placeSelected = () => {
      const st = useStore.getState();
      const sel = st.selectedRx;
      if (sel === placed) return;
      if (sel === null || !st.receivers[sel]) {
        placed = sel;
        return;
      }
      // (the focused pane not up yet: when it is)
      if (!paneRts.has(st.layout.focus)) return;
      placed = sel;
      const src = srcOfRx(sel);
      const hz = tune.dialOf(sel);
      const list = [...paneRts].filter(([k]) => k !== OVERVIEW && popouts.receiverOf(k) === null).map(([k, rt]) => [k, srcOf(k), panes.shows(rt.pan.geom, hz)] as [number, number, boolean]);
      const p = panes.placeSelection(list, st.layout.focus, src);
      // (kept from now on, also where the pane only followed the selection: no radio, nothing of its own)
      const layout = { ...panes.setPaneSource(st.layout, p.focus, src), focus: p.focus };
      if (JSON.stringify(layout) === JSON.stringify(st.layout)) return;
      panes.saveLayout(layout);
      set({ layout });
    };
    /** A receiver drawn in this pane (its source's). */
    const ownsRx = (key: number, id: number) => srcOfRx(id) === srcOf(key);
    /** What each pane draws, for its tag, Decode buttons and Pop out. */
    const publishSources = () => {
      const now: Record<number, number> = {};
      for (const [key, rt] of paneRts) if (rt.src) now[key] = rt.src;
      const was = useStore.getState().paneSources;
      if (JSON.stringify(now) !== JSON.stringify(was)) set({ paneSources: now });
    };
    const createView = (key: number) => {
      const rt = paneRts.get(key);
      // (a pane up: the selected receiver may now be checked against them all)
      keepShown();
      const src = srcOf(key);
      if (!rt || rt.viewId !== null || (useStore.getState().bound === null && !src)) return;
      const st = useStore.getState();
      const paused = matchMedia(PHONE).matches && st.layout.focus !== key;
      rt.paused = paused;
      rt.src = src;
      rt.gen += 1;
      publishSources();
      syncMarks(rt.pan);
      sock.send({
        case: 'viewCreate',
        value: {
          clientRef: panes.viewRef(key, rt.gen),
          params: {
            centerHz: rt.pan.geom.center,
            spanHz: rt.pan.geom.span,
            widthPx: rt.pan.width,
            lineRate: st.lineRate,
            thresholdCdb: 200,
            paused,
            ...viewSrc(src),
          },
        },
      } as never);
    };
    // A pane's source changed (another receiver selected, the focus moved, one removed): its view told, the pane
    // started afresh (none yet and an UberSDR receiver or a box to draw, made).
    const syncSources = () => {
      placeSelected();
      for (const [key, rt] of paneRts) {
        const src = srcOf(key);
        if (rt.viewId === null) {
          if (src) createView(key);
          continue;
        }
        if (src === rt.src) continue;
        rt.src = src;
        rt.pan.clear();
        syncMarks(rt.pan);
        sock.send({ case: 'viewUpdate', value: { viewId: rt.viewId, params: viewSrc(src) } } as never);
      }
      publishSources();
    };
    const offSources = useStore.subscribe((s, p) => {
      if (s.selectedRx !== p.selectedRx || s.receivers !== p.receivers || s.layout.focus !== p.layout.focus) syncSources();
    });
    const createRx = (hz: number, params: object = {}) => {
      const mode = defaultMode(hz);
      const [lowHz, highHz] = passbandFor(mode, defaultWidth(mode));
      selectNew = true;
      sock.send({
        case: 'receiverCreate',
        value: { clientRef: 1n, params: { freqMhz: BigInt(Math.round(hz * 1000)), mode, lowHz, highHz, ...params }, audio: codecSub(useStore.getState().codec) },
      } as never);
    };
    bmctl.make.fn = (hz, params) => {
      void audio.start().then(() => set({ audioOn: true }), (e: Error) => notify(audioProblem(e)));
      createRx(hz, params);
    };
    const anotherRx = (view: Geometry) => {
      void audio.start().then(() => set({ audioOn: true }), (e: Error) => notify(audioProblem(e)));
      const st = useStore.getState();
      const p = st.selectedRx !== null ? st.receivers[st.selectedRx]?.params : undefined;
      if (!p || !panes.shows(view, tune.dialOf(st.selectedRx!))) return createRx(T.snap(view.center, T.stepFor(st.steps, defaultMode(view.center))));
      selectNew = true;
      sock.send({ case: 'receiverCreate', value: { clientRef: 1n, params: V.sameAs(p as V.Tuning), audio: codecSub(st.codec) } } as never);
    };
    /** The receiver a click in a pane is for (null: none, one is made), and whether the pane is its own window's. */
    const clicked = (key: number, hz: number): { id: number | null; mine: boolean } => {
      const st = useStore.getState();
      const rt = paneRts.get(key);
      if (!rt) return { id: null, mine: false };
      const list = Object.values(st.receivers)
        .filter((r) => ownsRx(key, r.receiverId))
        .map((r) => ({ id: r.receiverId, freq: Number(r.params?.freqMhz ?? 0n) / 1000 }));
      // In a receiver's own window, always its receiver (made the active one, and tuned, by the one click), wherever
      // its view is; elsewhere the active receiver if it's in the pane, else the nearest one there.
      // A pane drawing an UberSDR receiver's spectrum: that receiver, as its own window's. A box's or another HL2's:
      // its receivers as the radio's are, and with none in view the active one if it's on it, else its first (a
      // receiver there isn't made by a click). No radio, the active one (none can be made).
      const src = srcOf(key);
      const boxSrc = !!src && panes.groupOf(st.receivers[src]) !== null;
      const own = popouts.receiverOf(key) ?? (boxSrc ? null : src || null);
      const mine = own !== null && st.receivers[own] ? own : null;
      const onBox = () => (st.selectedRx !== null && ownsRx(key, st.selectedRx) ? st.selectedRx : src);
      const id = mine ?? panes.receiverForClick(list, st.selectedRx, rt.pan.geom, hz) ?? (boxSrc ? onBox() : st.bound === null ? st.selectedRx : null);
      return { id: id !== null && st.receivers[id] ? id : null, mine: mine !== null };
    };
    const click = (key: number, hz: number) => {
      // The first click also starts audio (browsers need a gesture).
      void audio.start().then(() => set({ audioOn: true }), (e: Error) => notify(audioProblem(e)));
      const st = useStore.getState();
      if (!paneRts.has(key)) return;
      const { id, mine } = clicked(key, hz);
      const r = id !== null ? st.receivers[id] : undefined;
      // To the nearest step of the receiver's mode (a new one's: the mode it will have).
      const m = r?.params?.mode ?? defaultMode(hz);
      const f = T.snap(hz, T.stepFor(st.steps, m));
      if (mine && id !== st.selectedRx) set({ selectedRx: id });
      else if (r && r.receiverId !== st.selectedRx) {
        // Not the active receiver (the active one isn't in this pane): the first click makes it active; the next
        // tunes it.
        set({ selectedRx: r.receiverId });
        return;
      }
      if (r) tune.tuneTo(r.receiverId, f, {}, false);
      else createRx(f);
      // From the overview: the focused pane goes there too, if it isn't showing it (its span kept).
      if (key === OVERVIEW) {
        const fp = paneRts.get(st.layout.focus)?.pan;
        if (fp && Math.abs(f - fp.geom.center) > fp.geom.span * 0.45) fp.setGeometry({ center: f, span: fp.geom.span });
      }
    };
    // RADE's speech as it's decoded: played here (its own stream), and sent up while the server computer's device
    // plays it (copied first: playing it hands its buffer over).
    raderuns.setPlayer((rx, x, disc) => {
      if (hostaudio.pageAudio(rx)) {
        let u = uploads.get(rx);
        if (!u) uploads.set(rx, (u = new SpeechUpload(rx, (f) => sock.sendFrame(f))));
        u.push(x);
      }
      audio.pushLocal(raderuns.speechId(rx), x, 1, disc, raderuns.SPEECH_TARGET_MS);
    });
    const sock = new RxSocket({
      onAudio(h, payload) {
        audio.push(h.receiver, h.codec, h.rate, h.channels, (h.flags & 1) !== 0, payload, h.utcMs);
      },
      onSkim(frame) {
        skimmer().onFrame(frame);
      },
      onMeters(entries) {
        const signal: Record<number, number> = { ...useStore.getState().signal };
        const nrLoad: Record<number, number> = {};
        const snr: Record<number, { db: number; open: boolean }> = {};
        const carrier: Record<number, { hz: number; db: number }> = {};
        const rxs = useStore.getState().receivers;
        let changed = false;
        for (const e of entries) {
          if (e.kind === 0x01) {
            signal[e.subject] = e.value === -32768 ? NaN : e.value / 100;
            changed = true;
          } else if (e.kind === 0x02) snr[e.subject] = { db: e.value === -32768 || e.flags & 1 ? NaN : e.value / 100, open: (e.flags & 8) === 0 };
          else if (e.kind === 0x04) nrLoad[e.subject] = e.flags & 4 ? -1 : e.value / 10000;
          else if (e.kind === 0x05 && !(e.flags & 1)) {
            // (The offset is from where the receiver listens: the dial plus RIT.)
            const f = vfo.rxHz(rxs[e.subject]?.params);
            if (f > 0) carrier[e.subject] = { hz: f + e.value, db: e.peak / 100 };
          }
        }
        // Zero-beat readings, held through CW's gaps (a receiver with no carrier this time reads none).
        if (entries.some((e) => e.kind === 0x05)) for (const id of Object.keys(rxs).map(Number)) zb.feed(id, carrier[id]?.hz ?? null, carrier[id]?.db ?? NaN);
        // (what each receiver heard, for a report: not while we transmit)
        if (changed && !useStore.getState().tx?.keyed)
          for (const e of entries) if (e.kind === 0x01) report.feed(e.subject, signal[e.subject] ?? NaN, snr[e.subject]?.db ?? NaN);
        if (changed) set({ signal, nrLoad, snr, carrier });
      },
      onState(connected) {
        set({ connected, latency: null });
        latency.reset();
        // The server drops a page's views and receivers when its socket closes: the page's go with them, and the
        // station is made again from what was kept when the radio is taken again (as after a reload).
        if (!connected) dropRadio();
      },
      onControl(m) {
        const msg = m.msg;
        switch (msg.case) {
          case 'pong':
            latency.pong(msg.value.clientMs, performance.now());
            serverClock.pong(performance.now() - msg.value.clientMs, Number(msg.value.serverUtcNs / 1000n) / 1000, Date.now());
            break;
          case 'welcome':
            set({ welcome: msg.value, error: null, bound: null });
            // (a new connection: its receivers are new, their routes sent again)
            hostaudio.resetRoutes();
            rxheard.reset();
            saveSession(msg.value.session);
            // (decoded cycles the server hasn't taken: again)
            reporting.connected();
            digilink.connected();
            autoTake = true;
            macs.clear();
            // (the receivers on UberSDR instances, KiwiSDR (Offload) boxes and USB SDRs there were, back)
            uberctl.restore();
            kiwictl.restore();
            usbctl.restore();
            break;
          case 'radioBound': {
            set({ bound: msg.value.radioId, pickerOpen: false, error: null, taken: null });
            const r = useStore.getState().radios.find((x) => x.radioId === msg.value.radioId);
            if (r) P.put('lastRadio', macKey(r.mac));
            // The views asked for before (none of the radio's: an UberSDR receiver's, or nothing) let go of: one kept
            // would go on drawing, and holding its instance's spectrum, and take the pane back when it next spoke.
            for (const [key, rt] of paneRts) {
              if (rt.viewId !== null) {
                sock.send({ case: 'viewDelete', value: { viewId: rt.viewId } } as never);
                wide.gone(rt.viewId);
              }
              rt.pan.clear();
              rt.viewId = null;
              createView(key);
            }
            wide.onBound(true);
            skimmer().setRadio(msg.value.radioId, r ? macKey(r.mac) : undefined);
            // The station this browser had on this radio, as it was (the server drops a page's receivers when it
            // goes); none kept: one receiver on 20 m, in USB.
            const s2 = useStore.getState();
            // (receivers on UberSDR instances and boxes aren't the radio's: its own come back beside them)
            if (Object.values(s2.receivers).every((x) => panes.offRadio(x))) {
              const kept = r ? station.load(localStorage, macKey(r.mac)) : null;
              if (kept) {
                restoring.clear();
                restoredIds = [];
                pendingTrack = kept.track;
                // (the radio's RF gain as it was, if it's different now)
                const g = kept.gain;
                const cur = s2.rxGain;
                if (g && (!cur || (cur.mode === GainMode.AGC) !== g.agc || (!g.agc && cur.gainDb !== g.db)))
                  sock.send({ case: 'rxGainSet', value: g.agc ? { mode: GainMode.AGC } : { mode: GainMode.MANUAL, gainDb: g.db } } as never);
                kept.receivers.forEach((k, i) => {
                  const params = station.paramsOf(k);
                  if (!params) return;
                  const ref = ++recallRef;
                  pendingStrips.set(ref, k.strip);
                  restoring.set(ref, { i, selected: i === kept.selected, tx: i === kept.tx, locked: k.locked, decoder: k.decoder, stt: k.stt });
                  sock.send({ case: 'receiverCreate', value: { clientRef: ref, params, audio: codecSub(DS.codecFor(s2.codec, k.decoder)) } } as never);
                });
                // (a restore that never completes doesn't stop saving for good)
                window.setTimeout(() => restoring.clear(), 5000);
              } else {
                const b = s2.bandPlan.bands.find((x) => x.lo <= 14.1e6 && x.hi >= 14.1e6);
                // (its phone register: a voice mode, so PTT and the test tones work from the start)
                const reg = (b && [...bandstack.defaults(b)].reverse().find((x) => x.mode === Mode.USB || x.mode === Mode.LSB)) || { hz: 14.2e6, mode: Mode.USB, lowHz: 100, highHz: 2800 };
                selectNew = true;
                sock.send({
                  case: 'receiverCreate',
                  value: { clientRef: 1n, params: { freqMhz: BigInt(Math.round(reg.hz * 1000)), mode: reg.mode, lowHz: reg.lowHz, highHz: reg.highHz }, audio: codecSub(s2.codec) },
                } as never);
                // The focused pane on the band, when the overview shows the whole of it.
                const fp = paneRts.get(s2.layout.focus)?.pan;
                if (b && fp && fp.geom.span >= 30e6 && useDock.getState().docked && useDock.getState().layout.overview.on)
                  fp.setGeometry({ center: (b.lo + b.hi) / 2, span: Math.max(b.hi - b.lo, 50e3) * 1.1 });
              }
            }
            // The receivers on other HL2s it had beside it, back: asked for after the radio's own, so the server
            // numbers them after its own and they keep their letters (letters go by receiver id) as before.
            hl2ctl.restore();
            break;
          }
          case 'receiverState': {
            const st = useStore.getState();
            const fresh = !(msg.value.receiverId in st.receivers);
            // No DDC free for it: say so once, when it happens.
            const starved = msg.value.status === ReceiverStatus.RX_NO_FREE_DDC;
            if (starved && st.receivers[msg.value.receiverId]?.status !== ReceiverStatus.RX_NO_FREE_DDC) {
              const ids = [...Object.keys(st.receivers).map(Number), msg.value.receiverId].filter((v, i, a) => a.indexOf(v) === i).sort((a, b) => a - b);
              notify(
                `${String.fromCharCode(65 + ids.indexOf(msg.value.receiverId))}: every DDC is in use, so it hears the wideband snapshot (coarser). Close a pane or move a receiver into a band already in use.`,
              );
            }
            const receivers = { ...st.receivers, [msg.value.receiverId]: msg.value };
            const sel = fresh && (selectNew || msg.value.clientRef === uberctl.NEW_REF) ? msg.value.receiverId : (st.selectedRx ?? msg.value.receiverId);
            if (fresh) selectNew = false;
            set({ receivers, selectedRx: sel });
            // Made for split (clientRef 3): the transmitter goes on it; muted, so what's heard doesn't change.
            const back = fresh ? restoring.get(msg.value.clientRef) : undefined;
            if (back) {
              restoring.delete(msg.value.clientRef);
              restoredIds[back.i] = msg.value.receiverId;
              const cur = useStore.getState();
              set({
                ...(back.selected ? { selectedRx: msg.value.receiverId } : {}),
                ...(back.tx ? { txRx: msg.value.receiverId } : {}),
                ...(back.locked ? { locked: { ...cur.locked, [msg.value.receiverId]: true as const } } : {}),
                ...(back.decoder ? { decoders: { ...cur.decoders, [msg.value.receiverId]: DS.besides(back.decoder, cur.decoders) } } : {}),
                ...(back.stt ? { transcribe: { ...cur.transcribe, [msg.value.receiverId]: back.stt } } : {}),
              });
              // Its decoder runs again at once; its window, if it was open and the browser allows a window now.
              if (back.decoder?.shown && !decwin.show(msg.value.receiverId, true)) {
                decwin.update(msg.value.receiverId, (d) => ({ ...d, shown: false }));
                notify(`${DS.label(back.decoder)} is decoding again; its window opens from its button (the browser opens windows only on a click)`);
              }
              // (a transcription the same; one that was stopped, and whose window can't come back, is let go of)
              if (back.stt && !(back.stt.shown && sttwin.show(msg.value.receiverId))) {
                if (!back.stt.on) sttwin.gone(msg.value.receiverId);
                else {
                  sttwin.update(msg.value.receiverId, (d) => ({ ...d, shown: false }));
                  if (back.stt.shown) notify('Transcribing again; the window opens from its button (the browser opens windows only on a click)');
                }
              }
              // All back: the dual watch between the two it was on.
              const t = pendingTrack;
              if (restoring.size === 0 && t && restoredIds[t.a] !== undefined && restoredIds[t.b] !== undefined) {
                set({ track: { a: restoredIds[t.a]!, b: restoredIds[t.b]!, offset: t.offset } });
                pendingTrack = null;
              }
            }
            if (fresh && msg.value.clientRef === 3n) {
              set({ txRx: msg.value.receiverId, mix: { ...useStore.getState().mix, [msg.value.receiverId]: { ...mixer.STRIP, mute: true } } });
              notify('Split: transmitting on B (muted: L·R hears A left and B right)');
            }
            // (made for a spot's split: the same, or let go again if it isn't wanted any more)
            if (fresh && msg.value.clientRef === vfoctl.SPOT_REF) {
              set({ mix: { ...useStore.getState().mix, [msg.value.receiverId]: { ...mixer.STRIP, mute: true } } });
              vfoctl.madeForSpot(msg.value.receiverId);
            }
            const strip = fresh ? pendingStrips.get(msg.value.clientRef) : undefined;
            if (strip) {
              pendingStrips.delete(msg.value.clientRef);
              set({ mix: { ...useStore.getState().mix, [msg.value.receiverId]: strip } });
            }
            if (fresh) applyMix();
            // Dual watch: A moved, B goes along; B moved by hand, the new offset.
            const tr = useStore.getState().track;
            if (tr && (msg.value.receiverId === tr.a || msg.value.receiverId === tr.b)) {
              const next = V.follow(tr, msg.value.receiverId, tune.dialOf(tr.a), tune.dialOf(tr.b), (hz) => {
                if (!useStore.getState().locked[tr.b]) tune.tuneTo(tr.b, hz);
              });
              if (next !== tr) set({ track: next });
            }
            break;
          }
          case 'receiverRemoved': {
            const st = useStore.getState();
            const receivers = { ...st.receivers };
            delete receivers[msg.value.receiverId];
            audio.remove(msg.value.receiverId);
            decwin.gone(msg.value.receiverId);
            sttwin.gone(msg.value.receiverId);
            divctl.gone(msg.value.receiverId);
            const ids = Object.keys(receivers).map(Number);
            // (a pane drawing it: its source forgotten, so a receiver given its id later doesn't take the pane; one
            // drawing its box or its other HL2 goes on with the next receiver there)
            const was = panes.groupOf(st.receivers[msg.value.receiverId]);
            const next = was !== null ? panes.firstOf(was, receivers) : 0;
            let layout = st.layout;
            for (const p of st.layout.panes) if (p.src === msg.value.receiverId) layout = panes.setPaneSource(layout, p.key, next);
            if (layout !== st.layout) panes.saveLayout(layout);
            set({
              layout,
              receivers,
              selectedRx: st.selectedRx === msg.value.receiverId ? (ids[0] ?? null) : st.selectedRx,
              txRx: st.txRx === msg.value.receiverId ? null : st.txRx,
              track: st.track && (st.track.a === msg.value.receiverId || st.track.b === msg.value.receiverId) ? null : st.track,
            });
            break;
          }
          case 'audioStream':
            set({ streams: { ...useStore.getState().streams, [msg.value.receiverId]: msg.value } });
            break;
          case 'radioUnbound': {
            // Stolen by another session: said so (the radio list comes up), and forgotten as the radio this page
            // used last, so it isn't taken back by itself, now or after a reconnect or a reload.
            const by = steal.takenBy(msg.value);
            if (by !== null) {
              const st = useStore.getState();
              const r = st.radios.find((x) => x.radioId === st.bound);
              P.put('lastRadio', steal.lastAfter(msg.value, P.get('lastRadio')));
              autoTake = false;
              set({ taken: { radio: r?.name ?? 'The radio', by } });
            }
            dropRadio();
            break;
          }
          case 'viewState': {
            const { key, gen } = panes.fromViewRef(msg.value.clientRef);
            if (key === wide.WIDE_REF) {
              wide.onView(msg.value.viewId);
              break;
            }
            const rt = paneRts.get(key);
            // (one the pane asked for before this one, still on its way when the radio was taken: not the pane's)
            if (rt && gen !== rt.gen) {
              if (msg.value.viewId !== rt.viewId) sock.send({ case: 'viewDelete', value: { viewId: msg.value.viewId } } as never);
              break;
            }
            if (!rt) {
              // A pane closed before its view arrived: the view goes too.
              sock.send({ case: 'viewDelete', value: { viewId: msg.value.viewId } } as never);
              break;
            }
            rt.viewId = msg.value.viewId;
            rt.views = msg.value;
            if (key === useStore.getState().layout.focus) set({ view: msg.value });
            break;
          }
          case 'radioList': {
            const radios = msg.value.radios;
            for (const [from, to] of radiomac.changed(macs, radios)) radiomac.follow(kv, kv.all(), from, to);
            set({ radios, scanning: msg.value.scanning, divPairs: msg.value.divPairs });
            // Once per connection: take back the radio this browser used last, if it is free.
            if (autoTake && useStore.getState().bound === null) {
              autoTake = false;
              const r = steal.autoTake(radios, P.get('lastRadio'));
              if (r) sock.send({ case: 'radioTake', value: { radioId: r.radioId } } as never);
            }
            break;
          }
          case 'radioStatus':
            set({ status: msg.value });
            break;
          case 'mqttState':
            set({ mqtt: msg.value });
            break;
          case 'rotatorState':
            set({ rotator: msg.value });
            break;
          case 'so2rState':
            set({ so2r: msg.value });
            desktop.bridge()?.turn(desktop.turn(msg.value));
            applyMix();
            break;
          case 'notifyHistory':
          case 'notifyPosted':
          case 'notifyRead':
            notifyctl.fromServer(msg as never);
            break;
          case 'digiRequest':
            digilink.request(msg.value);
            break;
          case 'hostStats':
            hoststats.push(msg.value);
            break;
          case 'rxGain':
            // (this session's own radio's, or one held beside it: kept by radio)
            if (msg.value.own || !msg.value.radioId) set({ rxGain: msg.value });
            else set({ rxGains: { ...useStore.getState().rxGains, [msg.value.radioId]: msg.value } });
            break;
          case 'catCommand': {
            void catctl.serve(msg.value, (m) => useStore.getState().send(m as never));
            break;
          }
          case 'spot': {
            const w = msg.value;
            if (w.remove) spotsctl.drop(w.source as spotsE.Source, w.call);
            else {
              const s = spotsE.fromWire(w, Date.now());
              // (RBN's in their turn: so many a second)
              if (s?.source === 'rbn') spotsctl.queueRbn(s);
              else if (s) spotsctl.add([s]);
            }
            break;
          }
          case 'clusterLine':
            spotsctl.line(msg.value.source, msg.value.text);
            break;
          case 'ctlDevices':
            ctlctl.serverDevices(msg.value);
            break;
          case 'ctlInput':
            ctlctl.serverInput(msg.value.device, msg.value.data);
            break;
          case 'bookmarksVersion':
            bmctl.seen(Number(msg.value.version));
            break;
          case 'logVersion':
            LB.seen(Number(msg.value.version));
            cty.serverHas(msg.value.cty);
            break;
          case 'hpsdrStatus': {
            const h = msg.value;
            set({
              hpsdr: {
                available: h.available,
                on: h.on,
                other: h.other,
                listening: h.listening,
                address: h.address,
                program: h.program,
                slices: h.slices,
                rate: h.rate,
                transmitting: h.transmitting,
                canTransmit: h.canTransmit,
                error: h.error,
              },
            });
            break;
          }
          case 'tciStatus': {
            const t = msg.value;
            set({ tci: { available: t.available, on: t.on, listening: t.listening, address: t.address, programs: t.programs, error: t.error, clients: [...t.clients] } });
            break;
          }
          case 'kissStatus':
            set({ kiss: packet.kissOf(msg.value) });
            packet.held(packet.kissOf(msg.value));
            break;
          case 'packetTx':
            packet.received(msg.value);
            break;
          case 'catStatus': {
            const c = msg.value;
            set({ cat: { rigctld: c.rigctld, kenwood: c.kenwood, slot: c.slot, serving: c.serving, served: c.served, programs: c.programs, clients: [...c.clients] } });
            break;
          }
          case 'clusterStatus':
            if (msg.value.source === 'rbn') set({ rbnStatus: { state: msg.value.state, text: msg.value.text } });
            else set({ clusterStatus: { state: msg.value.state, text: msg.value.text } });
            break;
          case 'spectrogramImage':
            sgctl.onImage(msg.value);
            break;
          case 'spectrogramState':
            sgctl.onState(msg.value);
            break;
          case 'signalScan': {
            if (scanSent?.on) set({ scan: msg.value });
            break;
          }
          case 'adaptiveState': {
            const { receiverId, on, active, lowHz, highHz } = msg.value;
            const adaptive = { ...useStore.getState().adaptive };
            if (on) adaptive[receiverId] = { active, lowHz, highHz };
            else delete adaptive[receiverId];
            set({ adaptive });
            for (const rt of paneRts.values()) syncMarks(rt.pan);
            break;
          }
          case 'othrState': {
            const { receiverId, on, delayS, sliceHz, removedDb, radars } = msg.value;
            set({ othr: { ...useStore.getState().othr, [receiverId]: { on, delayS, sliceHz, removedDb, radars } } });
            break;
          }
          case 'diversityState':
            divctl.onState(msg.value);
            break;
          case 'ddcWindows':
            set({ windows: msg.value });
            for (const rt of paneRts.values()) syncMarks(rt.pan);
            break;
          case 'ack':
            if (uberctl.reply(m.reqId, msg)) break;
            reporting.acked(m.reqId);
            break;
          case 'ubersdrInstances':
            set({ ubersdrInstances: msg.value.instances });
            break;
          case 'ubersdrFound':
            set({ ubersdrFound: msg.value });
            break;
          case 'ubersdrProbed':
          case 'ubersdrSaved':
            uberctl.reply(m.reqId, msg);
            break;
          case 'kiwiBoxes':
          case 'kiwiFound':
          case 'kiwiProbed':
          case 'kiwiSaved':
            kiwictl.take(m.reqId, msg);
            break;
          case 'usbDevices':
            usbctl.take(m.reqId, msg);
            break;
          case 'skimState':
            skimmer().onState(msg.value);
            break;
          case 'error':
            // (what the skimmer asked for and can't have: said in its panel; an UberSDR request's: where it was asked)
            if (skimmer().onError(m.reqId, msg.value.message)) break;
            if (uberctl.reply(m.reqId, msg)) break;
            if (divctl.onError(m.reqId, msg.value.message)) break;
            set({ error: msg.value.message });
            if (useStore.getState().bound !== null || Object.values(useStore.getState().receivers).some((x) => panes.offRadio(x))) notify(msg.value.message);
            break;
          case 'freedvStations': {
            fdvctl.take(msg.value);
            break;
          }
          case 'hostAudioState': {
            const h = msg.value;
            const ids = Object.keys(useStore.getState().receivers).map(Number);
            const who = ids.includes(h.receiverId) ? V.letter(ids, h.receiverId) : 'A receiver';
            if (h.error) {
              notify(`${who} can’t play on the server computer’s device: ${h.error} (it plays here instead)`);
              // (here again: the choice set back to this browser)
              if (ids.includes(h.receiverId)) hostaudio.setOut(V.letter(ids, h.receiverId), '');
            } else if (h.instead) notify(`${who}: the chosen device isn’t on the server computer now; playing on its default (${h.name})`);
            break;
          }
        }
      },
      onLine(h, d) {
        let rt: PaneRt | undefined;
        for (const x of paneRts.values()) if (x.viewId === h.viewId) rt = x;
        if (!rt && !wide.isOwn(h.viewId)) return;
        if (db.length !== d.held.length) db = new Float32Array(d.held.length);
        d.toDb(db);
        wide.onLine(h.viewId, { db, firstHz: d.firstPxHz, hzPerPt: d.hzPerPx });
        if (!rt) return;
        // The RBW from the source: the snapshot FFT, or a DDC's (both Blackman-Harris, ~2 bins); a zoomed-in view's
        // finer one (its level depends on the zoom) as the view's state says.
        const rbw =
          h.source === Source.Ubersdr || h.source === Source.Kiwi || h.source === Source.UsbSdr
            ? rt.views?.rbwHz || 1000
            : h.source === Source.DdcNarrow
              ? rt.views?.rbwHz || (768e3 / 16384) * 2
              : h.source === Source.Ddc
                ? (768e3 / 16384) * 2
                : 4687.5 * 2;
        rt.pan.pushLine(db.slice(), d.firstPxHz, d.hzPerPx, rbw);
      },
    });
    // (a receiver in RADE on FreeDV's sideband for its dial, whatever built the change)
    // (and its squelch on going into RADE, back as it was on leaving)
    sock.rewrite = (m) => {
      const cur = (rx: number) => useStore.getState().receivers[rx]?.params;
      const r = raderuns.useRade.getState();
      return radeside.sided(radesql.withSql(m, cur, P.get('radeSql')), cur, (hz) => xvtrctl.shown(hz), r.version, r.side);
    };
    // (decoded cycles to the server, for PSK Reporter and WSPRnet)
    reporting.attach((c) =>
      sock.open
        ? sock.send({
            case: 'digiSpots',
            value: { mode: c.mode, receiverId: c.receiverId, dialHz: c.dialHz, periodMs: BigInt(c.periodMs), ft: c.ft, wspr: c.wspr, noPsk: !c.psk, noWsprnet: !c.wsprnet, skimmer: !!c.skimmer },
          } as never)
        : null,
    );
    // (the FT8 and FT4 QSOs to the server, for the session's WSJT-X UDP listener; and what that asks)
    const offDigi = digilink.attach({
      send: (m) => sock.open && useStore.getState().access === 'full' && (sock.send(m as never), true),
      driver: decwin.ftQsoOf,
      dialHz: (rx) => vfo.rxHz(useStore.getState().receivers[rx]?.params),
      me: () => LB.myStation(loadStation()),
      say: (t) => notify(t),
      haltOthers: (now) => wsprtx.all().forEach((w) => (now ? w.halt() : w.enableTx(false))),
    });
    const offDigiOp = windows.onOperator(digilink.operated);
    ctlRef.current = { sock, audio, panes: paneRts, createView, click, syncMarks, anotherRx, rxFor: (key, hz) => clicked(key, hz).id, syncSources };
    set({ rxAudio: audio });
    audio.watch = useStore.getState().selectedRx;
    for (const [key, pan] of early) {
      paneRts.set(key, { pan, viewId: null, timer: null, paused: false, views: null, src: 0, gen: 0 });
      pan.onClick = (hz) => click(key, hz);
      pan.onGrab = (g, hz) => grabbed(g, hz);
      wireNotches(pan);
      syncMarks(pan);
    }
    early.clear();
    set({ send: (m) => sock.send(m) });
    const offUberActive = uberctl.watchActivity();
    const offUberKept = uberctl.watchKept();
    const offKiwiKept = kiwictl.watchKept();
    const offUsbKept = usbctl.watchKept();
    const offHl2Kept = hl2ctl.watchKept();
    wide.attach((m) => sock.send(m));
    skimmer().attach((m) => sock.send(m));
    onSkimNotice(notify);
    onDecoderNotice(notify);
    sock.connect();
    let lastBytes = 0;
    const meter = window.setInterval(() => {
      set({ linkKbps: ((sock.bytes - lastBytes) * 8) / 1000, desyncs: sock.desyncs });
      lastBytes = sock.bytes;
    }, 1000);
    const pinger = window.setInterval(() => {
      // (from the server's welcome on: it answers none before)
      if (!sock.open || !useStore.getState().connected) return;
      const now = performance.now();
      set({ latency: latency.read(now) });
      latency.sent(now);
      sock.send({ case: 'ping', value: { clientMs: now } } as never);
    }, PING_MS);
    const unsub = useStore.subscribe((st, prev) => {
      if (
        st.receivers !== prev.receivers ||
        st.selectedRx !== prev.selectedRx ||
        st.tx !== prev.tx ||
        st.bandPlan !== prev.bandPlan ||
        st.bound !== prev.bound ||
        st.radios !== prev.radios
      )
        for (const rt of paneRts.values()) syncMarks(rt.pan);
      if (st.bound !== prev.bound || st.radios !== prev.radios) {
        // The radio's region: its default plan (unless this browser has its own).
        const r = st.radios.find((x) => x.radioId === st.bound);
        if (r && !bandplan.custom() && st.bandPlan.region !== (r.region || 1)) set({ bandPlan: bandplan.defaultPlan(r.region || 1) });
      }
      if (st.layout.focus !== prev.layout.focus) {
        focusedView();
        pauseHidden();
      }
      if (st.selectedRx !== prev.selectedRx) audio.watch = st.selectedRx;
      if (st.receivers !== prev.receivers || st.selectedRx !== prev.selectedRx || st.layout.panes.length !== prev.layout.panes.length) keepShown();
      if (
        st.volume !== prev.volume ||
        st.mix !== prev.mix ||
        st.hear !== prev.hear ||
        st.audioOn !== prev.audioOn ||
        st.selectedRx !== prev.selectedRx ||
        st.track !== prev.track ||
        Object.keys(st.receivers).length !== Object.keys(prev.receivers).length
      )
        applyMix();
    });
    // On a phone one pane shows: the others get no lines (their receivers and audio carry on).
    const pauseHidden = () => {
      const phone = matchMedia(PHONE).matches;
      const focus = useStore.getState().layout.focus;
      for (const [key, rt] of paneRts) {
        const paused = phone && key !== focus;
        if (paused === rt.paused || rt.viewId === null) continue;
        rt.paused = paused;
        if (paused) wide.gone(rt.viewId);
        sock.send({ case: 'viewUpdate', value: { viewId: rt.viewId, params: { paused } } } as never);
        if (!paused) sock.send({ case: 'keyframeRequest', value: { viewId: rt.viewId } } as never);
      }
    };
    const mq = matchMedia(PHONE);
    mq.addEventListener('change', pauseHidden);
    return () => {
      mq.removeEventListener('change', pauseHidden);
      offDigi();
      offDigiOp();
      offUberActive();
      offUberKept();
      offKiwiKept();
      offUsbKept();
      offHl2Kept();
      unsub();
      offHostOut();
      offTapChange();
      offDuck();
      offRadeSync();
      offRadeSq();
      raderuns.setPlayer(() => {});
      for (const u of uploads.values()) u.close();
      offMarks();
      offScanDock();
      offSources();
      window.clearInterval(meter);
      window.clearInterval(pinger);
      sock.close();
      ctlRef.current = null;
      tune.follow.fn = null;
    };
  }, []);

  // Packet's messages, with each radio (packet decoders tell the server their modems again).
  const packetOn = useStore(packet.radioOf);
  useEffect(() => {
    if (packetOn === null) return;
    packet.attach((m) => ctlRef.current?.sock.send(m as never) ?? 0);
    return () => packet.attach(null);
  }, [packetOn]);

  useEffect(() => {
    const c = ctlRef.current;
    if (!c) return;
    for (const rt of c.panes.values()) if (rt.viewId !== null) c.sock.send({ case: 'viewUpdate', value: { viewId: rt.viewId, params: { lineRate } } } as never);
  }, [lineRate]);

  // The Colours menu's choices: the theme into every window's page at once (before anything draws again in it), and
  // the panes in it.
  useEffect(
    () =>
      useStore.subscribe((s, prev) => {
        if (s.theme === prev.theme && s.palette === prev.palette) return;
        if (s.theme !== prev.theme) themes.show(s.theme, windows.documents());
        for (const rt of ctlRef.current?.panes.values() ?? []) {
          if (s.theme !== prev.theme) rt.pan.recolour();
          if (s.palette !== prev.palette) rt.pan.setPalette(s.palette);
        }
      }),
    [],
  );

  // CAT: while this browser serves it, the server hears what the radio is doing the moment it changes (a frequency,
  // mode, split, RIT/XIT...: on the store's change, which comes with the server's own messages even in a tab in the
  // background, where timers slow to a second or a minute), the meters, which move all the time, at most every
  // CAT_METER_MS; again after a reconnect, and "off" once when it stops. (PTT and the TX meters the server reads from the
  // transmitter itself, the moment the radio keys.) The timer catches what the store doesn't hold (the transmitter
  // panel's own: data, XIT, tune) and a meter held back.
  const catOn = useStore((s) => s.catOn);
  const welcome = useStore((s) => s.welcome);
  useEffect(() => {
    if (!catOn) {
      if (useStore.getState().connected) useStore.getState().send({ case: 'catState', value: { on: false } } as never);
      return;
    }
    const { look, soon } = catctl.pusher(
      () => {
        const st = useStore.getState();
        return st.connected && st.bound !== null ? catctl.state(true) : null;
      },
      (s) => useStore.getState().send({ case: 'catState', value: s } as never),
      CAT_METER_MS,
    );
    look();
    const unsub = useStore.subscribe(soon);
    const iv = window.setInterval(look, CAT_POLL_MS);
    return () => {
      unsub();
      window.clearInterval(iv);
    };
  }, [catOn, welcome]);

  // The receivers' audio to the chosen output.
  const output = useStore((s) => s.devices.output);
  const rxAudio = useStore((s) => s.rxAudio);
  useEffect(() => {
    if (!rxAudio) return;
    // (a chosen output that isn't there, or goes: the default meanwhile; back on it when it returns)
    let onDefault = false;
    const toDefault = (why: string) => {
      if (onDefault) return;
      onDefault = true;
      notify(`Audio output: ${why} (the default instead)`);
      void rxAudio.setSink('').catch(() => undefined);
    };
    const check = async () => {
      if (!output || !navigator.mediaDevices?.enumerateDevices) return;
      const outs = (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'audiooutput');
      // (names hidden until the microphone is allowed: then the ids aren't either, and nothing can be told)
      if (!outs.some((d) => d.deviceId)) return;
      const there = outs.some((d) => d.deviceId === output);
      if (!there) toDefault('the chosen device isn’t connected');
      else if (onDefault) {
        onDefault = false;
        rxAudio.setSink(output).then(
          () => notify('Audio output: the chosen device is back'),
          (e: Error) => toDefault(e.message),
        );
      }
    };
    rxAudio.setSink(output).then(
      () => void check(),
      (e: Error) => toDefault(e.message),
    );
    // (and once the browser tells which devices there are: a chosen output can't be had before)
    return Dev.follow(() => void check());
  }, [output, rxAudio]);

  // Hardware controllers: opened while the page runs (MIDI if it was on, knobs allowed before).
  useEffect(() => {
    ctlctl.setContext(actionCtx.current);
    return ctlctl.start();
  }, []);
  // The server computer's controllers follow the page of their radio focused last: this one, when it's focused (and
  // when it takes a radio or connects, while it has the focus). The same tells the server which page of the session
  // shows its system notifications (the one focused last), radio or not.
  const ctlBound = useStore((s) => s.bound);
  const ctlUp = useStore((s) => s.connected);
  useEffect(() => {
    const focus = () => useStore.getState().connected && useStore.getState().send({ case: 'ctlFocus', value: {} } as never);
    if (ctlUp && document.hasFocus()) focus();
    window.addEventListener('focus', focus);
    return () => window.removeEventListener('focus', focus);
  }, [ctlUp, ctlBound]);

  // Spots: the sources followed while the page runs; the cluster and RBN asked for again after a reconnect.
  useEffect(() => spotsctl.run(), []);
  useEffect(() => actctl.run(), []);
  useEffect(() => notifyctl.start(), []);
  useEffect(() => watchctl.start(), []);
  useEffect(() => qsonotify.start(), []);
  useEffect(() => netsctl.run(), []);
  // Recording on its own when the transmitter is keyed (if chosen).
  useEffect(() => recctl.runAuto(), []);
  const spotCfg = useStore((s) => s.spotCfg);
  useEffect(() => {
    if (!useStore.getState().connected) return;
    useStore.getState().send({ case: 'cluster', value: spotsctl.clusterConfig('cluster') } as never);
    if (!spotCfg.cluster) set({ clusterStatus: { state: 'off', text: '' } });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [welcome, spotCfg.cluster, spotCfg.host, spotCfg.clusterStartup]);
  useEffect(() => {
    if (!useStore.getState().connected) return;
    useStore.getState().send({ case: 'cluster', value: spotsctl.clusterConfig('rbn') } as never);
    if (!spotCfg.rbn) set({ rbnStatus: { state: 'off', text: '' } });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [welcome, spotCfg.rbn, spotCfg.rbnHost, spotCfg.rbnStartup]);

  /** The band buttons: the focused pane goes there; with `add`, a new pane opens there. */
  const view = (g: Geometry, add = false) => {
    const l = useStore.getState().layout;
    const band = bandplan.at(useStore.getState().bandPlan, g.center).band?.name;
    const next = add ? panes.addPane(l, g, band) : panes.setPaneGeometry(l, l.focus, g, band ?? null);
    if (!next) return notify(`At most ${panes.MAX_PANES} panes: close one first`);
    panes.saveLayout(next);
    set({ layout: next });
  };
  /** The bar's +: another pane, with a receiver of its own (anotherRx), so the band buttons and the
   * dial then move that one and leave the others. */
  const addPane = (g: Geometry) => {
    const st = useStore.getState();
    if (st.layout.panes.length >= panes.MAX_PANES) return notify(`At most ${panes.MAX_PANES} panes: close one first`);
    view(g, true);
    if (st.bound === null) return;
    if (Object.keys(st.receivers).length >= V.MAX_RX) return notify(`At most ${V.MAX_RX} receivers: the new pane has none of its own`);
    ctlRef.current?.anotherRx(g);
  };
  /** A band's button: the selected receiver to the band's register (band stacking: where it was left, or pressed
   * again, the next), and the focused pane to the band; shift: the band in a new pane, nothing tuned. */
  const goBand = (b: bandplan.Band, add = false, xvtr = '') => {
    const g = { center: (b.lo + b.hi) / 2, span: Math.max(b.hi - b.lo, 50e3) * 1.1 };
    const st = useStore.getState();
    // (a transverter in use: where the receiver is goes to its own register, not the IF's band)
    const xs = xvtrctl.list();
    const curX = st.selectedRx !== null ? XV.inUse(xs, st.xvtr, tune.dialOf(st.selectedRx)) : null;
    const plan = curX ? { ...st.bandPlan, bands: [{ name: `xv:${curX.name}`, lo: curX.ifHz, hi: curX.ifHz + curX.widthHz, segments: [] }, ...st.bandPlan.bands] } : st.bandPlan;
    // A receiver already on this band (not the selected one): go to it, rather than moving the selected one there
    // (several: the next one after the selected, by letter). Its pane gets the focus; none shows it: the focused
    // pane goes to it.
    if (!add && !xvtr) {
      const ids = Object.keys(st.receivers).map(Number).sort((x, y) => x - y);
      const onBand = ids.filter((id) => {
        const hz = tune.dialOf(id);
        return hz >= b.lo && hz <= b.hi && xvtrctl.offsetAt(hz) === 0;
      });
      const others = onBand.filter((id) => id !== st.selectedRx);
      if (others.length && !(st.selectedRx !== null && onBand.includes(st.selectedRx) && onBand.length === 1)) {
        const next = others.find((id) => st.selectedRx === null || id > st.selectedRx) ?? others[0]!;
        const hz = tune.dialOf(next);
        set({ selectedRx: next });
        const shows = [...(ctlRef.current?.panes ?? [])].find(([k, rt]) => k !== OVERVIEW && Math.abs(hz - rt.pan.geom.center) <= rt.pan.geom.span / 2);
        if (shows) {
          if (shows[0] !== st.layout.focus) set({ layout: { ...useStore.getState().layout, focus: shows[0] } });
        } else view(g, false);
        return;
      }
    }
    if (!add) xvtrctl.use(xvtr);
    const sel = st.selectedRx;
    const p = sel !== null ? st.receivers[sel]?.params : undefined;
    if (!add && sel !== null && p) {
      // Locked: say so, and stay (the registers untouched, the view where it is).
      if (!tune.free(sel)) return;
      const cur = { hz: tune.dialOf(sel), mode: p.mode ?? Mode.USB, lowHz: p.lowHz ?? 0, highHz: p.highHz ?? 0 };
      const { reg, stacks } = bandstack.press(bandStacks, plan, b, cur);
      bandStacks = stacks;
      bandstack.save(stacks);
      tune.tuneTo(sel, reg.hz, { mode: reg.mode, lowHz: reg.lowHz, highHz: reg.highHz }, 'band');
    }
    view(g, add);
  };
  const actionCtx = useRef<ActionContext>({ band: () => {} });
  actionCtx.current.band = (dir: number) => {
    const st = useStore.getState();
    const bands = [...st.bandPlan.bands].sort((x, y) => x.lo - y.lo);
    if (!bands.length) return;
    const sel = st.selectedRx;
    const hz = sel !== null ? tune.dialOf(sel) : (st.layout.panes.find((x) => x.key === st.layout.focus) ?? st.layout.panes[0])?.center ?? 0;
    const i = bands.findIndex((b) => hz >= b.lo && hz <= b.hi);
    // From inside a band: its neighbour; from between bands: the nearest that way.
    const next = i >= 0 ? bands[(i + dir + bands.length) % bands.length] : dir > 0 ? (bands.find((b) => b.lo > hz) ?? bands[0]) : ([...bands].reverse().find((b) => b.hi < hz) ?? bands[bands.length - 1]);
    if (next) goBand(next);
  };
  actionCtx.current.goBand = (name: string) => {
    const b = useStore.getState().bandPlan.bands.find((x) => x.name === name);
    if (b) goBand(b);
  };
  actionCtx.current.view = (g) => view(g);
  /** A monitoring layout: its panes, then its receivers (the ones here go) with their mix. */
  const recall = (m: Monitor) => {
    const c = ctlRef.current;
    const st = useStore.getState();
    panes.saveLayout(m.layout);
    set({ layout: m.layout });
    if (!c) return;
    void c.audio.start().then(() => useStore.getState().set({ audioOn: true }), (e: Error) => notify(audioProblem(e)));
    for (const id of Object.keys(st.receivers)) c.sock.send({ case: 'receiverDelete', value: { receiverId: Number(id) } } as never);
    set({ mix: {}, selectedRx: null });
    for (const r of m.receivers) {
      const ref = ++recallRef;
      pendingStrips.set(ref, r.strip);
      c.sock.send({
        case: 'receiverCreate',
        value: { clientRef: ref, params: { freqMhz: BigInt(Math.round(r.freq * 1000)), mode: r.mode, lowHz: r.lowHz, highHz: r.highHz }, audio: codecSub(st.codec) },
      } as never);
    }
  };
  const docked = layout.panes.filter((p) => !pops[p.key]);
  const many = docked.length > 1;
  const ovDisplay = useMemo(() => panes.cleanDisplay(ov.display ?? { show: 'spectrum' }), [ov.display]);
  const cols = !phone && docked.length >= 4 ? 2 : 1;

  return (
    <div className={`app ${phone ? '' : 'docked'}`}>
      <TopBar phone={phone} onView={view} onAdd={addPane} onBand={goBand} onRecall={recall} />
      <UpdateBar />
      <HttpsBar />
      <Shortcuts ctx={actionCtx.current} />
      <div className="dock-top">{!phone && <DockSide side="top" />}</div>
      <Workspace docked={!phone}>
      {!phone && <DockSide side="left" />}
      {/* (here, not with the receiver's panels: it needs no radio) */}
      <InPanel id="prop">
        <PropagationPanel />
      </InPanel>
      <InPanel id="dxped">
        <DxpedPanel />
      </InPanel>
      <InPanel id="needed">
        <NeededPanel />
      </InPanel>
      <InPanel id="voicescan">
        <VoiceScanPanel />
      </InPanel>
      <InPanel id="bookmarks">
        <BookmarksPanel />
      </InPanel>
      <InPanel id="spectrogram">
        <SpectrogramPanel />
      </InPanel>
      <div className="centre">
      <AudioStart
        onStart={() => void ctlRef.current?.audio.start().then(() => useStore.getState().set({ audioOn: true }), (e: Error) => notify(audioProblem(e)))}
      />
      {!phone && ov.on && (
        <>
          <div className="overview" style={{ height: ovH ?? ov.h }}>
            <Pane spec={{ key: OVERVIEW, center: ov.center, span: ov.span, display: ovDisplay }} focused={false} many={false} overview />
          </div>
          <div
            className="ov-split"
            role="separator"
            aria-orientation="horizontal"
            aria-label="Overview height"
            aria-valuenow={ov.h}
            tabIndex={0}
            title="Drag for the overview's height"
            onKeyDown={(e) => {
              const d = e.key === 'ArrowUp' ? -10 : e.key === 'ArrowDown' ? 10 : 0;
              if (d) dockEdit((l) => D.overviewSet(l, { h: ov.h + d }));
            }}
            onPointerDown={(e) => {
              (e.target as HTMLElement).setPointerCapture(e.pointerId);
              ovDrag.current = { y: e.clientY, h: ov.h };
            }}
            onPointerMove={(e) => {
              const d = ovDrag.current;
              if (d) setOvH(Math.max(D.OVERVIEW_H.min, Math.min(D.OVERVIEW_H.max, d.h + e.clientY - d.y)));
            }}
            onPointerUp={() => {
              if (ovDrag.current && ovH !== null) dockEdit((l) => D.overviewSet(l, { h: ovH }));
              ovDrag.current = null;
              setOvH(null);
            }}
          />
        </>
      )}
      <main className="panes" style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))` }}>
        {docked.map((p) => (
          <Pane key={p.key} spec={p} focused={p.key === layout.focus} many={many} />
        ))}
        {!docked.length && <div className="panes-empty">Every pane is in a window of its own: Dock in one brings it back here.</div>}
        {phone && many && (
          <nav className="pane-switch" aria-label="Panes">
            {layout.panes.map((p) => (
              <button
                key={p.key}
                className={p.key === layout.focus ? 'on' : ''}
                onClick={() => set({ layout: { ...layout, focus: p.key } })}
              >
                {paneLabel(plan, p)}
              </button>
            ))}
          </nav>
        )}
        <RadioPicker />
        <BandPlanEditor />
        <KeysDialog />
        <BookmarkDialogs />
        <PanMenuHost />
        <SpotsDialog />
        <PropagationDialog />
        <DxpedDialog />
        <NeededDialog />
        <NetsDialog />
        <NetBanner />
        <RotatorHost />
        <OpeningsHost />
        <UbersdrDialog />
        <KiwiHost />
        <UsbHost />
        <AddRxDialog onRadio={createRx} />
        <So2rDialog />
        <NotifyDialog />
        <MqttDialog />
        <MqttDisplays />
        <ControllersDialog />
        <RecordingsDialog />
        {transcriptsOpen && <TranscriptsDialog onClose={() => useStore.setState({ transcriptsOpen: false })} />}
        <TxHistoryWindow />
        <SwrSweepWindow />
      </main>
      </div>
      {!phone && <DockSide side="right" />}
      {!phone && <FloatLayer />}
      </Workspace>
      {phone && <PhoneDigital />}
      <div className="sheet">
        {phone && <PhonePanel />}
        <div className="sheet-body">
          <ReceiverStrip />
          <TransmitPanel />
          {phone ? (
            <InPanel id={STATUS}>
              <StatusBar />
            </InPanel>
          ) : (
            bottomOn && <StatusBar />
          )}
        </div>
        {phone && <PhoneTabs keyed={keyed} />}
      </div>
      <PhoneScreens />
      <Toast />
      <Readout />
      <StationRequired />
      {Object.entries(pops).map(([k, p]) => {
        const spec = layout.panes.find((x) => x.key === Number(k));
        return (
          spec && (
            <InWindow key={k} id={k}>
              <PopoutView spec={spec} rx={p.rx} />
            </InWindow>
          )
        );
      })}
      {Object.keys(decoders).map((k) => (
        <InWindow key={k} id={decwin.winId(Number(k))}>
          <DecoderWindow rx={Number(k)} />
        </InWindow>
      ))}
      {Object.keys(transcribe).map((k) => (
        <InWindow key={`stt${k}`} id={sttwin.winId(Number(k))}>
          <TranscribeWindow rx={Number(k)} />
        </InWindow>
      ))}
      <PanelWindows />
      <InWindow id={Q.WIN} title="Lookup · hl2trx">
        <QrzWindow />
      </InWindow>
      <ScoreHost at="top" />
      <InWindow id={LB.WIN} title="Log · hl2trx">
        <LogWindow />
      </InWindow>
      <InWindow id={QSO_WIN} title="QSOs heard · hl2trx">
        <QsoWindow />
      </InWindow>
      <InWindow id={RUN_WIN} title="FT Run · hl2trx">
        <RunWindow />
      </InWindow>
      <InWindow id={WSPR_WIN} title="WSPR map · hl2trx">
        <WsprMapWindow />
      </InWindow>
      <InWindow id={SKIM_WIN} title="Skimmer map · hl2trx">
        <SkimMapWindow />
      </InWindow>
      <DivHost />
      <QrzNeed />
    </div>
  );
}

/** A pane in its own window: drawn into it from here (its bar and the pane), for its receiver. It picks one when it
 * has none (a restore), keeps it in view wherever it's tuned from, takes its name for the window's title, and goes
 * back into the main window when the receiver is removed (one made again at the same frequency, after a reconnect,
 * takes its place). */
function PopoutView({ spec, rx }: { spec: panes.PaneSpec; rx: number | null }) {
  const el = useWindows((s) => s.els[spec.key]);
  const receivers = useStore((s) => s.receivers);
  const connected = useStore((s) => s.connected);
  const focus = useStore((s) => s.layout.focus);
  const sel = useStore((s) => s.selectedRx);
  const lastHz = useRef<number | null>(null);
  const r = rx !== null ? receivers[rx] : undefined;
  const hz = r ? Number(r.params?.freqMhz ?? 0n) / 1000 : null;
  if (hz !== null) lastHz.current = hz;
  const list = () => Object.values(useStore.getState().receivers).map((x) => ({ id: x.receiverId, freq: Number(x.params?.freqMhz ?? 0n) / 1000 }));

  // A receiver for it, or its receiver gone.
  useEffect(() => {
    if (r) return;
    if (rx === null) {
      const g = ctlRef.current?.panes.get(spec.key)?.pan.geom ?? spec;
      const id = panes.paneReceiver(list(), null, g);
      if (id !== null) popouts.bind(spec.key, id);
      return;
    }
    if (!connected) return;
    const t = window.setTimeout(() => {
      const was = lastHz.current;
      const again = was === null ? undefined : list().find((x) => Math.abs(x.freq - was) < 1);
      if (again) popouts.bind(spec.key, again.id);
      else popouts.dock(spec.key);
    }, 2000);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [r, rx, connected, receivers]);

  // Its receiver kept in view, however it's tuned (from here, the main window, CAT, a memory…).
  // (the window's pane may not be made yet when it opens: tried again until it is)
  useEffect(() => {
    if (hz === null || hz <= 0) return;
    let tries = 0;
    let t = 0;
    const fit = () => {
      const pan = ctlRef.current?.panes.get(spec.key)?.pan;
      if (!pan) {
        if (++tries < 20) t = window.setTimeout(fit, 100);
        return;
      }
      const g = pan.geom;
      const m = g.span * 0.05;
      if (hz < g.center - g.span / 2 + m || hz > g.center + g.span / 2 - m) pan.setGeometry({ center: hz, span: g.span });
    };
    fit();
    return () => window.clearTimeout(t);
  }, [hz, spec.key]);

  // The window's title: the receiver.
  const ids = Object.keys(receivers).map(Number);
  const radio = useRadioName();
  const title = r ? `${V.letter(ids, r.receiverId)} ${((hz ?? 0) / 1e3).toFixed(3)} ${MODES.find(([m]) => m === r.params?.mode)?.[1] ?? ''} · ${radio}` : radio;
  useEffect(() => {
    if (el) el.ownerDocument.title = title;
  }, [el, title]);

  return (
    <div className="popout">
      <div onPointerDownCapture={() => rx !== null && rx !== sel && useStore.getState().set({ selectedRx: rx })}>
        <PopoutBar rx={rx} onDock={() => popouts.dock(spec.key)} />
      </div>
      <Pane spec={spec} focused={spec.key === focus} many={false} popped />
    </div>
  );
}
