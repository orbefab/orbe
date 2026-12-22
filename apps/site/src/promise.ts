// What orbe promises and where it stops, said the same way here, in llms.txt and in README.md,
// which promise.test.ts holds to these words.

export const PROMISE =
  "orbe runs your firmware on simulated parts and checks your build against each part's datasheet. For the parts and conditions it models, it checks firmware, wiring, power and ratings, and says what failed and why. When a part runs outside its guaranteed range, orbe shows what a typical part does and warns. Past a part's absolute maximum, it warns that the real part may be damaged. Results are for typical parts at room temperature. orbe tells you what it simplified or did not check: on each part's card, next to any result it affects, and on the build sheet before you buy. Parts lists, wiring guides and power summaries orbe writes come from the scene it tested.";

export interface PlainList {
  readonly title: string;
  readonly items: readonly string[];
}

export const LISTS: readonly PlainList[] = [
  {
    title: "What orbe runs",
    items: [
      "Your sketch, compiled for an Arduino Nano, an Arduino Uno, an ESP32-S3 DevKitC-1 or a Guition JC3636K718 round knob display.",
      "The circuit around it, with its voltages, currents and power.",
      "Buttons, knobs, LEDs, screens, sensors, servos, motors and relays, with the usual Arduino libraries.",
      "Wi-Fi on the ESP32-S3, with web and MQTT servers your scene describes.",
      "Tests your agent writes, so it sees when a change breaks the build.",
    ],
  },
  {
    title: "What it does not simulate",
    items: [
      "Bluetooth, on any board.",
      "I2S sound, CAN, touch pins and deep sleep on the ESP32-S3.",
      "The classic ESP32, or any board not named here.",
      "Your real network or the internet.",
      "Batteries running down.",
      "Heat. A part over its power rating gets a warning, and nothing in orbe warms up.",
      "A case, and whether the build fits in it.",
    ],
  },
  {
    title: "What to check on the bench",
    items: [
      "Which leg is which on the parts you bought, since copies differ.",
      "The voltage on each power rail, before you connect the rest.",
      "Each warning and each reading near a limit that orbe lists.",
      "The upload to the real board, and your own Wi-Fi.",
      "How warm the parts get, and how long the batteries last.",
    ],
  },
];

/** What a person pastes into their agent. */
export const TELL_AGENT = "Use orbe to design and test this. Run `orbe skills get core` first.";
