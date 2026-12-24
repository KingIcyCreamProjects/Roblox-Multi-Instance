import "@/lib/i18n/discover";
import * as ToggleGroup from "@radix-ui/react-toggle-group";
import * as Tooltip from "@radix-ui/react-tooltip";
import {
  keepPreviousData,
  useInfiniteQuery,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import clsx from "clsx";
import { Copy, LayoutGrid, List, MapPin, Play, Search, Server, Star, X } from "lucide-react";
import { memo, useMemo, useRef, useState } from "react";
import { useUi } from "@/app/store";
import { Glider } from "@/components/ui/Glider";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { usePlay } from "@/features/playbar/usePlay";
import { call, type GameTile } from "@/lib/ipc";
import { flow } from "@/lib/flow";
import { t } from "@/lib/i18n";
import { reportError } from "@/lib/report";
import { removedToast } from "./Favorites";
import {
  copyText,
  ErrorLine,
  FAV_KEY,
  fmtCount,
  fmtPct,
  PanelEmpty,
  PanelTitle,
  pickRowCls,
  Quiet,
  Split,
  sendToBar,
  Thumb,
  useDebounced,
  useDiscover,
  useKept,
} from "./shared";

export function useGames(query: string) {
  return useInfiniteQuery({
    queryKey: ["games", query],
    queryFn: ({ pageParam }) =>
      query
        ? call("games_search", { query, pageToken: pageParam })
        : call("games_discover").then((games) => ({ games, nextPageToken: null })),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextPageToken,
    // a new search keeps the old results on screen until its own arrive, not a skeleton flash
    placeholderData: keepPreviousData,
    staleTime: 10 * 60_000,
    meta: { silent: true },
  });
}

export function Games() {
  const [q, setQ] = useKept("games.q", "");
  const [pick, setPick] = useKept<number | undefined>("games.pick", undefined);
  const box = useRef<HTMLInputElement>(null);
  const query = useDebounced(q.trim(), 350);
  const mode = useDiscover((d) => d.gamesView);
  const res = useGames(query);
  const games = useMemo(() => res.data?.pages.flatMap((p) => p.games) ?? [], [res.data]);
  const cur = useMemo(() => games.find((g) => g.placeId === pick) ?? games[0], [games, pick]);
  const selPick = cur?.placeId;

  let body;
  // the old results were empty: not yet an answer to the new search
  if (res.isPending || (res.isPlaceholderData && !games.length))
    body = mode === "grid" ? <ShelfSkeleton /> : <ListSkeleton />;
  else if (res.isError && !games.length)
    body = (
      <ErrorLine
        message={t("games.loadErr")}
        busy={res.isFetching}
        retry={() => void res.refetch()}
      />
    );
  else if (!games.length)
    body = (
      <Quiet icon={Search}>{query ? t("games.noMatch", { q: query }) : t("games.none")}</Quiet>
    );
  else
    body = (
      <>
        {mode === "grid" ? (
          <Shelf games={games} pick={selPick} onPick={setPick} />
        ) : (
          <Rows games={games} pick={selPick} onPick={setPick} />
        )}
        {res.isError && (
          <ErrorLine
            message={t("games.loadErr")}
            busy={res.isFetching}
            retry={() => void (res.hasNextPage ? res.fetchNextPage() : res.refetch())}
          />
        )}
        {res.hasNextPage && !res.isError && (
          <div className="flex justify-center pt-8">
            {/* aria-disabled: a disabled button would drop the keyboard focus on every page */}
            <Button
              aria-disabled={res.isFetching}
              className="aria-disabled:opacity-40"
              onClick={() => !res.isFetching && void res.fetchNextPage()}
            >
              {res.isFetchingNextPage ? t("games.loadingMore") : t("games.loadMore")}
            </Button>
          </div>
        )}
      </>
    );

  const list = (
    <>
      <div className="flex h-11 shrink-0 items-center gap-2 pb-1">
        <div className="relative min-w-0 flex-1">
          <Search
            size={14}
            strokeWidth={1.75}
            aria-hidden
            className="pointer-events-none absolute top-1/2 left-[10px] -translate-y-1/2 text-text-3"
          />
          <input
            ref={box}
            type="search"
            aria-label={t("games.search")}
            placeholder={t("games.search")}
            maxLength={100}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && q && (e.stopPropagation(), setQ(""))}
            className="h-8 w-full rounded-control bg-field pr-8 pb-0.5 pl-8 text-13 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline)] transition-shadow duration-[var(--dur-quick)] placeholder:text-text-3 hover:shadow-[inset_0_0_0_1px_var(--hairline-strong)] focus-visible:shadow-[var(--focus-ring)] [&::-webkit-search-cancel-button]:hidden"
          />
          {q && (
            <button
              type="button"
              aria-label={t("games.clear")}
              onClick={() => {
                setQ("");
                box.current?.focus();
              }}
              className="absolute top-1/2 right-1 inline-grid size-6 -translate-y-1/2 place-items-center rounded-chip text-text-3 transition-colors duration-[var(--dur-quick)] hover:bg-surface-4 hover:text-text-1"
            >
              <X size={12} strokeWidth={1.75} />
            </button>
          )}
        </div>
        <ToggleGroup.Root
          type="single"
          value={mode}
          onValueChange={(v) => v && useDiscover.setState({ gamesView: v as "grid" | "list" })}
          aria-label={t("games.view")}
          className="relative flex gap-0.5 rounded-full bg-surface-3 p-0.5 shadow-[inset_0_0_0_1px_var(--hairline)]"
        >
          <Glider />
          {(
            [
              ["list", List, "games.viewList"],
              ["grid", LayoutGrid, "games.viewGrid"],
            ] as const
          ).map(([v, Icon, label]) => (
            // the same styled tooltip as IconButton, not a bare title (it owns data-state: aria-checked)
            <Tooltip.Root key={v}>
              <Tooltip.Trigger asChild>
                <ToggleGroup.Item
                  value={v}
                  aria-label={t(label)}
                  className="relative inline-grid h-7 w-9 place-items-center rounded-full text-text-3 transition-colors duration-[var(--dur-quick)] hover:text-text-1 aria-checked:text-text-1"
                >
                  <Icon size={14} strokeWidth={1.75} />
                </ToggleGroup.Item>
              </Tooltip.Trigger>
              <Tooltip.Portal>
                <Tooltip.Content
                  sideOffset={6}
                  className="glass z-50 rounded-chip px-2 py-1 text-12 text-text-1"
                >
                  {t(label)}
                </Tooltip.Content>
              </Tooltip.Portal>
            </Tooltip.Root>
          ))}
        </ToggleGroup.Root>
      </div>
      <div
        aria-busy={res.isFetching}
        className={clsx(
          "fade-b min-h-0 flex-1 overflow-auto pb-6 transition-opacity duration-[var(--dur-base)]",
          // still the last search's games
          res.isPlaceholderData && games.length > 0 && "opacity-50",
        )}
      >
        {res.isPending && (
          <span role="status" className="sr-only">
            {t("games.loading")}
          </span>
        )}
        {body}
      </div>
    </>
  );
  return (
    <Split
      label={t("games.results")}
      list={list}
      panel={
        cur ? <Details key={cur.placeId} g={cur} /> : <PanelEmpty>{t("discover.pick")}</PanelEmpty>
      }
    />
  );
}

// rem floor: tiles grow with the text at a bigger UI scale, so the stats line keeps its numbers
const SHELF = "grid grid-cols-[repeat(auto-fill,minmax(11rem,1fr))] gap-3";

/** Likes and players as two separate spans (no middot chains). */
function Stats({ g, className }: { g: GameTile; className?: string }) {
  if (g.likeRatio === null && g.playing === null) return null;
  return (
    <p className={clsx("flex gap-3 tnum", className)}>
      {g.likeRatio !== null && (
        <span className="min-w-0 truncate">{t("games.likes", { pct: fmtPct(g.likeRatio) })}</span>
      )}
      {g.playing !== null && (
        <span className="min-w-0 truncate">{t("games.playing", { n: fmtCount(g.playing) })}</span>
      )}
    </p>
  );
}

const Shelf = memo(function Shelf({
  games,
  pick,
  onPick,
}: {
  games: GameTile[];
  pick: number | undefined;
  onPick: (id: number) => void;
}) {
  return (
    <ul className={SHELF} aria-label={t("games.results")}>
      <Glider className="pill-soft" />
      {games.map((g, i) => (
        <li key={`${g.placeId}-${i}`} ref={flow}>
          <button
            type="button"
            aria-pressed={pick === g.placeId}
            onClick={() => onPick(g.placeId)}
            data-hov
            className={clsx(pickRowCls, "block w-full p-2")}
          >
            <Thumb src={g.thumbnail} className="aspect-video rounded-chip" />
            <span className="mt-2 block truncate text-13 font-medium text-text-1">{g.name}</span>
            <Stats g={g} className="truncate text-12 text-text-3" />
          </button>
        </li>
      ))}
    </ul>
  );
});

const Rows = memo(function Rows({
  games,
  pick,
  onPick,
}: {
  games: GameTile[];
  pick: number | undefined;
  onPick: (id: number) => void;
}) {
  return (
    <ul aria-label={t("games.results")} className="flex flex-col gap-0.5">
      <Glider className="pill-soft" />
      {games.map((g, i) => (
        <li key={`${g.placeId}-${i}`} ref={flow}>
          <button
            type="button"
            aria-pressed={pick === g.placeId}
            onClick={() => onPick(g.placeId)}
            data-hov
            className={clsx(pickRowCls, "flex h-14 w-full items-center gap-3 px-3")}
          >
            <Thumb src={g.icon ?? g.thumbnail} className="size-9 shrink-0 rounded-chip" />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-14 font-medium text-text-1">{g.name}</span>
              {g.playing !== null && (
                <span className="block truncate text-12 text-text-3 tnum">
                  {t("games.playing", { n: fmtCount(g.playing) })}
                </span>
              )}
            </span>
            {g.likeRatio !== null && (
              <span className="text-13 text-text-2 tnum">
                {t("games.likes", { pct: fmtPct(g.likeRatio) })}
              </span>
            )}
          </button>
        </li>
      ))}
    </ul>
  );
});

/** Side panel: Set as destination, Play now, Favorite, Copy place id, View servers. */
const Details = memo(function Details({ g }: { g: GameTile }) {
  const qc = useQueryClient();
  const sel = useUi((u) => u.sel.ids);
  const { play } = usePlay();
  const {
    data: favs,
    isError: favsErr,
    refetch: refetchFavs,
  } = useQuery({
    queryKey: FAV_KEY,
    queryFn: () => call("favorites_list"),
    meta: { silent: true },
  });
  const fav = favs?.find((f) => f.placeId === g.placeId && !f.privateLink);
  const [favBusy, setFavBusy] = useState(false);
  const toggleFav = async () => {
    setFavBusy(true);
    try {
      if (fav) {
        const at = favs!.findIndex((f) => f.id === fav.id);
        await call("favorites_remove", { id: fav.id });
        removedToast(qc, fav, at); // the same Undo as the Favorites tab
      } else await call("favorites_add", { placeId: g.placeId, name: g.name, privateLink: null });
    } catch (e) {
      reportError(e);
    }
    await qc.invalidateQueries({ queryKey: FAV_KEY });
    setFavBusy(false);
  };
  return (
    <>
      <Thumb src={g.thumbnail} className="aspect-video shrink-0 rounded-panel" />
      {/* the star sits by the title: next to the two buttons it wrapped alone at 960 px */}
      <div className="flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <PanelTitle title={g.name} sub={g.creator} />
        </div>
        <IconButton
          label={fav ? t("games.unfavorite") : t("games.favorite")}
          className="-mt-1.5 -mr-2"
          aria-busy={favBusy || undefined}
          // busy blocks the click without the disabled dim: the star must not blink on every save
          disabled={!favs && !favsErr}
          onClick={() => !favBusy && void (favs ? toggleFav() : refetchFavs())}
        >
          <Star size={16} strokeWidth={1.75} fill={fav ? "currentColor" : "none"} />
        </IconButton>
      </div>
      <Stats g={g} className="-mt-2 text-12 text-text-3" />
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" onClick={() => sendToBar(String(g.placeId), g.name)}>
          <MapPin size={14} strokeWidth={1.75} />
          {t("games.setDest")}
        </Button>
        <Button
          disabled={!sel.length}
          aria-describedby={sel.length ? undefined : "games-play-why"}
          onClick={() => play(sel, { here: true, dest: String(g.placeId) })}
        >
          <Play size={14} strokeWidth={1.75} />
          {t("games.playNow")}
        </Button>
      </div>
      {/* visible, not a hover title: a disabled button can't be focused or hovered for it */}
      {!sel.length && (
        <p id="games-play-why" className="-mt-2 text-12 text-text-3">
          {t("games.playNowNeedsAccount")}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        <Button onClick={() => useDiscover.getState().viewServers(g.placeId)}>
          <Server size={14} strokeWidth={1.75} />
          {t("games.viewServers")}
        </Button>
        <Button
          variant="ghost"
          onClick={() => void copyText(String(g.placeId), t("games.placeIdWhat"))}
        >
          <Copy size={14} strokeWidth={1.75} />
          {t("games.copyPlace")}
        </Button>
      </div>
    </>
  );
});

function ShelfSkeleton() {
  return (
    <div aria-hidden className={SHELF}>
      {/* mirrors a Shelf tile: p-2, rounded-chip thumb, name, stats */}
      {Array.from({ length: 12 }, (_, i) => (
        <div key={i} className="animate-pulse p-2">
          <div className="aspect-video rounded-chip bg-[var(--skeleton)]" />
          <div className="mt-2 h-3 w-3/4 rounded-full bg-[var(--skeleton)]" />
          <div className="mt-1.5 h-2.5 w-1/2 rounded-full bg-[var(--skeleton)]" />
        </div>
      ))}
    </div>
  );
}

function ListSkeleton() {
  return (
    <div aria-hidden className="flex flex-col">
      {Array.from({ length: 10 }, (_, i) => (
        <div key={i} className="flex h-14 animate-pulse items-center gap-3 px-3">
          <span className="size-9 rounded-chip bg-[var(--skeleton)]" />
          <span className="h-3 w-1/3 rounded-full bg-[var(--skeleton)]" />
        </div>
      ))}
    </div>
  );
}
