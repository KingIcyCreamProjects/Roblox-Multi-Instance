import clsx from "clsx";
import { useCallback, useLayoutEffect, useRef } from "react";

/** What can be picked: tabs, segments and menu entries by their role, any other row by `data-hov`. */
const ITEM = "[data-hov], [role=tab], [role=radio], [role=option], [role^=menuitem]";
/** The chosen item, however its control says so. */
const CHOSEN =
  ":is([aria-current], [aria-selected=true], [aria-checked=true], [aria-pressed=true], [data-picked])";
const OFF = ":is(:disabled, [aria-disabled=true], [data-disabled])";

/** Moves a block behind `item`: it slides there, or appears in place when it was hidden. */
function put(el: HTMLElement, box: HTMLElement, item: HTMLElement | null | undefined) {
  if (!item?.offsetWidth) {
    // nothing to mark, or the page is hidden
    delete el.dataset.placed;
    el.style.opacity = "0";
    return;
  }
  let x = 0;
  let y = 0;
  // offsets, not rects: a row that is still gliding in counts as already there
  for (let n: Element | null = item; n instanceof HTMLElement && n !== box; n = n.offsetParent) {
    x += n.offsetLeft;
    // a virtual row's own `top`: where it is heading while a group folds
    y += parseFloat(n.style.top) || n.offsetTop;
  }
  el.style.opacity = "";
  el.style.width = `${item.offsetWidth}px`;
  el.style.height = `${item.offsetHeight}px`;
  el.style.borderRadius = getComputedStyle(item).borderRadius;
  el.style.transform = `translate(${x}px, ${y}px)`;
  requestAnimationFrame(() => el.style.opacity || (el.dataset.placed = ""));
}

/** The highlight of a tab row, list or menu: one block behind the chosen item and a fainter one behind
 * the item under the pointer (in a menu: the focused one), both sliding from item to item. The first
 * child of the box that holds the items. Measured, not a Motion layout node: that would pull domMax
 * into cold boot. `hoverOnly`: where several items can be chosen, each draws its own `pill-soft`. */
export function Glider({
  className = "pill",
  on = CHOSEN,
  hoverOnly,
}: {
  className?: string;
  /** another selector for the chosen item */
  on?: string;
  hoverOnly?: boolean;
}) {
  const chosen = useRef<HTMLSpanElement>(null);
  const over = useRef<HTMLSpanElement>(null);
  const at = useRef<HTMLElement | null>(null); // the item under the pointer
  const place = useCallback(() => {
    const box = over.current!.parentElement!;
    const own = (el: HTMLElement) => el.closest("[data-glide]") === box;
    if (chosen.current)
      put(
        chosen.current,
        box,
        [...box.querySelectorAll<HTMLElement>(ITEM)].find((el) => el.matches(on) && own(el)),
      );
    const el = at.current;
    put(over.current!, box, el?.isConnected && !el.matches(`${on}, ${OFF}`) ? el : null);
  }, [on]);
  useLayoutEffect(() => void (over.current!.parentElement!.dataset.glide = ""), []);
  useLayoutEffect(place); // the parent rendered: another item may be chosen
  useLayoutEffect(() => {
    const box = over.current!.parentElement!;
    const menu = box.getAttribute("role") === "menu";
    let gone = 0;
    const move = (e: Event) => {
      clearTimeout(gone);
      const hit = (e.target as Element).closest<HTMLElement>(ITEM);
      // an open submenu holds the focus: its entry stays marked
      const item =
        hit?.closest("[data-glide]") === box
          ? hit
          : menu && box.querySelector<HTMLElement>("[data-state=open]");
      if (item === at.current) return;
      if (!item) {
        // the gap between two items is not worth a blink
        gone = window.setTimeout(leave, 60);
        return;
      }
      if (box.closest("[data-scrolling]")) delete over.current!.dataset.placed;
      at.current = item;
      place();
    };
    const leave = () => {
      clearTimeout(gone);
      at.current = null;
      place();
    };
    const enter = menu ? "focusin" : "pointerover";
    box.addEventListener(enter, move);
    if (!menu) box.addEventListener("pointerleave", leave);
    // labels collapsing to icons, the UI scale, the font swap
    const size = new ResizeObserver(place);
    size.observe(box);
    return () => {
      clearTimeout(gone);
      box.removeEventListener(enter, move);
      box.removeEventListener("pointerleave", leave);
      size.disconnect();
    };
  }, [place]);
  return (
    <>
      {!hoverOnly && <span ref={chosen} aria-hidden className={clsx("glider", className)} />}
      <span ref={over} aria-hidden className="glide-over" style={{ opacity: 0 }} />
    </>
  );
}
