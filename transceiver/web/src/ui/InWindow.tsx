// What a window of our own (engine/windows.ts) shows, drawn into it from the main window: nothing while it's closed
// or loading. The page's passing messages show in it too, while it's the one in use.

import { useEffect, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useWindows } from '../engine/windows';
import { Toast } from './Toast';

/** `title`: the window's (without one, what's drawn sets its own). */
export function InWindow({ id, title, children }: { id: string; title?: string; children: ReactNode }) {
  const el = useWindows((s) => s.els[id]);
  useEffect(() => {
    if (el && title) el.ownerDocument.title = title;
  }, [el, title]);
  if (!el) return null;
  return createPortal(
    <>
      {children}
      <Toast own={el} />
    </>,
    el,
    id,
  );
}
