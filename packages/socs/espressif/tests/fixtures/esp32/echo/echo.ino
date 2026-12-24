// Each UART sends back what it hears. UART1 crosses the GPIO matrix, at another speed and
// format, and UART2 sits on its own IO_MUX pads.
void setup() {
  Serial.begin(115200);
  Serial1.begin(9600, SERIAL_7E1, 26, 27);
  Serial2.begin(57600, SERIAL_8N1, 16, 17);
  Serial.println("ready");
}

void echo(HardwareSerial &port) {
  while (port.available()) {
    port.write(port.read());
  }
}

void loop() {
  echo(Serial);
  echo(Serial1);
  echo(Serial2);
  delay(1);
}
