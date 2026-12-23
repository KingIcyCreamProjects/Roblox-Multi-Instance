import clsx from "clsx";
import { Volume2, VolumeX, Zap } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { still } from "@/app/season";
import { Week } from "@/features/presets/Week";
import { clock } from "@/features/presets/model";
import { t } from "@/lib/i18n";
import type { Use } from "./steps";

/** Small drawings of the tour, all from the app's own surfaces and text colours. */

// they overlap: the glass underneath keeps the one behind from showing through
const solid = {
  background:
    "linear-gradient(var(--surface-4), var(--surface-4)), linear-gradient(var(--glass), var(--glass)), var(--glass)",
};

function Win({ x, y, w, h, lit }: { x: number; y: number; w: number; h: number; lit?: boolean }) {
  return (
    <rect
      {...{ x, y, rx: 2.5, width: w, height: h }}
      fill={lit ? "var(--text-1)" : "var(--surface-4)"}
      stroke={lit ? "none" : "var(--hairline-strong)"}
    />
  );
}

const USE_ART: Record<Use, ReactNode> = {
  one: (
    <>
      <Win x={11} y={9} w={34} h={24} lit />
      <path d="M31 15.5a6 6 0 1 0 4 10.4 7.4 7.4 0 0 1-4-10.4Z" fill="var(--bg)" />
    </>
  ),
  play: (
    <>
      <Win x={26} y={4} w={24} h={17} />
      <Win x={20} y={9} w={24} h={17} />
      <Win x={6} y={14} w={30} h={22} lit />
      <path d="M18.5 20.5v9l7-4.5Z" fill="var(--bg)" />
    </>
  ),
  farm: [0, 1, 2, 3, 4, 5, 6, 7, 8].map((i) => (
    <Win key={i} x={6 + (i % 3) * 15} y={4 + Math.floor(i / 3) * 12} w={13} h={10} lit={i === 0} />
  )),
  switch: (
    <>
      <circle cx={16} cy={21} r={9} fill="var(--text-1)" />
      <circle
        {...{ cx: 40, cy: 21, r: 8.5 }}
        fill="var(--surface-4)"
        stroke="var(--hairline-strong)"
      />
      <path
        d="M16 7.5C22 3 32 3 38 6.5m0 0-.4-4m.4 4-4 .6M40 34.5C34 39 24 39 18 35.5m0 0 .4 4m-.4-4 4-.6"
        {...{ fill: "none", stroke: "var(--text-2)", strokeWidth: 1.75 }}
        {...{ strokeLinecap: "round", strokeLinejoin: "round" }}
      />
    </>
  ),
  custom: [
    [10, 34],
    [21, 18],
    [32, 40],
  ].map(([y, x]) => (
    <g key={y}>
      <path
        d={`M8 ${y}h40`}
        {...{ stroke: "var(--hairline-strong)", strokeWidth: 2.5, strokeLinecap: "round" }}
      />
      <circle {...{ cx: x, cy: y, r: 4.5 }} fill="var(--text-1)" />
    </g>
  )),
};

export function UseArt({ use }: { use: Use }) {
  return (
    <svg aria-hidden viewBox="0 0 56 42" className="h-10.5 w-14 shrink-0">
      {USE_ART[use]}
    </svg>
  );
}

/** Two Roblox windows that take turns in front: what the one behind uses follows the switch. */
export function QuietArt({ on }: { on: boolean }) {
  const [front, setFront] = useState(0);
  useEffect(() => {
    if (still()) return;
    const id = setInterval(() => setFront((f) => 1 - f), 3000);
    return () => clearInterval(id);
  }, []);
  return (
    <div aria-hidden className="relative h-40 shrink-0">
      {[0, 1].map((i) => {
        const first = i === front;
        const quiet = on && !first;
        const Sound = quiet ? VolumeX : Volume2;
        return (
          <div
            key={i}
            className={clsx(
              "absolute top-3 left-1/2 flex h-32 w-52 flex-col justify-end gap-2.5 rounded-control p-3.5 transition-transform duration-[var(--dur-hero)] ease-[var(--ease-out)]",
              "shadow-[inset_0_0_0_1px_var(--hairline-strong),inset_0_1px_0_var(--sheen),var(--shadow-float)]",
              first && "z-1",
            )}
            style={{
              ...solid,
              transform: `translate(${i ? "-5%" : "-95%"}, ${first ? "0.5rem" : "-0.25rem"}) scale(${first ? 1 : 0.9})`,
            }}
          >
            <span className="absolute top-3 left-3.5 flex gap-1.5">
              {[0, 1, 2].map((n) => (
                <i key={n} className="size-1.5 rounded-full bg-text-3 opacity-60" />
              ))}
            </span>
            {[Zap, Sound].map((Icon, n) => (
              <span
                key={n}
                className={clsx(
                  "flex items-center gap-2 transition-colors duration-[var(--dur-hero)]",
                  quiet ? "text-text-3" : "text-text-1",
                )}
              >
                <Icon size={15} strokeWidth={1.75} />
                <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-surface-3">
                  <i
                    className="block h-full origin-left rounded-full bg-current transition-transform duration-[var(--dur-flow)] ease-[var(--ease-out)]"
                    style={{ transform: `scaleX(${quiet ? [0.16, 0][n] : [0.86, 0.6][n]})` }}
                  />
                </span>
              </span>
            ))}
          </div>
        );
      })}
    </div>
  );
}

export type Afk = "off" | "click" | "rejoin";

/** One hour of an account nobody touches. Roblox ends it at 20 minutes. */
export function AfkLine({ how }: { how: Afk }) {
  return (
    <span
      aria-hidden
      className={clsx("relative mt-2.5 mb-2 flex h-1.5", how === "rejoin" ? "gap-2.5" : "gap-1")}
    >
      {[0, 1, 2].map((i) => (
        <i
          key={i}
          className={clsx(
            "flex-1 rounded-full",
            how === "off" && i ? "bg-surface-3" : "bg-text-2",
            how === "click" && i && "-ml-2",
          )}
        />
      ))}
      {how === "click" &&
        [1, 2, 3, 4, 5].map((i) => (
          <i
            key={i}
            className="absolute top-1/2 size-3 -translate-1/2 rounded-full bg-text-1 shadow-[0_0_0_2.5px_var(--glass)]"
            style={{ left: `${(i / 6) * 100}%` }}
          />
        ))}
    </span>
  );
}

/** A preset as its page shows it, and the night it covers. */
export function PresetArt() {
  return (
    <div aria-hidden className="flex flex-col gap-3.5 px-4 py-4">
      <div className="flex items-center gap-3.5">
        <span className="flex -space-x-2.5">
          {["A", "B", "C"].map((x) => (
            <i
              key={x}
              style={solid}
              className="grid size-8.5 place-items-center rounded-full text-12 font-semibold text-text-1 not-italic shadow-[0_0_0_2px_var(--glass)]"
            >
              {x}
            </i>
          ))}
        </span>
        <span className="min-w-0 flex-1">
          <b className="block text-14 font-semibold text-text-1">{t("tour.presets.demo")}</b>
          <span className="flex items-center gap-2.5 text-12 text-text-3 tabular-nums">
            <Week days={[0, 1, 2, 3, 4, 5, 6]} />
            {t("pre.span", { from: clock("22:00"), to: clock("08:00") })}
          </span>
        </span>
        <span className="flex h-8 items-center rounded-control bg-surface-3 px-3.5 text-13 font-semibold text-text-1 shadow-[inset_0_1px_0_var(--sheen)]">
          {t("pre.start")}
        </span>
      </div>
      <div>
        <span className="relative block h-1.5 rounded-full bg-surface-3">
          {/* 6 PM to 12 PM, so 10 PM to 8 AM is 4/18 to 14/18 */}
          <i className="absolute inset-y-0 right-[22.2%] left-[22.2%] rounded-full bg-text-1" />
        </span>
        <span className="mt-1.5 flex justify-between text-12 text-text-3 tabular-nums">
          {["18:00", "00:00", "06:00", "12:00"].map((x) => (
            <span key={x}>{clock(x)}</span>
          ))}
        </span>
      </div>
    </div>
  );
}
