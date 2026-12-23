/** The order of the cards on /orbe/blocks/, simple Blocks first. A new Block takes its place here. */
export const BLOCK_ORDER: readonly string[] = [
  // A button and an LED.
  "nano-button-led",
  "uno-button-led",
  "devkitc-button-led",

  // Lights.
  "nano-led-fade",
  "nano-rgb-led",
  "nano-shift-leds",
  "nano-neopixel-stick",
  "nano-neopixel-ring",

  // Sensors, with the knobs and keys a person turns and presses.
  "nano-tmp36",
  "nano-thermistor",
  "nano-light-comparator",
  "nano-pir",
  "nano-ultrasonic",
  "nano-ds18b20",
  "nano-mpu6050",
  "nano-joystick",
  "nano-rotary-encoder",
  "nano-keypad",
  "devkitc-ds18b20",
  "devkitc-gy-bmp280",
  "devkitc-bme280",
  "devkitc-rotary-encoder",

  // Screens.
  "nano-7seg-count",
  "nano-lcd1602-i2c",
  "nano-lcd1602",
  "nano-oled",
  "nano-oled-sh1106",
  "nano-max7219-matrix",
  "nano-max7219-scroll",
  "nano-lcd-st7789",
  "devkitc-oled-sh1106",
  "devkitc-lcd-st7789",
  "knob-dial",

  // Motion, with sound and a relay.
  "nano-servo-sweep",
  "nano-dc-motor-mosfet",
  "nano-buzzer",
  "nano-relay-led",

  // Power.
  "nano-aa-pack",
  "nano-9v-regulator",

  // Wi-Fi.
  "devkitc-wifi-ntp-clock",
  "devkitc-wifi-bmp280-poster",
  "devkitc-wifi-mqtt-relay",
];

/** `blocks` in BLOCK_ORDER. One the list does not name, such as a Block the published catalog keeps
 * after it left the repo, goes last. */
export function orderBlocks<B extends { readonly name: string }>(blocks: readonly B[]): B[] {
  const place = (block: B) => {
    const index = BLOCK_ORDER.indexOf(block.name);
    return index < 0 ? BLOCK_ORDER.length : index;
  };
  return [...blocks].sort((a, b) => place(a) - place(b));
}
