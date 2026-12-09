// Hand-written cases for the buzzer's hz reading, played once from a table. D12 toggles just
// before each step that changes the drive, so a test finds when it began. tone() plays on
// Timer2 on any pin, analogWrite on Timer0 (D5), Timer1 (D9) or Timer2 (D3).
// packages/session/tests/buzzer.rs reads the same table from this file.

#include <avr/pgmspace.h>

enum Op : uint8_t {
  TONE,      // tone(pin, a), then wait us.
  TONE_FOR,  // tone(pin, a, b), then wait us.
  NO_TONE,   // noTone(pin), then wait us.
  PWM,       // analogWrite(pin, a), then wait us.
  PWM_AT,    // Wait until the pin's timer counts b, analogWrite(pin, a), then wait us.
  PWM_OFF,   // analogWrite(pin, 0), then wait us.
  HIGH_DC,   // digitalWrite(pin, HIGH), then wait us.
  LOAD,      // Interrupts while waiting: a = 0 none, 1 the serial port, 2 Timer1 every 250 us.
};

struct Step {
  uint8_t op;
  uint8_t pin;
  uint16_t a;
  uint16_t b;
  uint32_t us;
};

#define S(op, pin, a, b, us) {op, pin, a, b, us}
static const Step steps[] PROGMEM = {
  // Notes from silence.
  S(TONE, 8, 31, 0, 150000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 32, 0, 150000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 35, 0, 150000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 100, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 440, 0, 40000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 500, 0, 40000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 880, 0, 40000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 4000, 0, 30000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 9, 330, 0, 40000),
  S(NO_TONE, 9, 0, 0, 40000),
  S(PWM, 9, 128, 0, 40000),
  S(PWM_OFF, 9, 0, 0, 40000),
  // Timed notes of one to two cycles from silence, and after a gap shorter than a rest.
  S(TONE_FOR, 8, 100, 15, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 100, 20, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 31, 65, 100000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 440, 4, 40000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 1000, 2, 40000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 46, 35, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 80, 25, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 117, 15, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE_FOR, 8, 94, 18, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 600, 0, 20000),
  S(NO_TONE, 8, 0, 0, 5000),
  S(TONE_FOR, 8, 100, 20, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 600, 0, 20000),
  S(NO_TONE, 8, 0, 0, 5000),
  S(TONE_FOR, 8, 46, 35, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 600, 0, 20000),
  S(NO_TONE, 8, 0, 0, 5000),
  S(TONE_FOR, 8, 440, 4, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  // Notes with no rest between, some a cycle or three long.
  S(TONE, 8, 99, 0, 30200),
  S(TONE, 8, 50, 0, 60000),
  S(TONE, 8, 31, 0, 97000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 989, 0, 20000),
  S(TONE, 8, 500, 0, 2000),
  S(TONE, 8, 300, 0, 3333),
  S(TONE, 8, 700, 0, 1429),
  S(TONE, 8, 200, 0, 5000),
  S(TONE, 8, 400, 0, 2500),
  S(TONE, 8, 800, 0, 1250),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 989, 0, 20000),
  S(TONE, 8, 500, 0, 4000),
  S(TONE, 8, 300, 0, 6667),
  S(TONE, 8, 700, 0, 2857),
  S(TONE, 8, 200, 0, 10000),
  S(TONE, 8, 400, 0, 5000),
  S(TONE, 8, 800, 0, 2500),
  S(NO_TONE, 8, 0, 0, 40000),
  // 1000 Hz to 250 Hz, and 425 Hz to 698 Hz, at each point of the first note's cycle.
  S(TONE, 8, 1000, 0, 20000),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20050),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20100),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20150),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20200),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20250),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20300),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20350),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20400),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20450),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20500),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20550),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20600),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20650),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20700),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20750),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20800),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20850),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20900),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 1000, 0, 20950),
  S(TONE, 8, 250, 0, 20000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 20000),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 20200),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 20400),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 20600),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 20800),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 21000),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 21200),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 21400),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 21600),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 21800),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 22000),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  S(TONE, 8, 425, 0, 22200),
  S(TONE, 8, 698, 0, 15000),
  S(NO_TONE, 8, 0, 0, 30000),
  // Notes 0.4% to 1.2% apart, with no rest between.
  S(TONE, 8, 694, 0, 60000),
  S(TONE, 8, 698, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 631, 0, 60000),
  S(TONE, 8, 628, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 500, 0, 60000),
  S(TONE, 8, 502, 0, 60000),
  S(TONE, 8, 504, 0, 60000),
  S(TONE, 8, 506, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 4000, 0, 60000),
  S(TONE, 8, 3968, 0, 60000),
  S(TONE, 8, 4000, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 2000, 0, 60000),
  S(TONE, 8, 2010, 0, 60000),
  S(TONE, 8, 1990, 0, 60000),
  S(TONE, 8, 2000, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 1000, 0, 60000),
  S(TONE, 8, 1007, 0, 60000),
  S(TONE, 8, 1000, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 3000, 0, 60000),
  S(TONE, 8, 2976, 0, 60000),
  S(TONE, 8, 3000, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 100, 0, 60000),
  S(TONE, 8, 101, 0, 60000),
  S(TONE, 8, 100, 0, 60000),
  S(NO_TONE, 8, 0, 0, 40000),
  // A start pulse at each point of 2976 Hz's cycle, 7 ms after 563 Hz.
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7000),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7021),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7042),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7063),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7084),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7105),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7126),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7147),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7168),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7189),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7210),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7231),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7252),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7273),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7294),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(TONE, 8, 563, 0, 30000),
  S(NO_TONE, 8, 0, 0, 7315),
  S(TONE, 8, 2976, 0, 20000),
  S(NO_TONE, 8, 0, 0, 40000),
  // analogWrite at a set point of the timer's count, after a gap shorter than a rest, after a rest, and after a DC high.
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM_AT, 5, 1, 240, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM_AT, 5, 1, 244, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM_AT, 5, 1, 248, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM_AT, 5, 1, 250, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM_AT, 5, 1, 252, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM_AT, 5, 1, 254, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM_AT, 5, 1, 255, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 25000),
  S(PWM_AT, 5, 1, 248, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 25000),
  S(PWM_AT, 5, 1, 252, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 5, 128, 0, 10000),
  S(PWM_OFF, 5, 0, 0, 25000),
  S(PWM_AT, 5, 1, 255, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(HIGH_DC, 5, 0, 0, 25000),
  S(PWM_AT, 5, 1, 248, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(HIGH_DC, 5, 0, 0, 25000),
  S(PWM_AT, 5, 1, 252, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(HIGH_DC, 5, 0, 0, 25000),
  S(PWM_AT, 5, 1, 255, 20000),
  S(PWM_OFF, 5, 0, 0, 40000),
  S(PWM, 9, 128, 0, 10000),
  S(PWM_OFF, 9, 0, 0, 5000),
  S(PWM_AT, 9, 4, 10, 20000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(PWM, 9, 128, 0, 10000),
  S(PWM_OFF, 9, 0, 0, 5000),
  S(PWM_AT, 9, 4, 128, 20000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(PWM, 9, 128, 0, 10000),
  S(PWM_OFF, 9, 0, 0, 5000),
  S(PWM_AT, 9, 4, 250, 20000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(PWM, 3, 128, 0, 10000),
  S(PWM_OFF, 3, 0, 0, 5000),
  S(PWM_AT, 3, 4, 10, 20000),
  S(PWM_OFF, 3, 0, 0, 40000),
  S(PWM, 3, 128, 0, 10000),
  S(PWM_OFF, 3, 0, 0, 5000),
  S(PWM_AT, 3, 4, 128, 20000),
  S(PWM_OFF, 3, 0, 0, 40000),
  S(PWM, 3, 128, 0, 10000),
  S(PWM_OFF, 3, 0, 0, 5000),
  S(PWM_AT, 3, 4, 250, 20000),
  S(PWM_OFF, 3, 0, 0, 40000),
  // A note, then PWM on another pin after a gap, and two pins in turn.
  S(TONE, 8, 440, 0, 30000),
  S(NO_TONE, 8, 0, 0, 0),
  S(PWM, 9, 128, 0, 30000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(TONE, 8, 440, 0, 30000),
  S(NO_TONE, 8, 0, 0, 5000),
  S(PWM, 9, 128, 0, 30000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(TONE, 8, 440, 0, 30000),
  S(NO_TONE, 8, 0, 0, 10000),
  S(PWM, 9, 128, 0, 30000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(TONE, 8, 440, 0, 30000),
  S(NO_TONE, 8, 0, 0, 20000),
  S(PWM, 9, 128, 0, 30000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(TONE, 8, 457, 0, 30000),
  S(NO_TONE, 8, 0, 0, 0),
  S(PWM, 5, 4, 0, 30000),
  S(PWM_OFF, 5, 0, 0, 0),
  S(PWM, 9, 254, 0, 30000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(TONE, 8, 457, 0, 30000),
  S(NO_TONE, 8, 0, 0, 5000),
  S(PWM, 5, 4, 0, 30000),
  S(PWM_OFF, 5, 0, 0, 5000),
  S(PWM, 9, 254, 0, 30000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(TONE, 8, 457, 0, 30000),
  S(NO_TONE, 8, 0, 0, 25000),
  S(PWM, 5, 4, 0, 30000),
  S(PWM_OFF, 5, 0, 0, 25000),
  S(PWM, 9, 254, 0, 30000),
  S(PWM_OFF, 9, 0, 0, 40000),
  S(TONE, 8, 440, 0, 30000),
  S(NO_TONE, 8, 0, 0, 0),
  S(TONE, 9, 330, 0, 30000),
  S(NO_TONE, 9, 0, 0, 0),
  S(TONE, 8, 523, 0, 30000),
  S(NO_TONE, 8, 0, 0, 0),
  S(TONE, 9, 392, 0, 30000),
  S(NO_TONE, 9, 0, 0, 0),
  S(TONE, 8, 880, 0, 30000),
  S(NO_TONE, 8, 0, 0, 0),
  S(TONE, 9, 660, 0, 30000),
  S(NO_TONE, 9, 0, 0, 0),
  S(NO_TONE, 9, 0, 0, 40000),
  // Notes up to and past 20 kHz.
  S(TONE, 8, 10000, 0, 30000),
  S(TONE, 8, 12048, 0, 30000),
  S(TONE, 8, 15151, 0, 30000),
  S(TONE, 8, 18181, 0, 30000),
  S(TONE, 8, 19607, 0, 30000),
  S(TONE, 8, 20833, 0, 30000),
  S(NO_TONE, 8, 0, 0, 40000),
  // Notes while the serial port sends without a pause, and while Timer1 interrupts every 250 us.
  S(LOAD, 0, 1, 0, 0),
  S(TONE, 8, 440, 0, 50000),
  S(TONE, 8, 2000, 0, 50000),
  S(TONE, 8, 4000, 0, 50000),
  S(TONE, 8, 3968, 0, 50000),
  S(TONE, 8, 8000, 0, 50000),
  S(TONE, 8, 12000, 0, 50000),
  S(TONE, 8, 16000, 0, 50000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(LOAD, 0, 2, 0, 0),
  S(TONE, 8, 2000, 0, 50000),
  S(TONE, 8, 4000, 0, 50000),
  S(TONE, 8, 3968, 0, 50000),
  S(TONE, 8, 8000, 0, 50000),
  S(NO_TONE, 8, 0, 0, 40000),
  S(LOAD, 0, 0, 0, 0),
};

static uint8_t marker = LOW;
static uint8_t load = 0;

ISR(TIMER1_COMPA_vect) { delayMicroseconds(8); }

static void wait(uint32_t us) {
  uint32_t from = micros();
  while (micros() - from < us) {
    if (load == 1) Serial.write('U');
  }
}

static uint8_t count(uint8_t pin) {
  if (pin == 5 || pin == 6) return TCNT0;
  if (pin == 9 || pin == 10) return TCNT1L;
  return TCNT2;
}

static void mark() {
  marker = !marker;
  digitalWrite(12, marker);
}

static void timer1(bool tick) {
  if (tick) {
    TCCR1A = 0;
    TCCR1B = _BV(WGM12) | _BV(CS11);
    OCR1A = 499;
    TIMSK1 |= _BV(OCIE1A);
  } else {
    TIMSK1 &= ~_BV(OCIE1A);
    TCCR1A = _BV(WGM10);
    TCCR1B = _BV(CS11) | _BV(CS10);
  }
}

void setup() {
  Serial.begin(115200);
  pinMode(3, OUTPUT);
  pinMode(5, OUTPUT);
  pinMode(8, OUTPUT);
  pinMode(9, OUTPUT);
  pinMode(12, OUTPUT);
  delay(20);
  for (uint16_t k = 0; k < sizeof(steps) / sizeof(steps[0]); k++) {
    Step s;
    memcpy_P(&s, &steps[k], sizeof(s));
    if (s.op == LOAD) {
      load = s.a;
      timer1(load == 2);
      continue;
    }
    if (s.op == PWM_AT) {
      while (count(s.pin) != s.b) {
      }
    }
    mark();
    switch (s.op) {
      case TONE: tone(s.pin, s.a); break;
      case TONE_FOR: tone(s.pin, s.a, s.b); break;
      case NO_TONE: noTone(s.pin); break;
      case PWM:
      case PWM_AT: analogWrite(s.pin, s.a); break;
      case PWM_OFF: analogWrite(s.pin, 0); break;
      case HIGH_DC: digitalWrite(s.pin, HIGH); break;
    }
    wait(s.us);
  }
}

void loop() {}
