import "@/lib/i18n/presets";
import { Clock3, Lock, Moon, Power, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { useSettings, useSetSettings } from "@/app/useSettings";
import { Button } from "@/components/ui/Button";
import { t } from "@/lib/i18n";
import { usePresetsStatus } from "./usePresets";

function Line({
  icon: Icon,
  bad,
  children,
  action,
}: {
  icon: LucideIcon;
  /** it would keep the next start from happening */
  bad?: boolean;
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <li className="flex items-start gap-3 py-2 text-13">
      <Icon
        size={15}
        strokeWidth={1.75}
        aria-hidden
        className={bad ? "mt-0.5 shrink-0 text-warn" : "mt-0.5 shrink-0 text-text-3"}
      />
      <span className={bad ? "min-w-0 flex-1 text-text-1" : "min-w-0 flex-1 text-text-2"}>
        {children}
      </span>
      {action && <span className="-my-1 shrink-0">{action}</span>}
    </li>
  );
}

/** What a start by the clock needs, said before it fails: RMI open, the vault open, the PC awake.
 * `short`: only what is in the way right now (the editor). */
export function Checks({ short }: { short?: boolean }) {
  const { data: s } = useSettings((s) => ({
    vault: s.vault,
    login: s.startup.launchOnLogin,
  }));
  const { data: st } = usePresetsStatus();
  const set = useSetSettings();
  if (!s || !st) return null;
  const { autoLockMin: n, lockOnSleep } = s.vault;
  const lock =
    n > 0
      ? t(lockOnSleep ? "pre.chk.lockBoth" : "pre.chk.lock", { n })
      : lockOnSleep && t("pre.chk.lockSleep");
  const sleeps = st.sleepMin === null ? t("pre.chk.awake") : t("pre.chk.sleep", { n: st.sleepMin });
  const lines = [
    lock && (
      <Line
        key="lock"
        icon={Lock}
        bad
        action={
          <Button sm onClick={() => set.mutate({ vault: { autoLockMin: 0, lockOnSleep: false } })}>
            {t("pre.chk.keepOpen")}
          </Button>
        }
      >
        {lock} <span className="text-text-3">{t("pre.chk.keepOpen.d")}</span>
      </Line>
    ),
    st.sleepMin !== 0 && (!short || st.sleepMin !== null) && (
      <Line key="sleep" icon={Moon} bad={st.sleepMin !== null}>
        {sleeps}
      </Line>
    ),
    !short && (
      <Line
        key="open"
        icon={Power}
        action={
          !s.login && (
            <Button sm onClick={() => set.mutate({ startup: { launchOnLogin: true } })}>
              {t("pre.chk.login")}
            </Button>
          )
        }
      >
        {t(s.login ? "pre.chk.open" : "pre.chk.openLogin")}
      </Line>
    ),
    !short && (
      <Line key="late" icon={Clock3}>
        {t("pre.chk.late")}
      </Line>
    ),
  ].filter(Boolean);
  if (!lines.length) return null;
  return <ul aria-label={t("pre.chk.title")}>{lines}</ul>;
}
