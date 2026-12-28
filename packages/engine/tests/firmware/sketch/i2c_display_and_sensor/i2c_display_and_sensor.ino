// Talks to an SSD1306 or SH1106 and to a sensor over and over through the TWI's own registers at
// 400 kHz. It turns the display on, writes a few lit columns and turns it off again, and reads the
// chip ID of a BMP280 or BME280 and of an MPU-6050 it has woken. It prints what the bus answered, so
// a module that isn't there shows as a missing ACK.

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
  Serial.write(status);
}

static void read(uint8_t address, uint8_t reg) {
  twi(_BV(TWSTA));
  uint8_t status = send(address << 1);
  Serial.write(status);
  if (status == 0x18) {
    send(reg);
    twi(_BV(TWSTA));
    send(address << 1 | 1);
    twi(0);
    Serial.write(TWDR);
  }
  stop();
}

void setup() {
  Serial.begin(500000);
  digitalWrite(SDA, HIGH);
  digitalWrite(SCL, HIGH);
  TWBR = 12;
}

void loop() {
  static const uint8_t wake[] = {0x6B, 0};
  static const uint8_t on[] = {0, 0x8D, 0x14, 0xAF};
  static const uint8_t lit[] = {0x40, 0xFF, 0xFF, 0xFF};
  static const uint8_t off[] = {0, 0xAE};
  write(0x68, wake, sizeof wake);
  read(0x76, 0xD0);
  write(0x3C, on, sizeof on);
  read(0x68, 0x75);
  write(0x3C, lit, sizeof lit);
  read(0x76, 0xD0);
  write(0x3C, off, sizeof off);
}
