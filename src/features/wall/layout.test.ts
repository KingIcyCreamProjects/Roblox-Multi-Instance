import { holes, layout, shape } from "./layout";

test("tiles are as big as they can be, never overlap and never leave the box", () => {
  for (const [w, h] of [
    [1232, 640],
    [900, 420],
    [500, 900],
  ] as const)
    for (let n = 1; n <= 24; n++) {
      const all = layout(n, w, h, 16 / 9, 12);
      expect(all).toHaveLength(n);
      for (const [i, a] of all.entries()) {
        expect(a.x >= 0 && a.y >= 0 && a.x + a.w <= w && a.y + a.h <= h).toBe(true);
        for (const b of all.slice(i + 1))
          expect(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y).toBe(
            true,
          );
      }
    }
  // six in a wide window: three beside each other
  const six = layout(6, 1232, 640, 16 / 9, 12);
  expect(new Set(six.map((t) => t.y)).size).toBe(2);
  // five: the short row stands in the middle
  const five = layout(5, 1232, 640, 16 / 9, 12);
  expect(five[3]!.x - 0).toBe(1232 - (five[4]!.x + five[4]!.w));
});

test("no room and no clients are no tiles", () => {
  expect(layout(0, 800, 600, 1.5, 12)).toEqual([]);
  expect(layout(9, 10, 10, 1.5, 12)).toEqual([]);
});

test("the shape is the one most clients have; a client without a size does not count", () => {
  const s = (width: number, height: number) => ({ width, height });
  expect(shape([s(800, 600), s(0, 0), s(1600, 900), s(800, 600)])).toBeCloseTo(4 / 3);
  expect(shape([s(100, 4000)])).toBe(1);
  expect(shape([])).toBeCloseTo(16 / 9);
});

test("every hole is its own closed shape", () => {
  const p = holes(100, 50, [{ x: 10, y: 10, w: 30, h: 20 }], 4);
  expect(p).toBe(
    "M0 0h100v50h-100zM14 10h22a4 4 0 0 1 4 4v12a4 4 0 0 1 -4 4h-22a4 4 0 0 1 -4 -4v-12a4 4 0 0 1 4 -4z",
  );
});
