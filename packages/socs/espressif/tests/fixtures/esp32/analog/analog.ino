// Reads every analog pin, one pin with each attenuation and width, and then dims an LED with a knob.
const uint8_t PINS[] = {36, 37, 38, 39, 32, 33, 34, 35, 4, 0, 2, 15, 13, 12, 14, 27, 25, 26};
const uint8_t KNOB = 34;
const uint8_t LED = 5;

void setup() {
  Serial.begin(115200);
  for (uint8_t pin : PINS) {
    Serial.printf("%u: %u, %u mV\n", pin, analogRead(pin), analogReadMilliVolts(pin));
  }
  const adc_attenuation_t steps[] = {ADC_0db, ADC_2_5db, ADC_6db, ADC_11db};
  for (adc_attenuation_t step : steps) {
    analogSetAttenuation(step);
    for (uint8_t pin : {33, 26}) {
      Serial.printf("step %d of %u: %u, %u mV\n", step, pin, analogRead(pin), analogReadMilliVolts(pin));
    }
  }
  for (int bits = 9; bits <= 13; bits++) {
    analogReadResolution(bits);
    Serial.printf("%d bits: %u, %u mV\n", bits, analogRead(33), analogReadMilliVolts(33));
  }
  analogReadResolution(12);
  Serial.printf("no ADC there: %u\n", analogRead(LED));
  uint32_t from = micros();
  for (int i = 0; i < 100; i++) {
    analogRead(KNOB);
  }
  Serial.printf("100 reads in %lu us\n", micros() - from);
  Serial.println("knob");
}

void loop() {
  analogWrite(LED, analogRead(KNOB) / 16);
  delay(5);
}
