// Serial1 restarts and changes its baud while a line is still on its way out.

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
  Serial.println("done");
}

void loop() {
  delay(100);
}
