/**
 * What the home page says, and the data behind it, apart from how it looks. llms.txt, the page's
 * search data and its Markdown (src/lib/home-markdown.ts) read it too. The message for the agent is
 * in packages/brand.
 */
import { BLOCKS } from "@orbe/brand/links";
import { INSTALL_STEPS } from "@orbe/brand/message";

/** What orbe does, at length. */
export const ABOUT =
  "orbe runs your firmware on simulated parts and checks the build against each part's datasheet. It checks the firmware, the wiring, the power and the parts' limits, and says what failed and why. It runs Arduino Nano and Uno boards, and ESP32-S3 boards and devices, with Wi-Fi on the ESP32-S3.";

export const HERO = {
  title: "Try your next project before you buy the parts.",
  lead: "orbe is a free simulator for Arduino and ESP32-S3 projects. Your AI agent designs the circuit, writes the code and tests both in orbe, so a missing resistor or an overloaded pin shows up before you build.",
  start: "Start a project",
  more: "See more projects",
  picture:
    "A theremin on a breadboard, with an Arduino Nano, a distance sensor and a ring of 16 lights",
  hand: "Hand in front of the sensor",
  drag: "Drag to play",
  block: "nano-theremin",
  play: "See the circuit run",
};

export const SEARCH = {
  title: "orbe: Arduino and ESP32-S3 simulator for AI agents | Orbefab",
  description:
    "orbe is a free, open source CLI that simulates Arduino and ESP32-S3 boards. Your AI agent runs the firmware and tests the circuit before you buy the parts.",
  picture: "https://orbefab.com/home/share.jpg",
  pictureAlt: HERO.picture,
};

export const AGENTS_SECTION = {
  title: "orbe plugs into the agent you already use",
  lead: "orbe is a command line tool (CLI), so any AI agent that can run commands can use it.",
};

export const CONVERSATION = {
  title: "Ask your agent for a project and watch it run in orbe",
  lead: "orbe runs the firmware on the simulated board and checks the wiring, the power and each part’s limits.",
  project: "Theremin",
  waiting: "Waiting for your agent",
};

/* More projects */

/** The page of a Block on the orbe site, where its circuit runs. */
export const blockPage = (id: string) => `${BLOCKS}${id}/`;

/** The checks are what each project's own test looks for. `block` is the Block that holds it, to
 * play with in a browser. */
export const PROJECTS = {
  title: "Four more projects we tested in orbe",
  play: "Play with it",
  items: [
    {
      id: "eye",
      block: "knob-eye",
      name: "Robot’s eye",
      wish: "a robot’s eye.",
      alt: "A robot’s eye, orange on a round screen, looking to the side",
      picture: { width: 1200, height: 867 },
      whole: true,
      checks: [
        "Opens and looks straight ahead",
        "Looks right when you touch the right side",
        "Follows your finger to the lower left",
        "Looks ahead again when you let go",
      ],
    },
    {
      id: "snake",
      block: "devkitc-snake",
      name: "Pocket Snake",
      wish: "a pocket Snake.",
      alt: "A Snake game on a small screen, wired to an ESP32-S3 board and a joystick",
      picture: { width: 1200, height: 800 },
      whole: false,
      checks: [
        "Starts a game as soon as it has power",
        "Turns when you push the joystick",
        "Scores a point for every apple",
        "Plays again when you press the stick",
      ],
    },
    {
      id: "thermostat",
      block: "knob-thermostat",
      name: "Thermostat",
      wish: "a thermostat.",
      alt: "A round thermostat with the temperature on its screen",
      picture: { width: 1200, height: 1100 },
      whole: true,
      checks: [
        "Gets the room temperature over Wi-Fi",
        "Asks for heat when you turn it up to 21 °C",
        "Stops asking once the room is warm",
        "Reconnects after the Wi-Fi drops",
      ],
    },
    {
      id: "dry-box",
      block: "devkitc-dry-box",
      name: "Filament dry box",
      wish: "a filament dry box.",
      alt: "A filament dry box controller on a breadboard, its small screen red at 52 %, with a fan’s motor beside it",
      picture: { width: 1200, height: 880 },
      whole: false,
      checks: [
        "Leaves the fan off while the air is dry",
        "Turns the screen red when you add a damp spool",
        "Runs the fan at full speed while the air is damp",
        "Stops the fan again at 19 %",
      ],
    },
  ],
} as const;

/* The message for the agent */

export const START = {
  title: "What do you want to build?",
  lead: "Paste this into your agent. It installs orbe for you and starts on your project.",
  ideas: [
    { name: "Dry box", text: "a controller that keeps my filament dry", picture: "/home/project-dry-box-small.webp" },
    { name: "Robot’s eye", text: "a robot’s eye that follows my finger", picture: "/home/project-eye-small.webp" },
    { name: "Snake", text: "a Snake game that fits in my pocket", picture: "/home/project-snake-small.webp" },
    { name: "Thermostat", text: "a thermostat with a round dial", picture: "/home/project-thermostat-small.webp" },
  ],
  computer: "orbe runs on your own computer (Linux, or a Mac with Apple silicon).",
  install: "Install it yourself",
} as const;

/* Boards and parts. The pictures are copies of the orbe site's, on a clear ground. */

export const BOARDS = {
  title: "Arduino Nano, Uno and ESP32-S3, plus more than 80 parts",
  items: [
    {
      id: "nano-board",
      name: "Arduino Nano",
      about: "Small enough for a breadboard",
      alt: "An Arduino Nano board",
    },
    {
      id: "uno-board",
      name: "Arduino Uno",
      about: "The one most people start with",
      alt: "An Arduino Uno board",
    },
    {
      id: "esp32s3-devkitc-1",
      name: "ESP32-S3 boards",
      about: "Wi-Fi and a faster chip",
      alt: "An ESP32-S3 development board",
    },
    {
      id: "jc3636k718",
      name: "ESP32-S3 devices",
      about: "Screen, knob and lights built in",
      alt: "A round ESP32-S3 device with a screen and a knob",
    },
  ],
  parts: [
    { id: "hc-sr04", name: "Distance sensor" },
    { id: "oled-ssd1306-128x64", name: "Small OLED screen" },
    { id: "servo-sg90", name: "Servo" },
    { id: "lcd1602-i2c", name: "Text screen" },
    { id: "keypad-4x4", name: "Keypad" },
    { id: "joystick-ky023", name: "Joystick" },
    { id: "neopixel-ring-16", name: "Ring of 16 lights" },
    { id: "dht22", name: "Temperature and humidity sensor" },
    { id: "relay-module-1ch", name: "Relay" },
    { id: "max7219-matrix-4in1", name: "LED matrix" },
    { id: "display-7seg-cc", name: "Number display" },
    { id: "potentiometer-wh148", name: "Potentiometer" },
    { id: "dc-motor-rf300fa", name: "Motor" },
    { id: "gy-521", name: "Motion and tilt sensor" },
    { id: "ky-040", name: "Rotary knob" },
    { id: "hc-sr501", name: "Presence sensor" },
  ],
  more: "Sensors, screens, motors and lights.",
  all: "See all the parts",
};

export const CLOSING = {
  title: "orbe is free and open source",
  lead: "If you like orbe, give it a star.",
  star: "Star it on GitHub",
  picture: "The theremin’s ring of 16 lights, all lit",
};

/** Where an agent reads on, in Markdown. */
export const ORBE_LINKS = `- [orbe for agents](https://orbefab.com/orbe/llms.txt): every page, Block and part
- [Docs](https://orbefab.com/orbe/): install orbe, update it, and what to ask your agent
- [Blocks](https://orbefab.com/orbe/blocks/): small circuits that work, to play with in a browser
- [Parts](https://orbefab.com/orbe/parts/): the catalog`;

/** What /llms.txt says. */
export const LLMS = `# Orbefab

> For people who make things move.

## orbe

orbe is a free, open source simulator for Arduino and ESP32-S3.

${ABOUT} [Parts](https://orbefab.com/orbe/parts/) lists them all.

${INSTALL_STEPS}

${ORBE_LINKS}

## Orbefab

- [Home](https://orbefab.com/)
- [Brand](https://orbefab.com/brand): the mark, the colors and the type
`;
