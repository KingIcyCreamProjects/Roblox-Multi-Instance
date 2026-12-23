import { fallen, lay, push } from "./bank";

const sum = (h: Float32Array) => h.reduce((a, b) => a + b, 0);
const full = (width = 600, radius = 20) => {
  const b = lay(width, radius);
  b.h.set(b.rest.map((r) => r * 10));
  return b;
};

test("snow lies on the flat of a box, not on its round ends", () => {
  const { rest, drop } = lay(600, 20);
  expect([rest[0], rest.at(-1), drop[0], drop[100]]).toEqual([0, 0, 20, 0]);
  expect(Math.min(...rest.slice(12, -12))).toBeGreaterThan(0.3);
});

test("the shovel clears its way and pushes a heap along that holds only so much", () => {
  const b = full();
  const before = sum(b.h);
  let over = 0;
  for (let i = 50; i < 120; i++) over += push(b, i, 1);
  expect(Math.max(...b.h.slice(50, 120))).toBe(0);
  expect(Math.max(...b.h.slice(120, 140))).toBeGreaterThan(14); // the heap, higher than the snow
  expect(Math.max(...b.h)).toBeLessThanOrEqual(16.01);
  expect(over).toBeGreaterThan(100);
  expect(sum(b.h) + over).toBeCloseTo(before, 0); // nothing vanishes on the way
});

test("pushed to the end, everything falls off", () => {
  for (const dir of [1, -1] as const) {
    const b = full();
    const last = b.h.length - 1;
    for (let i = 0; i <= last; i++) push(b, dir > 0 ? i : last - i, dir);
    expect(sum(b.h)).toBe(0);
  }
});

test("snow gets deeper for two hours of an open app, and thin again the next day", () => {
  const at = (h: number, day = 23) => fallen(new Date(2026, 11, day, h));
  expect(at(9)).toBe(0);
  expect(at(10)).toBeCloseTo(0.5);
  expect(at(12)).toBe(1);
  expect(localStorage.getItem("rmi.snowfall")).toBe("Wed Dec 23 2026|10800000"); // kept for a restart
  expect(at(0, 24)).toBe(0);
  expect(at(1, 24)).toBeCloseTo(0.5);
});
