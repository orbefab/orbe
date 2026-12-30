// One sketch for every board: the part is chosen by the wires from GND to the four choice pins,
// and only the pin numbers and the calls each core lacks differ. It works the part once, prints
// what it read, prints "done" and rests, so boards that start at different times end alike.
#include <SPI.h>
#include <Wire.h>
#include <OneWire.h>
#include <Adafruit_NeoPixel.h>
#ifdef __AVR__
#include <Servo.h>
#endif

#ifdef __AVR__
const uint8_t CHOICE[] = { 2, 3, 4, 5 }, P1 = 6, P2 = 7, P3 = 9, SPARE = 8, AN = A0, CS = 10, MO = 11, MI = 12, CK = 13;
#elif CONFIG_IDF_TARGET_ESP32
const uint8_t CHOICE[] = { 13, 16, 17, 32 }, P1 = 4, P2 = 18, P3 = 19, SPARE = 25, AN = 34, CS = 26, MO = 23, MI = 33, CK = 27, SD = 21, SC = 22;
#else
const uint8_t CHOICE[] = { 15, 16, 17, 18 }, P1 = 4, P2 = 5, P3 = 7, SPARE = 6, AN = 1, CS = 10, MO = 11, MI = 13, CK = 12, SD = 8, SC = 9;
#endif
enum { PIXELS, TWO_WIRE, HARD_SPI, SHIFT_OUT, ONE_WIRE, PULSE, ANALOG_IN, TURNS, ARM, PANEL, NEIGHBOUR, FAST_SPI, SPI_AGAIN, CARD };

void beginSpi(uint32_t hz = 4000000, int8_t miso = -1) {
#ifdef __AVR__
  SPI.begin();
#else
  SPI.begin(CK, miso, MO, -1);
#endif
  SPI.beginTransaction(SPISettings(hz, MSBFIRST, SPI_MODE0));
}

void pixels() {
  Adafruit_NeoPixel strip(8, P1, NEO_GRB + NEO_KHZ800);
  strip.begin();
  for (int frame = 1; frame < 3; frame++) {
    for (int i = 0; i < 8; i++) strip.setPixelColor(i, 16 * i, 10 * frame, 200 - i);
    strip.show();
    delay(5);
  }
}

// Asks an SSD1306, an MPU-6050 and a BMP280. Reads a sensor's identity and lights 12 dots on the
// display.
void i2c() {
#ifdef __AVR__
  Wire.begin();
  Wire.setWireTimeout(25000, true);
#else
  Wire.begin(SD, SC);
#endif
  const uint8_t part[][2] = { { 0x3C, 0x00 }, { 0x68, 0x75 }, { 0x76, 0xD0 } };
  for (auto &p : part) {
    Wire.beginTransmission(p[0]);
    Wire.write(p[1]);
    bool ok = Wire.endTransmission() == 0;
    Serial.print(p[0], HEX);
    Serial.print(ok ? " answers" : " silent");
    if (ok && p[0] != 0x3C && Wire.requestFrom(p[0], (uint8_t)1)) {
      Serial.print(' ');
      Serial.print(Wire.read(), HEX);
    }
    if (ok && p[0] == 0x3C) {
      const uint8_t dots[] = { 0x40, 0xFF, 0x0F };
      Wire.beginTransmission(p[0]);
      Wire.write(dots, sizeof dots);
      Wire.endTransmission();
    }
    Serial.println();
  }
}

// Two bytes and a latch: a MAX7219's register and value. A 74HC595 keeps the second.
void latched(bool hard, uint8_t reg, uint8_t value) {
  digitalWrite(CS, LOW);
  if (hard) {
    SPI.transfer(reg);
    SPI.transfer(value);
  } else {
    shiftOut(MO, CK, MSBFIRST, reg);
    shiftOut(MO, CK, MSBFIRST, value);
  }
  digitalWrite(CS, HIGH);
}

void registers(bool hard, uint32_t hz = 4000000) {
  pinMode(CS, OUTPUT);
  digitalWrite(CS, HIGH);
  if (hard) {
    beginSpi(hz);
  } else {
    pinMode(MO, OUTPUT);
    pinMode(CK, OUTPUT);
  }
  const uint8_t on[][2] = { { 15, 0 }, { 11, 7 }, { 9, 0 }, { 10, 4 }, { 12, 1 } };
  for (auto &r : on) latched(hard, r[0], r[1]);
  for (uint8_t row = 1; row < 9; row++) latched(hard, row, row * 29);
  latched(hard, 1, 0xA5);
}

// The clock and data pins rest on their pull-ups between two uses of the bus.
void spiAgain() {
  registers(true);
  SPI.endTransaction();
  SPI.end();
  pinMode(CK, INPUT_PULLUP);
  pinMode(MO, INPUT_PULLUP);
  delay(1);
  registers(true);
}

// Asks an SD card to go idle, as each library does first. It answers 1 within 8 bytes.
void card() {
  pinMode(CS, OUTPUT);
  digitalWrite(CS, HIGH);
  beginSpi(400000, MI);
  for (uint8_t i = 0; i < 10; i++) SPI.transfer(0xFF);
  digitalWrite(CS, LOW);
  const uint8_t idle[] = { 0x40, 0, 0, 0, 0, 0x95 };
  for (uint8_t byte : idle) SPI.transfer(byte);
  uint8_t answer = 0xFF;
  for (uint8_t i = 0; i < 8 && answer != 1; i++) answer = SPI.transfer(0xFF);
  digitalWrite(CS, HIGH);
  Serial.println(answer == 1 ? "card" : "no card");
}

// A DS18B20 at 9 bits, which converts in 94 ms.
void oneWire() {
  OneWire wire(P1);
  Serial.println(wire.reset() ? "present" : "none");
  const uint8_t nine[] = { 0xCC, 0x4E, 0, 0, 0x1F };
  wire.write_bytes(nine, sizeof nine);
  wire.reset();
  wire.skip();
  wire.write(0x44);
  delay(100);
  wire.reset();
  wire.skip();
  wire.write(0xBE);
  uint8_t pad[9];
  wire.read_bytes(pad, 9);
  Serial.print((int16_t)(pad[1] << 8 | pad[0]) / 16);
  Serial.println(OneWire::crc8(pad, 8) == pad[8] ? " C" : " bad");
}

// An HC-SR04's echo, to the nearest 5 cm.
void pulse() {
  pinMode(P1, OUTPUT);
  pinMode(P2, INPUT);
  digitalWrite(P1, LOW);
  delay(1);
  digitalWrite(P1, HIGH);
  delayMicroseconds(10);
  digitalWrite(P1, LOW);
  Serial.print((pulseIn(P2, HIGH, 30000) + 145) / 290 * 5);
  Serial.println(" cm");
}

// The share of the board's own logic supply, to the nearest 5%, finer than either ADC's error.
void analog() {
#ifdef __AVR__
  long share = analogRead(AN) * 100L / 1023;
#else
  long share = analogReadMilliVolts(AN) / 33;
#endif
  Serial.print((share + 2) / 5 * 5);
  Serial.println('%');
}

void encoder() {
  pinMode(P1, INPUT_PULLUP);
  pinMode(P2, INPUT_PULLUP);
  Serial.println("turn");
  const int8_t step[] = { 0, -1, 1, 0, 1, 0, 0, -1, -1, 0, 0, 1, 0, 1, -1, 0 };
  int count = 0;
  uint8_t last = 3;
  for (uint32_t start = millis(); millis() - start < 150;) {
    uint8_t now = digitalRead(P1) << 1 | digitalRead(P2);
    count += step[last << 2 | now];
    last = now;
  }
  Serial.println(count);
}

void servo() {
#ifdef __AVR__
  static Servo arm;
  arm.attach(P3);
  arm.writeMicroseconds(1800);
#else
  ledcAttach(P3, 50, 14);
  ledcWrite(P3, 1800 * 16384L / 20000);
#endif
  delay(200);
}

// An ST7789 with P1 on its DC pin: awake, on, and two red dots.
void display() {
  auto send = [](bool data, uint8_t byte) {
    digitalWrite(P1, data);
    digitalWrite(CS, LOW);
    SPI.transfer(byte);
    digitalWrite(CS, HIGH);
  };
  pinMode(P1, OUTPUT);
  pinMode(CS, OUTPUT);
  digitalWrite(CS, HIGH);
  beginSpi();
  delay(125);
  send(false, 0x11);
  delay(125);
  send(false, 0x3A);
  send(true, 0x55);
  send(false, 0x29);
  send(false, 0x2C);
  for (int i = 0; i < 2; i++) {
    send(true, 0xF8);
    send(true, 0x00);
  }
}

// Reads P1 beside SPARE, an input it never reads.
void neighbour() {
  pinMode(P1, INPUT);
  pinMode(SPARE, INPUT);
  delay(1);
  Serial.println(digitalRead(P1) ? "high" : "low");
}

void setup() {
  Serial.begin(115200);
  uint8_t choice = 0;
  for (uint8_t i = 0; i < 4; i++) {
    pinMode(CHOICE[i], INPUT_PULLUP);
    delayMicroseconds(10);
    choice |= !digitalRead(CHOICE[i]) << i;
  }
  switch (choice) {
    case PIXELS: pixels(); break;
    case TWO_WIRE: i2c(); break;
    case HARD_SPI: registers(true); break;
    case SHIFT_OUT: registers(false); break;
    case ONE_WIRE: oneWire(); break;
    case PULSE: pulse(); break;
    case ANALOG_IN: analog(); break;
    case TURNS: encoder(); break;
    case ARM: servo(); break;
    case PANEL: display(); break;
    case NEIGHBOUR: neighbour(); break;
    case FAST_SPI: registers(true, 8000000); break;
    case SPI_AGAIN: spiAgain(); break;
    case CARD: card(); break;
  }
  Serial.println("done");
}

void loop() {}
