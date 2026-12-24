import { useEffect, useRef } from "react";
import { shovel } from "./festive/bank";
import { lights } from "./festive/lights";
import { snow } from "./festive/snow";
import type { Paint, Scene } from "./festive/sprite";
import { still, useMelt, useSeason } from "./season";
import { useUi } from "./store";
import { useSettings } from "./useSettings";

/** Smooth: the nearest snow moves 21 px a second, so under one pixel a frame. */
const STEP_MS = 33;
/** The lights are slow, so a third of the frames will do. */
const LIGHTS_EVERY = 3;
/** Seconds of snowfall so far. Outside the component, so the snow falls on across an unlock. */
let clock = 40;

/** A box that snow lies on, or something with one in it. */
const lies = (n: Node) =>
  n instanceof Element && (n.matches(".glass-panel") || !!n.querySelector(".glass-panel"));

/** Lays the scene out for the canvas as it is now: its size, the screen, the UI scale and the theme. */
const setUp = (canvas: HTMLCanvasElement, scene: Scene, melt: number): Paint | undefined => {
  const { clientWidth: w, clientHeight: h } = canvas;
  const ctx = w ? canvas.getContext("2d") : null;
  if (!ctx) return;
  const root = document.documentElement;
  const unit = parseFloat(getComputedStyle(root).fontSize) / 16;
  canvas.width = Math.round(w * devicePixelRatio);
  canvas.height = Math.round(h * devicePixelRatio);
  const light = root.dataset.theme === "light";
  return scene(ctx, w / unit, h / unit, devicePixelRatio * unit, light, still(), melt);
};

/** Christmas look: snow behind the panels and on top of them, string lights in front. christmas.css
 * places both canvases, and hides them without :root[data-christmas]. */
export function Festive() {
  const back = useRef<HTMLCanvasElement>(null);
  const front = useRef<HTMLCanvasElement>(null);
  const melt = useMelt();
  const { gliding } = useSeason();
  const last = useRef(7 / 8); // what is still there fades out as it was
  if (melt < 1) last.current = melt;
  const left = last.current;
  const snowing = useSettings((s) => s.ui.snow).data !== false; // off: christmas.css fades it out
  // a remote session covers the page: its picture needs the frames, and would cut the bulbs in half
  const on = !useUi((u) => u.remoteOpen) && (melt < 1 || gliding);
  // Drawn 30 times a second from a timer, and only while the window has focus. Nearly all of the
  // cost is the frame itself, whatever is on it, so a running CSS animation or requestAnimationFrame
  // (a frame per screen refresh, 165 a second here) costs many times as much.
  useEffect(() => {
    if (!on) return;
    let timer: number | undefined;
    let soon: number | undefined;
    let paintSnow: Paint | undefined;
    let paintLights: Paint | undefined;
    let ratio = 0;
    let step = 0;
    const stop = () => {
      window.clearInterval(timer);
      timer = undefined;
    };
    const run = () => {
      stop();
      if (!document.hasFocus() || document.hidden || still()) return;
      let last = performance.now();
      timer = window.setInterval(
        () => {
          if (ratio !== devicePixelRatio) fit(); // moved to another screen
          // real time, so a late frame does not slow the snow down
          const now = performance.now();
          clock += Math.min(now - last, 200) / 1000;
          last = now;
          paintSnow?.(clock);
          if (!snowing || step++ % LIGHTS_EVERY === 0) paintLights?.(clock);
        },
        STEP_MS * (snowing ? 1 : LIGHTS_EVERY),
      );
    };
    /** Also draws while stopped: a resize empties a canvas, and with reduced motion this is it. */
    const fit = () => {
      ratio = devicePixelRatio;
      paintSnow = snowing ? setUp(back.current!, snow, left) : undefined;
      paintLights = setUp(front.current!, lights, left);
      paintSnow?.(clock);
      paintLights?.(clock);
      run();
    };
    /** Without frames (reduced motion, another window in front) the picture is drawn again when
     * something changed it. `after`: snow on a new box fades in, so it takes a second look. */
    const redraw = (after = false) => {
      if (timer || soon || document.hidden) return;
      soon = window.setTimeout(
        () => {
          soon = undefined;
          paintSnow?.(clock);
          if (!after && !still()) redraw(true);
        },
        after ? 250 : STEP_MS,
      );
    };
    const shown = () => {
      run();
      redraw(); // what changed while it was hidden
    };
    const move = (e: PointerEvent) => shovel(e) && redraw();
    // another page has other boxes, and a bar at the bottom comes and goes
    const boxes = new MutationObserver((all) => {
      if (still() || all.some((m) => [...m.addedNodes, ...m.removedNodes].some(lies))) redraw();
    });
    if (snowing) {
      window.addEventListener("pointermove", move, { passive: true });
      boxes.observe(back.current!.parentElement!, { childList: true, subtree: true });
    }
    let resized: number | undefined;
    // calls once at the start too. While a window edge is dragged the picture stretches along and is
    // laid out again ten times a second: every frame was more than macOS could draw
    const size = new ResizeObserver(() => {
      if (!paintLights) return fit();
      resized ??= window.setTimeout(() => {
        resized = undefined;
        fit();
      }, 100);
    });
    size.observe(back.current!);
    size.observe(front.current!); // grows with the UI scale
    const look = new MutationObserver(fit);
    look.observe(document.documentElement, {
      attributeFilter: ["data-theme", "data-reduced-motion"],
    });
    const os = matchMedia("(prefers-reduced-motion: reduce)");
    os.addEventListener("change", fit);
    window.addEventListener("focus", run);
    window.addEventListener("blur", stop);
    document.addEventListener("visibilitychange", shown);
    return () => {
      stop();
      clearTimeout(soon);
      clearTimeout(resized);
      window.removeEventListener("pointermove", move);
      boxes.disconnect();
      size.disconnect();
      look.disconnect();
      os.removeEventListener("change", fit);
      window.removeEventListener("focus", run);
      window.removeEventListener("blur", stop);
      document.removeEventListener("visibilitychange", shown);
    };
  }, [on, snowing, left]);
  if (!on) return null;
  return (
    <>
      <canvas ref={back} className="snow" aria-hidden />
      <canvas ref={front} className="lights" aria-hidden />
    </>
  );
}
