// The eye's picture, row by row. It paints the white and the iris once, into memory. Each frame
// then copies pieces of them, so the eye moves without painting them again. A pixel is RGB565 with
// its high byte first, as the panel reads it, so a finished row goes out as it is.
#pragma once
#pragma GCC optimize("O2")
#include <math.h>
#include <stdint.h>
#include <string.h>

constexpr int EYE_SIZE = 360;            // the glass is round, 360 pixels across
constexpr int EYE_MID = EYE_SIZE / 2;
constexpr int IRIS_R = 112;
constexpr int IRIS_BOX = 2 * IRIS_R + 1;
constexpr int PUPIL_SMALL = 30, PUPIL_WIDE = 44;   // the pupil's radius, looking and at rest

struct EyeLook {
  float x, y;    // where it looks, in pixels from the middle of the glass
  float pupil;   // the pupil's radius, in pixels
  float lid;     // 0 is open and 1 is shut
};

struct EyeColor {
  const char *name;
  uint8_t r, g, b;     // the 12 lights
  uint8_t in[3];       // the iris beside the pupil
  uint8_t out[3];      // the iris at its rim
};

const EyeColor EYE_COLORS[] = {
  {"amber", 255, 84, 0, {255, 196, 60}, {232, 82, 8}},
  {"green", 20, 255, 60, {214, 250, 110}, {18, 150, 84}},
  {"blue", 0, 110, 255, {150, 236, 255}, {10, 92, 220}},
  {"violet", 150, 20, 255, {244, 176, 255}, {112, 40, 214}},
  {"red", 255, 0, 20, {255, 150, 110}, {206, 16, 34}},
};
constexpr int EYE_COLOR_COUNT = 5;

static uint16_t *white;          // the white of the eye, the whole glass
static uint16_t *iris;           // the iris, a square around it
static uint8_t *iris_radius;     // each iris pixel's distance from its middle, 255 at the rim
static uint16_t *iris_angle;     // and its angle, 0 to 1023
// How far the iris reaches to each side, by row from its middle, and how far without its soft rim.
static int16_t iris_half[IRIS_R + 1], iris_solid[IRIS_R + 1];
static uint8_t fiber[1024];      // how light the iris is at each angle

// Where the lids are now, by distance from the middle column, and how far the open eye reaches to
// each side of that column in each row. -1 is a row the lids cover.
static int16_t lid_top[EYE_MID + 1], lid_bottom[EYE_MID + 1], open_half[EYE_SIZE];

static inline int mix(int a, int b, int t) { return a + ((b - a) * t >> 8); }
static inline int clip(int v) { return v < 0 ? 0 : v > 255 ? 255 : v; }

static inline uint16_t rgb565(int r, int g, int b) { return __builtin_bswap16((r & 0xf8) << 8 | (g & 0xfc) << 3 | b >> 3); }

// Adds a fine pattern before the color is cut to 16 bits, so a soft shade shows no steps.
static uint16_t soft565(int r, int g, int b, int x, int y)
{
  static const uint8_t DITHER[4][4] = {{0, 4, 1, 5}, {6, 2, 7, 3}, {1, 5, 0, 4}, {7, 3, 6, 2}};
  const int d = DITHER[y & 3][x & 3];
  return rgb565(clip(r + d), clip(g + (d >> 1)), clip(b + d));
}

static inline uint16_t blend(uint16_t from, uint16_t to, int t)   // t of 256 of the way
{
  const uint16_t a = __builtin_bswap16(from), b = __builtin_bswap16(to);
  return __builtin_bswap16(mix(a >> 11, b >> 11, t) << 11 | mix(a >> 5 & 63, b >> 5 & 63, t) << 5 | mix(a & 31, b & 31, t));
}

const uint16_t PUPIL = rgb565(0, 4, 8), LID = rgb565(34, 36, 42), LIGHT = 0xffff, SHADE = 0;

static uint32_t hash32(uint32_t v)
{
  v ^= v >> 16; v *= 0x7feb352dU; v ^= v >> 15; v *= 0x846ca68bU; v ^= v >> 16;
  return v;
}

// Paints the iris in one color: a light collar around the pupil, fibers, and a dark rim.
static void paint_iris(const EyeColor &c)
{
  const int inner = PUPIL_SMALL * 255 / IRIS_R;
  for (int y = 0, at = 0; y < IRIS_BOX; y++) {
    for (int x = 0; x < IRIS_BOX; x++, at++) {
      const int radius = iris_radius[at];
      if (radius < inner || radius == 255) continue;   // under the pupil, or outside
      const int t = (radius - inner) * 256 / (255 - inner), a = iris_angle[at];
      const int f = fiber[(a + (t >> 5)) & 1023], f2 = fiber[(a - (t >> 4) - 300) & 1023];
      const int collar = 62 + (f2 >> 2);
      const int tone = t < collar ? t * 90 / collar : 90 + (t - collar) * 166 / (256 - collar);
      int light = 128 + (f * 150 >> 8) + (t < collar ? 26 : 0);
      if (t > 200) light = light * (330 - t) / 130;
      if (t < 16) light = light * (90 + t * 10) >> 8;
      iris[at] = soft565(mix(c.in[0], c.out[0], tone) * light >> 8, mix(c.in[1], c.out[1], tone) * light >> 8,
                         mix(c.in[2], c.out[2], tone) * light >> 8, x, y);
    }
  }
}

// The fibers: four layers from broad to fine, each eased from one random height to the next.
static void make_fibers()
{
  const int counts[4] = {24, 56, 128, 256};
  const float weights[4] = {0.22f, 0.30f, 0.30f, 0.18f};
  for (int i = 0; i < 1024; i++) {
    float v = 0;
    for (int k = 0; k < 4; k++) {
      const float p = i * counts[k] / 1024.0f;
      const int c = (int)p;
      const float t = (p - c) * (p - c) * (3 - 2 * (p - c));
      const float a = (hash32(c * 31 + k * 977 + 5) & 1023) / 1023.0f;
      const float b = (hash32(((c + 1) % counts[k]) * 31 + k * 977 + 5) & 1023) / 1023.0f;
      v += weights[k] * (a + (b - a) * t);
    }
    fiber[i] = (uint8_t)(255 * v);
  }
}

// Paints everything but the iris's color. The iris is copied the most, so it sits in the chip's own
// fast memory, and the rest in the PSRAM.
static bool eye_begin()
{
  white = (uint16_t *)heap_caps_malloc(EYE_SIZE * EYE_SIZE * 2, MALLOC_CAP_SPIRAM);
  iris = (uint16_t *)heap_caps_malloc(IRIS_BOX * IRIS_BOX * 2, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
  iris_radius = (uint8_t *)heap_caps_malloc(IRIS_BOX * IRIS_BOX, MALLOC_CAP_SPIRAM);
  iris_angle = (uint16_t *)heap_caps_malloc(IRIS_BOX * IRIS_BOX * 2, MALLOC_CAP_SPIRAM);
  if (!white || !iris || !iris_radius || !iris_angle) return false;

  for (int y = 0, at = 0; y < IRIS_BOX; y++) {
    for (int x = 0; x < IRIS_BOX; x++, at++) {
      const float dx = x - IRIS_R, dy = y - IRIS_R;
      const float d = sqrtf(dx * dx + dy * dy) * (255.0f / IRIS_R);
      iris_radius[at] = d > 255 ? 255 : (uint8_t)d;
      if (d >= 255) continue;
      iris_angle[at] = (uint16_t)(atan2f(dy, dx) * (512.0f / (float)M_PI) + 1024.0f) & 1023;
      if (y < IRIS_R || x < IRIS_R) continue;
      iris_half[y - IRIS_R] = x - IRIS_R;
      if (d <= 246) iris_solid[y - IRIS_R] = x - IRIS_R;
    }
  }
  for (int k = 0; k <= IRIS_R; k++) if (iris_radius[(k + IRIS_R) * IRIS_BOX + IRIS_R] > 246) iris_solid[k] = -1;
  make_fibers();

  // The white darkens toward the edge of the glass, by the square of the distance from its middle.
  uint8_t shade[513];
  for (int k = 0; k <= 512; k++) {
    const float t2 = k / 256.0f;
    shade[k] = (uint8_t)(250 * max(0.0f, 1.0f - 0.10f * t2 - 0.62f * t2 * t2 * sqrtf(t2)));
  }
  for (int y = 0, at = 0; y < EYE_SIZE; y++) {
    for (int x = 0; x < EYE_SIZE; x++, at++) {
      const int s = shade[((x - EYE_MID) * (x - EYE_MID) + (y - EYE_MID) * (y - EYE_MID)) * 256 / (EYE_MID * EYE_MID)];
      white[at] = soft565(s, s * 252 >> 8, s * 246 >> 8, x, y);
    }
  }
  return true;
}

// Sets the lids for a frame. The upper one falls most of the way and the lower one rises to meet it.
static void eye_lids(float lid)
{
  const int upper = 34 + (int)(lid * 184), lower = 336 - (int)(lid * 74);
  const int lift = (int)(256 * (1 - lid));
  for (int d = 0; d <= EYE_MID; d++) {
    const int bend = 74 * d * d / (EYE_MID * EYE_MID), curve = bend * lift >> 8;
    lid_top[d] = upper + curve + (bend * (256 - lift) >> 10);
    lid_bottom[d] = lower - (curve * 3 >> 2);
  }
  for (int y = 0; y < EYE_SIZE; y++) {
    int d = EYE_MID;
    while (d >= 0 && (y < lid_top[d] || y > lid_bottom[d])) d--;
    open_half[y] = d;
  }
}

// A glint of light on the eye, an ellipse around (cx, cy). `soft` is how far in from its edge it fades.
static void glint(uint16_t *px, int y, int cx, int cy, int rx, int ry, int most, int soft)
{
  const int dy = y - cy;
  if (dy <= -ry || dy >= ry) return;
  for (int dx = -rx; dx <= rx; dx++) {
    const int in = 4096 - dx * dx * 4096 / (rx * rx) - dy * dy * 4096 / (ry * ry);   // 4096 in the middle
    if (in <= 0) continue;
    px[cx + dx] = blend(px[cx + dx], LIGHT, in >= soft ? most : in * most / soft);
  }
}

// Draws columns x0 to x1 of row y into `out`. They hold the whole iris in any row that shows it.
static void eye_row(const EyeLook &look, int y, int x0, int x1, uint16_t *out)
{
  uint16_t *px = out - x0;   // so px[x] is column x
  auto copy = [&](const uint16_t *from, int a, int b) { if (a <= b) memcpy(px + a, from + a, (b - a + 1) * 2); };
  auto fill = [&](uint16_t color, int a, int b) { for (int x = a; x <= b; x++) px[x] = color; };

  // The open eye runs from column `a` to `b`, and the lids cover the rest.
  const int half = open_half[y], a = max(x0, EYE_MID - half), b = min(x1, EYE_MID + half);
  const uint16_t *ball = white + y * EYE_SIZE;
  const int cx = EYE_MID + (int)look.x, dy = abs(y - EYE_MID - (int)look.y);
  if (dy > IRIS_R) {
    copy(ball, a, b);
  } else {
    // The iris over the white. Its rim melts into it, and the rest is a copy.
    const int row = (y - EYE_MID - (int)look.y + IRIS_R) * IRIS_BOX + IRIS_R - cx;
    const uint16_t *from = iris + row;       // from[x] and radius[x] are the iris at column x
    const uint8_t *radius = iris_radius + row;
    const int solid = iris_solid[dy], wide = iris_half[dy];
    copy(ball, a, min(b, cx - solid - 1));
    copy(ball, max(a, cx + solid + 1), b);
    for (int x = cx - wide; x < cx - solid; x++) px[x] = blend(px[x], from[x], (255 - radius[x]) * 28);
    for (int x = cx + solid + 1; x <= cx + wide; x++) px[x] = blend(px[x], from[x], (255 - radius[x]) * 28);
    copy(from, cx - solid, cx + solid);
    const int pupil = (int)look.pupil;
    if (dy <= pupil) {
      const int reach = (int)sqrtf(pupil * (pupil + 1) - dy * dy);
      fill(PUPIL, cx - reach, cx + reach);
    }
    // Two glints, which move less than the iris does, as they would on a wet eye.
    const int gx = EYE_MID + (int)(look.x * 0.72f), gy = EYE_MID + (int)(look.y * 0.72f);
    glint(px, y, gx - 42, gy - 44, 27, 21, 256, 1000);
    glint(px, y, gx + 46, gy + 50, 12, 12, 128, 4096);
  }

  // The lids are the robot's shell, dark with a lit edge, and the upper one throws a shadow.
  fill(LID, x0, min(x1, EYE_MID - half - 1));
  fill(LID, max(x0, EYE_MID + half + 1), x1);
  for (int side = -1; side <= 1; side += 2) {
    const int most = side < 0 ? EYE_MID - x0 : x1 - EYE_MID, middle = side < 0 ? 1 : 0;
    for (int d = max(half + 1, middle); d <= most; d++) {
      const bool upper = y < lid_top[d];
      const int away = upper ? lid_top[d] - y : y - lid_bottom[d];
      if (away >= 7) break;
      px[EYE_MID + side * d] = blend(LID, LIGHT, (7 - away) * (upper ? 11 : 6));
    }
    for (int d = min(half, most); d >= middle; d--) {
      const int under = y - lid_top[d], x = EYE_MID + side * d;
      if (under >= 44) break;
      px[x] = blend(SHADE, px[x], 126 + under * 3);
    }
  }
}
