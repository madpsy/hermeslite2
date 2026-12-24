import { describe, expect, it } from 'vitest';
import { splitOf, splitText } from './spotsplit';

/** [kHz, mode, comment, the kHz it listens on or null]. As clusters carry them. */
type Row = [number, string, string, number | null];

const check = (rows: Row[]) => {
  const wrong = rows
    .map(([khz, mode, c, want]) => ({ khz, mode, c, want, got: ((h) => (h === null ? null : h / 1000))(splitOf(c, Math.round(khz * 1000), mode)) }))
    .filter((r) => r.got !== r.want);
  expect(wrong).toEqual([]);
};

describe('a split from a spot’s comment', () => {
  it('up and down by so much', () =>
    check([
      [14025, 'CW', 'UP 2', 14027],
      [14025, 'CW', 'UP2', 14027],
      [14025, 'CW', 'up 2', 14027],
      [14025, 'CW', 'CW UP 1', 14026],
      [14025, 'CW', 'CW up1 tnx new one', 14026],
      [14025, 'CW', 'UP 1.5', 14026.5],
      [14025, 'CW', 'up 1,5', 14026.5],
      [14025, 'CW', 'UP 0.5', 14025.5],
      [14025, 'CW', 'UP 2KHZ', 14027],
      [14025, 'CW', 'UP 2 KHZ', 14027],
      [14025, 'CW', 'UP 2.5kHz tnx', 14027.5],
      [14025, 'CW', 'UP +2', null],
      [14025, 'CW', 'QSX +2', 14027],
      [14025, 'CW', 'QSX UP 2', 14027],
      [14025, 'CW', 'QSX up2', 14027],
      [14025, 'CW', 'Listening up 3', 14028],
      [14025, 'CW', 'LSN UP 1 TNX QSO', 14026],
      [14025, 'CW', 'tnx QSO, up 2!', 14027],
      [14025, 'CW', 'CQ CQ up 2 73', 14027],
      [14025, 'CW', 'UP 2 599', 14027],
      [14025, 'CW', '599 in IO91 up 1', 14026],
      [14025, 'CW', 'FB sig, up 1 EU', null], // (a signal up by so much, as far as anyone can tell)
      [14025, 'CW', 'UP 2 UP 2 UP 2', 14027],
      [14025, 'CW', 'UP UP UP 2', 14027],
      [14195, 'SSB', 'UP 5', 14200],
      [14195, 'SSB', 'UP 5-10', 14200],
      [14195, 'SSB', 'UP 5 - 10', 14200],
      [14195, 'SSB', 'UP 5/10', 14200],
      [14195, 'SSB', 'UP 5 to 10', 14200],
      [14195, 'SSB', 'up 5–10 big pileup', 14200],
      [14195, 'SSB', 'UP5-15 LOUD', 14200],
      [14195, 'SSB', 'UP 10-20', 14205],
      [14195, 'SSB', 'split up 10', 14205],
      [14195, 'SSB', 'SPLIT, UP 5, EU ONLY', 14200],
      [14195, 'USB', '59 UP 5', 14200],
      [14195, '', 'UP 5', 14200],
      [14195, '', '3Y0K up 5-10 tnx', 14200],
      [14195, 'SSB', 'OC-013 UP 5', 14200],
      [7085, '', 'UP 5', 7090],
      [3795, 'LSB', 'DN 5', 3790],
      [14025, 'CW', 'DN 1.5', 14023.5],
      [14025, 'CW', 'DN1.5', 14023.5],
      [14025, 'CW', 'DOWN 2', 14023],
      [14025, 'CW', 'Down 2 kHz', 14023],
      [21295, 'SSB', 'DOWN 5-10', 21290],
      [14025, 'CW', 'DN2', 14023],
      // the number first
      [14025, 'CW', '2 UP', 14027],
      [14025, 'CW', '2UP', 14027],
      [14195, 'SSB', '5-10 UP', 14200],
      [14195, 'SSB', '5-10UP TNX', 14200],
      [14025, 'CW', '599 2 up tnx', 14027],
      [14025, 'CW', 'QSX 2 UP', 14027],
      [3795, 'SSB', '5 DOWN', 3790],
      [144300, 'SSB', 'UP 5', 144305],
    ]));

  it('a bare UP: 1 kHz in CW, 5 kHz in phone', () =>
    check([
      [14025, 'CW', 'UP', 14026],
      [14025, 'CW', 'UP UP', 14026],
      [14025, 'CW', 'CW UP', 14026],
      [14025, 'CW', '599 UP', 14026],
      [14025, 'CW', 'UP 599', 14026],
      [14025, 'CW', 'UP 5NN', 14026],
      [14025, 'CW', 'UP TNX', 14026],
      [14025, 'CW', 'TNX UP', 14026],
      [14025, 'CW', 'UP, LOUD!', 14026],
      [14025, 'CW', 'CQ UP', 14026],
      [14025, 'CW', 'QSX UP', 14026],
      [14025, 'CW', 'LISTENING UP', 14026],
      [14025, 'CW', 'UP 73', 14026],
      [14025, 'CW', 'up tu 73', 14026],
      [14025, 'CW', 'UP EU ONLY', 14026],
      [14025, 'CW', 'US-0001 POTA UP', 14026],
      [14025, '', 'UP', 14026],
      [14195, 'SSB', 'UP', 14200],
      [14195, 'SSB', '59 UP', 14200],
      [14195, 'SSB', 'UP 59', 14200],
      [14195, 'SSB', 'SPLIT UP', 14200],
      [14195, '', 'UP', 14200],
      // (nobody's guess whether CW or phone there)
      [7085, '', 'UP', null],
    ]));

  it('QSX: a frequency on the band', () =>
    check([
      [14020, 'CW', 'QSX 14025.5', 14025.5],
      [14020, 'CW', 'QSX14025.5', 14025.5],
      [14020, 'CW', 'QSX 14025,5', 14025.5],
      [14020, 'CW', 'QSX: 14025', 14025],
      [14020, 'CW', 'QSX 14.025.5', 14025.5],
      [14020, 'CW', 'tnx, QSX 14025 kHz', 14025],
      [7065, 'SSB', 'QSX 7.205', 7205],
      [7065, 'SSB', 'QSX 7,205', 7205],
      [7065, 'SSB', 'QSX 7.205 MHz', 7205],
      [7065, 'SSB', 'QSX 7205', 7205],
      [7065, 'SSB', 'QSX 205', 7205],
      [7065, 'SSB', 'CQ QSX 205 USA', 7205],
      [7065, 'SSB', 'QSX 205.5', 7205.5],
      [7065, 'SSB', 'QSX 7205-7210', 7205],
      [7065, 'SSB', 'QSX 7205/7210', 7205],
      [7065, 'SSB', 'QSX 205-210', 7205],
      [7065, 'SSB', 'QSX 7.2', 7200],
      [14005, 'CW', 'QSX 010', 14010],
      [3780, 'SSB', 'QSX 3.850', 3850],
      [3780, 'SSB', 'UP QSX 3850', 3850],
      [28495, 'SSB', 'QSX 505', 28505],
      [1826.5, 'CW', 'QSX 1831.5', 1831.5],
      [18145, 'SSB', 'QSX 18150 UP 5', 18150],
      [144200, 'SSB', 'QSX 144.205', 144205],
      // not on the band, not a frequency, or it could be two things
      [7065, 'SSB', 'QSX 14205', null],
      [7065, 'SSB', 'QSX 405', null],
      [7065, 'SSB', 'QSX 25', null],
      [7065, 'SSB', 'QSX 5', null],
      [14020, 'CW', 'QSX 599', null],
      [3520, 'CW', 'QSX 599', null],
      [3505, 'CW', 'QSX 3995', null],
      [14020, 'CW', 'QSX 14020', null],
      [14020, 'CW', 'QSX 2 M', null],
      [14020, 'CW', 'QSX', null],
      [14020, 'CW', 'QSX PSE', null],
      [14020, 'CW', 'QSX 14.O25', null],
      [28495, 'SSB', 'QSX 29500', null],
      [14020, 'CW', 'QSX 14025 UP 2', null],
      [14020, 'CW', 'NO QSX', null],
    ]));

  it('words, reports, references, times, heights and speeds are none', () =>
    check([
      [14025, 'CW', '', null],
      [14025, 'CW', 'TNX UP LATE', null],
      [14025, 'CW', 'PSE QSL UP TO JUNE', null],
      [14025, 'CW', 'PSE QSL UP TO 5 QSOS', null],
      [14025, 'CW', 'UP TO 5 KHZ WIDE', null],
      [14025, 'CW', 'UP AND RUNNING', null],
      [14025, 'CW', 'WAKE UP', null],
      [14025, 'CW', 'HE IS UP', null],
      [14025, 'CW', 'UP NOW', null],
      [14025, 'CW', 'SIGS UP', null],
      [14025, 'CW', 'SIG UP 10 DB', null],
      [14025, 'CW', 'sig up 10', null],
      [14025, 'CW', 'UP 10 DB', null],
      [14195, 'SSB', 'BIG PILE UP', null],
      [14195, 'SSB', 'PILEUP', null],
      [14195, 'SSB', 'pile up 5 deep', null],
      [14195, 'SSB', 'QSY UP 5', null],
      [14195, 'SSB', 'MOVED UP 2', null],
      [14195, 'SSB', 'QSY UP', null],
      [14195, 'SSB', 'ANT UP 20 M', null],
      [14195, 'SSB', 'dipole up 10', null],
      [14195, 'SSB', 'up 12 m', null],
      [14195, 'SSB', 'UP 30FT', null],
      [14195, 'SSB', 'back up 5', null],
      [14195, 'SSB', 'QRM UP 2', null],
      [14195, 'SSB', 'band coming up', null],
      [14195, 'SSB', 'muf up 28', null],
      [14195, 'SSB', 'up 5 min', null],
      [14195, 'SSB', 'UP 2 HRS', null],
      [14195, 'SSB', 'up since 1200z', null],
      [14195, 'SSB', 'UP 1200Z', null],
      [14195, 'SSB', 'UP 1200', null],
      [14195, 'SSB', 'UP 100W', null],
      [14195, 'SSB', 'UP 14205', null],
      [14195, 'SSB', 'UP 50', null],
      [14195, 'SSB', 'UP 0', null],
      [14195, 'SSB', 'UP2DATE', null],
      [14195, 'SSB', 'UP 2 DATE', null],
      [14195, 'SSB', 'UP-0001 park', null],
      [14195, 'SSB', 'UP 0001', null],
      [14195, 'SSB', 'set up 2 el yagi', null],
      [14195, 'SSB', 'line up please', null],
      [14195, 'SSB', 'UP THE HILL', null],
      [14195, 'SSB', '14200 and up', null],
      [14195, 'SSB', 'NR 5 UP', null],
      [14195, 'SSB', 'calling 5 up', null],
      [14025, 'CW', '25 WPM UP 30 WPM', null],
      [14025, 'CW', 'DN70', null],
      [14025, 'CW', 'FN42 DN31', null],
      [14025, 'CW', 'DN70 <> IO91', null],
      [14025, 'CW', 'DN', null],
      [14025, 'CW', 'DOWN', null],
      [14195, 'SSB', 'band going down', null],
      [14195, 'SSB', 'power down 10 db', null],
      [14195, 'SSB', 'NO SPLIT', null],
      [14195, 'SSB', 'NOT UP 5', null],
      [14195, 'SSB', 'SIMPLEX UP LATER', null],
      [14195, 'SSB', 'SPLIT', null],
      [14195, 'SSB', 'JA UP 5 EU UP 10', null],
      [14195, 'SSB', 'UP 5 DN 5', null],
      // real ones, from the feeds
      [14025, 'CW', 'CW 12 dB 22 WPM CQ', null],
      [7031.03, 'CW', 'RBN 9 dB 25 WPM via WX7V-#', null],
      [7188, 'SSB', 'Qrt 2-fer: US-6393 US-1588', null],
      [14286, 'SSB', 'TOTA OKR-1702', null],
      [14214, 'SSB', '[PW] VEFF-0871 Pinette Provincial Park, CA-6594 Pinette, NA-029 P', null],
      [21056, 'CW', 'also SOTA HB/FR-036', null],
      [14309, 'SSB', '59 nc', null],
      [7175, 'SSB', '5/5', null],
      [7262, 'SSB', '< 73 – Merry Christmas from east Tennessee >', null],
      [14312, 'SSB', '5w', null],
      [144325, 'SSB', 'Trying hr nw with H-pol [sotl.as]', null],
    ]));

  it('data modes never, and FT8 and FT4 frequencies with no mode named', () =>
    check([
      [14074, 'FT8', 'UP 2', null],
      [14090, 'FT8', 'F/H UP', null],
      [14080, 'RTTY', 'UP 2', null],
      [14080.5, '', 'RTTY UP 2', null],
      [14074, '', 'UP 1', null],
      [14075.5, '', 'UP 1', null],
      [14090, '', 'FT8 fox up', null],
      [14195, 'FM', 'UP 5', null],
      [7180, 'AM', 'UP 5', null],
      [14236, 'FREEDV', 'UP 5', null],
    ]));

  it('off the band: none', () =>
    check([
      [14349, 'SSB', 'UP 5', null],
      [7001, 'CW', 'DN 5', null],
      [15000, 'CW', 'UP 5', null],
      [10149.5, 'CW', 'UP', null],
      [0, 'CW', 'UP 5', null],
    ]));

  it('nonsense of any length gives none, quickly', () => {
    expect(splitOf('UP '.repeat(5000), 14_025_000, 'CW')).toBe(14_026_000);
    expect(splitOf('1-'.repeat(5000), 14_025_000, 'CW')).toBeNull();
    expect(splitOf(`UP ${'9'.repeat(5000)}`, 14_025_000, 'CW')).toBeNull();
    expect(splitOf('\u0000\u200b\ud83d\ude00 UP\n2', 14_025_000, 'CW')).toBe(14_027_000);
  });

  it('said briefly', () => {
    expect(splitText(14_025_000, 14_026_500)).toBe('UP 1.5');
    expect(splitText(3_795_000, 3_790_000)).toBe('DN 5');
    expect(splitText(7_065_000, 7_205_000)).toBe('UP 140');
  });
});
