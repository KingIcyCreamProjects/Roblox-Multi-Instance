import { useEffect, useState } from "react";

const MAX_CACHE = 128;
const cache = new Map<string, string | null>();

function remember(src: string, color: string | null) {
  if (cache.size >= MAX_CACHE) {
    const first = cache.keys().next().value;
    if (first !== undefined) cache.delete(first);
  }
  cache.set(src, color);
}

/** Average colour of an image for the bloom; null when unreadable (tainted canvas, no image). */
export function useBloom(src: string | null) {
  const [c, setC] = useState<string | null>(() => (src ? (cache.get(src) ?? null) : null));
  useEffect(() => {
    if (!src) {
      setC(null);
      return;
    }
    if (cache.has(src)) {
      setC(cache.get(src) ?? null);
      return;
    }
    setC(null);
    let dead = false;
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      if (dead) return;
      try {
        const cv = document.createElement("canvas");
        cv.width = cv.height = 16;
        const g = cv.getContext("2d")!;
        g.drawImage(img, 0, 0, 16, 16);
        const d = g.getImageData(0, 0, 16, 16).data;
        let [r, gr, b, n] = [0, 0, 0, 0];
        for (let i = 0; i < d.length; i += 4)
          if (d[i + 3] > 40) [r, gr, b, n] = [r + d[i], gr + d[i + 1], b + d[i + 2], n + 1];
        const color = n ? `rgb(${(r / n) | 0} ${(gr / n) | 0} ${(b / n) | 0})` : null;
        remember(src, color);
        setC(color);
      } catch {
        remember(src, null);
        setC(null);
      }
    };
    img.src = src;
    return () => {
      dead = true;
    };
  }, [src]);
  return c;
}
