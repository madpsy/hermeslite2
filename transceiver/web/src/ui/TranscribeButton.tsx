// A receiver's Transcribe button, beside Decode: its speech written down as it's heard, in a window of its own. Lit
// while it runs (the window open or not); then a click brings the window back.

import { notify, useStore } from '../store';
import * as sttwin from './sttwin';

export function TranscribeButton({ rx }: { rx: number }) {
  const on = useStore((s) => s.transcribe[rx]?.on);
  return (
    <button
      className={`btn ${on ? 'on' : ''}`}
      title={on ? 'Transcribing this receiver: its window' : 'Write down the speech on this receiver as it’s heard, muted or not, in a window of its own (recognised on this computer)'}
      onClick={() => {
        if (on === undefined) sttwin.attach(rx);
        else if (!sttwin.show(rx)) notify('The browser didn’t open the transcription’s window: allow pop-ups for this page');
      }}
    >
      Transcribe
    </button>
  );
}
