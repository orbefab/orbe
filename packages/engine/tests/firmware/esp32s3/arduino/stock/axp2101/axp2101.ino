// An AXP2101 power chip through the XPowersLib that comes with Waveshare's
// ESP32-S3-Touch-AMOLED-1.75C, set up in the order its example does. It prints what the chip reads
// each time that changes, and a line for each press of the PWR key.
#include <Wire.h>
#define XPOWERS_CHIP_AXP2101
#include <XPowersLib.h>

const int SDA_PIN = 9, SCL_PIN = 10;
// High: the sound chip's supply is off, all supplies go off, all supplies go off and on again, and
// a rail that nothing hangs on goes on.
const int SOUND_OFF = 4, SHUT_DOWN = 5, RESTART = 6, OTHER_RAIL = 7;

XPowersPMU power;
bool sound = true, other = false;
char last[120];

void setup() {
  Serial.begin(115200);
  for (int pin : {SOUND_OFF, SHUT_DOWN, RESTART, OTHER_RAIL}) pinMode(pin, INPUT);
  Wire.begin(SDA_PIN, SCL_PIN);
  if (!power.begin(Wire, AXP2101_SLAVE_ADDRESS, SDA_PIN, SCL_PIN)) {
    Serial.println("no power chip");
    while (true) delay(1000);
  }
  power.disableIRQ(XPOWERS_AXP2101_ALL_IRQ);
  power.setChargeTargetVoltage(XPOWERS_AXP2101_CHG_VOL_4V2);
  power.clearIrqStatus();
  power.enableIRQ(XPOWERS_AXP2101_PKEY_SHORT_IRQ | XPOWERS_AXP2101_PKEY_LONG_IRQ);
  power.enableTemperatureMeasure();
  power.enableBattDetection();
  power.enableVbusVoltageMeasure();
  power.enableBattVoltageMeasure();
  power.enableSystemVoltageMeasure();
  delay(5);
  Serial.printf("ready, 3.3 V rails %u and %u mV\n", power.getDC1Voltage(), power.getALDO1Voltage());
}

const char *charge() {
  switch (power.getChargerStatus()) {
    case XPOWERS_AXP2101_CHG_TRI_STATE: return "trickle";
    case XPOWERS_AXP2101_CHG_PRE_STATE: return "pre-charge";
    case XPOWERS_AXP2101_CHG_CC_STATE: return "constant current";
    case XPOWERS_AXP2101_CHG_CV_STATE: return "constant voltage";
    case XPOWERS_AXP2101_CHG_DONE_STATE: return "full";
    default: return "no charge";
  }
}

// The voltage of USB as ESPHome's components read it, with no question whether a cable is there.
unsigned usbRegister() {
  uint8_t bytes[2] = {0, 0};
  power.readRegister(0x38, bytes, 2);
  return (bytes[0] & 0x3F) << 8 | bytes[1];
}

void loop() {
  if (digitalRead(SOUND_OFF) == sound) {
    sound = !sound;
    if (sound) power.enableALDO1(); else power.disableALDO1();
    Serial.printf("sound %s\n", power.isEnableALDO1() ? "on" : "off");
  }
  if (digitalRead(OTHER_RAIL) != other) {
    other = !other;
    if (other) power.enableALDO2(); else power.disableALDO2();
  }
  if (digitalRead(SHUT_DOWN)) power.shutdown();
  if (digitalRead(RESTART)) power.reset();
  power.getIrqStatus();
  if (power.isPekeyShortPressIrq()) Serial.println("PWR short");
  if (power.isPekeyLongPressIrq()) Serial.println("PWR long");
  power.clearIrqStatus();

  char line[120];
  snprintf(line, sizeof line, "battery %u mV %d%%, USB %u mV, system %u mV, %s%s, %.0f C, 38h %u",
           power.getBattVoltage(), power.getBatteryPercent(), power.getVbusVoltage(),
           power.getSystemVoltage(), power.isDischarge() ? "discharging, " : "", charge(),
           power.getTemperature(), usbRegister());
  if (strcmp(line, last) != 0) {
    strcpy(last, line);
    Serial.println(line);
  }
  delay(10);
}
