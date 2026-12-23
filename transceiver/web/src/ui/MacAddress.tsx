import { useEffect, useState } from 'react';
import { useStore } from '../store';
import * as M from '../engine/radiomac';
import { macKey } from '../engine/kept';
import type { RadioInfo } from '../wire/gen/control_pb';

/** The change running or last run, polled while the section is open. */
function useJob(open: boolean): [M.MacJob | null, (j: M.MacJob | null) => void] {
  const [job, setJob] = useState<M.MacJob | null>(null);
  useEffect(() => {
    if (!open) return;
    let live = true;
    let t = 0;
    const tick = async () => {
      const j = await M.job().catch(() => undefined);
      if (!live) return;
      if (j !== undefined) setJob(j);
      t = window.setTimeout(tick, M.running(j) ? 500 : 3000);
    };
    void tick();
    return () => {
      live = false;
      window.clearTimeout(t);
    };
  }, [open]);
  return [job, setJob];
}

/** Why anyone would change it: two radios as they ship can't share a network. */
export function MacWhy({ r }: { r: RadioInfo }) {
  return (
    <>
      {r.macTwin && (
        <p className="fw-warn" role="alert">
          Two radios are answering with this address{r.macTwin !== r.address ? ` (at ${r.address} and ${r.macTwin})` : ''}. Switch off the one you aren’t changing, scan, then give the other an address of its own.
        </p>
      )}
      <p>
        Hermes-Lite 2s often ship from the factory with the same MAC address, {M.SHIPPED[0]}. One on its own is fine. Two with the same address on one network clash: the router gives both the same IP address, and hl2trx can’t tell them
        apart. Before you use a second radio, give one of them an address of its own.
      </p>
      <p>
        <b>Have only the radio you’re changing switched on</b> if another has the same address.
      </p>
    </>
  );
}

/** A radio's MAC address: a new one stored in the radio with two clicks, which restarts with it; and whether what's
 *  kept for the radio goes with it, or stays for another that has the old address. */
export function MacAddress({ r, open }: { r: RadioInfo; open: boolean }) {
  const bound = useStore((s) => s.bound);
  const radios = useStore((s) => s.radios);
  const send = useStore((s) => s.send);
  const [typed, setTyped] = useState('');
  const [moves, setMoves] = useState(true);
  const [sure, setSure] = useState(false);
  const [err, setErr] = useState('');
  const [job, setJob] = useJob(open);
  useEffect(() => {
    if (!sure) return;
    const t = window.setTimeout(() => setSure(false), 6000);
    return () => window.clearTimeout(t);
  }, [sure]);

  const now = macKey(r.mac);
  const mine = bound === r.radioId;
  const mac = M.read(typed);
  const why = M.problem(typed, r.radioId, radios);
  const thisJob = job && job.radio === r.radioId ? job : null;
  const another = M.running(job) && !thisJob;

  const go = async () => {
    setSure(false);
    setErr('');
    try {
      if (mine) {
        // (this page's hold released first; the server refuses a radio someone is using)
        send({ case: 'radioRelease', value: { radioId: r.radioId } } as never);
        for (let i = 0; i < 30 && useStore.getState().bound === r.radioId; i++) await new Promise((ok) => setTimeout(ok, 100));
      }
      setJob(await M.change(r.radioId, mac!, moves || !r.hasSettings));
      setTyped('');
    } catch (e) {
      setErr((e as Error).message);
    }
  };

  if (thisJob && M.running(thisJob)) {
    return (
      <div className="fw">
        <p className="fw-now">
          Changing <b>{thisJob.from}</b> to <b>{thisJob.to}</b>
        </p>
        <p className="fw-stage" role="status">
          {M.stageText(thisJob)}
        </p>
        {thisJob.warnings.map((w) => (
          <p className="fw-warn" key={w}>
            {w}
          </p>
        ))}
        <p className="dim">Leave the radio powered and connected until it’s back (about 15 seconds).</p>
      </div>
    );
  }

  return (
    <div className="fw">
      {thisJob && (
        <p className={thisJob.stage === 'done' ? 'fw-done' : 'fw-error'} role="status">
          {M.stageText(thisJob)}
        </p>
      )}
      <MacWhy r={r} />
      <div className="mac-new">
        <label>
          New address <span className="mac-fixed">{M.PREFIX}</span>
          <input value={typed} maxLength={17} placeholder="3f:16" spellCheck={false} autoCapitalize="off" autoComplete="off" aria-label="The last two bytes of the new MAC address" aria-invalid={!!why} onChange={(e) => (setTyped(e.target.value), setSure(false))} />
        </label>
        <button className="btn" title="One no radio here has" onClick={() => (setTyped(M.suggest(radios)), setSure(false))}>
          Suggest one
        </button>
      </div>
      {why && <p className="fw-error">{why}</p>}
      {r.hasSettings && (
        <div className="fw-list" role="radiogroup" aria-label="Which radio this is">
          <label className={`fw-opt ${moves ? 'on' : ''}`}>
            <input type="radio" name={`mac-${r.radioId}`} checked={moves} onChange={() => (setMoves(true), setSure(false))} />
            <span>
              This is {r.name}, the radio hl2trx knows
              <small>Its name, calibration, limits and other settings go with it.</small>
            </span>
          </label>
          <label className={`fw-opt ${moves ? '' : 'on'}`}>
            <input type="radio" name={`mac-${r.radioId}`} checked={!moves} onChange={() => (setMoves(false), setSure(false))} />
            <span>
              This is another radio with the same address
              <small>{r.name}’s settings stay for {r.name}. This one starts as a new radio{r.receiveOnly ? ', which may transmit: mark it receive only if it mustn’t' : ''}.</small>
            </span>
          </label>
        </div>
      )}
      {err && <p className="fw-error">{err}</p>}
      <div className="fw-go">
        <button className={`btn ${sure ? 'warn' : 'primary'}`} disabled={!mac || !!why || another || !!r.macTwin} onClick={() => (sure ? void go() : setSure(true))}>
          {sure ? `Click again: ${now} becomes ${mac}` : mine ? 'Release and change' : 'Change'}
        </button>
        <span className="dim">
          {another
            ? `${job?.radio_name} is being changed: one at a time.`
            : 'It’s stored in the radio, which restarts (about 15 seconds). Its IP address may change too: if your router reserves one for this radio, enter the new MAC address there.'}
        </span>
      </div>
    </div>
  );
}
