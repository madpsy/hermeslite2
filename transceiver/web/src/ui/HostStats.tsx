// The server computer's figures in the bottom bar (processor, memory, network, load, disk), each with a thin meter
// and amber or red near its limit; and over it, on hovering (a click keeps it), a panel with each over time. With the
// pointer on the graphs, the panel's figures are those of that moment.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import * as H from '../engine/hoststats';
import * as P from '../engine/prefs';
import type { HostStats } from '../wire/gen/control_pb';

const OPEN_MS = 150;
const CLOSE_MS = 300;

const pct = (v: number | null | undefined) => (v === null || v === undefined ? '--' : `${Math.round(v)}%`);
const NAMES: Record<H.Metric, string> = { cpu: 'CPU', mem: 'Mem', net: 'Net', load: 'Load', disk: 'Disk' };
const WORD: Record<H.Level, string> = { ok: '', warn: 'near its limit', crit: 'at its limit' };

/** One figure in the bar: its name, its value (`n` characters, so the bar doesn't move), a meter of `part` (0–1). */
function Cell({ m, level, n, part, children }: { m: H.Metric; level: H.Level; n: number; part: number | null; children: string }) {
  return (
    <span className={`host-m ${level} host-${m}`}>
      <span className="st-l">{NAMES[m]}</span>
      <span className="st-v">{children.padStart(n)}</span>
      <i className="host-bar" aria-hidden="true">
        {part !== null && <i style={{ width: `${Math.max(0, Math.min(1, part)) * 100}%` }} />}
      </i>
    </span>
  );
}

export function HostFigures() {
  const recent = H.useHost((x) => x.recent);
  const [open, setOpen] = useState(false);
  const [kept, setKept] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const timer = useRef(0);
  const s = recent[recent.length - 1];
  const shut = () => (window.clearTimeout(timer.current), setOpen(false), setKept(false));
  const soon = (to: boolean, ms: number) => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setOpen(to), ms);
  };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !wrap.current?.contains(e.target as Node) && shut();
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && shut();
    window.addEventListener('pointerdown', away);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', away);
      window.removeEventListener('keydown', esc);
    };
  }, [open]);
  if (!s) return null;
  const lv = H.levels(recent);
  const bad = (Object.keys(NAMES) as H.Metric[]).filter((m) => lv[m] !== 'ok');
  const use = H.linkUse(s);
  return (
    <div
      className="host"
      ref={wrap}
      onPointerEnter={(e) => e.pointerType === 'mouse' && soon(true, OPEN_MS)}
      onPointerLeave={(e) => e.pointerType === 'mouse' && !kept && soon(false, CLOSE_MS)}
    >
      <button
        className="host-btn"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`The server computer: processor ${pct(s.cpu)}, memory ${pct(H.memUse(s))}, network ${H.rate(s.rxBps)} in and ${H.rate(s.txBps)} out Mb/s${s.load.length ? `, load ${s.load[0]!.toFixed(1)}` : ''}, disk ${pct(H.diskUse(s))} full${bad.length ? `. Near a limit: ${bad.map((m) => NAMES[m]).join(', ')}` : ''}`}
        onClick={() => {
          window.clearTimeout(timer.current);
          if (open && kept) return shut();
          setOpen(true);
          setKept(true);
        }}
      >
        <Cell m="cpu" level={lv.cpu} n={4} part={s.cpu / 100}>
          {pct(s.cpu)}
        </Cell>
        <Cell m="mem" level={lv.mem} n={4} part={(H.memUse(s) ?? 0) / 100}>
          {pct(H.memUse(s))}
        </Cell>
        <Cell m="net" level={lv.net} n={8} part={use === null ? null : use / 100}>
          {`↓${H.rate(s.rxBps)} ↑${H.rate(s.txBps)}`}
        </Cell>
        {s.load.length > 0 && (
          <Cell m="load" level={lv.load} n={4} part={s.load[0]! / Math.max(1, s.cores.length)}>
            {s.load[0]!.toFixed(1)}
          </Cell>
        )}
        {s.disks.length > 0 && (
          <Cell m="disk" level={lv.disk} n={4} part={(H.diskUse(s) ?? 0) / 100}>
            {pct(H.diskUse(s))}
          </Cell>
        )}
      </button>
      {open && <Panel s={s} lv={lv} kept={kept} />}
    </div>
  );
}

type Loaded = H.Past & { host: H.About | null; uptime_s: number | null };

/** The figures' past over the span chosen: second by second it goes on with what comes; longer, it's read again. */
function usePast(s: HostStats, span: number): { past: Loaded | null; err: string } {
  const [past, setPast] = useState<Loaded | null>(null);
  const [err, setErr] = useState('');
  const fine = span <= 300;
  useEffect(() => {
    let live = true;
    const read = () =>
      H.fetchPast(span).then(
        (p) => live && (setPast(p), setErr('')),
        () => live && setErr('The server’s history can’t be read'),
      );
    void read();
    const t = fine ? 0 : window.setInterval(read, span <= 3600 ? 10_000 : 30_000);
    return () => {
      live = false;
      window.clearInterval(t);
    };
  }, [span, fine]);
  useEffect(() => {
    if (fine) setPast((p) => p && p.step_s === 1 ? { ...p, ...H.append(p, s, span) } : p);
  }, [s, span, fine]);
  return { past, err };
}

function Panel({ s, lv, kept }: { s: HostStats; lv: Record<H.Metric, H.Level>; kept: boolean }) {
  const [span, setSpan] = useState(() => P.get('hostSpan'));
  const { past, err } = usePast(s, span);
  // (the moment under the pointer: its time)
  const [at, setAt] = useState<number | null>(null);
  const [dx, setDx] = useState(0);
  const pop = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const r = pop.current?.getBoundingClientRect();
    if (r && r.left - dx < 8) setDx(8 - (r.left - dx));
    else if (dx) setDx(0);
  }, [s, dx]);

  const t1 = Number(s.timeMs);
  const t0 = t1 - span * 1000;
  const i = past && at !== null ? H.nearest(past, at) : null;
  /** A column's figure: of the moment under the pointer, else now's. */
  const v = (c: Exclude<keyof H.Past, 'step_s' | 't'>, now: number | null) => (past && i !== null ? (past[c][i] ?? null) : now);
  const top = (c: Exclude<keyof H.Past, 'step_s' | 't'>) => Math.max(0, ...(past?.[c].filter((x): x is number => x !== null) ?? []));
  const cores = Math.max(1, s.cores.length);
  const then = i !== null;
  const own = v('own', s.ownCpu);
  const rx = v('rx', s.rxBps);
  const tx = v('tx', s.txBps);
  const load = v('load', s.load[0] ?? null);
  const netTop = H.nice(Math.max(1e6, top('rx_max'), top('tx_max')));
  const loadTop = Math.max(cores, H.nice(top('load')));
  const nets = s.nets.filter((n) => n.linkBps > 0n || n.rxBps + n.txBps > 0);
  const g = { past, t0, t1, at: past && i !== null ? past.t[i]! : null, onAt: setAt };
  const time = (ms: number) => new Date(ms).toLocaleTimeString([], span > 300 ? { hour: '2-digit', minute: '2-digit' } : { hour: '2-digit', minute: '2-digit', second: '2-digit' });

  return (
    <div className="host-pop" role="dialog" aria-label="The server computer" ref={pop} style={dx ? { right: -dx } : undefined}>
      <div className="host-head">
        <span className="host-name" title={past?.host ? `${past.host.cpu}, ${past.host.cores} cores` : undefined}>
          <b>{past?.host?.name || 'The server computer'}</b>
          {past?.host && <span>{past.host.os}</span>}
          {past?.uptime_s ? <span>up {H.uptime(past.uptime_s)}</span> : null}
        </span>
        <div className="seg" role="radiogroup" aria-label="How far back">
          {H.SPANS.map(([k, t]) => (
            <button key={k} type="button" role="radio" aria-checked={span === k} className={`btn ${span === k ? 'on' : ''}`} onClick={() => (P.put('hostSpan', k), setSpan(k), setAt(null))}>
              {t}
            </button>
          ))}
        </div>
      </div>

      <Row m="cpu" level={then ? 'ok' : lv.cpu} value={pct(v('cpu', s.cpu))} note={<>this server {own === null ? '--' : own.toFixed(0)}% of a core{then ? '' : `, ${H.mem(Number(s.ownMem))}`}</>}>
        <Graph {...g} max={100} limits={H.LIMITS.cpu} top="100%" lines={[{ c: 'cpu', peak: 'cpu_max' }]} />
      </Row>
      <div className="host-cores" aria-label={`Each core: ${s.cores.map((c) => pct(c)).join(', ')}`} title={`Each of the ${cores} cores now`}>
        {s.cores.map((c, k) => (
          <i key={k} className={c >= H.LIMITS.cpu[1] ? 'crit' : c >= H.LIMITS.cpu[0] ? 'warn' : ''}>
            <i style={{ height: `${Math.max(4, c)}%` }} />
          </i>
        ))}
      </div>

      <Row
        m="mem"
        level={then ? 'ok' : lv.mem}
        word={s.memPressure >= 2 ? (s.memPressure >= 4 ? 'very short, says macOS' : 'short, says macOS') : undefined}
        value={pct(v('mem', H.memUse(s)))}
        note={then ? `of ${H.mem(Number(s.memTotal))}` : `${H.mem(Number(s.memUsed))} of ${H.mem(Number(s.memTotal))}${s.swapUsed > 0n ? `, swap ${H.mem(Number(s.swapUsed))}` : ''}`}
      >
        <Graph {...g} max={100} limits={s.memPressure ? undefined : H.LIMITS.mem} top="100%" lines={[{ c: 'mem' }]} />
      </Row>

      <Row
        m="net"
        level={then ? 'ok' : lv.net}
        value={
          <>
            <span className="host-key rx">↓</span>
            {rx === null ? '--' : H.rate(rx)} <span className="host-key tx">↑</span>
            {tx === null ? '--' : H.rate(tx)}
            <small> Mb/s</small>
          </>
        }
        note={nets.map((n) => `${n.name}${n.linkBps ? ` ${H.link(Number(n.linkBps))}` : ''}`).join(', ')}
        title={nets.map((n) => `${n.name}: ↓ ${H.rate(n.rxBps)} ↑ ${H.rate(n.txBps)} Mb/s${n.linkBps ? ` of a ${H.link(Number(n.linkBps))} link` : ''}`).join('\n')}
      >
        <Graph {...g} max={netTop} top={H.link(netTop)} lines={[{ c: 'tx', peak: 'tx_max', cls: 'tx' }, { c: 'rx', peak: 'rx_max' }]} />
      </Row>

      {s.load.length > 0 && (
        <Row
          m="load"
          level={then ? 'ok' : lv.load}
          value={load === null ? '--' : load.toFixed(2)}
          note={then ? `for ${cores} cores` : `5 min ${s.load[1]!.toFixed(1)}, 15 min ${s.load[2]!.toFixed(1)}`}
          title={`Tasks running or waiting to, over the last minute: more than the ${cores} cores, and some wait.${s.loadEstimated ? ' Windows keeps no load average: worked out here as Unix does, since the server started.' : ''}`}
        >
          <Graph {...g} max={loadTop} limits={[cores * H.LIMITS.load[0], cores * H.LIMITS.load[1]]} top={loadTop === cores ? `${cores} cores` : String(loadTop)} lines={[{ c: 'load' }]} />
        </Row>
      )}

      {s.disks.length > 0 && (
        <Row
          m="disk"
          level={then ? 'ok' : lv.disk}
          value={pct(v('disk', H.diskUse(s)))}
          note={s.disks.map((d) => `${H.disk(Number(d.total - d.used))} free${s.disks.length > 1 ? ` on ${d.mount}` : ` of ${H.disk(Number(d.total))}`}`).join(', ')}
          title={s.disks.map((d) => `${d.mount}: ${H.disk(Number(d.used))} used of ${H.disk(Number(d.total))}${d.data ? ' (the server’s data is here)' : ''}`).join('\n')}
        >
          <Graph {...g} max={100} top="100%" lines={[{ c: 'disk' }]} />
        </Row>
      )}

      <div className="host-foot">
        <span>{err || (i !== null && past ? time(past.t[i]!) : past ? (past.t.length < 2 ? 'The history begins with the server' : `${time(t0)} to now`) : 'Reading the history…')}</span>
        {kept ? <span>Click away to close</span> : <span>Click to keep open</span>}
      </div>
    </div>
  );
}

function Row(p: { m: H.Metric; level: H.Level; word?: string; value: React.ReactNode; note: React.ReactNode; title?: string; children: React.ReactNode }) {
  return (
    <div className={`host-row ${p.level}`} title={p.title}>
      <div className="host-txt">
        <span className="st-l">{NAMES[p.m]}</span>
        <span className="host-val">{p.value}</span>
        <span className="host-note">{p.note}</span>
        {p.level !== 'ok' && <span className="host-word">{p.word ?? WORD[p.level]}</span>}
      </div>
      {p.children}
    </div>
  );
}

const W = 260;
const HT = 44;

interface GraphProps {
  past: H.Past | null;
  t0: number;
  t1: number;
  at: number | null;
  onAt: (t: number | null) => void;
  max: number;
  /** Where the line turns amber, and red. */
  limits?: readonly [number, number] | number[];
  top: string;
  lines: { c: Exclude<keyof H.Past, 'step_s' | 't'>; peak?: Exclude<keyof H.Past, 'step_s' | 't'>; cls?: string }[];
}

function Graph({ past, t0, t1, at, onAt, max, limits, top, lines }: GraphProps) {
  const y = (v: number) => HT - (Math.min(v, max) / max) * HT;
  const d = (r: [number, number][]) => r.map(([x, yy], k) => `${k ? 'L' : 'M'}${x.toFixed(1)} ${yy.toFixed(1)}`).join('');
  // (the line's colour by its height: amber from the first limit, red from the second)
  const bands = limits ? ([[0, limits[0]!, ''], [limits[0]!, limits[1]!, 'warn'], [limits[1]!, Infinity, 'crit']] as const) : ([[0, Infinity, '']] as const);
  return (
    <div
      className="host-graph"
      onPointerMove={(e) => {
        const r = e.currentTarget.getBoundingClientRect();
        onAt(t0 + ((e.clientX - r.left) / r.width) * (t1 - t0));
      }}
      onPointerLeave={() => onAt(null)}
    >
      <svg viewBox={`0 0 ${W} ${HT}`} preserveAspectRatio="none" aria-hidden="true">
        {limits && limits[0]! < max && <line className="host-lim" x1={0} x2={W} y1={y(limits[0]!)} y2={y(limits[0]!)} />}
        {past &&
          lines.map((l) => {
            const run = H.runs(past, past[l.c], t0, t1, max, W, HT);
            const peaks = l.peak && past.step_s > 1 ? H.runs(past, past[l.peak], t0, t1, max, W, HT) : [];
            return (
              <g key={l.c} className={l.cls}>
                {peaks.map((r, k) => (
                  <path key={k} className="host-peak" d={`${d(r)}L${r[r.length - 1]![0].toFixed(1)} ${HT}L${r[0]![0].toFixed(1)} ${HT}Z`} />
                ))}
                {bands.map(([lo, hi, cls]) => {
                  if (lo >= max) return null;
                  const yHi = hi >= max ? -2 : y(hi);
                  return (
                    <svg key={cls} className={cls} x={0} y={yHi} width={W} height={(lo ? y(lo) : HT + 2) - yHi} viewBox={`0 ${yHi} ${W} ${(lo ? y(lo) : HT + 2) - yHi}`} preserveAspectRatio="none">
                      {run.map((r, k) => (
                        <g key={k}>
                          <path className="host-fill" d={`${d(r)}L${r[r.length - 1]![0].toFixed(1)} ${HT}L${r[0]![0].toFixed(1)} ${HT}Z`} />
                          <path className="host-line" d={r.length === 1 ? `M${r[0]![0] - 1} ${r[0]![1]}h2` : d(r)} />
                        </g>
                      ))}
                    </svg>
                  );
                })}
              </g>
            );
          })}
        {at !== null && <line className="host-x" x1={((at - t0) / (t1 - t0)) * W} x2={((at - t0) / (t1 - t0)) * W} y1={0} y2={HT} />}
      </svg>
      <span className="host-top">{top}</span>
    </div>
  );
}
