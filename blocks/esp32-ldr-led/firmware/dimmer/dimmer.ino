// A night light. A light sensor on GPIO34 sets how bright an LED on GPIO26 glows: full in the
// dark, dimmer as the room gets brighter, and off in good light.
const int lightPin = 34;  // on ADC1, which also reads while Wi-Fi runs
const int ledPin = 26;

const int dark = 300;     // analogRead at or under this gives full brightness
const int bright = 3000;  // and at or over this turns the LED off

void setup() {
  Serial.begin(115200);
  ledcAttach(ledPin, 1000, 8);  // PWM at 1 kHz with 8 bits, so duty goes from 0 to 255
}

void loop() {
  int light = analogRead(lightPin);  // 0 to 4095, higher in more light
  int duty = map(constrain(light, dark, bright), dark, bright, 255, 0);
  ledcWrite(ledPin, duty);

  static unsigned long printed = 0;
  if (millis() - printed >= 500) {
    printed = millis();
    Serial.printf("light %d, LED %d of 255\n", light, duty);
  }
  delay(20);
}
