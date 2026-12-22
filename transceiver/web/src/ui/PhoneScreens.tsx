// A phone's windows (engine/windows.ts): what a desktop browser shows in a window of its own (the log, a lookup, the
// maps, the run, a transcription) is a screen over the page here, under its name and a ✕. The phone's own Back puts the
// front one away too, rather than leaving the page.

import { useCallback, useEffect } from 'react';
import { screenTitle } from '../engine/phone';
import { dismiss, screenAt, useWindows } from '../engine/windows';

export function PhoneScreens() {
  const screens = useWindows((s) => s.screens);
  useBack(screens.length > 0, () => {
    const front = useWindows.getState().screens.at(-1);
    if (front) dismiss(front);
  });
  return (
    <>
      {screens.map((id, i) => (
        <Screen key={id} id={id} z={i} />
      ))}
    </>
  );
}

function Screen({ id, z }: { id: string; z: number }) {
  const at = useCallback((el: HTMLDivElement | null) => screenAt(id, el), [id]);
  const title = screenTitle(id);
  return (
    <section className="phone-screen" style={{ zIndex: 30 + z }} role="dialog" aria-label={title}>
      <header className="phone-head">
        <b>{title}</b>
        <button type="button" aria-label={`Close ${title}`} onClick={() => dismiss(id)}>
          ✕
        </button>
      </header>
      <div className="phone-screen-body" ref={at} />
    </section>
  );
}

const MARK = 'hl2trx-screen';

/** While `on`, the phone's Back does `back` and stays on the page: an entry of ours in the history for it to go from. */
function useBack(on: boolean, back: () => void): void {
  useEffect(() => {
    if (!on) return;
    const mark = () => {
      if ((history.state as { mark?: string } | null)?.mark !== MARK) history.pushState({ mark: MARK }, '');
    };
    const pop = () => {
      back();
      // (others under it: the next Back is theirs)
      if (useWindows.getState().screens.length) mark();
    };
    mark();
    window.addEventListener('popstate', pop);
    return () => {
      window.removeEventListener('popstate', pop);
      // (put away by its ✕: our entry goes too, unless another opens at once)
      window.setTimeout(() => {
        if (!useWindows.getState().screens.length && (history.state as { mark?: string } | null)?.mark === MARK) history.back();
      }, 60);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [on]);
}
