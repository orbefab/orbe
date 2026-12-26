// What a mat can carry in print: true millimetres along its edges, their numbers, angles, and
// orbe's mark. The letters are one small image of distances to an outline, made once from the
// shapes below, so a number is sharp from any distance and a mat of any size needs no image of
// its own.
import { DataTexture, LinearFilter, RedFormat } from "three";

/** What is printed on a mat. The field is the part the lines cover, a whole number of cm each way,
 * and the rim is around it. A build stands on the field, so nothing hides the rim. */
export interface Print {
  readonly ink: string;
  /** The rim's width at the sides, at the front and at the back, in mm. */
  readonly rim: readonly [sides: number, front: number, back: number];
  /** How much of the field stays free around the build, in mm. 20 when left out. */
  readonly clear?: number;
  /** A line for each mm around the field, 0 to 1 strong. */
  readonly ticks?: number;
  /** The cm along the front and the left edge, or along all four, how high a number is in mm, and
   * every how many cm there is one. */
  readonly numbers?: { readonly high: number; readonly around?: boolean; readonly every?: number };
  /** A fan of angles, 15 degrees apart, from the field's back left corner, by its radius in mm. */
  readonly angles?: number;
  /** The mark, as the ring alone or the whole wordmark, and the ring's outer size in mm. It is in
   * the back rim at the right, `in` mm from the mat's edge, or it stands on the field's zero, the
   * front left corner that every line and number counts from. */
  readonly mark?: { readonly as: "ring" | "word"; readonly high: number; readonly in: number | "zero" };
}

/** 0 to 9 in Schibsted Grotesk, a thousandth of the letter size to a unit, on
 * a baseline at 0. Each has the width it is drawn in. */
const DIGITS: readonly (readonly [number, string])[] = [
  [618, "M309 12Q183 12 114 -83Q45 -179 45 -352Q45 -524 114 -620Q183 -715 309 -715Q436 -715 504 -620Q573 -524 573 -352Q573 -179 504 -83Q436 12 309 12ZM309 -74Q383 -74 421 -145Q459 -215 459 -352Q459 -488 421 -558Q383 -629 309 -629Q235 -629 197 -558Q159 -488 159 -352Q159 -215 197 -145Q235 -74 309 -74Z"],
  [364, "M180 0V-541Q141 -505 106 -482Q71 -458 28 -443V-548Q52 -559 79 -575Q105 -591 137 -621Q169 -651 208 -703H288V0Z"],
  [581, "M34 0V-69L282 -276Q330 -316 360 -349Q389 -382 403 -417Q417 -451 417 -492Q417 -538 401 -569Q386 -599 357 -614Q327 -629 287 -629Q236 -629 207 -608Q177 -588 163 -555Q149 -522 146 -482L33 -516Q37 -565 69 -610Q102 -656 158 -686Q213 -715 286 -715Q329 -715 372 -703Q415 -691 451 -666Q487 -640 509 -598Q531 -557 531 -498Q531 -415 484 -349Q436 -282 350 -217L165 -73L113 -90H540V0Z"],
  [585, "M294 12Q225 12 168 -14Q110 -39 74 -89Q37 -138 31 -209L140 -242Q144 -165 184 -119Q223 -74 292 -74Q352 -74 393 -109Q433 -144 433 -210Q433 -237 421 -267Q409 -296 380 -317Q350 -337 295 -337H211V-421H293Q351 -421 381 -452Q412 -482 412 -521Q412 -566 381 -597Q350 -629 292 -629Q223 -629 190 -590Q156 -551 152 -479L44 -510Q47 -560 79 -607Q110 -654 166 -685Q222 -715 298 -715Q360 -715 410 -692Q461 -669 491 -628Q521 -587 521 -532Q521 -497 507 -466Q492 -436 463 -415Q433 -393 386 -384Q462 -371 504 -322Q547 -274 547 -208Q547 -150 525 -108Q504 -67 468 -40Q432 -13 387 -1Q342 12 294 12Z"],
  [599, "M381 0V-227L384 -232V-634L411 -596L108 -231L81 -264H573V-174H28V-269L391 -703H488V0Z"],
  [592, "M299 12Q235 12 178 -13Q121 -39 83 -88Q44 -137 38 -208L149 -237Q154 -167 190 -121Q227 -74 298 -74Q342 -74 375 -95Q408 -116 426 -153Q444 -190 444 -238Q444 -309 404 -348Q363 -387 300 -387Q247 -387 217 -362Q186 -336 171 -302L62 -311L92 -703H513V-613H182L164 -365L141 -370Q168 -415 215 -444Q262 -472 328 -472Q395 -472 447 -443Q498 -413 527 -361Q555 -309 555 -241Q555 -162 520 -106Q484 -49 426 -18Q367 12 299 12Z"],
  [602, "M312 12Q181 12 113 -81Q44 -174 44 -336Q44 -413 60 -482Q76 -550 109 -603Q142 -655 194 -685Q245 -715 317 -715Q388 -715 440 -687Q492 -659 522 -616Q552 -574 558 -528L451 -501Q449 -559 414 -595Q379 -631 318 -631Q272 -631 242 -610Q211 -590 193 -557Q175 -524 166 -484Q157 -445 154 -406Q151 -367 151 -336L140 -344Q161 -391 208 -426Q255 -461 330 -461Q395 -461 447 -433Q499 -405 529 -352Q558 -300 558 -227Q558 -154 528 -100Q497 -46 441 -17Q386 12 312 12ZM312 -72Q377 -72 413 -114Q449 -155 449 -226Q449 -298 413 -338Q378 -377 314 -377Q249 -377 209 -336Q169 -295 169 -224Q169 -154 208 -113Q247 -72 312 -72Z"],
  [543, "M119 0Q157 -182 232 -331Q307 -481 415 -613H24V-703H519V-625Q467 -550 423 -477Q379 -404 344 -328Q309 -253 283 -172Q257 -90 242 0Z"],
  [590, "M295 12Q221 12 163 -14Q105 -40 72 -88Q39 -136 39 -201Q39 -268 79 -319Q120 -370 199 -384Q156 -393 125 -414Q94 -436 77 -467Q61 -499 61 -537Q61 -589 91 -629Q121 -670 174 -693Q226 -715 295 -715Q365 -715 417 -693Q469 -670 499 -629Q529 -589 529 -537Q529 -499 512 -467Q496 -436 465 -414Q434 -393 391 -384Q470 -370 511 -319Q552 -268 552 -201Q552 -137 518 -89Q485 -41 427 -14Q369 12 295 12ZM295 -79Q362 -79 401 -114Q439 -148 439 -209Q439 -269 401 -304Q362 -339 295 -339Q229 -339 190 -304Q150 -269 150 -209Q150 -148 190 -113Q229 -79 295 -79ZM295 -421Q353 -421 387 -448Q420 -475 420 -524Q420 -575 387 -604Q353 -634 295 -634Q237 -634 203 -604Q170 -575 170 -524Q170 -475 203 -448Q237 -421 295 -421Z"],
  [602, "M289 12Q217 12 164 -16Q112 -44 82 -86Q52 -128 46 -172L153 -200Q156 -143 189 -108Q223 -72 290 -72Q335 -72 364 -93Q393 -113 411 -146Q428 -179 436 -218Q444 -258 447 -297Q449 -336 450 -367L465 -358Q442 -308 394 -271Q347 -235 272 -235Q207 -235 155 -264Q103 -294 73 -347Q42 -401 42 -474Q42 -548 74 -602Q106 -656 163 -686Q220 -715 294 -715Q366 -715 416 -688Q466 -661 497 -613Q528 -564 542 -500Q556 -435 556 -361Q556 -289 542 -222Q528 -156 497 -103Q466 -50 415 -19Q364 12 289 12ZM291 -319Q357 -319 396 -362Q435 -405 435 -479Q435 -549 398 -590Q361 -631 296 -631Q229 -631 193 -589Q156 -546 156 -474Q156 -402 192 -361Q228 -319 291 -319Z"],
];
/** The letters after the ring, in Syne, each at its place in the wordmark. */
const WORD: readonly (readonly [number, string])[] = [
  [0, "M78 0V-648H461Q533 -648 586 -628Q639 -607 668 -565Q697 -522 697 -456Q697 -412 682 -380Q667 -349 640 -329Q613 -309 578 -298Q542 -287 502 -284L492 -291Q556 -290 598 -279Q640 -269 662 -240Q684 -212 684 -157V0H571V-151Q571 -189 558 -211Q544 -232 512 -240Q479 -249 419 -249H192V0ZM192 -342H461Q521 -342 552 -372Q583 -402 583 -451Q583 -498 552 -523Q521 -549 461 -549H192Z"],
  [728, "M78 0V-648H408Q527 -648 591 -604Q654 -559 654 -475Q654 -421 629 -390Q605 -358 560 -342Q515 -327 454 -323L458 -329Q502 -328 542 -321Q581 -315 612 -299Q642 -283 659 -255Q677 -226 677 -181Q677 -121 647 -82Q617 -43 564 -23Q511 -2 442 0ZM192 -97H425Q490 -97 526 -119Q562 -142 562 -190Q562 -228 540 -245Q518 -263 483 -268Q449 -273 410 -273H192ZM192 -368H401Q466 -368 502 -390Q537 -413 537 -462Q537 -510 502 -531Q466 -551 409 -551H192Z"],
  [1417, "M192 -276V-98H647V0H78V-648H646V-550H192V-370H564V-276Z"],
  [2094, "M646 -648V-550H192V-362H564V-268H192V0H78V-648Z"],
  [2666, "M168 -152V-249H554V-152ZM18 0 301 -648H423L708 0H585L337 -585H387L140 0Z"],
  [3363, "M78 0V-648H408Q527 -648 591 -604Q654 -559 654 -475Q654 -421 629 -390Q605 -358 560 -342Q515 -327 454 -323L458 -329Q502 -328 542 -321Q581 -315 612 -299Q642 -283 659 -255Q677 -226 677 -181Q677 -121 647 -82Q617 -43 564 -23Q511 -2 442 0ZM192 -97H425Q490 -97 526 -119Q562 -142 562 -190Q562 -228 540 -245Q518 -263 483 -268Q449 -273 410 -273H192ZM192 -368H401Q466 -368 502 -390Q537 -413 537 -462Q537 -510 502 -531Q466 -551 409 -551H192Z"],
];

/** The image's size, and where things are in it, in its own pixels. */
const SHEET = { wide: 512, high: 136, em: 64, cell: 46, base: 52, wordEm: 100, wordAt: 8, wordBase: 126, reach: 8 } as const;

let made: DataTexture | undefined;

/** Distances to the outline of each number and letter, in one image. */
export function letters(): DataTexture {
  if (made !== undefined) return made;
  const { wide, high, em, cell, base, wordEm, wordAt, wordBase, reach } = SHEET;
  const canvas = document.createElement("canvas");
  Object.assign(canvas, { width: wide, height: high });
  const pen = canvas.getContext("2d", { willReadFrequently: true });
  const far = new Uint8Array(wide * high);
  if (pen !== null) {
    const put = (x: number, y: number, size: number, path: string) => {
      pen.setTransform(size / 1000, 0, 0, size / 1000, x, y);
      pen.fill(new Path2D(path));
    };
    for (const [k, [width, path]] of DIGITS.entries()) put(cell * (k + 0.5) - (width * em) / 2000, base, em, path);
    for (const [x, path] of WORD) put(wordAt + (x * wordEm) / 1000, wordBase, wordEm, path);
    const cover = pen.getImageData(0, 0, wide, high).data;
    // A pixel the outline crosses says by its cover how far away the outline is.
    const from = (inside: boolean) => {
      const grid = new Float64Array(wide * high);
      for (let k = 0; k < grid.length; k += 1) {
        const a = (cover[4 * k + 3] ?? 0) / 255;
        const c = inside ? 1 - a : a;
        grid[k] = c >= 1 ? 0 : c <= 0 ? 1e12 : Math.max(0, 0.5 - c) ** 2;
      }
      return spread(grid, wide, high);
    };
    const [out, in_] = [from(false), from(true)];
    for (let k = 0; k < far.length; k += 1) {
      const d = Math.sqrt(out[k] ?? 0) - Math.sqrt(in_[k] ?? 0);
      far[k] = Math.max(0, Math.min(255, Math.round(128 - (d / reach) * 127)));
    }
  }
  made = new DataTexture(far, wide, high, RedFormat);
  made.magFilter = LinearFilter;
  made.minFilter = LinearFilter;
  made.unpackAlignment = 1;
  made.needsUpdate = true;
  return made;
}

/** The squared distance from each pixel to the nearest one that holds 0 (Felzenszwalb and
 * Huttenlocher), one row and then one column at a time. */
export function spread(grid: Float64Array, wide: number, high: number): Float64Array {
  const line = (start: number, step: number, n: number) => {
    const f = Float64Array.from({ length: n }, (_, k) => grid[start + k * step] ?? 0);
    const at = new Int32Array(n);
    const edge = new Float64Array(n + 1);
    edge[0] = -Infinity;
    edge[1] = Infinity;
    let k = 0;
    const meet = (q: number, r: number) => ((f[q] ?? 0) - (f[r] ?? 0) + q * q - r * r) / (2 * (q - r));
    for (let q = 1; q < n; q += 1) {
      let s = meet(q, at[k] ?? 0);
      while (k > 0 && s <= (edge[k] ?? 0)) {
        k -= 1;
        s = meet(q, at[k] ?? 0);
      }
      k += 1;
      at[k] = q;
      edge[k] = s;
      edge[k + 1] = Infinity;
    }
    k = 0;
    for (let q = 0; q < n; q += 1) {
      while ((edge[k + 1] ?? Infinity) < q) k += 1;
      const r = at[k] ?? 0;
      grid[start + q * step] = (q - r) ** 2 + (f[r] ?? 0);
    }
  };
  for (let y = 0; y < high; y += 1) line(y * wide, 1, wide);
  for (let x = 0; x < wide; x += 1) line(x, wide, high);
  return grid;
}

const f = (value: number) => value.toFixed(4);

/** GLSL that prints: `lookPrint(at, px)` is how much ink and how much of the dot's orange a point
 * on the mat holds, where a pixel is `px` mm wide there. What is thinner than a pixel fades by its
 * share of it, so a far number turns grey and never flickers. */
export const PRINT_GLSL = `
  uniform sampler2D uLetters; uniform vec4 uField; uniform vec4 uPrint; uniform vec4 uMark; uniform float uEach;
  float lookFill(float d, float thin, float px) { return clamp(0.5 - d / px, 0.0, 1.0) * clamp(thin / px, 0.0, 1.0); }
  float lookStroke(float d, float wide, float px) { return (1.0 - smoothstep(wide * 0.5, wide * 0.5 + px, abs(d))) * clamp(wide / px, 0.0, 1.0); }
  float lookLetter(vec2 at, float mm, float thin, float px) {
    float d = (0.502 - texture2D(uLetters, at / vec2(${f(SHEET.wide)}, ${f(SHEET.high)})).r) * ${f((255 / 127) * SHEET.reach)} * mm;
    return lookFill(d, thin, px);
  }
  float lookNumber(vec2 at, float n, float high, float px) {
    float count = n < 9.5 ? 1.0 : n < 99.5 ? 2.0 : 3.0; float mm = high / ${f(0.703 * SHEET.em)};
    float x = at.x / (mm * ${f(0.61 * SHEET.em)}) + count * 0.5; float slot = floor(x);
    if (slot < 0.0 || slot >= count || abs(at.y) > high * 0.62) return 0.0;
    float digit = mod(floor(n / pow(10.0, count - 1.0 - slot) + 0.001), 10.0);
    return lookLetter(vec2(${f(SHEET.cell)} * (digit + 0.5) + (x - slot - 0.5) * ${f(0.61 * SHEET.em)}, ${f(SHEET.base)} - at.y / mm - ${f(0.703 * SHEET.em * 0.5)}), mm, high * 0.15, px);
  }
  float lookTick(float along, float off, float px) {
    float n = floor(along + 0.5); float reach = mod(n, 10.0) < 0.5 ? 2.6 : mod(n, 5.0) < 0.5 ? 1.9 : 1.2;
    return off < 0.0 ? 0.0 : lookStroke(along - n, 0.13, px) * (1.0 - smoothstep(reach, reach + px, off));
  }
  vec2 lookPrint(vec2 at, float px) {
    vec2 from = at - uField.xy; vec2 off = abs(from) - uField.zw; vec2 size = uField.zw * 2.0;
    vec2 p = vec2(from.x + uField.z, uField.w - from.y);
    float clear = uMark.w > 0.0 && uMark.w < 1.0 ? 128.0 * uMark.z : -1.0;
    float ink = 0.0; float high = uPrint.y; float around = uPrint.z;
    bool ns = off.y > 0.0 && off.x < 5.0 && (from.y > 0.0 || around > 0.5);
    bool ew = off.x > 0.0 && off.y < 5.0 && (from.x < 0.0 || around > 0.5);
    if (uPrint.x > 0.0) {
      if (ns && off.x < 0.07 && p.x > clear) ink = uPrint.x * lookTick(p.x, off.y, px);
      if (ew && off.y < 0.07 && p.y > clear) ink = max(ink, uPrint.x * lookTick(p.y, off.x, px));
    }
    if (high > 0.0) {
      float gap = (uPrint.x > 0.0 ? 3.4 : 1.6) + high * 0.5;
      float nx = floor(p.x / 10.0 / uEach + 0.5) * uEach; float ny = floor(p.y / 10.0 / uEach + 0.5) * uEach;
      if (ns && nx * 10.0 > clear - 0.5 && nx * 10.0 < size.x + 0.5) ink = max(ink, lookNumber(vec2(p.x - nx * 10.0, (off.y - gap) * -sign(from.y)), nx, high, px));
      if (ew && ny * 10.0 > clear - 0.5 && ny * 10.0 < size.y + 0.5) ink = max(ink, lookNumber(vec2((off.x - gap - high * 0.15) * sign(from.x), p.y - ny * 10.0), ny, high, px));
    }
    if (uPrint.w > 0.0) {
      vec2 q = vec2(p.x, size.y - p.y); float far = length(q);
      if (q.x > 0.0 && q.y > 0.0 && far < uPrint.w + 8.0) {
        float turn = degrees(atan(q.y, q.x)); float n = clamp(floor(turn / 15.0 + 0.5), 1.0, 5.0);
        vec2 way = vec2(cos(radians(n * 15.0)), sin(radians(n * 15.0)));
        ink = max(ink, 0.7 * lookStroke(q.x * way.y - q.y * way.x, 0.16, px) * step(10.0, far) * step(far, uPrint.w));
        ink = max(ink, 0.7 * lookStroke(far - uPrint.w, 0.16, px));
        float one = floor(turn + 0.5); ink = max(ink, 0.7 * lookStroke(radians(turn - one) * far, 0.12, px) * step(uPrint.w - (mod(one, 5.0) < 0.5 ? 2.2 : 1.2), far) * step(far, uPrint.w));
        vec2 to = q - way * (uPrint.w + 3.6); ink = max(ink, lookNumber(vec2(to.x, -to.y), n * 15.0, 2.0, px));
      }
    }
    float orange = 0.0;
    if (uMark.w > 0.0) {
      vec2 m = (at - uMark.xy) / uMark.z; float unit = px / uMark.z;
      if (abs(m.y) < 130.0 && m.x > -130.0 && m.x < 1400.0) {
        ink = max(ink, lookFill(abs(length(m) - 100.0) - 16.0, 32.0, unit));
        orange = lookFill(length(m - vec2(61.6, -78.8)) - 32.0, 64.0, unit);
        if (uMark.w > 1.5 && m.x > 150.0 && abs(m.y) < 102.0) {
          float per = ${f((1119 / 320) * (SHEET.wordEm / 1000))};
          ink = max(ink, lookLetter(vec2(${f(SHEET.wordAt)} + (m.x + 160.0) * per - ${f((1085 * SHEET.wordEm) / 1000)}, ${f(SHEET.wordBase)} + (m.y - ${f(((884.5 - 559.5) * 320) / 1119)}) * per), 1.0 / per, 30.0, unit));
        }
      }
    }
    return vec2(ink, orange);
  }
`;

/** How wide a mark is beside its ring's outer size: the ring alone, and the whole word. */
export const MARK_WIDE = { ring: 1, word: ((5125 - 154) / 1119) * (320 / 232) } as const;
/** The ring's outer size in units of the mark's own drawing. */
export const MARK_UNITS = 232;
