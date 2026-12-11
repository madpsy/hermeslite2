import { describe, expect, it } from 'vitest';
import { micAdvice } from './TxLog';

describe("a voice over's mic level", () => {
  it('is fine near −10 dBFS, quiet well under (with how much to raise it), clipped at 0; data and CW not judged', () => {
    expect(micAdvice('USB', -10)).toEqual({ text: '' });
    const q = micAdvice('LSB', -27);
    expect(q.tone).toBe('warn');
    expect(q.text).toContain('about 17 dB');
    expect(micAdvice('FM', -0.5).tone).toBe('bad');
    expect(micAdvice('FT8', -30)).toEqual({ text: '' });
    expect(micAdvice('CW', NaN)).toEqual({ text: '' });
  });
});
