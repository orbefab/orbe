// Sends to three listeners on one line, in 9-bit frames at 115200 baud. A frame with the ninth
// bit set names the listener the data frames after it are for.
void send(unsigned int frame) {
  while (!(UCSR0A & _BV(UDRE0))) {
  }
  if (frame & 0x100) {
    UCSR0B |= _BV(TXB80);
  } else {
    UCSR0B &= ~_BV(TXB80);
  }
  UDR0 = frame;
}

void to(byte address, const char *text) {
  send(0x100 | address);
  while (*text) {
    send(*text++);
  }
}

void setup() {
  UCSR0A = _BV(U2X0);
  UBRR0 = 16;
  UCSR0C = _BV(UCSZ01) | _BV(UCSZ00);
  UCSR0B = _BV(TXEN0) | _BV(UCSZ02);
  delay(10);
  to(1, "one");
  to(2, "Hel");
  to(3, "three");
  to(2, "lo\n");
}

void loop() {}
