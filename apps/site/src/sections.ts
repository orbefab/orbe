// The parts list's groups, by the names people use. Keeping them here avoids adding keys to
// parts/*/part.jsonc, which would bump the part format.

export const PART_SECTIONS = [
  "Lights",
  "Buttons, knobs and keys",
  "Sensors",
  "Screens",
  "Memory cards",
  "Motors, sound and power",
  "Boards",
  "Small parts",
] as const;

export type PartSection = (typeof PART_SECTIONS)[number];

/** What holds a circuit together, such as resistors, chips, headers and cables. The list folds it. */
export const SMALL_PARTS: PartSection = "Small parts";

/** Every listed part id mapped to the group it appears under on /orbe/parts/. */
export const PART_SECTION_BY_ID: Readonly<Record<string, PartSection>> = {
  "led-3mm": "Lights",
  "led-3mm-blue": "Lights",
  "led-3mm-green": "Lights",
  "led-3mm-white": "Lights",
  "led-3mm-yellow": "Lights",
  "led-5mm": "Lights",
  "led-5mm-blue": "Lights",
  "led-5mm-green": "Lights",
  "led-5mm-rgb-ca": "Lights",
  "led-5mm-rgb-cc": "Lights",
  "led-5mm-white": "Lights",
  "led-5mm-yellow": "Lights",
  "neopixel-ring-16": "Lights",
  "neopixel-stick-8": "Lights",

  "potentiometer-wh148": "Buttons, knobs and keys",
  "trimmer-3362p": "Buttons, knobs and keys",
  "joystick-ky023": "Buttons, knobs and keys",
  "ky-040": "Buttons, knobs and keys",
  "keypad-4x4": "Buttons, knobs and keys",
  "ir-remote-21": "Buttons, knobs and keys",
  "slide-switch-ss12d00": "Buttons, knobs and keys",
  "tactile-switch-6mm": "Buttons, knobs and keys",

  bmp280: "Sensors",
  dht11: "Sensors",
  dht22: "Sensors",
  ds18b20: "Sensors",
  "ds3231-module": "Sensors",
  "flame-sensor-ky026": "Sensors",
  "gas-sensor-mq2": "Sensors",
  "gy-bme280": "Sensors",
  "gy-bmp280": "Sensors",
  "hc-sr04": "Sensors",
  "hc-sr501": "Sensors",
  "hx711-module": "Sensors",
  "gy-521": "Sensors",
  "gy-neo6mv2": "Sensors",
  "ir-obstacle-fc51": "Sensors",
  "ir-receiver-ky022": "Sensors",
  "ldr-5mm": "Sensors",
  "load-cell-5kg": "Sensors",
  "reed-switch-14mm": "Sensors",
  "soil-moisture-capacitive": "Sensors",
  "soil-moisture-resistive": "Sensors",
  "sound-sensor-ky038": "Sensors",
  "thermistor-ntc-10k": "Sensors",
  "tilt-switch-sw520d": "Sensors",
  tmp36: "Sensors",
  "touch-ttp223": "Sensors",
  "water-level-sensor": "Sensors",

  "display-7seg-ca": "Screens",
  "display-7seg-cc": "Screens",
  "hd44780-1602": "Screens",
  "hd44780-1602-i2c": "Screens",
  "lcd-st7789-240x240": "Screens",
  lcd1602: "Screens",
  "lcd1602-i2c": "Screens",
  "max7219-matrix-4in1": "Screens",
  "max7219-matrix-8x8": "Screens",
  "oled-sh1106-128x64": "Screens",
  "oled-ssd1306-128x64": "Screens",
  "ssd1306-oled-128x64": "Screens",

  "microsd-module-3v3": "Memory cards",
  "microsd-module-5v": "Memory cards",
  "microsd-module-5v-shared-bus": "Memory cards",

  "buzzer-12mm": "Motors, sound and power",
  "dc-motor-rf300fa": "Motors, sound and power",
  "gear-motor-tt": "Motors, sound and power",
  "l298n-module": "Motors, sound and power",
  "relay-module-1ch": "Motors, sound and power",
  "relay-srd-05vdc-sl-c": "Motors, sound and power",
  "servo-sg90": "Motors, sound and power",
  "lm7805-to220": "Motors, sound and power",
  "barrel-jack-dc21": "Motors, sound and power",
  "battery-9v": "Motors, sound and power",
  "battery-aa-4x": "Motors, sound and power",

  "esp32-devkitc-v4": "Boards",
  "esp32s3-devkitc-1": "Boards",
  "esp32s3-n16r8-board": "Boards",
  jc3636k718: "Boards",
  "nano-board": "Boards",
  "pro-mini-board": "Boards",
  "uno-board": "Boards",
  "xiao-esp32s3": "Boards",

  "atmega328p-dip28": "Small parts",
  "capacitor-ceramic-disc": "Small parts",
  "capacitor-electrolytic-radial": "Small parts",
  "crystal-hc49us": "Small parts",
  "resistor-axial": "Small parts",
  "resistor-sqp15": "Small parts",
  "ahct125-dip14": "Small parts",
  "bss138-level-shifter": "Small parts",
  "diode-1n4007": "Small parts",
  "hc595-dip16": "Small parts",
  "l298": "Small parts",
  "lm358-dip8": "Small parts",
  "nmos-irf520-to220": "Small parts",
  "nmos-irlz44n-to220": "Small parts",
  "npn-2n2222-to92": "Small parts",
  "pmos-irf9540n-to220": "Small parts",
  "pnp-2n3906-to92": "Small parts",
  "xc6206-sot23": "Small parts",
  "zener-1n4733a": "Small parts",
  "breadboard-400": "Small parts",
  "breadboard-830": "Small parts",
  "dip-socket-28": "Small parts",
  "pin-header-1x12": "Small parts",
  "pin-header-1x15": "Small parts",
  "pin-header-1x16": "Small parts",
  "pin-header-1x19": "Small parts",
  "pin-header-1x2": "Small parts",
  "pin-header-1x22": "Small parts",
  "pin-header-1x3": "Small parts",
  "pin-header-1x4": "Small parts",
  "pin-header-1x5": "Small parts",
  "pin-header-1x6": "Small parts",
  "pin-header-1x7": "Small parts",
  "pin-header-1x8": "Small parts",
  "pin-header-2x3": "Small parts",
  "socket-strip-1x10": "Small parts",
  "socket-strip-1x6": "Small parts",
  "socket-strip-1x8": "Small parts",
  "usb-b-socket": "Small parts",
  "usb-cable-b": "Small parts",
  "usb-cable-c": "Small parts",
  "usb-cable-micro-b": "Small parts",
  "usb-cable-mini-b": "Small parts",
};

export interface PartGroup<P> {
  readonly section: PartSection;
  readonly parts: readonly P[];
}

export function sectionOfPart(id: string, table: Readonly<Record<string, PartSection>> = PART_SECTION_BY_ID): PartSection {
  const section = table[id];
  if (section === undefined) throw new Error(`part "${id}" has no section in PART_SECTION_BY_ID`);
  return section;
}

/** Groups parts in the fixed section order, preserving each section's input order and leaving out
 * empty sections. */
export function groupParts<P extends { readonly name: string; readonly section?: PartSection }>(
  parts: readonly P[],
  table: Readonly<Record<string, PartSection>> = PART_SECTION_BY_ID,
): PartGroup<P>[] {
  const buckets = new Map<PartSection, P[]>(PART_SECTIONS.map((section) => [section, []]));
  for (const part of parts) {
    const section = part.section ?? sectionOfPart(part.name, table);
    const list = buckets.get(section);
    if (list === undefined) throw new Error(`part "${part.name}" has unknown section "${section}"`);
    list.push(part);
  }
  return PART_SECTIONS.flatMap((section) => {
    const list = buckets.get(section) ?? [];
    return list.length === 0 ? [] : [{ section, parts: list }];
  });
}

/** Checks that every listed part has a section and that the table names no part that does not
 * exist in the catalog. Throws an error naming each offending part id. */
export function validatePartSections(
  listedIds: readonly string[],
  existingIds: readonly string[],
  table: Readonly<Record<string, PartSection>> = PART_SECTION_BY_ID,
): void {
  const knownSections = new Set<string>(PART_SECTIONS);
  const missing = listedIds.filter((id) => {
    const section = table[id];
    return section === undefined || !knownSections.has(section);
  });
  if (missing.length > 0) {
    throw new Error(`listed part(s) have no section in PART_SECTION_BY_ID: ${missing.join(", ")}`);
  }
  const existing = new Set(existingIds);
  const unknown = Object.keys(table).filter((id) => !existing.has(id));
  if (unknown.length > 0) {
    throw new Error(`PART_SECTION_BY_ID names part(s) that do not exist: ${unknown.join(", ")}`);
  }
}

/** What nearly every circuit uses whatever it does, so it says nothing about one. */
export const isPlumbing = (id: string): boolean => /^(breadboard|usb-cable|pin-header|resistor-axial)/.test(id);
