// Draws on an SSD1306 and reads an MPU-6050 while a timer starts conversions of the 1.1 V reference
// against the 5 V supply, at any moment of a transfer, and prints each code.
#include <Wire.h>

volatile uint8_t codes[32];
volatile uint8_t head = 0;

ISR(TIMER2_COMPA_vect) { ADCSRA |= _BV(ADSC); }
ISR(ADC_vect) { codes[head++ & 31] = ADC; }

void setup() {
  Serial.begin(500000);
  Wire.begin();
  Wire.setClock(400000);
  Wire.beginTransmission(0x68);
  Wire.write(0x6B);
  Wire.write((uint8_t)0);
  Wire.endTransmission();
  ADMUX = _BV(REFS0) | 14;
  ADCSRA = _BV(ADEN) | _BV(ADIE) | 7;
  TCCR2A = _BV(WGM21);
  TCCR2B = _BV(CS22);
  OCR2A = 52;
  TIMSK2 = _BV(OCIE2A);
}

void loop() {
  static uint8_t tail = 0;
  static bool on = false;
  on = !on;
  Wire.beginTransmission(0x3C);
  Wire.write((uint8_t)0);
  Wire.write(0x8D);
  Wire.write(on ? 0x14 : 0x10);
  Wire.write(on ? 0xAF : 0xAE);
  Wire.endTransmission();
  Wire.beginTransmission(0x68);
  Wire.write(0x3B);
  Wire.endTransmission(false);
  Wire.requestFrom(0x68, 14);
  while (Wire.available()) Wire.read();
  while (tail != head) {
    Serial.print(codes[tail++ & 31], HEX);
  }
  Serial.println();
}
