// The clock in the top bar: UTC, the server's time or the browser's, one or two of them; a click steps on, and over it
// all three are told.

import { useEffect, useState } from 'react';
import { apart, clocksOf, nextClock, readings, ServerClock, toNext } from '../engine/clock';
import { useStore } from '../store';

/** The server's clock, as the pings on /ws/rx tell it. */
export const serverClock = new ServerClock();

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
  return (
    <div className="clock">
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
        <p>Click to change what’s shown: one, or two together</p>
      </div>
    </div>
  );
}
