// The scripted conversations. The words are written beforehand. The tool calls, the circuits and what
// they read are real.

export interface Line {
  readonly id: string;
  readonly asks: string;
  /** What runs, in order. `edit` stands for an AI that edits a file with its own tools. */
  readonly runs: readonly ({ readonly edit: string } | { readonly tool: string })[];
  /** Before the tools, and after, from what the last of them said. */
  readonly first?: string;
  readonly says: (said: string, selected: string | null) => string;
  /** Offered only once this line was said. */
  readonly after?: string;
  readonly needsSelection?: boolean;
}

export interface Talk {
  readonly circuit: string;
  readonly title: string;
  readonly lines: readonly Line[];
}

/** The line of `orbe snapshot` about a part. */
const lineOf = (said: string, part: string) => said.split("\n").find((line) => line.startsWith(`${part} `))?.replace(/\s+/g, " ") ?? `${part} did not say`;

const pointing: Line = {
  id: "this",
  asks: "What is this for?",
  runs: [],
  says: (_said, selected) => `With an AI connected, it would answer about the part you selected. The view told the app:\n\n“${selected ?? "nothing is selected"}”`,
  after: "show",
  needsSelection: true,
};

export const TALKS: readonly Talk[] = [
  {
    circuit: "button-led",
    title: "Button and LED",
    lines: [
      {
        id: "show",
        asks: "Build me a Nano with a button that lights an LED, and show it running.",
        first: "The scene and the sketch are ready. Opening it.",
        runs: [{ tool: "show_circuit" }],
        says: () => "It runs. Hold the button on the board and the red LED lights.",
      },
      {
        id: "change",
        asks: "Make that LED green, and add a blue one that lights with it.",
        runs: [{ edit: "scene.jsonc" }, { tool: "reopen_circuit" }],
        says: () => "Done. The view above already shows it: hold the button and both light.",
        after: "show",
      },
      {
        id: "read",
        asks: "How much current does the LED take right now?",
        runs: [{ tool: "read_circuit" }],
        says: (said) => `orbe reads: ${lineOf(said, "led1")}. Hold the button in the view and ask again to see it change.`,
        after: "show",
      },
      pointing,
    ],
  },
  {
    circuit: "night-light",
    title: "Night light",
    lines: [
      {
        id: "show",
        asks: "I want a night light that comes on when the room gets dark.",
        first: "A light sensor and a knob for how dark it has to be. Opening it.",
        runs: [{ tool: "show_circuit" }],
        says: () => "It runs in a lit room, so the LED is off. Open Inputs and lower the light, or turn the small blue knob on the board.",
      },
      {
        id: "read",
        asks: "Is the LED on now?",
        runs: [{ tool: "read_circuit" }],
        says: (said) => `orbe reads: ${lineOf(said, "led1")}.`,
        after: "show",
      },
      { id: "change", asks: "Use a yellow LED, it is warmer.", runs: [{ edit: "scene.jsonc" }, { tool: "reopen_circuit" }], says: () => "Done, the LED is yellow in the view above.", after: "show" },
      pointing,
    ],
  },
  {
    circuit: "knob-dial",
    title: "Knob with a screen",
    lines: [
      {
        id: "show",
        asks: "Show me the round knob with the screen, counting as I turn it.",
        first: "Opening it.",
        runs: [{ tool: "show_circuit" }],
        says: () => "It runs. Drag the metal ring around and the number on the screen follows.",
      },
      { id: "read", asks: "What does the board print?", runs: [{ tool: "read_circuit" }], says: (said) => `orbe reads:\n\n${said.split("\n").slice(0, 8).join("\n")}`, after: "show" },
      pointing,
    ],
  },
];
