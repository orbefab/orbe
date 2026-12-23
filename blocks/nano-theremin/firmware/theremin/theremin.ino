// A theremin: hold a hand in front of the distance sensor, and the note follows it. Close is
// high and far is low. The ring of 16 lights fills with the note and changes color with it.
#include <Adafruit_NeoPixel.h>

const uint8_t TRIG = 9, ECHO = 10, SOUND = 8, RING = 6;
const int LIGHTS = 16;
const float NEAR_CM = 5, FAR_CM = 45;      // past FAR_CM it is quiet
const float LOW_HZ = 220, OCTAVES = 2;     // from A3 up to A5
const unsigned long PING_MS = 60;          // the sensor's sheet asks for 60 ms between pings

Adafruit_NeoPixel ring(LIGHTS, RING, NEO_GRB + NEO_KHZ800);

float distanceCm() {
  digitalWrite(TRIG, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG, LOW);
  const unsigned long us = pulseIn(ECHO, HIGH, 30000UL);
  return us == 0 ? 999 : us * 0.0343f / 2;   // sound travels 0.0343 cm in 1 us, there and back
}

// Plays a note, or rests at 0. A steady note plays on by itself, so it only sets a new one.
void play(unsigned int hz) {
  static unsigned int playing = 0;
  if (hz == playing) return;
  playing = hz;
  if (hz == 0) noTone(SOUND);
  else tone(SOUND, hz);
}

// Lights the first `height` of the ring, 0 to 1. The colors run from violet at the low notes to
// red at the high ones. It sends them only when they change.
void show(float height) {
  static int shown = -1;
  const int lit = (int)(height * LIGHTS * 8 + 0.5f);   // in eighths of a light
  if (lit == shown) return;
  shown = lit;
  for (int i = 0; i < LIGHTS; i++) {
    const uint16_t hue = 49000U - i * 3266U;
    ring.setPixelColor(i, ring.ColorHSV(hue, 255, constrain(lit - i * 8, 0, 8) * 30));
  }
  ring.show();
}

void setup() {
  pinMode(TRIG, OUTPUT);
  pinMode(ECHO, INPUT);
  ring.begin();
}

void loop() {
  const unsigned long started = millis();
  const float cm = distanceCm();
  if (cm > FAR_CM) {
    play(0);
    show(0);
  } else {
    const float height = constrain((FAR_CM - cm) / (FAR_CM - NEAR_CM), 0.03f, 1.0f);
    play((unsigned int)(LOW_HZ * pow(2, OCTAVES * height)));
    show(height);
  }
  const unsigned long took = millis() - started;
  if (took < PING_MS) delay(PING_MS - took);
}
