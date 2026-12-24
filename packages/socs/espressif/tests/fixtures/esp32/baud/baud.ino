// Changes the baud rate of UART0 while it sends, and of UART2 while it receives.
#include <esp_rom_sys.h>

int heard() {
  delay(30);
  int bytes = Serial2.available();
  Serial.printf("heard %d:", bytes);
  while (Serial2.available()) Serial.printf(" %02x", Serial2.read());
  Serial.println();
  Serial.flush();
  return bytes;
}

void setup() {
  esp_rom_printf("a message before setup\n");
  Serial.begin(9600);
  Serial.println("at 9600");
  Serial.flush();
  esp_rom_printf("a message of the ROM\n");
  Serial.begin(115200);
  Serial.println("at 115200");
  Serial.flush();

  // The test sends "ab" at 9600 baud, and "cd" at 19200 after.
  Serial2.begin(9600, SERIAL_8N1, 16, 17);
  Serial.println("listening");
  Serial.flush();
  while (digitalRead(16)) {}
  delayMicroseconds(250);
  Serial2.updateBaudRate(19200);
  heard();
  while (!Serial2.available()) {}
  heard();
}

void loop() {}
