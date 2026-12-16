// The server has a newer page (engine/update.ts): said at the top, with a reload for when it suits.

import { useEffect } from 'react';
import { useUpdate, watch } from '../engine/update';

export function UpdateBar() {
  useEffect(watch, []);
  const { next, later } = useUpdate();
  if (!next || next.build === later) return null;
  return (
    <div className="update-bar" role="status">
      <span>
        The server has been updated{next.server ? ` (${next.server})` : ''}: reload this page to use it.
      </span>
      <button type="button" className="btn primary" title="Reload the page now (a transmission stops; the session, its windows and settings come back as they were)" onClick={() => location.reload()}>
        Reload
      </button>
      <button type="button" className="btn" title="Not now: said again when there's another update" onClick={() => useUpdate.setState({ later: next.build })}>
        Later
      </button>
    </div>
  );
}
