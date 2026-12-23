import { useEffect, useRef } from "react";
import { lights } from "./festive/lights";
import { snow } from "./festive/snow";
import type { Paint, Scene } from "./festive/sprite";
import { useUi } from "./store";
import { useSettings } from "./useSettings";

/** `ui.christmas`: "auto" = December and January. */
export const isChristmas = (mode: string | undefined, now = new Date()) =>
  mode === "always" || (mode !== "never" && [11, 0].includes(now.getMonth()));

/** Smooth: the nearest snow moves 21 px a second, so under one pixel a frame. */
const STEP_MS = 33;
/** The lights are slow, so a third of the frames will do. */
const LIGHTS_EVERY = 3;
/** Seconds of snowfall so far. Outside the component, so the snow falls on across an unlock. */
let clock = 40;

/** Same rule as index.css: the setting first, then the OS. */
const still = () => {
  const mode = document.documentElement.dataset.reducedMotion;
  return (
    mode === "on" || (mode !== "off" && matchMedia("(prefers-reduced-motion: reduce)").matches)
  );
};

/** Lays the scene out for the canvas as it is now: its size, the screen, the UI scale and the theme. */
const setUp = (canvas: HTMLCanvasElement, scene: Scene): Paint | undefined => {
  const { clientWidth: w, clientHeight: h } = canvas;
  const ctx = w ? canvas.getContext("2d") : null;
  if (!ctx) return;
  const root = document.documentElement;
  const unit = parseFloat(getComputedStyle(root).fontSize) / 16;
  canvas.width = Math.round(w * devicePixelRatio);
  canvas.height = Math.round(h * devicePixelRatio);
  const light = root.dataset.theme === "light";
  return scene(ctx, w / unit, h / unit, devicePixelRatio * unit, light, still());
};

/** Christmas look: snow behind the panels, string lights in front of them. christmas.css places
 * both, and hides them without :root[data-christmas]. */
export function Festive() {
  const back = useRef<HTMLCanvasElement>(null);
  const front = useRef<HTMLCanvasElement>(null);
  const christmas = isChristmas(useSettings((s) => s.ui.christmas).data);
  const snowing = useSettings((s) => s.ui.snow).data !== false; // off: christmas.css fades it out
  // a remote session covers the page: its picture needs the frames, and would cut the bulbs in half
  const on = !useUi((u) => u.remoteOpen) && christmas;
  // Drawn 30 times a second from a timer, and only while the window has focus. Nearly all of the
  // cost is the frame itself, whatever is on it, so a running CSS animation or requestAnimationFrame
  // (a frame per screen refresh, 165 a second here) costs many times as much.
  useEffect(() => {
    if (!on) return;
    let timer: number | undefined;
    let paintSnow: Paint | undefined;
    let paintLights: Paint | undefined;
    let ratio = 0;
    let step = 0;
    const stop = () => window.clearInterval(timer);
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
      paintSnow = snowing ? setUp(back.current!, snow) : undefined;
      paintLights = setUp(front.current!, lights);
      paintSnow?.(clock);
      paintLights?.(clock);
      run();
    };
    const size = new ResizeObserver(fit); // calls once at the start too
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
    document.addEventListener("visibilitychange", run);
    return () => {
      stop();
      size.disconnect();
      look.disconnect();
      os.removeEventListener("change", fit);
      window.removeEventListener("focus", run);
      window.removeEventListener("blur", stop);
      document.removeEventListener("visibilitychange", run);
    };
  }, [on, snowing]);
  if (!on) return null;
  return (
    <>
      <canvas ref={back} className="snow" aria-hidden />
      <canvas ref={front} className="lights" aria-hidden />
    </>
  );
}
