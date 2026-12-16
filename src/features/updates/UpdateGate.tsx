// The game-launcher update flow: a screen while RMI checks as it opens and while an update
// installs (no skip; Rust drives it, so a headless start updates too), and a bar in the app
// when a later check finds one.
import { LoaderCircle } from "lucide-react";
import { useEffect, useState } from "react";
import { onEvent, UPDATE_PROGRESS, type UpdatePhase } from "@/lib/ipc";
import { t } from "@/lib/i18n";

export { UpdateBanner, useUpdatePhase } from "./UpdateBanner";

const mb = (n: number) => (n / 1048576).toFixed(1);

/** Full-window screen for `checking` and `installing`. */
export function UpdateGate({ phase }: { phase: Exclude<UpdatePhase, { phase: "done" }> }) {
  const [p, setP] = useState<[number, number | null] | null>(null);
  useEffect(() => onEvent<[number, number | null]>(UPDATE_PROGRESS, setP), []);
  const [got, total] = p ?? [0, null];
  const pct = total ? Math.min(100, Math.round((got * 100) / total)) : null;
  return (
    <main className="grid min-h-full place-items-center p-6">
      <div role="status" className="flex w-full max-w-[20rem] flex-col items-center gap-4">
        {phase.phase === "checking" ? (
          <>
            <LoaderCircle
              size={22}
              strokeWidth={1.75}
              className="text-text-3 motion-safe:animate-spin"
              aria-hidden
            />
            <p className="text-14 text-text-2">{t("upd.checking")}</p>
          </>
        ) : (
          <>
            <p className="text-16 font-semibold text-text-1">
              {t("upd.installing", { v: phase.version })}
            </p>
            <div
              role="progressbar"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={pct ?? undefined}
              aria-label={t("upd.installing", { v: phase.version })}
              className="h-1.5 w-full overflow-hidden rounded-full bg-surface-4"
            >
              <div
                className="h-full rounded-full bg-accent transition-[width] duration-[var(--dur-quick)]"
                style={{ width: `${pct ?? 0}%` }}
              />
            </div>
            <p className="text-13 text-text-3 tnum">
              {got > 0 &&
                (total ? t("upd.progress", { done: mb(got), total: mb(total) }) : `${mb(got)} MB`)}
            </p>
            <p className="text-13 text-text-3">{t("upd.restarts")}</p>
          </>
        )}
      </div>
    </main>
  );
}
