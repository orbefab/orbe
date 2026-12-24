// Uses Wire and SPI at once, one from each core, beside a PWM, an LED strip, an interrupt every
// 100 us and long prints.
#include <Adafruit_NeoPixel.h>
#include <SPI.h>
#include <Wire.h>

Adafruit_NeoPixel strip(8, 4);
volatile uint32_t ticks;
volatile int wire = -1;

void IRAM_ATTR tick() {
  ticks = ticks + 1;
}

// Writes and reads back 16 bytes at a time in a memory at 0x50.
void other(void *) {
  Wire.begin(21, 22, 400000);
  int right = 0;
  for (int round = 0; round < 20; round++) {
    Wire.beginTransmission(0x50);
    Wire.write(round);
    for (int i = 0; i < 16; i++) Wire.write(round * 16 + i);
    Wire.endTransmission();
    Wire.beginTransmission(0x50);
    Wire.write(round);
    Wire.endTransmission(false);
    Wire.requestFrom(0x50, 16);
    for (int i = 0; i < 16; i++) right += Wire.read() == (uint8_t)(round * 16 + i);
  }
  wire = right;
  vTaskDelete(NULL);
}

void setup() {
  Serial.begin(115200);
  ledcAttach(25, 20000, 8);
  ledcWrite(25, 64);
  hw_timer_t *timer = timerBegin(1000000);
  timerAttachInterrupt(timer, tick);
  strip.begin();
  pinMode(5, OUTPUT);
  digitalWrite(5, HIGH);
  SPI.begin();
  static uint8_t out[256], in[256];
  for (int i = 0; i < 256; i++) out[i] = i * 3 + 1;

  uint32_t from = micros();
  timerAlarm(timer, 100, true, 0);
  xTaskCreatePinnedToCore(other, "other", 4096, NULL, 1, NULL, 0);
  int right = 0;
  for (int round = 0; round < 20; round++) {
    SPI.beginTransaction(SPISettings(10000000, MSBFIRST, SPI_MODE0));
    digitalWrite(5, LOW);
    SPI.transferBytes(out, in, 256);
    digitalWrite(5, HIGH);
    SPI.endTransaction();
    for (int i = 0; i < 256; i++) right += in[i] == (i ? out[i - 1] : 0x5a);
    for (int i = 0; i < 8; i++) strip.setPixelColor(i, round, i, 0x55);
    strip.show();
    Serial.printf("round %d: the quick brown fox jumps over the lazy dog\n", round);
  }
  while (wire < 0) delay(1);
  timerStop(timer);
  uint32_t took = micros() - from;
  Serial.printf("SPI: %d right, Wire: %d right\n", right, wire);
  Serial.printf("ticks: %d\n", abs((int)(took / 100 - ticks)) <= 1);
  Serial.println("done");
}

void loop() {}
