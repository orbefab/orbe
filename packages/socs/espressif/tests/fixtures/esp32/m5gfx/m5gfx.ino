// M5GFX draws on an ST7789 over SPI with no DMA and on an SSD1306 over I2C.
#include <M5GFX.h>
#include <lgfx/v1/panel/Panel_SSD1306.hpp>
#include <lgfx/v1/panel/Panel_ST7789.hpp>

class Tft : public lgfx::LGFX_Device {
  lgfx::Panel_ST7789 screen;
  lgfx::Bus_SPI bus;

public:
  Tft() {
    auto spi = bus.config();
    spi.spi_host = VSPI_HOST;
    spi.freq_write = 40000000;
    spi.freq_read = 16000000;
    spi.spi_3wire = true;
    spi.dma_channel = 0;
    spi.pin_sclk = 18;
    spi.pin_mosi = 23;
    spi.pin_miso = -1;
    spi.pin_dc = 2;
    bus.config(spi);
    screen.setBus(&bus);
    auto glass = screen.config();
    glass.pin_cs = 15;
    glass.pin_rst = 4;
    glass.panel_width = 240;
    glass.panel_height = 240;
    glass.invert = true;
    screen.config(glass);
    setPanel(&screen);
  }
};

class Oled : public lgfx::LGFX_Device {
  lgfx::Panel_SSD1306 screen;
  lgfx::Bus_I2C bus;

public:
  Oled() {
    auto i2c = bus.config();
    i2c.i2c_port = 0;
    i2c.freq_write = 400000;
    i2c.pin_sda = 21;
    i2c.pin_scl = 22;
    i2c.i2c_addr = 0x3C;
    bus.config(i2c);
    screen.setBus(&bus);
    setPanel(&screen);
  }
};

static Tft lcd;
static Oled oled;
static LGFX_Sprite sprite(&lcd);
static uint16_t image[16 * 16];

void setup() {
  Serial.begin(115200);
  Serial.printf("lcd %d\n", lcd.init());
  lcd.fillScreen(TFT_BLUE);
  lcd.fillRect(20, 10, 60, 20, TFT_RED);

  // A sprite, sent from the two halves of the SPI buffer in turn.
  sprite.setColorDepth(16);
  Serial.printf("sprite %d\n", sprite.createSprite(240, 100) != nullptr);
  sprite.fillSprite(TFT_YELLOW);
  sprite.fillRect(0, 0, 10, 100, TFT_GREEN);
  sprite.fillRect(230, 90, 10, 10, TFT_MAGENTA);
  sprite.pushSprite(0, 40);

  // An image, a changed rotation and a read, in a transaction left open until the end.
  for (int i = 0; i < 256; i++) image[i] = lgfx::color565(255, i, 0);
  lcd.startWrite();
  lcd.pushImageDMA(100, 10, 16, 16, (lgfx::rgb565_t *)image);
  lcd.setRotation(1);
  lcd.fillRect(0, 0, 8, 4, TFT_WHITE);
  lcd.setRotation(0);
  lcd.readPixel(0, 0);
  lcd.fillRect(200, 10, 5, 5, TFT_CYAN);
  lcd.endWrite();

  Serial.printf("oled %d\n", oled.init());
  oled.fillScreen(TFT_BLACK);
  oled.fillRect(10, 10, 20, 20, TFT_WHITE);
  Serial.println("drawn");
}

void loop() {}
