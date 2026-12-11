import { describe, expect, it } from 'vitest';
import { needsGateware, overall, percent, running, stageText, type FwJob } from './firmware';

const job = (o: Partial<FwJob>): FwJob => ({
  radio: 2,
  radio_name: 'HL2 .67',
  image: 'hl2b5up_kotx.rbf',
  source: 'release v0.4.2',
  stage: 'program',
  done: 0,
  total: 0,
  warnings: [],
  error: null,
  touched: false,
  before: '74.201',
  after: null,
  moved_to: null,
  sha256: null,
  started_ms: 1,
  ended_ms: null,
  ...o,
});

describe('a gateware update', () => {
  it('says where it has got to', () => {
    expect(stageText(job({ stage: 'program', done: 720, total: 1438 }))).toBe('Writing the gateware: 50 %');
    expect(stageText(job({ stage: 'done', after: '74.202', ended_ms: 2 }))).toBe('Done: HL2 .67 has gateware 74.202 (was 74.201).');
    expect(stageText(job({ stage: 'done', after: '74.202', moved_to: '192.168.9.80', ended_ms: 2 }))).toContain('now at 192.168.9.80');
    expect(stageText(job({ stage: 'failed', error: 'Programming stopped at block 3/6', ended_ms: 2 }))).toContain('block 3/6');
    expect(stageText(job({ stage: 'download' }))).toContain('SHA256SUMS');
  });
  it('counts progress, and knows when it is over', () => {
    expect(percent(job({ done: 0, total: 0 }))).toBe(0);
    expect(percent(job({ done: 1438, total: 1438 }))).toBe(100);
    expect(overall(job({ done: 1438, total: 1438 }))).toBe(90);
    expect(overall(job({ stage: 'restart' }))).toBe(90);
    expect(overall(job({ stage: 'done', ended_ms: 2 }))).toBe(100);
    expect(running(job({}))).toBe(true);
    expect(running(job({ ended_ms: 5 }))).toBe(false);
    expect(running(null)).toBe(false);
  });
  it('knows a radio that needs the transmit gateware', () => {
    expect(needsGateware({ engineReason: '' })).toBe(false);
    expect(needsGateware({ engineReason: 'stock gateware 74.2: flash the transmit gateware (Radios: Gateware)' })).toBe(true);
    expect(needsGateware({ engineReason: '15-DDC receive-only gateware: flash the transmit gateware (Radios: Gateware)' })).toBe(true);
    expect(needsGateware({ engineReason: 'its gateware is being updated' })).toBe(false);
  });
});
