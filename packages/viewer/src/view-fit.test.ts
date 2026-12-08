import { PerspectiveCamera, Vector3 } from "three";
import { expect, test } from "vitest";
import { bestFit, clip, easeFit, FIT_MARGIN, fitInto, freeRooms, MIN_SCALE, NO_FIT, viewOffset } from "./view-fit";

const CANVAS = { x: 0, y: 0, width: 1200, height: 700 };

test("a board already in the free room stays where it is", () => {
  expect(fitInto(CANVAS, { x: 100, y: 100, width: 300, height: 200 }, { x: 0, y: 0, width: 800, height: 700 })).toEqual(NO_FIT);
});

test("a board under a right rail slides into the free middle, at full size when it fits", () => {
  const fit = fitInto(CANVAS, { x: 400, y: 250, width: 400, height: 200 }, { x: 0, y: 0, width: 800, height: 700 });
  expect(fit.scale).toBe(1);
  // Its middle, canvas x 600, lands on the free room's middle, x 400.
  expect(fit.scale * 600 - fit.x).toBeCloseTo(400);
  expect(fit.scale * 350 - fit.y).toBeCloseTo(350);
});

test("a board wider than the room between two rails shrinks to fit it, and no further than the least scale", () => {
  const free = { x: 380, y: 0, width: 440, height: 700 };
  const fit = fitInto(CANVAS, { x: 200, y: 200, width: 800, height: 300 }, free);
  expect(fit.scale).toBeCloseTo((440 - 2 * FIT_MARGIN) / 800);
  expect(fit.scale * 600 - fit.x).toBeCloseTo(600);
  expect(fitInto(CANVAS, { x: 0, y: 0, width: 1200, height: 700 }, { x: 500, y: 0, width: 120, height: 700 }).scale).toBe(MIN_SCALE);
});

test("a board zoomed past the canvas fits what shows of it, not the whole board", () => {
  const fit = fitInto(CANVAS, { x: -2000, y: -2000, width: 5000, height: 5000 }, { x: 0, y: 0, width: 600, height: 700 });
  expect(fit.scale).toBeCloseTo((600 - 2 * FIT_MARGIN) / 1200);
  expect(clip({ x: -10, y: 0, width: 20, height: 5 }, CANVAS)).toEqual({ x: 0, y: 0, width: 10, height: 5 });
  expect(clip({ x: 2000, y: 0, width: 20, height: 5 }, CANVAS)).toBeNull();
});

test("easing lands on the fit", () => {
  let now = NO_FIT;
  const to = { scale: 0.6, x: 120, y: -40 };
  for (let k = 0; k < 80; k += 1) now = easeFit(now, to);
  expect(now).toEqual(to);
});

test("the view offset draws a canvas point where the fit says, so a pointer picks what it is over", () => {
  const fit = { scale: 0.7, x: 150, y: -30 };
  const plain = new PerspectiveCamera(40, CANVAS.width / CANVAS.height, 1, 1000);
  const shifted = plain.clone();
  shifted.setViewOffset(...viewOffset(fit, CANVAS.width, CANVAS.height));
  for (const camera of [plain, shifted]) {
    camera.position.set(0, 0, 100);
    camera.updateMatrixWorld();
    camera.updateProjectionMatrix();
  }
  const point = new Vector3(12, -7, 0);
  const pixel = (camera: PerspectiveCamera) => {
    const ndc = point.clone().project(camera);
    return [((ndc.x + 1) / 2) * CANVAS.width, ((1 - ndc.y) / 2) * CANVAS.height];
  };
  const [u, v] = pixel(plain) as [number, number];
  const [x, y] = pixel(shifted) as [number, number];
  expect(x).toBeCloseTo(fit.scale * u - fit.x);
  expect(y).toBeCloseTo(fit.scale * v - fit.y);
});

test("a short card leaves room above or below it as well as beside it", () => {
  const area = { x: 0, y: 0, width: 1200, height: 640 };
  // Serial at the bottom left, the Part card at the top right.
  const serial = { x: 12, y: 540, width: 380, height: 90 };
  const part = { x: 808, y: 12, width: 380, height: 100 };
  const rooms = freeRooms(area, [serial, part]);
  expect(rooms).toContainEqual({ x: 392, y: 0, width: 416, height: 640 });
  expect(rooms).toContainEqual({ x: 0, y: 112, width: 1200, height: 428 });
  for (const room of rooms) for (const card of [serial, part]) expect(clip(room, card)).toBeNull();
  expect(freeRooms(area, [])).toEqual([area]);
});

test("the best fit shows the board largest, in the band between the cards rather than the column", () => {
  const area = { x: 0, y: 0, width: 1200, height: 640 };
  const rooms = freeRooms(area, [{ x: 12, y: 540, width: 380, height: 90 }, { x: 808, y: 12, width: 380, height: 100 }]);
  // Under the Part card, and too wide for the column between the rails at full size.
  const board = { x: 300, y: 60, width: 800, height: 300 };
  const fit = bestFit(CANVAS, board, rooms);
  expect(fit.scale).toBe(1);
  // Its middle lands on the band's middle.
  expect(fit.scale * 700 - fit.x).toBeCloseTo(600);
  expect(fit.scale * 210 - fit.y).toBeCloseTo(112 + 428 / 2);
  // A board that already fits a room stays put.
  expect(bestFit(CANVAS, { x: 450, y: 200, width: 300, height: 200 }, rooms)).toEqual(NO_FIT);
});

test("a fit that still shows the board in a room stays, so a card that grows beside the board leaves it be", () => {
  const area = { x: 0, y: 0, width: 1200, height: 640 };
  const board = { x: 300, y: 60, width: 800, height: 300 };
  const short = freeRooms(area, [{ x: 12, y: 540, width: 380, height: 90 }, { x: 808, y: 12, width: 380, height: 100 }]);
  const fit = bestFit(CANVAS, board, short);
  // The Serial card grows 20 px up, and the board, now 476 px down, still clears it.
  const taller = freeRooms(area, [{ x: 12, y: 520, width: 380, height: 110 }, { x: 808, y: 12, width: 380, height: 100 }]);
  expect(bestFit(CANVAS, board, taller, fit)).toBe(fit);
  // 60 px up it would cover the board, which moves.
  const tallest = freeRooms(area, [{ x: 12, y: 480, width: 380, height: 150 }, { x: 808, y: 12, width: 380, height: 100 }]);
  expect(bestFit(CANVAS, board, tallest, fit)).not.toBe(fit);
  // With every card closed the board goes back to where the camera drew it.
  expect(bestFit(CANVAS, board, [area], fit)).toEqual(NO_FIT);
});
