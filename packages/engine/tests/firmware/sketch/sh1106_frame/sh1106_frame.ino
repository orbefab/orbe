#include <Wire.h>

// Fills a 128 by 64 SH1106 panel at 0x3C at 400 kHz, page by page in page addressing, the way
// an SSD1306 page-mode driver and Adafruit SH110X send a frame: B0h plus the page, the column's
// high and low nibbles, then 128 bytes of 0xFF in transfers of 16. D2 picks the column each page
// starts at: low, column 0, where an SSD1306 driver starts, and high, column 2, where the glass
// starts on this panel. It prints DONE when the last page is sent.
const uint8_t ADDRESS = 0x3C;

// Display off, clock, multiplex 64, offset 0, start line 0, DC-DC on, segment remap, COM scan
// from the top, alternative COM pads, contrast, precharge, VCOM, pump 9 V, normal display,
// resume from RAM, display on.
const uint8_t INIT[] = {0xAE, 0xD5, 0x80, 0xA8, 0x3F, 0xD3, 0x00, 0x40, 0xAD, 0x8B, 0xA1, 0xC8,
                        0xDA, 0x12, 0x81, 0xFF, 0xD9, 0x1F, 0xDB, 0x40, 0x33, 0xA6, 0xA4, 0xAF};

void setup() {
  pinMode(2, INPUT);
  uint8_t start = digitalRead(2) == HIGH ? 2 : 0;
  Serial.begin(115200);
  Wire.begin();
  Wire.setClock(400000);
  Wire.beginTransmission(ADDRESS);
  Wire.write(0x00);
  Wire.write(INIT, sizeof(INIT));
  Wire.endTransmission();
  for (uint8_t page = 0; page < 8; page++) {
    Wire.beginTransmission(ADDRESS);
    Wire.write(0x00);
    Wire.write(0xB0 | page);
    Wire.write(0x10 | start >> 4);
    Wire.write(start & 0x0F);
    Wire.endTransmission();
    for (uint8_t sent = 0; sent < 128; sent += 16) {
      Wire.beginTransmission(ADDRESS);
      Wire.write(0x40);
      for (uint8_t k = 0; k < 16; k++) {
        Wire.write(0xFF);
      }
      Wire.endTransmission();
    }
  }
  Serial.println("DONE");
}

void loop() {}
