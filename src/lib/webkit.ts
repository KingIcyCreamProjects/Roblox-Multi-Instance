import { useDeferredValue, useEffect, useState } from "react";

/* WebKit (macOS, Linux) starts the clock of an animation when it is created, not with its first frame
   on screen like Chromium. A page or sheet takes 40 ms and more to build, and by then ease-out has
   done most of its way: it snaps into place instead of gliding. */
export const webkit = /AppleWebKit(?!.*(Chrome|jsdom))/.test(navigator.userAgent);

/** Holds every new CSS animation and transition at its start until the frame it begins with is out.
 * After a DOM change only: a hover is quick to draw. */
export function holdAnimations() {
  const seen = new WeakSet<Animation>();
  let queued = false;
  const hold = () => {
    queued = false;
    const fresh = document.getAnimations().filter((a) => {
      if (seen.has(a)) return false;
      seen.add(a);
      // not the scroll-driven ones, and not those a script made: it keeps their time itself
      const css = a instanceof CSSAnimation || a instanceof CSSTransition;
      return css && a.timeline === document.timeline && a.playState === "running";
    });
    if (!fresh.length) return;
    for (const a of fresh) {
      a.pause();
      a.currentTime = 0; // building the page has used some up already
    }
    // a paused one only: `play` would bring back one that was cancelled meanwhile
    requestAnimationFrame(() => fresh.forEach((a) => a.playState === "paused" && a.play()));
  };
  new MutationObserver(() => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(hold);
  }).observe(document.documentElement, { subtree: true, childList: true, attributes: true });
  // a hover on its way without a DOM change must not start over at the next one
  document.addEventListener("transitionrun", ({ target }) => {
    if (queued) return;
    for (const a of (target as Element).getAnimations({ subtree: true })) seen.add(a);
  });
}

/** `useDeferredValue`, and in WebKit three frames later: a highlight that slides to the clicked tab only
 * shows there once drawing the page behind the tab is out of its way. */
export function useSettled<T>(value: T): T {
  const [late, setLate] = useState(value);
  useEffect(() => {
    if (!webkit) return;
    const timer = setTimeout(() => setLate(value), 50);
    return () => clearTimeout(timer);
  }, [value]);
  return useDeferredValue(webkit ? late : value);
}
