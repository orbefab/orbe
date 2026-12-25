// Snake on a pocket console: an ESP32-S3, a 240 x 240 color screen and a thumb stick. Steer with
// the stick and eat the apples. The snake leaves the field at one edge and comes back in at the
// other, and the game ends when it bites itself or fills the whole field. Press the stick to play
// again. Each step sends the screen only the squares that look different, so the game stays quick
// as the snake grows.
#include <Adafruit_GFX.h>
#include <Adafruit_ST7789.h>
#include <SPI.h>
#include "letters.h"

const int LCD_CLK = 12, LCD_DIN = 11, LCD_CS = 10, LCD_DC = 4, LCD_RST = 5, LCD_BL = 6;
const int STICK_X = 7, STICK_Y = 8, STICK_PRESS = 15;

const int CELL = 20, COLS = 12, ROWS = 10, TOP = 40;   // the field sits under the score
const uint32_t STEP_MS = 180;
const int SHADES = 6;   // from bright lime at the head to teal at the tail

struct Cell { int8_t x, y; };

constexpr uint16_t rgb(int r, int g, int b) { return (r & 0xf8) << 8 | (g & 0xfc) << 3 | b >> 3; }
const uint16_t FIELD_A = rgb(20, 26, 48), FIELD_B = rgb(25, 32, 58), BAR = rgb(11, 14, 28);
const uint16_t APPLE = rgb(255, 70, 60), LEAF = rgb(90, 220, 90), WHITE = 0xffff, BLACK = 0;

Adafruit_ST7789 tft(LCD_CS, LCD_DC, LCD_RST);
// Everything is drawn in memory first, and goes to the screen in one piece.
GFXcanvas16 tile(CELL, CELL), bar(240, TOP), number(48, 24), message(160, 60);
Cell snake[COLS * ROWS];
int length_, score, best, turn;   // `turn` counts the apples
Cell apple, heading, next_;
uint16_t shown[ROWS][COLS];   // the look of each square on the screen, 0 before it is drawn
bool over;
uint32_t last_step;
// The apples' places, the same in every game, so a test can go and eat them.
const Cell APPLES[] = {{8, 5}, {8, 2}, {3, 2}, {2, 7}, {9, 8}, {10, 1}, {5, 4}, {1, 1}, {6, 8}, {11, 5}};

void send(GFXcanvas16 &canvas, int x, int y)
{
  tft.drawRGBBitmap(x, y, canvas.getBuffer(), canvas.width(), canvas.height());
}

int shade_of(int k) { return min(SHADES - 1, k * SHADES / max(8, length_)); }

uint16_t shade_color(int shade)
{
  const int t = shade * 255 / (SHADES - 1);
  return rgb(170 - t * 150 / 255, 250 - t * 90 / 255, 70 + t * 100 / 255);
}

bool on_snake(int x, int y)
{
  for (int k = 0; k < length_; k++) if (snake[k].x == x && snake[k].y == y) return true;
  return false;
}

// What a square looks like: 1 is bare, 2 is the apple. A piece of the snake is 16 or more: its
// shade, a bit for each side it joins, and one for the head, which looks away from its neck.
enum { BARE = 1, APPLE_HERE = 2, PIECE = 16, RIGHT = 32, LEFT = 64, DOWN = 128, UP = 256, HEAD = 512 };

// Which side of square `a` its neighbor `b` is on. Past an edge, the neighbor is at the far one.
int side_of(Cell a, Cell b)
{
  if (a.y == b.y) return (b.x - a.x + COLS) % COLS == 1 ? RIGHT : LEFT;
  return (b.y - a.y + ROWS) % ROWS == 1 ? DOWN : UP;
}

void draw_square(int x, int y, int look)
{
  tile.fillScreen((x + y) & 1 ? FIELD_A : FIELD_B);
  if (look == APPLE_HERE) {
    tile.fillCircle(10, 11, 7, APPLE);
    tile.fillCircle(7, 8, 2, rgb(255, 170, 160));
    tile.fillRect(10, 1, 2, 5, LEAF);
    tile.fillCircle(14, 3, 2, LEAF);
  }
  if (look & PIECE) {
    const uint16_t c = shade_color(look & 7);
    tile.fillRoundRect(2, 2, 16, 16, 6, c);
    if (look & RIGHT) tile.fillRect(10, 2, 10, 16, c);
    if (look & LEFT) tile.fillRect(0, 2, 10, 16, c);
    if (look & DOWN) tile.fillRect(2, 10, 16, 10, c);
    if (look & UP) tile.fillRect(2, 0, 16, 10, c);
  }
  if (look & HEAD) {
    const int fx = heading.x, fy = heading.y;
    for (int side = -1; side <= 1; side += 2) {
      const int ex = 10 + fx * 3 + fy * side * 4, ey = 10 + fy * 3 + fx * side * 4;
      tile.fillCircle(ex, ey, 3, WHITE);
      tile.fillCircle(ex + fx, ey + fy, 1, BLACK);
    }
  }
  send(tile, x * CELL, TOP + y * CELL);
}

// Works out how the whole field looks now, and draws the squares that changed.
void draw_field()
{
  uint16_t looks[ROWS][COLS];
  for (auto &row : looks) for (uint16_t &look : row) look = BARE;
  looks[apple.y][apple.x] = APPLE_HERE;
  for (int k = length_ - 1; k >= 0; k--) {
    int look = PIECE | shade_of(k);
    if (k > 0) look |= side_of(snake[k], snake[k - 1]);
    if (k < length_ - 1) look |= side_of(snake[k], snake[k + 1]);
    if (k == 0) look |= HEAD;
    looks[snake[k].y][snake[k].x] = look;
  }
  for (int y = 0; y < ROWS; y++) {
    for (int x = 0; x < COLS; x++) {
      if (looks[y][x] == shown[y][x]) continue;
      shown[y][x] = looks[y][x];
      draw_square(x, y, looks[y][x]);
    }
  }
}

void draw_number(int x, int value, uint16_t color)
{
  number.fillScreen(BAR);
  number.setFont(&SmallLetters);
  number.setTextColor(color);
  number.setCursor(0, 20);
  number.print(value);
  send(number, x, 9);
}

// The bar over the field: the apples eaten in this game, and in the best one.
void draw_bar()
{
  bar.fillScreen(BAR);
  bar.fillCircle(20, 21, 8, APPLE);
  bar.fillRect(20, 9, 2, 6, LEAF);
  bar.setFont(&SmallLetters);
  bar.setTextColor(rgb(140, 152, 190));
  bar.setCursor(130, 29);
  bar.print("best");
  send(bar, 0, 0);
}

void draw_score()
{
  draw_number(36, score, WHITE);
  draw_number(188, best, rgb(140, 152, 190));
}

void new_game()
{
  length_ = 5;
  for (int k = 0; k < length_; k++) snake[k] = {(int8_t)(5 - k), 5};
  heading = next_ = {1, 0};
  score = 0;
  over = false;
  apple = APPLES[0];
  turn = 0;
  memset(shown, 0, sizeof shown);   // the message of the last game may lie over the field
  draw_field();
  draw_score();
  last_step = millis();
  Serial.println("play");
}

// Puts the apple in its next place, or on the first free square after it when the snake lies there.
void place_apple()
{
  apple = APPLES[++turn % 10];
  while (on_snake(apple.x, apple.y)) {
    if (++apple.x < COLS) continue;
    apple.x = 0;
    apple.y = (apple.y + 1) % ROWS;
  }
}

void game_over(const char *text, int x)
{
  over = true;
  message.fillScreen(FIELD_A);
  message.fillRoundRect(0, 0, 160, 60, 12, BAR);
  message.setFont(&BigLetters);
  message.setTextColor(WHITE);
  message.setCursor(x, 41);
  message.print(text);
  send(message, 40, TOP + 3 * CELL);
  Serial.printf("over score=%d\n", score);
}

void step_snake()
{
  heading = next_;
  const Cell head = {(int8_t)((snake[0].x + heading.x + COLS) % COLS), (int8_t)((snake[0].y + heading.y + ROWS) % ROWS)};
  if (on_snake(head.x, head.y)) {
    game_over("Ouch!", 22);
    return;
  }
  const bool ate = head.x == apple.x && head.y == apple.y;
  if (ate) length_++;
  for (int k = length_ - 1; k > 0; k--) snake[k] = snake[k - 1];
  snake[0] = head;
  if (ate) {
    score++;
    best = max(best, score);
    draw_score();
    Serial.printf("score=%d\n", score);
  }
  const bool full = length_ == COLS * ROWS;
  if (ate && !full) place_apple();
  draw_field();
  if (full) game_over("Winner!", 8);
}

void setup()
{
  Serial.begin(115200);
  for (GFXcanvas16 *canvas : {&tile, &bar, &number, &message}) {
    if (canvas->getBuffer()) continue;
    Serial.println("no memory for the pictures");
    for (;;) delay(1000);
  }
  pinMode(STICK_PRESS, INPUT_PULLUP);
  pinMode(LCD_BL, OUTPUT);
  digitalWrite(LCD_BL, LOW);
  SPI.begin(LCD_CLK, -1, LCD_DIN);
  tft.init(240, 240);
  tft.setSPISpeed(40000000);
  tft.setRotation(2);
  draw_bar();
  new_game();
  digitalWrite(LCD_BL, HIGH);
}

void loop()
{
  // The stick rests in the middle. Past a quarter of its travel it steers, never straight back.
  // Its header points away from the player, so its X is up and down and its Y is left and right.
  const int x = 2048 - analogRead(STICK_Y), y = analogRead(STICK_X) - 2048;
  if (max(abs(x), abs(y)) > 1000) {
    const Cell want = abs(x) > abs(y) ? Cell{(int8_t)(x > 0 ? 1 : -1), 0} : Cell{0, (int8_t)(y > 0 ? 1 : -1)};
    if (want.x != -heading.x || want.y != -heading.y) next_ = want;
  }
  if (over && digitalRead(STICK_PRESS) == LOW) new_game();
  if (!over && millis() - last_step >= STEP_MS) {
    last_step += STEP_MS;
    step_snake();
  }
  delay(20);
}
