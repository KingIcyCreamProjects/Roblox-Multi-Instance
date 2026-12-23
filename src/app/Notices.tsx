import "@/lib/i18n/presets";
import "@/lib/i18n/report";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CalendarX2, LifeBuoy, Undo2, type LucideIcon } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button } from "@/components/ui/Button";
import { missText, presetsOf } from "@/features/presets/model";
import { usePresetsStatus } from "@/features/presets/usePresets";
import { startPreset } from "@/features/playbar/usePlay";
import { openReport } from "@/features/report/store";
import { t } from "@/lib/i18n";
import { call } from "@/lib/ipc";
import { reportError } from "@/lib/report";
import { STARTED } from "./started";
import { useUi } from "./store";
import { useSettings } from "./useSettings";

/** One calm line above the page, like the update bar. */
function Bar({
  icon: Icon,
  text,
  children,
}: {
  icon: LucideIcon;
  text: string;
  children: ReactNode;
}) {
  return (
    <div
      role="status"
      className="glass-panel mx-7 mb-2 flex animate-fade-in items-center gap-3 rounded-panel px-4 py-2 text-13 text-text-2"
    >
      <Icon size={14} strokeWidth={1.75} className="shrink-0 text-accent-text" aria-hidden />
      <p className="min-w-0 flex-1 text-text-1">{text}</p>
      <div className="flex shrink-0 items-center gap-1.5">{children}</div>
    </div>
  );
}

/** A new version did not start twice, and the one before runs again. */
function PutBack() {
  const qc = useQueryClient();
  const { data } = useQuery(STARTED);
  if (!data) return null;
  const seen = () => {
    qc.setQueryData(STARTED.queryKey, null);
    call("update_back_seen").catch(reportError);
  };
  return (
    <Bar icon={Undo2} text={t("rep.back", data)}>
      <Button sm onClick={openReport}>
        {t("rep.title")}
      </Button>
      <Button sm variant="ghost" onClick={seen}>
        {t("rep.back.ok")}
      </Button>
    </Bar>
  );
}

/** Once after a crash. Either answer is the end of it. */
function Crashed() {
  const qc = useQueryClient();
  const { data } = useQuery({
    queryKey: ["crash"],
    queryFn: () => call("crash_pending"),
    staleTime: Infinity,
    meta: { silent: true },
  });
  if (!data) return null;
  const answer = (yes: boolean) => {
    qc.setQueryData(["crash"], false);
    call("crash_asked").catch(reportError);
    if (yes) openReport();
  };
  return (
    <Bar icon={LifeBuoy} text={t("rep.crash")}>
      <Button sm onClick={() => answer(true)}>
        {t("rep.crash.yes")}
      </Button>
      <Button sm variant="ghost" onClick={() => answer(false)}>
        {t("rep.crash.no")}
      </Button>
    </Bar>
  );
}

const SEEN = "rmi.presetMissSeen";
const seenNow = () => {
  try {
    return localStorage.getItem(SEEN) ?? "";
  } catch {
    return "";
  }
};

/** A preset's clock could not start it: which one, and why. Until it is closed or starts again. */
function Missed() {
  const { data: presets } = useSettings(presetsOf);
  const { data: status } = usePresetsStatus();
  // the presets page says it in the row itself
  const there = useUi((s) => s.route === "presets");
  const [seen, setSeen] = useState(seenNow);
  const missed = (status?.presets ?? []).flatMap((x) => {
    const p = presets?.find((p) => p.id === x.id);
    return p && x.miss && !x.on ? [{ p, m: x.miss }] : [];
  });
  // one at a time, the latest first; closing it closes the older ones too
  const last = missed.sort((a, b) => b.m.at.localeCompare(a.m.at))[0];
  if (there || !last || last.m.at <= seen) return null;
  const { p, m } = last;
  const close = () => {
    setSeen(m.at);
    try {
      localStorage.setItem(SEEN, m.at);
    } catch {
      /* storage unavailable: it asks again after a restart */
    }
  };
  return (
    <Bar icon={CalendarX2} text={t("pre.bar", { name: p.name, text: missText(m) })}>
      {m.why !== "notStopped" && (
        <Button
          sm
          onClick={() => {
            close();
            startPreset(p.id);
          }}
        >
          {t("pre.bar.start")}
        </Button>
      )}
      <Button sm variant="ghost" onClick={close}>
        {t("pre.bar.ok")}
      </Button>
    </Bar>
  );
}

/** One line at a time: the next one comes when this one is answered. */
export function Notices() {
  return (
    <div className="[&>*+*]:hidden">
      <PutBack />
      <Crashed />
      <Missed />
    </div>
  );
}
