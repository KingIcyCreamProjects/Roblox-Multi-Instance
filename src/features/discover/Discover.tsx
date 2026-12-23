import "@/lib/i18n/discover";
import * as Tabs from "@radix-ui/react-tabs";
import clsx from "clsx";
import { Hourglass } from "lucide-react";
import { useEffect, useState, type CSSProperties } from "react";
import { Glider } from "@/components/ui/Glider";
import { t, type MsgKey } from "@/lib/i18n";
import { Favorites } from "./Favorites";
import { Games } from "./Games";
import { Outfits } from "./Outfits";
import { Servers } from "./Servers";
import { useDiscover, useRateLimited, type DiscoverTab } from "./shared";
import { Universe } from "./Universe";

const TABS: [DiscoverTab, MsgKey][] = [
  ["servers", "discover.servers"],
  ["games", "discover.games"],
  ["favorites", "discover.favorites"],
  ["outfits", "discover.outfits"],
  ["universe", "discover.universe"],
];

// tabIndex -1 on each panel: its controls are the Tab stops, not the whole page (whose focus ring
// would draw a line under the tab row)
const content = "min-h-0 flex-1 outline-none data-[state=inactive]:hidden";

export function Discover() {
  const tab = useDiscover((d) => d.tab);
  const setTab = useDiscover((d) => d.setTab);
  const limited = useRateLimited();
  // Mount stateful tabs lazily on first visit, then keep them mounted so running streams,
  // loaded rows and typed drafts survive tab switches without fetching hidden tabs on entry.
  const [visited, setVisited] = useState<Set<DiscoverTab>>(() => new Set([tab]));
  const has = (k: DiscoverTab) => tab === k || visited.has(k);
  useEffect(() => {
    setVisited((s) => (s.has(tab) ? s : new Set(s).add(tab)));
  }, [tab]);
  // a tab glides in from its side of the row; not on the way in, when the whole page does
  const [at, setAt] = useState({ tab, dx: 0 });
  if (at.tab !== tab) {
    const i = (k: DiscoverTab) => TABS.findIndex(([v]) => v === k);
    setAt({ tab, dx: i(tab) < i(at.tab) ? -1 : 1 });
  }
  const panel = clsx(content, at.dx && "page-in");
  return (
    <Tabs.Root
      value={tab}
      onValueChange={(v) => setTab(v as DiscoverTab)}
      // clipped, like Shell's pages: a tab gliding in must not bring up a scrollbar
      className="flex h-full flex-col overflow-clip"
      style={{ "--dx": `${at.dx * 20}px` } as CSSProperties}
    >
      <div className="flex h-12 shrink-0 items-center gap-6 px-7">
        <Tabs.List
          aria-label={t("nav.discover")}
          className="relative flex gap-0.5 rounded-full bg-surface-3 p-0.5 shadow-[inset_0_0_0_1px_var(--hairline)]"
        >
          <Glider />
          {TABS.map(([v, k]) => (
            <Tabs.Trigger
              key={v}
              value={v}
              className="relative h-7 rounded-full px-3.5 text-13 font-medium whitespace-nowrap text-text-2 transition-colors duration-[var(--dur-quick)] hover:text-text-1 data-[state=active]:text-text-1"
            >
              {t(k)}
            </Tabs.Trigger>
          ))}
        </Tabs.List>
        <p role="status" className="ml-auto flex items-center gap-2 text-13 text-text-2">
          {limited && (
            <>
              <Hourglass size={14} strokeWidth={1.75} aria-hidden className="text-warn" />
              {t("discover.rateLimited")}
            </>
          )}
        </p>
      </div>
      {/* Servers, Games, Outfits and Universe mount on first visit and stay mounted so a running stream, rows and typed drafts survive tab switches. */}
      <Tabs.Content value="servers" forceMount tabIndex={-1} className={panel}>
        {has("servers") && <Servers />}
      </Tabs.Content>
      <Tabs.Content value="games" forceMount tabIndex={-1} className={panel}>
        {has("games") && <Games />}
      </Tabs.Content>
      <Tabs.Content value="favorites" tabIndex={-1} className={panel}>
        <Favorites />
      </Tabs.Content>
      <Tabs.Content value="outfits" forceMount tabIndex={-1} className={panel}>
        {has("outfits") && <Outfits />}
      </Tabs.Content>
      <Tabs.Content value="universe" forceMount tabIndex={-1} className={panel}>
        {has("universe") && <Universe />}
      </Tabs.Content>
    </Tabs.Root>
  );
}
