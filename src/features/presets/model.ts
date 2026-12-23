import "@/lib/i18n/presets";
import { LOCALE, t } from "@/lib/i18n";
import type { Preset, PresetState, Settings } from "@/lib/ipc";

/** Monday first; 0 = Sunday, as in JavaScript. */
export const WEEK = [1, 2, 3, 4, 5, 6, 0];

// 3 January 2027 is a Sunday
export const dayName = (d: number, weekday: "short" | "long" | "narrow" = "short") =>
  new Date(2027, 0, 3 + d).toLocaleDateString(LOCALE, { weekday });

const time = (d: Date) => d.toLocaleTimeString(LOCALE, { hour: "numeric", minute: "2-digit" });

/** "22:00" → "10:00 PM" */
export const clock = (hm: string) => time(new Date(`2027-01-03T${hm}`));

export function daysText(days: number[]) {
  const on = WEEK.filter((d) => days.includes(d));
  if (on.length === 7) return t("pre.daily");
  if (on.join() === "1,2,3,4,5") return t("pre.weekdays");
  if (on.join() === "6,0") return t("pre.weekend");
  return on.map((d) => dayName(d)).join(", ");
}

/** "today, 10:00 PM", "Fri, 10:00 PM". `iso` is local time without a zone, up to a week away. */
export function whenText(iso: string, now = new Date()) {
  const d = new Date(iso);
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const off = Math.round((day(d) - day(now)) / 86_400_000);
  const at = time(d);
  if (off === 0) return t("pre.today", { t: at });
  if (off === 1) return t("pre.tomorrow", { t: at });
  return t("pre.day", { day: dayName(d.getDay()), t: at });
}

export const missText = (m: NonNullable<PresetState["miss"]>) =>
  t(`pre.miss.${m.why}`, { when: whenText(m.at), text: m.text ?? "" });

/** What the schedule does, in one sentence. */
export function sumText({ days, start, stop }: Preset["schedule"]) {
  const v = { days: daysText(days), from: clock(start), to: stop ? clock(stop) : "" };
  return t(!stop ? "pre.ed.sum" : stop > start ? "pre.ed.sumStop" : "pre.ed.sumNext", v);
}

export const presetsOf = (s: Settings | undefined): Preset[] => s?.presets ?? [];

/** Why it can't be saved yet, as shown beside Save. */
export function whyNot(p: Preset): string | null {
  if (!p.accounts.length) return t("pre.ed.noWho");
  if (!p.schedule.on) return null;
  if (!p.schedule.days.length) return t("pre.ed.noDays");
  if (!p.schedule.start || p.schedule.stop === "") return t("pre.ed.noTime");
  return null;
}
