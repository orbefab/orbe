// Drawings for the two things whose picture depends on the circuit: a resistor in the bands of its value,
// and jumper wires.

const BANDS: Readonly<Record<string, string>> = {
  black: "#1c1c1e",
  brown: "#7a4420",
  red: "#c8281e",
  orange: "#e8742a",
  yellow: "#e8c52a",
  green: "#2f8f46",
  blue: "#2f5fd0",
  violet: "#7d45b5",
  grey: "#85888e",
  white: "#f4f4f2",
  gold: "#c79a35",
  silver: "#b4b8bf",
};

/** The middle of each of four or five bands. The first and the last are on the wide ends, so they are taller. */
const FOUR = [27, 41, 51, 69] as const;
const FIVE = [27, 39, 47, 55, 69] as const;

/** With no bands it draws the resistor bare. */
export function ResistorDrawing({ bands, className }: { bands: readonly string[]; className: string }) {
  return (
    <svg aria-hidden="true" className={className} fill="none" viewBox="0 0 96 72">
      <path d="M6 58V40q0-4 4-4h76q4 0 4 4v18" stroke="light-dark(#a3a7b0,#8b8f98)" strokeLinecap="round" strokeWidth="3" />
      <path d="M28 24c6 0 7 3 12 3h16c5 0 6-3 12-3 7 0 10 5 10 12s-3 12-10 12c-6 0-7-3-12-3H40c-5 0-6 3-12 3-7 0-10-5-10-12s3-12 10-12z" fill="#dcc08c" />
      {(bands.length === 0 ? [] : bands.length === 5 ? FIVE : FOUR).map((x, index) => (
        <path d={x === 27 || x === 69 ? `M${x} 24v24` : `M${x} 27v18`} key={x} stroke={BANDS[bands[index] ?? ""]} strokeWidth="5" />
      ))}
    </svg>
  );
}

export function WiresDrawing({ className }: { className: string }) {
  return (
    <svg aria-hidden="true" className={className} fill="none" viewBox="0 0 96 72">
      <g strokeLinecap="round" strokeWidth="4">
        <path d="M20 50C24 14 58 12 70 38" stroke="#2f9e44" />
        <path d="M28 54C34 26 62 24 78 44" stroke="#ff8a1e" />
        <path d="M36 58C44 38 66 36 86 50" stroke="#2f5fd0" />
      </g>
      <g fill="light-dark(#17181c,#5a5f6c)">
        {[
          [16, 44],
          [24, 48],
          [32, 52],
          [66, 32],
          [74, 38],
          [82, 44],
        ].map(([x, y]) => (
          <rect height="15" key={x} rx="1.5" width="8" x={x} y={y} />
        ))}
      </g>
    </svg>
  );
}
