// Times each low pulse on D8 (ICP1) with Timer1's input capture and its noise canceler on, at
// 0.5 us a tick, and prints its width in microseconds. The canceler turns on while the pull-up
// holds D8 high.
volatile unsigned int fell;
volatile unsigned int width;
volatile bool done;

ISR(TIMER1_CAPT_vect) {
  unsigned int at = ICR1;
  if (TCCR1B & _BV(ICES1)) {
    width = at - fell;
    done = true;
    TCCR1B &= ~_BV(ICES1);
  } else {
    fell = at;
    TCCR1B |= _BV(ICES1);
  }
  TIFR1 = _BV(ICF1);
}

void setup() {
  pinMode(8, INPUT_PULLUP);
  Serial.begin(115200);
  noInterrupts();
  TCCR1A = 0;
  TCCR1B = _BV(ICNC1) | _BV(CS11);
  TIFR1 = _BV(ICF1);
  TIMSK1 = _BV(ICIE1);
  interrupts();
  Serial.println("ready");
}

void loop() {
  if (done) {
    noInterrupts();
    unsigned int ticks = width;
    done = false;
    interrupts();
    Serial.print("low for ");
    Serial.print(ticks / 2);
    Serial.println(ticks % 2 ? ".5 us" : ".0 us");
  }
}
