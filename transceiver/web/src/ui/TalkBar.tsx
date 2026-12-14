// The talk power, as a bar: how much the transmission averages against its peak.

import { useEffect, useRef } from 'react';
import { TalkPower, talkText } from '../engine/talkpower';
import { ValueBar } from './ValueBar';

/** `avgDb`: the average the server reported last, or null while nothing's going through; `at`: that report (each is
 * taken once). */
export function TalkBar({ avgDb, at }: { avgDb: number | null; at: unknown }) {
  const p = useRef(new TalkPower());
  useEffect(() => p.current.tick(avgDb, performance.now()), [at]);
  return (
    <ValueBar
      name="Talk power"
      value={() => p.current.db}
      lo={-20}
      hi={0}
      plain
      text={talkText}
      title="How much your speech averages against the peak power (its pauses left out): what people hear as loudness. Depth, CESSB, the compressor and the post gain all raise it. Natural speech is about 5%; 20–30% is punchy; much more sounds harsh"
    />
  );
}
