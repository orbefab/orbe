// Asks a BMP280 for its chip ID over and over through the TWI's own registers at 100 kHz, and turns
// the chip's pull-ups on while a line is low: first inside the address byte, whose last bits are 0,
// and then after an ACK, where SCL waits low and the sensor has let SDA go.

static void start(uint8_t flags) { TWCR = _BV(TWINT) | _BV(TWEN) | flags; }

static void done() {
  while (!(TWCR & _BV(TWINT))) {}
}

static void pull_ups(bool on) {
  if (on) PORTC |= _BV(4) | _BV(5);
  else PORTC &= ~(_BV(4) | _BV(5));
}

void setup() {
  Serial.begin(500000);
  TWBR = 72;
}

void loop() {
  static bool in_byte = true;
  start(_BV(TWSTA));
  done();
  TWDR = 0x76 << 1;
  start(0);
  delayMicroseconds(75);
  if (in_byte) pull_ups(true);
  done();
  delayMicroseconds(20);
  pull_ups(true);
  delayMicroseconds(20);
  TWDR = 0xD0;
  start(0);
  done();
  Serial.write(TWSR & 0xF8);
  start(_BV(TWSTO));
  while (TWCR & _BV(TWSTO)) {}
  pull_ups(false);
  in_byte = !in_byte;
}
