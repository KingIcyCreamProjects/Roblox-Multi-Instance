import { dayName, WEEK } from "./model";

/** M T W T F S S, the days it starts on in the strong colour. */
export function Week({ days }: { days: number[] }) {
  return (
    <span aria-hidden className="flex gap-1.5 font-mono text-12">
      {WEEK.map((d) => (
        <span
          key={d}
          className={days.includes(d) ? "font-semibold text-text-1" : "text-text-3 opacity-60"}
        >
          {dayName(d, "narrow")}
        </span>
      ))}
    </span>
  );
}
