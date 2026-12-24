import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render } from "@testing-library/react";
import { Festive } from "./Festive";
import { useUi } from "./store";

const paint = vi.hoisted(() => vi.fn());
vi.mock("./festive/snow", () => ({ snow: () => paint }));
const near = vi.hoisted(() => vi.fn());
vi.mock("./festive/bank", () => ({ shovel: near }));
const paintLights = vi.hoisted(() => vi.fn());
vi.mock("./festive/lights", () => ({ lights: () => paintLights }));

const setup = (christmas: string, snow = true) => {
  const qc = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  qc.setQueryData(["settings"], { ui: { christmas, snow } });
  const { container } = render(
    <QueryClientProvider client={qc}>
      <Festive />
    </QueryClientProvider>,
  );
  return container;
};
/** Frames drawn in the next second. */
const frames = () => {
  paint.mockClear();
  vi.advanceTimersByTime(1000);
  return paint.mock.calls.length;
};

let focus: ReturnType<typeof vi.spyOn>;
beforeEach(() => {
  vi.useFakeTimers();
  paint.mockClear();
  focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  // jsdom has no layout and no canvas
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1280);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({} as never);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private called = false;
      constructor(private call: () => void) {}
      observe() {
        // like the real one: all that is observed, in one call
        if (!this.called) this.call();
        this.called = true;
      }
      disconnect() {}
    },
  );
});
afterEach(() => {
  delete document.documentElement.dataset.reducedMotion;
  act(() => useUi.setState({ remoteOpen: false }));
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

test("the snow moves only while the window has focus and is on screen", () => {
  setup("always");
  expect(paint).toHaveBeenCalled(); // drawn at once, not on the first step
  expect(frames()).toBe(30);
  const [first, second] = paint.mock.calls as [number][];
  expect(second![0]).toBeGreaterThan(first![0]);

  focus.mockReturnValue(false);
  window.dispatchEvent(new Event("blur"));
  expect(frames()).toBe(0);

  focus.mockReturnValue(true);
  window.dispatchEvent(new Event("focus"));
  expect(frames()).toBe(30);

  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  expect(frames()).toBe(0);
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event("visibilitychange"));
  expect(frames()).toBe(30);
});

test("with the snow off only the lights move, on a third of the frames", () => {
  setup("always", false);
  expect(frames()).toBe(0);
  paintLights.mockClear();
  vi.advanceTimersByTime(990);
  expect(paintLights).toHaveBeenCalledTimes(10);
});

test("a window that opens in the background stays still", () => {
  focus.mockReturnValue(false);
  setup("always");
  expect(paint).toHaveBeenCalled();
  expect(frames()).toBe(0);
});

test("behind another window a bar that comes or goes gets its snow", async () => {
  focus.mockReturnValue(false);
  const page = setup("always");
  expect(frames()).toBe(0);
  const add = async (cls: string) => {
    const el = page.appendChild(document.createElement("div"));
    el.className = cls;
    await Promise.resolve(); // the observer
    return el;
  };
  await add("text");
  expect(frames()).toBe(0);
  const bar = await add("glass-panel");
  expect(frames()).toBe(2); // there, and again once it has faded in
  bar.remove();
  await Promise.resolve();
  expect(frames()).toBe(2);
});

test("reduced motion gets one still picture", () => {
  document.documentElement.dataset.reducedMotion = "on";
  setup("always");
  expect(paint).toHaveBeenCalled();
  window.dispatchEvent(new Event("focus"));
  expect(frames()).toBe(0);
});

test("reduced motion draws again only where the cursor meets snow", async () => {
  document.documentElement.dataset.reducedMotion = "on";
  near.mockReturnValue(false);
  setup("always");
  const move = () => window.dispatchEvent(new Event("pointermove"));
  move();
  expect(frames()).toBe(0);
  near.mockReturnValue(true);
  move();
  move();
  expect(frames()).toBe(1);
});

test("nothing is there with Christmas off or under a remote session", () => {
  expect(setup("never")).toBeEmptyDOMElement();
  expect(paint).not.toHaveBeenCalled();
  expect(frames()).toBe(0);

  const box = setup("always");
  expect(box).not.toBeEmptyDOMElement();
  act(() => useUi.setState({ remoteOpen: true }));
  expect(box).toBeEmptyDOMElement();
  expect(frames()).toBe(0);
});
