// How large a part's model may be, so that a page with many parts stays quick to load and to turn.

export const LIMITS = { triangles: 8000, bytes: 250_000, with_parts: 25_000 };

/** The parts over a limit, at their size today. Each may only shrink, and its number here with it. */
export const OVER = {
  'breadboard-830': { triangles: 9184, bytes: 420_188 },
  'max7219-8x8': { triangles: 11_128, bytes: 336_776 },
  'max7219-matrix-4in1': { with_parts: 48_092 },
};

const WHAT = { triangles: 'triangles', bytes: 'bytes', with_parts: 'triangles with the parts on it' };

/** What is too large, as a sentence, or null. `sizes` holds any of the keys of `LIMITS`. */
export function tooLarge(id, sizes) {
  for (const [key, size] of Object.entries(sizes)) {
    const most = OVER[id]?.[key] ?? LIMITS[key];
    if (size > most) return `the model has ${size} ${WHAT[key]}, and may have ${most}`;
  }
  return null;
}
