// Writes a display and wakes an MPU-6050 through the TWI's own registers at 400 kHz, with D3 and D4
// high and D6 and D7 low, as a sketch that lights LEDs holds them. It prints A0 between its bus calls.

static uint8_t twi(uint8_t flags) {
  TWCR = _BV(TWINT) | _BV(TWEN) | flags;
  while (!(TWCR & _BV(TWINT))) {}
  return TWSR & 0xF8;
}

static uint8_t send(uint8_t byte) {
  TWDR = byte;
  return twi(0);
}

static void stop() {
  TWCR = _BV(TWINT) | _BV(TWSTO) | _BV(TWEN);
  while (TWCR & _BV(TWSTO)) {}
}

static void write(uint8_t address, const uint8_t *bytes, uint8_t count) {
  twi(_BV(TWSTA));
  uint8_t status = send(address << 1);
  while (count-- && status != 0x20) status = send(*bytes++);
  stop();
}

void setup() {
  Serial.begin(500000);
  digitalWrite(3, HIGH);
  digitalWrite(4, HIGH);
  pinMode(3, OUTPUT);
  pinMode(4, OUTPUT);
  pinMode(6, OUTPUT);
  pinMode(7, OUTPUT);
  digitalWrite(SDA, HIGH);
  digitalWrite(SCL, HIGH);
  TWBR = 12;
}

void loop() {
  static const uint8_t wake[] = {0x6B, 0};
  static const uint8_t on[] = {0, 0x8D, 0x14, 0xAF};
  static const uint8_t lit[] = {0x40, 0xFF, 0xAA, 0x55, 0xFF, 0xFF, 0, 0xFF, 0xFF};
  write(0x68, wake, sizeof wake);
  write(0x3C, on, sizeof on);
  for (uint8_t k = 0; k < 4; k++) write(0x3C, lit, sizeof lit);
  Serial.println(analogRead(A0));
}
