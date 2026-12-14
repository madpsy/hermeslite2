import { describe, expect, it } from 'vitest';
import * as airplay from './airplay';

describe('a recording on the air', () => {
  it('can’t go without the transmit panel, and stops when told or when the panel goes', () => {
    airplay.register(null);
    expect(airplay.why()).toMatch(/no transmitter/);
    let why = '';
    const keyed: boolean[] = [];
    airplay.register({ why: () => why, key: (on) => keyed.push(on), inject: () => undefined });
    expect(airplay.why()).toBe('');
    why = 'Something is already transmitting: stop it first';
    expect(airplay.why()).toBe(why);
    // Another keying: the player is told to stop, once.
    let stops = 0;
    airplay.playing(() => stops++);
    airplay.stop();
    airplay.stop();
    expect(stops).toBe(1);
    // The panel going stops the one playing.
    airplay.playing(() => stops++);
    airplay.register(null);
    expect(stops).toBe(2);
    expect(airplay.get()).toBeNull();
  });
});
