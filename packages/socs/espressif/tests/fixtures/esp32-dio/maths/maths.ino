// Runs the CPU's arithmetic on random numbers and on the awkward ones, and prints a hash of each
// instruction's results. The rows after "done" are what QEMU does not compute as the chip does: the
// steps of a division and a square root, and what the ISA leaves open.
#include <esp_rom_crc.h>
#include <math.h>

const int ROUNDS = 1500;
const uint32_t odd[] = {0, 1, 0xffffffff, 0x80000000, 0x7fffffff, 0x8000, 0xffff, 0x3f800000,
                        0xbf800000, 0x7f800000, 0xff800000, 0x7fc00000, 0x7f800001, 0xffc12345,
                        0x00800000, 0x807fffff, 0x00000001, 0x7f7fffff, 0x4b000000, 0x4f000000,
                        0xcf000000, 0x4f800000, 0x3effffff, 0x3f000000, 0xc0200000, 0x34000000};
uint32_t state;

uint32_t next() {
  state ^= state << 13;
  state ^= state >> 17;
  state ^= state << 5;
  uint32_t pick = state >> 27;
  if (pick < 6) return odd[(state >> 8) % (sizeof(odd) / 4)];
  if (pick < 16) return 0x3f000000 + (state >> 6 & 0x1ffffff) - (state << 31);  // near 1
  return state;
}

bool isNaN(uint32_t bits) { return (bits & 0x7fffffff) > 0x7f800000; }

template <typename F> void row(const char *name, F op) {
  state = 0x2545f491;
  uint32_t hash = 0;
  for (int i = 0; i < ROUNDS; i++) {
    uint32_t a = next(), b = next(), c = next();
    if (isNaN(a) + isNaN(b) + isNaN(c) > 1) a = b = c;  // which of two NaNs comes out has its own row
    uint32_t r = op(a, b, c);
    hash = esp_rom_crc32_le(hash, (uint8_t *)&r, 4);
  }
  Serial.printf("%s %08lx\n", name, (unsigned long)hash);
}

#define INT2(op) row(op, [](uint32_t a, uint32_t b, uint32_t) { uint32_t r; \
  asm volatile(op " %0, %1, %2" : "=a"(r) : "a"(a), "a"(b)); return r; })
#define DIV2(op) row(op, [](uint32_t a, uint32_t b, uint32_t) { uint32_t r; if (!b) b = 7; \
  asm volatile(op " %0, %1, %2" : "=a"(r) : "a"(a), "a"(b)); return r; })
#define INT1(op, more) row(op more, [](uint32_t a, uint32_t, uint32_t) { uint32_t r; \
  asm volatile(op " %0, %1" more : "=a"(r) : "a"(a)); return r; })
#define SHIFT(set, op) row(set " " op, [](uint32_t a, uint32_t b, uint32_t c) { uint32_t r; \
  asm volatile(set " %3\n" op : "=a"(r) : "a"(a), "a"(b), "a"(c)); return r; })
#define MAC(name, setup) row(name, [](uint32_t a, uint32_t b, uint32_t c) { uint32_t lo, hi; \
  asm volatile("wsr %2, acclo\nwsr %3, acchi\nwsr %3, m0\nwsr %4, m2\n" setup "\nrsr %0, acclo\nrsr %1, acchi" \
               : "=&a"(lo), "=&a"(hi) : "a"(a), "a"(b), "a"(c)); return lo ^ hi * 31; })
// The flags an instruction raises are part of its result.
#define FLAGS "wur %3, fsr\n"
#define READ "\nrfr %0, f3\nrur %1, fsr"
#define FP(name, op) row(name, [](uint32_t a, uint32_t b, uint32_t c) { uint32_t r, flags; \
  asm volatile("wfr f0, %2\nwfr f1, %4\nwfr f2, %5\nwfr f3, %5\n" FLAGS op READ \
               : "=&a"(r), "=&a"(flags) : "a"(a), "a"(0), "a"(b), "a"(c) : "f0", "f1", "f2", "f3"); \
  return r ^ flags * 0x9e3779b1; })
#define TOINT(op, scale, keep) row(op scale, [](uint32_t a, uint32_t, uint32_t) { uint32_t r, flags; \
  asm volatile("wfr f0, %2\n" FLAGS op " %0, f0, " scale "\nrur %1, fsr" \
               : "=&a"(r), "=&a"(flags) : "a"(a), "a"(0) : "f0"); \
  return r ^ (flags & keep) * 0x9e3779b1; })
const uint32_t ALL = ~0u, INVALID = 0x800;
#define FROMINT(op, scale) row(op scale, [](uint32_t a, uint32_t, uint32_t) { uint32_t r, flags; \
  asm volatile(FLAGS op " f3, %2, " scale READ : "=&a"(r), "=&a"(flags) : "a"(a), "a"(0) : "f3"); \
  return r ^ flags * 0x9e3779b1; })
#define COMPARE(op) row(op, [](uint32_t a, uint32_t b, uint32_t) { uint32_t r = 0, flags; \
  asm volatile("wfr f0, %2\nwfr f1, %4\n" FLAGS op " b0, f0, f1\nmovi %0, 0\nmovt %0, %5, b0\nrur %1, fsr" \
               : "=&a"(r), "=&a"(flags) : "a"(a), "a"(0), "a"(b), "a"(1) : "f0", "f1", "b0"); \
  return r ^ flags * 0x9e3779b1; })
#define MATH(name, call) row(name, [](uint32_t a, uint32_t b, uint32_t c) { \
  float x = fromBits(a), y = fromBits(b); double dx = x, dy = y; (void)dx; (void)dy; \
  return toBits(call); })

float fromBits(uint32_t bits) { float f; memcpy(&f, &bits, 4); return f; }
// Every NaN is one result, since C leaves its sign and payload open.
uint32_t toBits(float f) { uint32_t bits; if (isnan(f)) return 0x7fc00000; memcpy(&bits, &f, 4); return bits; }
uint32_t toBits(double d) { uint64_t bits; if (isnan(d)) return 0x7fc00000; memcpy(&bits, &d, 8); return bits ^ bits >> 32; }

void integers() {
  INT2("add"); INT2("sub"); INT2("addx8"); INT2("subx4"); INT2("and"); INT2("xor");
  INT2("mull"); INT2("muluh"); INT2("mulsh"); INT2("mul16u"); INT2("mul16s");
  DIV2("quou"); DIV2("quos"); DIV2("remu"); DIV2("rems");
  INT2("min"); INT2("max"); INT2("minu"); INT2("maxu");
  INT1("nsa", ""); INT1("nsau", ""); INT1("abs", ""); INT1("neg", "");
  INT1("sext", ", 7"); INT1("sext", ", 22"); INT1("clamps", ", 7"); INT1("clamps", ", 22");
  INT1("extui", ", 5, 16"); INT1("srai", ", 31"); INT1("slli", ", 17");
  SHIFT("ssl", "sll %0, %1"); SHIFT("ssr", "srl %0, %1"); SHIFT("ssr", "sra %0, %1");
  SHIFT("ssr", "src %0, %1, %2"); SHIFT("ssa8l", "src %0, %1, %2");
  MAC("umul.aa.hl", "umul.aa.hl %2, %4"); MAC("mul.aa.lh", "mul.aa.lh %2, %4");
  MAC("mula.aa.hh", "mula.aa.hh %2, %4"); MAC("muls.ad.ll", "muls.ad.ll %4, m2");
  MAC("mula.dd.lh", "mula.dd.lh m0, m2");
  row("64-bit", [](uint32_t a, uint32_t b, uint32_t c) {
    int64_t x = (int64_t)a << 32 | b, y = c | 1;
    return (uint32_t)(x / y) ^ (uint32_t)(x % y) ^ (uint32_t)(x * y >> 32);
  });
  // One loop of 1 to 16 passes that a branch may leave, and two that may have none.
  row("loops", [](uint32_t a, uint32_t b, uint32_t) {
    uint32_t n = 0, left, passes = b & 15, out = a & 15;
    asm volatile("loop %2, 1f\naddi %0, %0, 1\nbeq %0, %3, 2f\nnop\n1:\naddi %0, %0, 32\n2:\nrsr %1, lcount"
                 : "+&a"(n), "=&a"(left) : "a"(passes + 1), "a"(out));
    asm volatile("loopgtz %1, 1f\naddi %0, %0, 64\n1:" : "+&a"(n) : "a"((int)passes - 8));
    asm volatile("loopnez %1, 1f\naddi %0, %0, 3\nxor %0, %0, %1\n1:" : "+&a"(n) : "a"(passes));
    return n ^ left << 16;
  });
}

void floats() {
  FP("add.s", "add.s f3, f0, f1"); FP("sub.s", "sub.s f3, f0, f1"); FP("mul.s", "mul.s f3, f0, f1");
  FP("madd.s", "madd.s f3, f0, f1"); FP("msub.s", "msub.s f3, f0, f1");
  FP("abs.s", "abs.s f3, f0"); FP("neg.s", "neg.s f3, f0");
  TOINT("round.s", "0", ALL); TOINT("round.s", "5", INVALID); TOINT("trunc.s", "0", ALL); TOINT("trunc.s", "15", INVALID);
  TOINT("floor.s", "0", ALL); TOINT("ceil.s", "0", ALL); TOINT("utrunc.s", "0", ALL); TOINT("utrunc.s", "3", INVALID);
  FROMINT("float.s", "0"); FROMINT("float.s", "15"); FROMINT("ufloat.s", "0"); FROMINT("ufloat.s", "9");
  COMPARE("oeq.s"); COMPARE("ueq.s"); COMPARE("olt.s"); COMPARE("ult.s"); COMPARE("ole.s"); COMPARE("ule.s"); COMPARE("un.s");
}

void steps() {
  FP("maddn.s", "maddn.s f3, f0, f1"); FP("divn.s", "divn.s f3, f0, f1");
  FP("div0.s", "div0.s f3, f0"); FP("recip0.s", "recip0.s f3, f0");
  FP("sqrt0.s", "sqrt0.s f3, f0"); FP("rsqrt0.s", "rsqrt0.s f3, f0"); FP("nexp01.s", "nexp01.s f3, f0");
  FP("mksadj.s", "mksadj.s f3, f0"); FP("mkdadj.s", "mkdadj.s f3, f0");
  FP("addexp.s", "addexp.s f3, f0"); FP("addexpm.s", "addexpm.s f3, f0");
}

// Three things the documents leave open, one line each.
void open() {
  float a = fromBits(0x7fc00001), b = fromBits(0xffc00002);
  asm volatile("add.s %0, %0, %1" : "+f"(a) : "f"(b));
  uint32_t kept, flags, n = 0, left;
  memcpy(&kept, &a, 4);
  Serial.printf("the first or the second of two NaNs: %08lx\n", (unsigned long)kept);
  asm volatile("wur %2, fsr\ntrunc.s %0, %3, 15\nrur %1, fsr" : "=&a"(kept), "=&a"(flags) : "a"(0), "f"(fromBits(0x7f000000)));
  Serial.printf("the flags of a scaled conversion out of range: %03lx\n", (unsigned long)flags);
  asm volatile("movi %1, 5\nloop %1, 1f\naddi %0, %0, 1\nbeqi %0, 3, 1f\n1:\nrsr %1, lcount" : "+&a"(n), "=&a"(left));
  Serial.printf("a loop left by its last instruction: %lu passes, lcount %lu\n", (unsigned long)n, (unsigned long)left);
}

void setup() {
  Serial.begin(115200);
  integers();
  for (uint32_t way = 0; way < 4; way++) {
    asm volatile("wur %0, fcr" : : "a"(way));
    Serial.printf("rounding %lu\n", (unsigned long)way);
    floats();
  }
  asm volatile("wur %0, fcr" : : "a"(0));
  MATH("x / y", x / y); MATH("sqrtf", sqrtf(x)); MATH("1 / x", 1 / x); MATH("fmodf", fmodf(x, y));
  MATH("sinf", sinf(x)); MATH("atan2f", atan2f(x, y)); MATH("expf", expf(x)); MATH("logf", logf(x)); MATH("powf", powf(x, y));
  MATH("double +", dx + dy); MATH("double *", dx * dy); MATH("double /", dx / dy); MATH("double < ", (float)(dx < dy));
  MATH("sqrt", sqrt(dx)); MATH("sin", sin(dx)); MATH("exp", exp(dx)); MATH("log10", log10(dx)); MATH("pow", pow(dx, dy));
  MATH("to int64", (float)(int64_t)(isnan(dx) || fabs(dx) > 1e18 ? 0 : dx * 3));
  Serial.printf("%.6f %.10g %e %g %a\n", PI, 1.0 / 3.0, 6.02214076e23, 1e-310, 0.1);
  Serial.println("done");
  steps();
  open();
  Serial.println("end");
}

void loop() {}
