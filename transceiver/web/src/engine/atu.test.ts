import { describe, expect, it } from 'vitest';
import { AMP_TUNES, ampTuneNote, ampTuneOf, autoNote, autoOf, flashOf, kindOf, swrText, title } from './atu';

const st = (atu: string, atuFailed: boolean, atuSwr: number, atuBusy = false) => ({ atu, atuFailed, atuSwr, atuBusy });

describe('the ATU button', () => {
  it('shows a tune that ended: green with the SWR for a match, red for a failure', () => {
    expect(flashOf(true, st('tuned: SWR 1.2:1 (3.1 s)', false, 1.23))).toEqual({ ok: true, text: '1.2:1' });
    expect(flashOf(true, st('no match in 6 s: the SWR settled at 2.5:1, over the 1.3:1 wanted', true, 2.5))).toEqual({ ok: false, text: '2.5:1' });
    expect(flashOf(true, st('gave up after 6 s: no forward power to read the SWR by', true, 0))).toEqual({ ok: false, text: 'Failed' });
    expect(flashOf(true, st('tuned', false, 0))).toEqual({ ok: true, text: 'Tuned' });
    expect(flashOf(true, st('the tuner failed (no match)', true, 150))).toEqual({ ok: false, text: '∞:1' });
  });

  it('shows nothing for one stopped, one whose result isn’t known, or one not just ended', () => {
    expect(flashOf(true, st('stopped', false, 1.5))).toBeNull();
    expect(flashOf(true, st("done (this gateware doesn't report the tuner's result: check the SWR)", false, 1.5))).toBeNull();
    expect(flashOf(false, st('tuned: SWR 1.2:1', false, 1.2))).toBeNull();
    expect(flashOf(true, st('tuning', false, 0, true))).toBeNull();
  });

  it('knows the radio’s tuner, and says what it does', () => {
    expect([kindOf('none'), kindOf('generic'), kindOf('ioboard'), kindOf(''), kindOf(undefined)]).toEqual(['none', 'generic', 'ioboard', 'ioboard', 'ioboard']);
    expect(title('generic', 1.3)).toContain('1.3:1 or under');
    expect(title('ioboard', 1.3)).toContain('AH-4');
    expect(title('generic', 1.3, 'bypass')).toContain('full-power carrier, the amplifier bypassed');
    expect(title('generic', 1.3, 'through')).toContain('through the amplifier');
    expect(title('generic', 1.3)).not.toContain('amplifier');
    expect(swrText(99.9)).toBe('99.9:1');
  });

  it('knows the setting for a band change, None unless set', () => {
    expect([autoOf('instant'), autoOf('preptt'), autoOf('none'), autoOf(''), autoOf(undefined)]).toEqual(['instant', 'preptt', 'none', 'none', 'none']);
    expect(autoNote('preptt')).toContain('late');
    expect(autoNote('instant')).toContain('by itself');
    expect(autoNote('none')).toBe('');
  });

  it('reads the amplifier while tuning: bypassed at full power unless set otherwise', () => {
    expect(ampTuneOf(undefined)).toBe('bypass');
    expect(ampTuneOf('')).toBe('bypass');
    expect(ampTuneOf('nonsense')).toBe('bypass');
    expect(ampTuneOf('bypass_level')).toBe('bypass_level');
    expect(ampTuneOf('through')).toBe('through');
    // (each choice the server takes, as it names them)
    expect(AMP_TUNES.map((k) => k[0])).toEqual(['bypass', 'bypass_level', 'through']);
    // (what bypassing relies on: the PTT line alone; a link adds standby and the interlock)
    expect(ampTuneNote('bypass', false)).toContain('not RF sense');
    expect(ampTuneNote('bypass_level', true)).toContain('standby first');
    expect(ampTuneNote('through', true)).toContain("amplifier's output");
  });
});
