// Listens as address 2 on a 9-bit line at 115200 baud in multi-processor mode, so only
// address frames and the data frames after its own address wake it. At the newline it prints
// what it kept and how many frames it read, at 8N1.
const byte ME = 2;
char kept[16];
byte length;
byte frames;

void setup() {
  UCSR0A = _BV(U2X0) | _BV(MPCM0);
  UBRR0 = 16;
  UCSR0C = _BV(UCSZ01) | _BV(UCSZ00);
  UCSR0B = _BV(RXEN0) | _BV(UCSZ02);
  while (true) {
    while (!(UCSR0A & _BV(RXC0))) {
    }
    bool address = UCSR0B & _BV(RXB80);
    byte data = UDR0;
    frames++;
    if (address) {
      if (data == ME) {
        UCSR0A &= ~_BV(MPCM0);
      } else {
        UCSR0A |= _BV(MPCM0);
      }
    } else if (data == '\n') {
      break;
    } else if (length < sizeof kept - 1) {
      kept[length++] = data;
    }
  }
  UCSR0B = 0;
  Serial.begin(115200);
  Serial.print(kept);
  Serial.print(" in ");
  Serial.print(frames);
  Serial.println(" frames");
}

void loop() {}
