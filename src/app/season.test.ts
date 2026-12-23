import { act, renderHook } from "@testing-library/react";
import { glide, melted, useSeason } from "./season";

test("the Christmas look: whole from December 1 to January 24, then an eighth less a day", () => {
  const on = (month: number, day: number, h = 12) =>
    melted("auto", new Date(2027, month - 1, day, h));
  expect(on(11, 30, 23)).toBe(1);
  expect(on(12, 1, 0)).toBe(0);
  expect(on(1, 24, 23)).toBe(0);
  expect(on(1, 25, 0)).toBe(1 / 8);
  expect(on(1, 31, 23)).toBe(7 / 8);
  expect(on(2, 1, 0)).toBe(1);
  expect(melted(undefined, new Date(2026, 11, 24))).toBe(0); // settings not loaded yet
});

test("switched on by hand it is whole on any day, off it is gone", () => {
  for (const day of [new Date(2027, 0, 31), new Date(2027, 6, 1)]) {
    expect(melted("always", day)).toBe(0);
    expect(melted("never", day)).toBe(1);
  }
});

test("the change glides for a second, and jumps with reduced motion", () => {
  vi.useFakeTimers();
  const root = document.documentElement;
  const { result } = renderHook(() => useSeason());
  act(glide);
  expect(root).toHaveAttribute("data-glide");
  expect(result.current.gliding).toBe(true);
  act(() => vi.advanceTimersByTime(1000));
  expect(root).not.toHaveAttribute("data-glide");
  expect(result.current.gliding).toBe(false);
  root.dataset.reducedMotion = "on";
  act(glide);
  expect(root).not.toHaveAttribute("data-glide");
  delete root.dataset.reducedMotion;
  vi.useRealTimers();
});
