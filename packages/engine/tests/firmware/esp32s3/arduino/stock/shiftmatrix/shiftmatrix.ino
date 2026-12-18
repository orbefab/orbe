// A 4-in-1 FC-16 MAX7219 module behind a BSS138 level shifter, driven by software SPI on
// GPIO11 (DIN), GPIO12 (CLK) and GPIO10 (CS). The chips power up with decode and display test
// off, so the sketch sets the scan limit, leaves shutdown, draws the top four rows of each chip
// and prints "drawn". Each chip's rows differ, so a word that lands on the wrong chip shows.

const uint8_t DIN = 11;
const uint8_t CLK = 12;
const uint8_t CS = 10;
const uint8_t CHIPS = 4;

// Sends one register and value to every chip in the chain.
void all(uint8_t reg, uint8_t value) {
  digitalWrite(CS, LOW);
  for (uint8_t chip = 0; chip < CHIPS; chip++) {
    shiftOut(DIN, CLK, MSBFIRST, reg);
    shiftOut(DIN, CLK, MSBFIRST, value);
  }
  digitalWrite(CS, HIGH);
}

void setup() {
  Serial.begin(115200);
  pinMode(DIN, OUTPUT);
  pinMode(CLK, OUTPUT);
  pinMode(CS, OUTPUT);
  digitalWrite(CS, HIGH);
  digitalWrite(CLK, LOW);
  all(0x0B, 7);  // scan all eight digits
  all(0x0C, 1);  // leave shutdown
  for (uint8_t r = 0; r < 4; r++) {
    digitalWrite(CS, LOW);
    // The first word shifted out ends in the last chip of the chain.
    for (uint8_t c = CHIPS; c-- > 0;) {
      shiftOut(DIN, CLK, MSBFIRST, r + 1);
      shiftOut(DIN, CLK, MSBFIRST, (uint8_t)(1u << ((r + 2 * c) & 7)));
    }
    digitalWrite(CS, HIGH);
  }
  Serial.println("drawn");
}

void loop() {
}
