// Two delay() call sites with a runtime duration so avr-gcc emits an out-of-line delay() whose
// inner loop branches back to the `ms != 0` guard before `call micros`. Exercises pin edges,
// serial output, and a zero-duration call alongside nonzero waits.
static volatile unsigned long wait_ms = 25;

void setup() {
  Serial.begin(115200);
  pinMode(LED_BUILTIN, OUTPUT);
  digitalWrite(LED_BUILTIN, HIGH);
  delay(0);
  delay(wait_ms);
  Serial.println("boot");
}

void loop() {
  digitalWrite(LED_BUILTIN, LOW);
  delay(40);
  digitalWrite(LED_BUILTIN, HIGH);
  delay(wait_ms);
  Serial.println("tick");
}
