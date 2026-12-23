/** Scroll motion. A row or card that scrolls into view glides the last bit into place, from the edge
 * it came in at (index.css, `[data-flow]`). Give one element `ref={flow}`, or a box whose children
 * each move `ref={flowKids}`. What is in view when a page opens just stands there. */
const seen =
  typeof IntersectionObserver === "undefined"
    ? undefined
    : new IntersectionObserver((entries) => {
        let n = 0; // several at once follow each other
        for (const { target, isIntersecting, boundingClientRect: r } of entries) {
          const el = target as HTMLElement;
          if (!isIntersecting) {
            const aside = r.right <= 0 || r.left >= innerWidth; // a strip that scrolls sideways
            el.dataset.out = aside ? "side" : r.top < innerHeight / 2 ? "up" : "down";
          } else if (el.dataset.out) {
            el.style.setProperty("--wait", `${Math.min(n++, 5) * 40}ms`);
            delete el.dataset.out;
          }
        }
      });

export const flow = (el: HTMLElement | null) => {
  if (!el || !seen) return;
  el.dataset.flow = "";
  seen.observe(el); // again for the same element: does nothing
};
/** Write it inline, `ref={(el) => flowKids(el)}`, where children come and go: it then runs again. */
export const flowKids = (el: HTMLElement | null) => {
  for (const kid of el?.children ?? []) flow(kid as HTMLElement);
};

/** A list on the move has `data-scrolling`: the hover highlight waits until it rests (index.css).
 * It used to ride off with its row and then jump back under the pointer. Half a screen in under 80 ms
 * makes it `data-fast` as well: rows then just stand there, or a long list would fly by empty. */
const moving = new WeakMap<Element, { top: number; at: number; rest?: number }>();
document.addEventListener(
  "scroll",
  ({ target: el }) => {
    if (!(el instanceof HTMLElement)) return;
    const m = moving.get(el) ?? { top: 0, at: 0 };
    moving.set(el, m);
    const far = Math.abs(el.scrollTop - m.top) > el.clientHeight / 2;
    const now = performance.now();
    if (far || now - m.at > 80) {
      el.toggleAttribute("data-fast", far);
      m.top = el.scrollTop;
      m.at = now;
    }
    el.dataset.scrolling = "";
    clearTimeout(m.rest);
    m.rest = window.setTimeout(() => {
      m.top = el.scrollTop;
      delete el.dataset.scrolling;
      delete el.dataset.fast;
    }, 120);
  },
  { capture: true, passive: true },
);
