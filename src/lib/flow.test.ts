type Seen = { target: Element; isIntersecting: boolean; boundingClientRect: Partial<DOMRect> };

let tell: (seen: Seen[]) => void;
let watched: Element[];
let flow: typeof import("./flow").flow;
let flowKids: typeof import("./flow").flowKids;

beforeEach(async () => {
  watched = [];
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(cb: typeof tell) {
        tell = cb;
      }
      observe(el: Element) {
        watched.push(el);
      }
    },
  );
  vi.resetModules();
  ({ flow, flowKids } = await import("./flow"));
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

/** One report about `el`: where its box is, in jsdom's 1024 x 768 window. */
const report = (el: Element, isIntersecting: boolean, top = 0, left = 0): Seen => ({
  target: el,
  isIntersecting,
  boundingClientRect: { top, left, right: left + 100, bottom: top + 40 },
});

test("a row waits behind the edge it left by, and comes in once it is in view", () => {
  const row = document.createElement("div");
  flow(row);
  expect(watched).toEqual([row]);
  tell([report(row, true)]);
  expect(row).not.toHaveAttribute("data-out"); // in view when the page opened: just stands there

  tell([report(row, false, 900)]);
  expect(row).toHaveAttribute("data-out", "down");
  tell([report(row, true, 700)]);
  expect(row).not.toHaveAttribute("data-out");
  tell([report(row, false, -50)]);
  expect(row).toHaveAttribute("data-out", "up");
  tell([report(row, false, 300, 1100)]);
  expect(row).toHaveAttribute("data-out", "side");
});

test("rows that come in together follow each other", () => {
  const box = document.createElement("section");
  box.append(...[0, 1, 2].map(() => document.createElement("p")));
  flowKids(box);
  const rows = [...box.children] as HTMLElement[];
  tell(rows.map((r) => report(r, false, 900)));
  tell(rows.map((r) => report(r, true, 700)));
  expect(rows.map((r) => r.style.getPropertyValue("--wait"))).toEqual(["0ms", "40ms", "80ms"]);
});

test("a list says when it moves, and when it flies", () => {
  vi.useFakeTimers();
  const list = document.body.appendChild(document.createElement("div"));
  Object.defineProperty(list, "clientHeight", { value: 600 });
  const to = (top: number) => {
    list.scrollTop = top;
    list.dispatchEvent(new Event("scroll"));
  };
  to(100);
  expect(list).toHaveAttribute("data-scrolling");
  expect(list).not.toHaveAttribute("data-fast");
  to(900);
  expect(list).toHaveAttribute("data-fast");
  vi.advanceTimersByTime(121);
  expect(list).not.toHaveAttribute("data-scrolling");
  expect(list).not.toHaveAttribute("data-fast");
  to(960); // the next one counts from where it came to rest
  expect(list).not.toHaveAttribute("data-fast");
  list.remove();
});
