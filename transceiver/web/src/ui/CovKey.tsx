// A coverage look's key (engine/coverage.ts): the colour scale in dB, and what the look shows.

import { COV_GRADIENT, covKeyText, SNR_HI, SNR_LO, type MapLook } from '../engine/coverage';

const TICKS = [-20, -10, 0, 10];

export function CovKey({ look, unplaced }: { look: MapLook; unplaced: number }) {
  const at = (v: number) => `${((v - SNR_LO) / (SNR_HI - SNR_LO)) * 100}%`;
  return (
    <span className="cov-key">
      <span className="cov-scale" title={`The report, dB: ${SNR_LO} or weaker at the left, +${SNR_HI} or stronger at the right`}>
        <i className="cov-bar" style={{ background: COV_GRADIENT }} />
        {TICKS.map((v) => (
          <b key={v} style={{ left: at(v) }}>
            {v > 0 ? `+${v}` : v}
          </b>
        ))}
      </span>
      <em>{covKeyText(look, unplaced)}</em>
    </span>
  );
}
