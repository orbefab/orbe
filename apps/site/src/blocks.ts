// What the Blocks page and a Block's page say beyond a Block's own record: its group, and a project
// that starts from it. Keeping them here avoids adding keys to blocks/*/block.jsonc, which would bump
// the Block format. A new Block takes one line.

export const BLOCK_GROUPS = [
  { id: "lights", name: "Lights" },
  { id: "controls", name: "Buttons, knobs and keys" },
  { id: "sensors", name: "Sensors" },
  { id: "screens", name: "Screens" },
  { id: "motors", name: "Motors, sound and power" },
  { id: "wifi", name: "Wi-Fi" },
] as const;

export type BlockGroupId = (typeof BLOCK_GROUPS)[number]["id"];

/** The Blocks to start with, over the groups. */
export const CHOSEN_BLOCKS = ["nano-button-led", "nano-max7219-scroll", "devkitc-wifi-ntp-clock", "knob-dial"] as const;

/** Something to build at home that starts from a Block. */
export interface Project {
  /** On its button. */
  readonly name: string;
  /** What follows "I want to build". */
  readonly text: string;
  /** The listed part whose picture its button shows, one the project adds or turns on. */
  readonly part: string;
}

export interface BlockNote {
  readonly group: BlockGroupId;
  readonly project: Project;
}

const note = (group: BlockGroupId, name: string, text: string, part: string): BlockNote => ({ group, project: { name, text, part } });

// The same Block on another board shares its project.
const buttonLed = note("controls", "Doorbell", "a doorbell with a buzzer", "buzzer-12mm");
const encoder = note("controls", "Kitchen timer", "a kitchen timer that I set with the knob", "oled-ssd1306-128x64");
const ds18b20 = note("sensors", "Freezer alarm", "an alarm for when my freezer gets too warm", "buzzer-12mm");
const oledSh1106 = note("screens", "Reaction game", "a game that times how fast I press a button", "tactile-switch-6mm");
const st7789 = note("screens", "Snake", "a Snake game that I steer with a joystick", "joystick-ky023");

/** Every Block, in the order its group shows it. */
export const BLOCK_NOTES: Readonly<Record<string, BlockNote>> = {
  "nano-led-fade": note("lights", "Bedside light", "a bedside light that fades out as I fall asleep", "led-5mm-yellow"),
  "nano-rgb-led": note("lights", "Mood light", "a mood light with a knob for the color", "potentiometer-wh148"),
  "nano-neopixel-stick": note("lights", "Brushing timer", "a light bar that times two minutes of brushing teeth", "tactile-switch-6mm"),
  "nano-neopixel-ring": note("lights", "Dimmable lamp", "a round lamp that I dim with a knob", "ky-040"),
  "nano-shift-leds": note("lights", "Stop the light", "a game where I stop the running light with a button", "tactile-switch-6mm"),

  "nano-button-led": buttonLed,
  "uno-button-led": buttonLed,
  "devkitc-button-led": buttonLed,
  "nano-joystick": note("controls", "Cat toy", "a cat toy that I steer with the joystick", "servo-sg90"),
  "nano-rotary-encoder": encoder,
  "devkitc-rotary-encoder": encoder,
  "nano-keypad": note("controls", "Secret box", "a box that opens with my secret code", "servo-sg90"),

  "nano-tmp36": note("sensors", "Color thermometer", "a night light that shows the room’s temperature as a color", "led-5mm-rgb-cc"),
  "nano-ultrasonic": note("sensors", "Parking helper", "a parking helper that beeps when I get close to the wall", "buzzer-12mm"),
  "nano-pir": note("sensors", "Hallway light", "a hallway light that turns on when I walk by", "neopixel-stick-8"),
  "nano-mpu6050": note("sensors", "Level", "a level that shows when my shelf is straight", "oled-ssd1306-128x64"),
  "nano-ds18b20": ds18b20,
  "devkitc-ds18b20": ds18b20,
  "nano-thermistor": note("sensors", "Cabinet fan", "a fan that starts when my cabinet gets warm", "dc-motor-rf300fa"),
  "nano-light-comparator": note("sensors", "Night light", "a night light that turns on in the dark", "led-5mm-white"),
  "devkitc-gy-bmp280": note("sensors", "Barometer", "a barometer that tells me when the weather is about to change", "oled-ssd1306-128x64"),
  "devkitc-bme280": note("sensors", "Fresh air", "a small screen that tells me when to air the room", "oled-sh1106-128x64"),

  "nano-oled": note("screens", "Thermometer", "a room thermometer with this screen", "ds18b20"),
  "nano-oled-sh1106": oledSh1106,
  "devkitc-oled-sh1106": oledSh1106,
  "nano-lcd1602-i2c": note("screens", "Scoreboard", "a scoreboard for game night with two buttons", "tactile-switch-6mm"),
  "nano-lcd1602": note("screens", "Stopwatch", "a stopwatch with a start and a stop button", "tactile-switch-6mm"),
  "nano-lcd-st7789": st7789,
  "devkitc-lcd-st7789": st7789,
  "nano-7seg-count": note("screens", "Dice", "an electronic dice with a button", "tactile-switch-6mm"),
  "nano-max7219-matrix": note("screens", "Desk pet", "a desk pet that smiles when I come close", "hc-sr04"),
  "nano-max7219-scroll": note("screens", "Door sign", "a sign for my door that says if I am busy", "tactile-switch-6mm"),
  "knob-dial": note("screens", "Tea timer", "a tea timer that I set by turning the dial", "jc3636k718"),

  "nano-servo-sweep": note("motors", "Needle thermometer", "a thermometer with a needle that moves", "tmp36"),
  "nano-dc-motor-mosfet": note("motors", "Desk fan", "a desk fan with a knob for the speed", "potentiometer-wh148"),
  "nano-buzzer": note("motors", "Music box", "a music box that plays when I open the lid", "ldr-5mm"),
  "nano-relay-led": note("motors", "Bathroom fan", "a bathroom fan that turns itself off after ten minutes", "dc-motor-rf300fa"),
  "nano-aa-pack": note("motors", "Hands-free bin", "a bin with a lid that opens when my hand is near", "hc-sr04"),
  "nano-9v-regulator": note("motors", "Lantern", "a small lantern that runs on a battery", "led-5mm-white"),

  "devkitc-wifi-ntp-clock": note("wifi", "Desk clock", "a desk clock that shows the room temperature too", "ds18b20"),
  "devkitc-wifi-bmp280-poster": note("wifi", "Room sensor", "a room sensor that sends its readings to my home server", "gy-bmp280"),
  "devkitc-wifi-mqtt-relay": note("wifi", "Phone switch", "a lamp that I switch on from my phone", "relay-module-1ch"),
};

export function blockNote(id: string): BlockNote {
  const found = BLOCK_NOTES[id];
  if (found === undefined) throw new Error(`Block "${id}" has no line in BLOCK_NOTES, in apps/site/src/blocks.ts`);
  return found;
}

export const blockGroupName = (id: BlockGroupId): string => BLOCK_GROUPS.find((group) => group.id === id)?.name ?? "";

/** The Blocks in their groups, each group in the order of BLOCK_NOTES. */
export function groupBlocks<B extends { readonly name: string }>(blocks: readonly B[]): { id: BlockGroupId; name: string; blocks: B[] }[] {
  const order = Object.keys(BLOCK_NOTES);
  const sorted = [...blocks].sort((a, b) => order.indexOf(a.name) - order.indexOf(b.name));
  return BLOCK_GROUPS.map(({ id, name }) => ({ id, name, blocks: sorted.filter((block) => blockNote(block.name).group === id) })).filter(
    (group) => group.blocks.length > 0,
  );
}

/** A board by the name people use, on a card and in a line of its own. */
const BOARDS: Readonly<Record<string, { readonly short: string; readonly long: string }>> = {
  "nano-board": { short: "Nano", long: "Arduino Nano" },
  "uno-board": { short: "Uno", long: "Arduino Uno" },
  "esp32s3-devkitc-1": { short: "ESP32-S3", long: "ESP32-S3 board" },
  jc3636k718: { short: "ESP32-S3", long: "ESP32-S3 device" },
};

export const boardName = (id: string, title: string) => BOARDS[id] ?? { short: title, long: title };

/** A Block's title without its board, which its card and its page say beside it. */
export const shortTitle = (title: string): string => title.replace(/ (?:on|with) an? (?:Nano|Uno|DevKitC-1)$/, "");

export const wiresText = (count: number): string => (count === 0 ? "no wires" : count === 1 ? "1 wire" : `${count} wires`);
