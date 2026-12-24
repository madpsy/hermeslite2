'use strict';
// Where a window goes: where it was, if a screen is still there to show it on.

const SIZE = { width: 1440, height: 900 };

/** `kept` as it can be shown on `screens` (their work areas), or, with none kept or its screen gone, null and a size
 * that fits the first. */
function place(kept, screens, size = SIZE) {
  const main = screens[0] ?? { x: 0, y: 0, width: size.width, height: size.height };
  const fresh = { width: Math.min(size.width, main.width), height: Math.min(size.height, main.height) };
  if (!kept) return fresh;
  // (its title bar has to be in reach: most of a hand's width of it)
  const on = screens.find((s) => Math.min(kept.x + kept.width, s.x + s.width) - Math.max(kept.x, s.x) >= 120 && kept.y >= s.y - 10 && kept.y < s.y + s.height - 40);
  if (!on) return { width: Math.min(kept.width, main.width), height: Math.min(kept.height, main.height) };
  return { x: kept.x, y: kept.y, width: Math.min(kept.width, on.width), height: Math.min(kept.height, on.height) };
}

module.exports = { place, SIZE };
