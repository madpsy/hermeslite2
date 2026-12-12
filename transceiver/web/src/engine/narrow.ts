/** Whether a media query is for narrow pages only: "(max-width: 720px)" as written, "(width <= 720px)" as the build
 * writes it. */
export const narrowOnly = (media: string): boolean => /max-width|width\s*<|[\d.]+(?:px|r?em)\s*>=?\s*width/.test(media);
