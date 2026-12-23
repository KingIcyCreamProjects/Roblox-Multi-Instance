import "@testing-library/jest-dom/vitest";

// jsdom lacks ResizeObserver and matchMedia.
window.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
// jsdom has no canvas and says so on every call; the app draws nothing without a context
HTMLCanvasElement.prototype.getContext = () => null;
window.matchMedia ??= ((query: string) => ({
  matches: false,
  media: query,
  addEventListener() {},
  removeEventListener() {},
})) as unknown as typeof window.matchMedia;

// Pages warm up in the background: a test file must not end while one still loads.
afterAll(() => vi.dynamicImportSettled());
