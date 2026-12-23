import type { WINDOW_HANDS } from "./theremin";

/** The chat beside orbe's window, and how it plays. */

export type Message =
  | { from: "you" | "agent"; text: string }
  | { from: "orbe"; command: string; ok: boolean; text: string };

export const MESSAGES: readonly Message[] = [
  { from: "you", text: "I want a theremin. I move my hand in the air, and the note follows." },
  {
    from: "agent",
    text: "I’ll use a distance sensor, a buzzer, a ring of 16 lights and an Arduino Nano.",
  },
  {
    from: "orbe",
    command: "orbe test",
    ok: false,
    text: "The buzzer takes 51.9 mA from pin D8. The pin is rated for 40.",
  },
  {
    from: "agent",
    text: "The buzzer asks too much of the pin. I’ll put a transistor in between.",
  },
  { from: "orbe", command: "orbe test", ok: true, text: "No problems found." },
  { from: "agent", text: "It plays. It’s open in orbe, so you can try it." },
];

export type WindowHand = (typeof WINDOW_HANDS)[number];

const NOTE: Record<WindowHand, string> = { 40: "266 Hz", 25: "446 Hz", 14: "651 Hz", 6: "850 Hz" };

export interface Scene {
  /** How many messages have arrived. */
  messages: number;
  status: "" | "Built" | "Testing" | "Running";
  /** What orbe's window reads. Without one, the window waits for the agent. */
  reading?: { hand: WindowHand | null; label: string; value: string; bad?: boolean };
  /** Milliseconds until the next scene. */
  lasts: number;
}

const note = (hand: WindowHand) => ({ hand, label: "Note", value: NOTE[hand] });
const AWAY = { hand: null, label: "Note", value: "quiet" };

/** The hand moving in front of the finished theremin. */
const playing = (hand: WindowHand, lasts: number): Scene => ({
  messages: 6,
  status: "Running",
  reading: note(hand),
  lasts,
});

export const SCENES: readonly Scene[] = [
  { messages: 0, status: "", lasts: 500 },
  { messages: 1, status: "", lasts: 1400 },
  { messages: 2, status: "Built", reading: AWAY, lasts: 1500 },
  {
    messages: 3,
    status: "Testing",
    reading: { hand: 6, label: "Pin D8", value: "51.9 mA", bad: true },
    lasts: 2200,
  },
  {
    messages: 4,
    status: "Testing",
    reading: { hand: 6, label: "Pin D8", value: "51.9 mA", bad: true },
    lasts: 1400,
  },
  { messages: 5, status: "Testing", reading: AWAY, lasts: 500 },
  { messages: 5, status: "Testing", reading: note(25), lasts: 1100 },
  playing(40, 900),
  playing(25, 800),
  playing(14, 800),
  playing(6, 800),
  playing(14, 800),
  playing(25, 3800),
];

/** Shown whole, when nothing moves. */
export const STILL_SCENE = playing(14, 0);
