// The clock in the top bar: UTC, the server's time or the browser's, one or two of them; a click steps on, and over it
// all three are told.

import { useEffect, useState } from 'react';
import { apart, clocksOf, hostText, nextClock, readings, serverClock, toNext } from '../engine/clock';
import { useStore } from '../store';

export { serverClock };

export function TopClock() {
  const shown = useStore((s) => s.clock);
  const zone = useStore((s) => s.welcome?.timeZone ?? '');
  const set = useStore((s) => s.set);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    let t = 0;
    const go = () => {
      setNow(Date.now());
      t = window.setTimeout(go, toNext(Date.now(), serverClock.offset()));
    };
    go();
    return () => window.clearTimeout(t);
  }, []);
  const all = readings(now, serverClock.offset(), zone);
  const on = clocksOf(shown).map((w) => all.find((r) => r.which === w)!);
  const off = apart(serverClock.offset());
  // (the server computer's clock, as its kernel reports it: with the radio's status)
  const st = useStore((s) => s.status);
  const [host, hostWarn] = st ? hostText(st.hostSynced, st.hostErrorMs) : ['', false];
  return (
    <div className={`clock ${hostWarn ? 'unsynced' : ''}`}>
      <button className={on.length > 1 ? 'two' : ''} aria-label={`Clock: ${on.map((r) => r.name).join(' and ')}. Click for the next`} onClick={() => set({ clock: nextClock(shown) })}>
        {on.map((r) => (
          <span key={r.which}>
            {r.time} <i>{r.name}</i>
          </span>
        ))}
      </button>
      <div className="clock-tip" role="tooltip">
        {all.map((r) => (
          <div key={r.which} className={on.includes(r) ? 'on' : ''}>
            <span>{r.name}</span>
            <b>{r.time}</b>
            <span>{r.date}</span>
            <span>{r.zone}</span>
          </div>
        ))}
        {off && <p className="warn-text">{off}</p>}
        {host && <p className={hostWarn ? 'warn-text' : ''}>{host}</p>}
        <p>Click to change what’s shown: one, or two together</p>
      </div>
    </div>
  );
}
