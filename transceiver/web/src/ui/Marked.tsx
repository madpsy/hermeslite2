import * as marks from '../engine/ftmarks';
import type { FtDecode } from '../engine/decoders/ft';

/** A decode's text, the callsigns another program has marked in its colours. */
export function Marked({ d }: { d: FtDecode }) {
  marks.useMarks();
  return (
    <>
      {marks.pieces(d.message, d.periodMs).map((p, i) =>
        p.bg || p.fg ? (
          <mark key={i} className="ft-marked" title="Marked by another program (WSJT-X UDP)" style={{ background: p.bg || 'none', color: p.fg || undefined }}>
            {p.text}
          </mark>
        ) : (
          p.text
        ),
      )}
    </>
  );
}
