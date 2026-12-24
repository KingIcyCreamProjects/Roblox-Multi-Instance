import { useQuery } from "@tanstack/react-query";
import { Play } from "lucide-react";
import * as m from "motion/react-m";
import { useId, useState } from "react";
import { toast } from "@/components/Toasts";
import { Button } from "@/components/ui/Button";
import { usePop } from "@/lib/motion";
import { call, type LaunchMode } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { Chip } from "./DestChip";
import { PrivatePicks } from "./PrivatePicks";
import { ServerPick } from "./ServerPick";
import { usePlayBar } from "./store";

export type PlayOnceBar = { destination: string; server: string; mode: LaunchMode };

/** Chevron popover: one play of every selected account at a destination typed here. */
export function PlayOnce({
  reasonFor,
  onPlay,
}: {
  reasonFor: (bar: PlayOnceBar) => string | null;
  onPlay: (bar: PlayOnceBar) => void;
}) {
  const id = useId();
  const pop = usePop();
  const [bar, setBar] = useState<PlayOnceBar>(() => {
    const { destination, server, mode } = usePlayBar.getState();
    return { destination, server, mode };
  });
  const { data: recents = [] } = useQuery({
    queryKey: ["recents"],
    queryFn: () => call("recents_list"),
    meta: { silent: true },
  });
  const reason = reasonFor(bar);
  const go = () => (reason ? void toast(reason) : onPlay(bar));
  return (
    <m.div
      {...pop}
      role="dialog"
      aria-label={t("playbar.once")}
      className="glass absolute right-7 bottom-[calc(100%+8px)] z-40 flex w-90 origin-bottom-right flex-col gap-3 rounded-panel p-4"
    >
      <label htmlFor={id} className="text-12 font-medium text-text-2">
        {t("playbar.once")}
      </label>
      <input
        id={id}
        autoFocus
        data-pii
        list={`${id}-recents`}
        value={bar.destination}
        spellCheck={false}
        placeholder={t("playbar.placeholder")}
        onChange={(e) => setBar({ ...bar, destination: e.target.value })}
        onKeyDown={(e) => {
          if (e.key !== "Enter") return;
          // Play moves focus to Cancel: the rest of this key press must not click it
          e.preventDefault();
          go();
        }}
        className="h-9 rounded-control bg-field px-3 text-13 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline-strong)] placeholder:text-text-3 focus:shadow-[var(--focus-ring)] focus:outline-none"
      />
      <datalist id={`${id}-recents`}>
        {recents.map((r) => (
          <option key={r.placeId} value={String(r.placeId)} label={r.name} />
        ))}
      </datalist>
      <div className="min-h-5">
        <Chip id={`${id}-pv`} input={bar.destination} />
      </div>
      <PrivatePicks
        value={bar.destination}
        onPick={(destination) => setBar({ destination, server: "", mode: "any" })}
      />
      <ServerPick
        mode={bar.mode}
        job={bar.server}
        onMode={(mode) => setBar({ ...bar, mode })}
        onJob={(server) => setBar({ ...bar, server })}
        onEnter={go}
      />
      <Button
        variant="primary"
        className="aria-disabled:bg-surface-3 aria-disabled:text-text-3 aria-disabled:shadow-none aria-disabled:focus-visible:shadow-[var(--focus-ring)]"
        aria-disabled={!!reason}
        title={reason ?? undefined}
        onClick={go}
      >
        <Play size={15} strokeWidth={2} fill="currentColor" aria-hidden />
        {t("playbar.play")}
      </Button>
    </m.div>
  );
}
