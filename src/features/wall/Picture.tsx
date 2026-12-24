import { useEffect, useRef } from "react";
import { call } from "@/lib/ipc";

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** One client's picture where Rust cannot draw it itself (macOS, Linux): asked for again and again,
 * the next one when this one is on screen, so a busy computer only gets fewer of them. */
export function Picture({
  pid,
  width,
  rate,
  onPaint,
}: {
  pid: number;
  width: number;
  /** pictures a second, at most */
  rate: number;
  onPaint: (there: boolean) => void;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  // steps: a new size starts the picture over
  const px = Math.min(1280, Math.ceil((width * window.devicePixelRatio) / 160) * 160);
  useEffect(() => {
    let on = true;
    const paint = async () => {
      const jpeg = await call("wall_frame", { pid, width: px });
      if (!jpeg.byteLength) return false;
      const image = await createImageBitmap(new Blob([jpeg], { type: "image/jpeg" }));
      const c = ref.current;
      if (on && c) {
        if (c.width !== image.width || c.height !== image.height)
          [c.width, c.height] = [image.width, image.height];
        c.getContext("2d")!.drawImage(image, 0, 0);
        onPaint(true);
      }
      image.close();
      return true;
    };
    const run = async () => {
      let without = 0;
      while (on) {
        const t0 = performance.now();
        const fresh = !document.hidden && (await paint().catch(() => false));
        without = fresh ? 0 : without + 1;
        // no picture for a while (the window is minimized): not so often. A single miss is only
        // two clocks that do not beat together: waiting long there stopped the picture for a moment
        const every = without < rate / 2 ? 1000 / rate : 400;
        await wait(Math.max(0, every - (performance.now() - t0)));
      }
    };
    void run();
    return () => {
      on = false;
    };
  }, [pid, px, rate, onPaint]);
  return <canvas ref={ref} aria-hidden className="absolute inset-0 size-full object-contain" />;
}
