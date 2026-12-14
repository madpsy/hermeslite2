/** The window an element is in: the main one, or one of our own it was drawn into (engine/windows.ts). What's drawn
 * every frame, measured or scaled must go by that window's frames and pixels: the main one's stop while it isn't
 * showing, and may be on a screen with others. */
export const winOf = (el: Element | null | undefined): Window & typeof globalThis => el?.ownerDocument.defaultView ?? window;
