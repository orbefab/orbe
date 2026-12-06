#include <avr/wdt.h>

// Prints why it started and arms the watchdog at 250 ms. Each pass of loop waits 100 ms, feeds
// the watchdog and prints the pass. The fifth pass hangs, so the watchdog resets the chip.
byte passes;

void setup() {
  byte cause = MCUSR;
  MCUSR = 0;
  wdt_disable();
  Serial.begin(115200);
  Serial.print("start ");
  Serial.println(cause & _BV(WDRF) ? "watchdog" : "power-on");
  wdt_enable(WDTO_250MS);
}

void loop() {
  delay(100);
  wdt_reset();
  passes++;
  Serial.print("fed ");
  Serial.println(passes);
  if (passes == 5) {
    Serial.println("hang");
    while (true) {
    }
  }
}
