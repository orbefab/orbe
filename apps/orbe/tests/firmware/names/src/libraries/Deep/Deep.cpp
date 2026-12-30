#include "Deep.h"

volatile unsigned count = 0;

unsigned __attribute__((noinline)) nest(unsigned deep) {
  if (deep == 0) {
    for (unsigned i = 0; i < 3000; i++) count += i;
    return 0;
  }
  unsigned below = nest(deep - 1);
  count += below;
  return below + 1;
}
