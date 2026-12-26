// KY-040 on a Nano: CLK on D2, DT on D3, SW on D4. The module pulls CLK and DT up; SW gets the
// Nano's own pull-up. Each detent changes CLK once, and clockwise DT differs from CLK after the
// change, so the count moves one per detent, clockwise up.
const int PIN_CLK = 2;
const int PIN_DT = 3;
const int PIN_SW = 4;

long count = 0;
int lastClk;
int lastBtn = -1;

void setup() {
  pinMode(PIN_CLK, INPUT);
  pinMode(PIN_DT, INPUT);
  pinMode(PIN_SW, INPUT_PULLUP);
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
  lastClk = digitalRead(PIN_CLK);
}

void loop() {
  int clk = digitalRead(PIN_CLK);
  int btn = digitalRead(PIN_SW) == LOW ? 1 : 0;
  bool changed = false;
  if (clk != lastClk) {
    count += digitalRead(PIN_DT) != clk ? 1 : -1;
    lastClk = clk;
    changed = true;
  }
  if (btn != lastBtn) {
    // A press zeroes the count and lights LED L while held.
    digitalWrite(LED_BUILTIN, btn ? HIGH : LOW);
    if (btn) {
      count = 0;
    }
    lastBtn = btn;
    changed = true;
  }
  if (changed) {
    Serial.print("count=");
    Serial.print(count); // count / 2 on a board that gives two counts a click
    Serial.print(" btn=");
    Serial.println(btn);
  }
}
