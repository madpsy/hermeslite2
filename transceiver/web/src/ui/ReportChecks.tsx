// A digital decoder's own say in where its spots go (its window's bar): PSK Reporter (FT8, FT4, FST4, WSPR, FST4W) and WSPRnet
// (WSPR, FST4W), each on unless unticked, where the session reports at all. Where it doesn't (or has no station yet), the
// box is greyed out, saying how to turn it on.

import * as D from '../engine/decoders/spec';
import * as reporting from '../engine/reporting';
import { useStation } from '../engine/station';
import * as decwin from './decwin';

const WHERE = 'the station settings (click the callsign in the top bar) or Edit on the sessions list';

/** The spec with `key` set (kept only when set). */
function set(s: D.DecoderSpec, key: 'noPsk' | 'noWsprnet', on: boolean): D.DecoderSpec {
  const n = { ...s };
  if (on) n[key] = true;
  else delete n[key];
  return n;
}

export function ReportChecks({ rx, spec }: { rx: number; spec: D.FtSpec | D.WsprSpec | D.Fst4wSpec }) {
  const session = reporting.useSettings();
  const station = useStation();
  const noStation = !station.call || !station.locator;
  const box = (key: 'noPsk' | 'noWsprnet', name: string, sessionOn: boolean, what: string) => {
    const off = noStation || !sessionOn;
    const title = noStation
      ? `Nothing goes to ${name} without this session's callsign and locator: set them in the station settings (click the station in the top bar)`
      : !sessionOn
        ? `${name} is turned off for this session: turn it on in ${WHERE}`
        : `${what} to ${name} (untick to keep this decoder's to itself)`;
    return (
      <label className={`dec-check ${off ? 'dec-check-off' : ''}`} title={title}>
        <input
          type="checkbox"
          disabled={off}
          checked={!off && !spec[key]}
          onChange={(e) => decwin.update(rx, (s) => set(s, key, !e.target.checked))}
        />
        {name}
      </label>
    );
  };
  return (
    <>
      {box('noPsk', 'PSK Reporter', session.psk, "This decoder's stations heard")}
      {(spec.kind === 'wspr' || spec.kind === 'fst4w') && box('noWsprnet', 'WSPRnet', session.wsprnet, "This decoder's stations heard")}
    </>
  );
}
