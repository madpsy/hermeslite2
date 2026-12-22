// The phone's pad: which of its buttons has its barrel out (over the row of buttons), shared by the receiver's and the
// transmitter's halves of it.

import { create } from 'zustand';

export type PadBarrel = 'zoom' | 'filter' | 'vol' | 'sql' | 'drive';
export const usePad = create<{ open: PadBarrel | null }>(() => ({ open: null }));
export const padOpen = (open: PadBarrel | null): void => usePad.setState({ open });
