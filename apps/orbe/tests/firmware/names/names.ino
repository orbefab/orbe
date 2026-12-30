#include "src/libraries/Deep/Deep.h"

volatile uint16_t sum = 0;

#define WORK(n) for (uint16_t i = 0; i < (n); i++) sum += i

struct Ball {
  void move();
};
struct Paddle {
  void move();
};
void __attribute__((noinline)) Ball::move() { WORK(600); }
void __attribute__((noinline)) Paddle::move() { WORK(300); }

void __attribute__((noinline)) draw(Ball) { WORK(500); }
void __attribute__((noinline)) draw(Paddle) { WORK(200); }

void __attribute__((noinline)) paint() { sum += nest(40); }

void (*blink)();

void setup() {
  pinMode(13, OUTPUT);
  blink = [] {
    WORK(400);
    PINB = 1 << 5;
  };
}

void loop() {
  Ball().move();
  Paddle().move();
  draw(Ball());
  draw(Paddle());
  paint();
  blink();
}
