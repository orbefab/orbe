// Serial1 restarts and changes its baud while a line is still on its way out, and loses its pin at
// three moments of a short word. Then GPIO15 sends Serial2 one byte by hand, and pulls its line low
// for a moment after it.

void sendFor(uint32_t us) {
  Serial1.begin(115200, SERIAL_8N1, 18, 17);
  delay(1);
  Serial1.print("UVW");
  uint32_t start = micros();
  while (micros() - start < us) {}
}

void mark() {
  Serial1.begin(115200, SERIAL_8N1, 18, 17);
  Serial1.print("|");
  Serial1.flush();
  Serial1.end();
}

void setup() {
  Serial.begin(115200);
  Serial1.begin(9600, SERIAL_8N1, 18, 17);
  Serial1.println("a line that end() cuts");
  delay(5);
  Serial1.end();
  Serial.println("ended");
  delay(30);
  Serial1.begin(9600, SERIAL_8N1, 18, 17);
  Serial1.println("a line that a new baud cuts");
  delay(5);
  Serial1.begin(38400);
  Serial1.println("a line at 38400");
  Serial1.flush();
  Serial1.println("a line that a restart cuts");
  delay(2);
  Serial1.end();
  Serial1.begin(9600, SERIAL_8N1, 18, 17);
  Serial1.println("the last line");
  Serial1.flush();
  Serial1.end();

  sendFor(50);
  Serial1.end();
  delay(3);
  mark();
  sendFor(72);
  Serial1.end();
  delay(3);
  mark();
  sendFor(20);
  pinMode(17, INPUT);
  delay(3);
  Serial1.end();

  pinMode(15, OUTPUT);
  digitalWrite(15, HIGH);
  Serial2.begin(9600, SERIAL_8N1, 16, -1);
  delay(1);
  noInterrupts();
  for (uint16_t frame = 'K' << 1 | 1 << 9; frame; frame >>= 1) {
    digitalWrite(15, frame & 1);
    delayMicroseconds(104);
  }
  digitalWrite(15, LOW);
  delayMicroseconds(20);
  digitalWrite(15, HIGH);
  interrupts();
  delay(50);
  Serial2.print("no pin sends this");
  Serial2.flush();
  Serial.printf("%d byte waits\ndone\n", Serial2.available());
}

void loop() {
  delay(100);
}
