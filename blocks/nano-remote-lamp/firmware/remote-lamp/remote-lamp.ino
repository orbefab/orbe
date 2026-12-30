// Remote-controlled RGB lamp on a Nano using Arduino-IRremote 4.7.1 (MIT).
// IR receiver S -> D10. RGB LED -> D5 (R), D9 (G), D6 (B), leaving Timer2 pins D3 and D11 free.
// Keys (Car mp3 NEC address 0x00):
//   play (>||): toggle on/off     k0 (0): off
//   k1..k7: red, green, blue, yellow, cyan, magenta, white
//   plus (+) / minus (-): brightness up/down (hold to keep changing)

#define DECODE_NEC
#include <IRremote.hpp>

const uint8_t IR_PIN = 10;
const uint8_t PIN_R = 5;
const uint8_t PIN_B = 6;
const uint8_t PIN_G = 9;

struct Color {
  const char* name;
  uint8_t r;
  uint8_t g;
  uint8_t b;
};

const Color COLORS[] = {
    {"red", 255, 0, 0},
    {"green", 0, 255, 0},
    {"blue", 0, 0, 255},
    {"yellow", 255, 255, 0},
    {"cyan", 0, 255, 255},
    {"magenta", 255, 0, 255},
    {"white", 255, 255, 255},
};

const uint8_t LEVELS[] = {51, 102, 153, 204, 255};  // 20% .. 100%

bool lampOn = true;
uint8_t colorIdx = 6;  // white
uint8_t levelIdx = 2;  // 60%

void applyLamp() {
  if (!lampOn) {
    analogWrite(PIN_R, 0);
    analogWrite(PIN_G, 0);
    analogWrite(PIN_B, 0);
    Serial.println(F("lamp off"));
    return;
  }
  uint8_t scale = LEVELS[levelIdx];
  const Color& c = COLORS[colorIdx];
  analogWrite(PIN_R, (uint16_t(c.r) * scale) / 255);
  analogWrite(PIN_G, (uint16_t(c.g) * scale) / 255);
  analogWrite(PIN_B, (uint16_t(c.b) * scale) / 255);
  Serial.print(F("lamp on color="));
  Serial.print(c.name);
  Serial.print(F(" level="));
  Serial.println(levelIdx + 1);
}

void setup() {
  Serial.begin(115200);
  pinMode(PIN_R, OUTPUT);
  pinMode(PIN_G, OUTPUT);
  pinMode(PIN_B, OUTPUT);
  IrReceiver.begin(IR_PIN, DISABLE_LED_FEEDBACK);
  applyLamp();
}

void loop() {
  if (!IrReceiver.decode()) {
    return;
  }
  auto& d = IrReceiver.decodedIRData;
  if ((d.protocol == NEC || d.protocol == NEC2) && d.address == 0x00) {
    bool repeat = (d.protocol == NEC) && ((d.flags & IRDATA_FLAGS_IS_REPEAT) != 0);
    uint8_t cmd = d.command;
    bool changed = false;

    if (cmd == 0x15) {  // plus (+)
      if (!lampOn) {
        lampOn = true;
        changed = true;
      } else if (levelIdx < 4) {
        levelIdx++;
        changed = true;
      }
    } else if (cmd == 0x07) {  // minus (-)
      if (lampOn && levelIdx > 0) {
        levelIdx--;
        changed = true;
      }
    } else if (!repeat) {
      switch (cmd) {
        case 0x43:  // play (>||)
          lampOn = !lampOn;
          changed = true;
          break;
        case 0x16:  // k0 (0)
          lampOn = false;
          changed = true;
          break;
        case 0x0C: colorIdx = 0; lampOn = true; changed = true; break;  // k1 red
        case 0x18: colorIdx = 1; lampOn = true; changed = true; break;  // k2 green
        case 0x5E: colorIdx = 2; lampOn = true; changed = true; break;  // k3 blue
        case 0x08: colorIdx = 3; lampOn = true; changed = true; break;  // k4 yellow
        case 0x1C: colorIdx = 4; lampOn = true; changed = true; break;  // k5 cyan
        case 0x5A: colorIdx = 5; lampOn = true; changed = true; break;  // k6 magenta
        case 0x42: colorIdx = 6; lampOn = true; changed = true; break;  // k7 white
        default: break;
      }
    }
    if (changed) {
      applyLamp();
    }
  }
  IrReceiver.resume();
}
