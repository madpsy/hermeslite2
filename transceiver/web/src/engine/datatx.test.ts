import { afterEach, describe, expect, it } from 'vitest';
import * as datatx from './datatx';

const st = (ch = {}) => ({ keyed: true, alcDb: 0, clipDb: 0, compressorDb: 0, ...ch });
afterEach(() => datatx.setDrive(st({ keyed: false })));

describe('how far the transmitter cuts the peaks', () => {
  it('the most of the ALC, the clipper and the compressor, on the air only', () => {
    let told = 0;
    const off = datatx.onDrive(() => told++);
    datatx.setDrive(st());
    expect([datatx.limitingDb(), told]).toEqual([0, 0]);
    datatx.setDrive(st({ alcDb: -1.24 }));
    datatx.setDrive(st({ alcDb: -1.21 }));
    expect([datatx.limitingDb(), told]).toEqual([1.2, 1]);
    datatx.setDrive(st({ alcDb: -1, clipDb: 4 }));
    expect(datatx.limitingDb()).toBe(4);
    datatx.setDrive(st({ compressorDb: -6 }));
    expect(datatx.limitingDb()).toBe(6);
    datatx.setDrive(st({ keyed: false, alcDb: -3 }));
    expect(datatx.limitingDb()).toBe(0);
    datatx.setDrive(st({ alcDb: NaN }));
    datatx.setDrive(st({ alcDb: -Infinity }));
    expect(datatx.limitingDb()).toBe(0);
    off();
    told = 0;
    datatx.setDrive(st({ alcDb: -2 }));
    expect(told).toBe(0);
  });
});
