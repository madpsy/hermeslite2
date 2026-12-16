// A page over plain http: said at the top (the browser gives it no audio), with the way to it over https.

import { useEffect, useState } from 'react';
import * as S from '../engine/secure';

export function HttpsBar() {
  const [port, setPort] = useState<number | null>(null);
  const [later, setLater] = useState(false);
  useEffect(() => {
    if (S.insecure()) void S.httpsPort().then(setPort);
  }, []);
  if (!S.insecure() || later) return null;
  const url = S.httpsUrl(location, port);
  return (
    <div className="update-bar" role="status">
      <span>
        This page is plain http, so the browser gives it no audio: no receive audio, no Monitor, and none of your own transmissions on the FT waterfalls.
        {url ? ' Open it over https for those.' : ' This server serves no https (its --https option is off).'}
      </span>
      {url && (
        <a className="btn primary" href={url} title={url}>
          Open over https
        </a>
      )}
      <button type="button" className="btn" title="Not now (said again when the page is next opened)" onClick={() => setLater(true)}>
        Later
      </button>
    </div>
  );
}
