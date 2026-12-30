// Two ports print many lines at 2000000 baud while SPI sends a MAX7219 its bytes and a pin toggles.
// Serial2 also receives what Serial1 sends. The lines go on while the sketch prints on Serial.
#include <SPI.h>

const int CS = 18;

void setup() {
  Serial.begin(115200);
  Serial1.begin(2000000, SERIAL_8N1, -1, 17);
  Serial2.begin(2000000, SERIAL_8N1, 16, 15);
  pinMode(CS, OUTPUT);
  SPI.begin(4, -1, 5, -1);
  SPI.beginTransaction(SPISettings(8000000, MSBFIRST, SPI_MODE0));
  for (int i = 0; i < 30; i++) {
    Serial1.printf("one %03d abcdefghijklmnopqrstuvwxyz\n", i);
    Serial2.printf("two %03d 0123456789\n", i);
    for (int k = 0; k < 10; k++) {
      digitalWrite(CS, LOW);
      SPI.transfer16(0x0100 + k);
      digitalWrite(CS, HIGH);
    }
  }
  Serial1.flush();
  Serial2.flush();
  Serial.println("done");
}

void loop() {}
