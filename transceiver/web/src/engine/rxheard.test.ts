import { beforeEach, describe, expect, it } from 'vitest';
import * as rxheard from './rxheard';
import * as rxtap from './rxtap';
import * as mixer from './mixer';

type Sent = { case: 'rxHeard'; value: { receiverIds: number[] } };

describe('the receivers the page uses', () => {
  beforeEach(() => rxheard.reset());

  it('are those heard in the mix, and those a decoder or a transcription listens to whatever the mix', () => {
    const ids = [3, 1, 2];
    // Hear: the selected one (1) only.
    const only = mixer.heardOnly(ids, 1, []);
    let g = mixer.gains({}, ids, 1, only);
    expect(rxheard.used(ids, g, () => false)).toEqual([1]);
    // All: every one, but a muted one or one at no level isn't.
    g = mixer.gains({ 2: { ...mixer.STRIP, mute: true }, 3: { ...mixer.STRIP, level: 0 } }, ids, 1);
    expect(rxheard.used(ids, g, () => false)).toEqual([1]);
    // The master volume at nothing: none heard; a decoder on 3 still uses it.
    g = mixer.gains({}, ids, 0);
    expect(rxheard.used(ids, g, () => false)).toEqual([]);
    expect(rxheard.used(ids, g, (id) => id === 3)).toEqual([3]);
    // (by default, what rxtap says)
    const stop = rxtap.listen(2, () => {});
    expect(rxheard.used(ids, g)).toEqual([2]);
    stop();
    expect(rxheard.used(ids, g)).toEqual([]);
  });

  it('are sent when they change, or the receivers do, and again on a new connection', () => {
    const sent: Sent[] = [];
    const send = (m: Sent) => sent.push(m);
    rxheard.sync([1, 2], [1], send);
    rxheard.sync([2, 1], [1], send); // (the same)
    expect(sent).toEqual([{ case: 'rxHeard', value: { receiverIds: [1] } }]);
    // Another selected: it's heard instead.
    rxheard.sync([1, 2], [2], send);
    expect(sent.at(-1)!.value.receiverIds).toEqual([2]);
    // A new receiver, not heard: said anyway (the server takes a new one as heard until told).
    rxheard.sync([1, 2, 5], [2], send);
    expect(sent.length).toBe(3);
    rxheard.reset();
    rxheard.sync([1, 2, 5], [2], send);
    expect(sent.length).toBe(4);
  });

  it('follow a receiver\'s first listener and its last', () => {
    let n = 0;
    const off = rxtap.onChange(() => n++);
    const a = rxtap.listen(9, () => {});
    const b = rxtap.listen(9, () => {});
    expect(n).toBe(1);
    a();
    a(); // (stopped twice: nothing)
    expect(n).toBe(1);
    b();
    expect(n).toBe(2);
    off();
    rxtap.listen(9, () => {})();
    expect(n).toBe(2);
  });

  it('say on the NR button what NR is doing', () => {
    expect(rxheard.nrTitle(false, undefined)).toBe('Noise reduction');
    expect(rxheard.nrTitle(true, 0.42)).toBe('Noise reduction: 42% of a core');
    expect(rxheard.nrTitle(true, 0)).toMatch(/^Noise reduction: resting/);
    expect(rxheard.nrTitle(true, -1)).toMatch(/stood aside/);
  });
});
