// Recurses 200 deep with 32 bytes on the stack at each level, far past the Nano's 2 KB of RAM,
// so its stack runs down into the I/O registers.
volatile uint8_t sink;

uint16_t depth(uint16_t n) {
  volatile uint8_t pad[32];
  pad[0] = n;
  sink = pad[0];
  return n == 0 ? 0 : depth(n - 1) + pad[0];
}

void setup() {
  Serial.begin(115200);
  Serial.println("start");
  Serial.println(depth(200));
}

void loop() {}
