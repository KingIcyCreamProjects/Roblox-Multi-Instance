import "@/lib/i18n/discover";
import {
  closestCenter,
  DndContext,
  DragOverlay,
  KeyboardSensor,
  MeasuringStrategy,
  PointerSensor,
  useSensor,
  useSensors,
  type DragCancelEvent,
  type DragEndEvent,
  type DragOverEvent,
  type DragStartEvent,
  type UniqueIdentifier,
} from "@dnd-kit/core";
import {
  arrayMove,
  defaultAnimateLayoutChanges,
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
  type AnimateLayoutChanges,
} from "@dnd-kit/sortable";
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { GripVertical, Link2, MapPin, Trash2 } from "lucide-react";
import { useReducedMotionConfig } from "motion/react";
import { memo, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { toast } from "@/components/Toasts";
import { Button } from "@/components/ui/Button";
import { Glider } from "@/components/ui/Glider";
import { IconButton } from "@/components/ui/IconButton";
import { ago } from "@/features/accounts/model";
import { call, type Favorite, type Recent } from "@/lib/ipc";
import { flow } from "@/lib/flow";
import { t } from "@/lib/i18n";
import { reportError } from "@/lib/report";
import { DROP, lockX, SORT } from "@/lib/sort";
import {
  ErrorLine,
  FAV_KEY,
  FieldLabel,
  inputCls,
  PanelEmpty,
  PanelTitle,
  pickRowCls,
  Quiet,
  RECENTS_KEY,
  sendToBar,
  Split,
  Thumb,
  useKept,
} from "./shared";

const GRAB = { activationConstraint: { distance: 4 } };
const KEYS = { coordinateGetter: sortableKeyboardCoordinates };
// rows are measured outside a drag too, so they can slide when one is removed or put back
const MEASURE = { droppable: { strategy: MeasuringStrategy.Always } };
const slide: AnimateLayoutChanges = (a) => defaultAnimateLayoutChanges({ ...a, wasDragging: true });

/** Move `from` to where `to` sits; `order` follows the new positions. */
export function reorderFavs(list: Favorite[], from: string, to: string): Favorite[] {
  const i = list.findIndex((f) => f.id === from);
  const j = list.findIndex((f) => f.id === to);
  if (i < 0 || j < 0 || i === j) return list;
  return arrayMove(list, i, j).map((f, order) => ({ ...f, order }));
}

/** Undo of a remove: today's order (edits since the remove kept) with the restored id put
 * back at its old position. */
export function undoOrder(qc: QueryClient, at: number, id: string): string[] {
  const ids = (qc.getQueryData<Favorite[]>(FAV_KEY) ?? []).map((x) => x.id).filter((x) => x !== id);
  ids.splice(Math.max(0, Math.min(at, ids.length)), 0, id);
  return ids;
}

/** "Removed {name}" with Undo, which adds it back at its old position `at`. Every remove of a
 *  favourite (this tab, the Games star) gives the same way back. */
export function removedToast(qc: QueryClient, f: Favorite, at: number) {
  toast(t("favs.removed", { name: f.name }), {
    label: t("accounts.undo"),
    run: () =>
      void call("favorites_add", { placeId: f.placeId, name: f.name, privateLink: f.privateLink })
        .then((back) => call("favorites_reorder", { ids: undoOrder(qc, at, back.id) }))
        .catch(reportError)
        .finally(() => void qc.invalidateQueries({ queryKey: FAV_KEY })),
  });
}

const LOCK_X = [lockX];

export function Favorites() {
  const qc = useQueryClient();
  const [pick, setPick] = useKept<string | null>("favs.pick", null);
  const rows = useRef<HTMLUListElement>(null);
  /** favourite being dragged: the ghost in the overlay */
  const [dragId, setDragId] = useState<string | null>(null);
  const reduced = !!useReducedMotionConfig();
  // read here, in the component that ends the drag: the drop's render must show the new order
  const q = useQuery({
    queryKey: FAV_KEY,
    queryFn: () => call("favorites_list"),
    meta: { silent: true },
  });
  const cur = q.data?.find((f) => f.id === pick) ?? q.data?.[0];
  const drag = q.data?.find((f) => f.id === dragId);
  const sensors = useSensors(useSensor(PointerSensor, GRAB), useSensor(KeyboardSensor, KEYS));
  const resync = (e: unknown) => {
    reportError(e);
    void qc.invalidateQueries({ queryKey: FAV_KEY });
  };
  /** Optimistic edit: an in-flight refetch (sent before the edit) must not overwrite it. */
  const optimistic = (fn: (l: Favorite[] | undefined) => Favorite[] | undefined) => {
    void qc.cancelQueries({ queryKey: FAV_KEY });
    qc.setQueryData<Favorite[]>(FAV_KEY, fn);
  };
  const onDragEnd = ({ active, over }: DragEndEvent) => {
    setDragId(null);
    if (!q.data || !over) return;
    const next = reorderFavs(q.data, String(active.id), String(over.id));
    if (next === q.data) return;
    optimistic(() => next);
    call("favorites_reorder", { ids: next.map((f) => f.id) }).catch(resync);
  };
  // screen readers hear the game's name in catalog text, not dnd-kit's English and raw ids
  const nameOf = (id: UniqueIdentifier) => q.data?.find((f) => f.id === id)?.name ?? "";
  const accessibility = {
    screenReaderInstructions: { draggable: t("favs.dnd.help") },
    announcements: {
      onDragStart: ({ active }: DragStartEvent) => t("favs.dnd.start", { name: nameOf(active.id) }),
      onDragOver: ({ active, over }: DragOverEvent) =>
        over ? t("favs.dnd.over", { name: nameOf(active.id), to: nameOf(over.id) }) : undefined,
      onDragEnd: ({ active, over }: DragEndEvent) =>
        over
          ? t("favs.dnd.end", { name: nameOf(active.id), to: nameOf(over.id) })
          : t("favs.dnd.cancel", { name: nameOf(active.id) }),
      onDragCancel: ({ active }: DragCancelEvent) =>
        t("favs.dnd.cancel", { name: nameOf(active.id) }),
    },
  };
  const update = (f: Favorite, patch: { name?: string; privateLink?: string | null }) => {
    optimistic((l) => l?.map((x) => (x.id === f.id ? { ...x, ...patch } : x)));
    call("favorites_update", { id: f.id, patch }).catch(resync);
  };
  const remove = (f: Favorite) => {
    const all = q.data ?? [];
    const at = all.findIndex((x) => x.id === f.id);
    // on to its neighbour, not back to the top; Remove goes away with it, so focus moves there too
    const next = all[at + 1] ?? all[at - 1];
    if (next) {
      setPick(next.id);
      rows.current?.querySelector<HTMLElement>(`[data-fav="${CSS.escape(next.id)}"]`)?.focus();
    }
    optimistic((l) => l?.filter((x) => x.id !== f.id));
    call("favorites_remove", { id: f.id }).then(() => removedToast(qc, f, at), resync);
  };

  const favIds = useMemo(() => q.data?.map((f) => f.id) ?? [], [q.data]);
  let body;
  if (q.isPending)
    body = (
      <div aria-hidden className="flex flex-col gap-0.5">
        {Array.from({ length: 4 }, (_, i) => (
          <div key={i} className="flex h-14 animate-pulse items-center gap-3 pr-3 pl-9">
            <span className="size-9 rounded-chip bg-[var(--skeleton)]" />
            <span className="h-3 w-1/3 rounded-full bg-[var(--skeleton)]" />
          </div>
        ))}
      </div>
    );
  else if (q.isError)
    body = (
      <ErrorLine message={t("favs.loadErr")} busy={q.isFetching} retry={() => void q.refetch()} />
    );
  else if (!q.data.length) body = <Quiet>{t("favs.empty")}</Quiet>;
  else
    body = (
      <DndContext
        sensors={sensors}
        collisionDetection={closestCenter}
        modifiers={LOCK_X}
        measuring={MEASURE}
        onDragStart={({ active }) => setDragId(String(active.id))}
        onDragCancel={() => setDragId(null)}
        onDragEnd={onDragEnd}
        accessibility={accessibility}
      >
        <SortableContext items={favIds} strategy={verticalListSortingStrategy}>
          <ul ref={rows} className="flex flex-col gap-0.5" aria-label={t("favs.title")}>
            {/* not while dragging: the rows move out from under it */}
            {!dragId && <Glider className="pill-soft" on="[data-picked]" />}
            {q.data.map((f) => (
              <FavRow key={f.id} f={f} on={cur?.id === f.id} onPick={setPick} />
            ))}
          </ul>
        </SortableContext>
        <DragOverlay zIndex={50} dropAnimation={reduced ? null : DROP}>
          {drag ? <FavGhost f={drag} /> : null}
        </DragOverlay>
      </DndContext>
    );

  const list = (
    <div className="fade-b -mx-1 min-h-0 flex-1 overflow-auto px-1 pb-6">
      <section aria-labelledby="favs-h">
        <h2 id="favs-h" className="mb-2 text-12 font-medium text-text-3">
          {t("favs.title")}
        </h2>
        {body}
      </section>
      <Recents />
    </div>
  );
  return (
    <Split
      label={t("favs.title")}
      list={list}
      panel={
        cur ? (
          <div key={cur.id} className="flex flex-1 flex-col gap-4">
            <PanelTitle title={cur.name} />
            <label className="flex flex-col gap-1.5">
              <FieldLabel>{t("favs.name")}</FieldLabel>
              <InlineText
                label={t("favs.name")}
                maxLength={100}
                value={cur.name}
                onCommit={(name) => name.trim() && update(cur, { name: name.trim() })}
              />
            </label>
            <label className="flex flex-col gap-1.5">
              <FieldLabel>{t("favs.link")}</FieldLabel>
              <InlineText
                label={t("favs.link")}
                placeholder={t("favs.linkPlaceholder")}
                pii={!!cur.privateLink}
                value={cur.privateLink ?? ""}
                onCommit={(v) => update(cur, { privateLink: v.trim() || null })}
              />
            </label>
            <div className="flex">
              <Button
                variant="primary"
                onClick={() => sendToBar(cur.privateLink ?? String(cur.placeId), cur.name)}
              >
                <MapPin size={14} strokeWidth={1.75} />
                {t("games.setDest")}
              </Button>
            </div>
            <Button
              variant="ghost"
              className="mt-auto -ml-3.5 self-start text-text-2 hover:text-error!"
              // the second click of a double-click lands on the next favourite's Remove
              onClick={(e) => e.detail < 2 && remove(cur)}
            >
              <Trash2 size={14} strokeWidth={1.75} />
              {t("favs.remove")}
            </Button>
          </div>
        ) : (
          <PanelEmpty>{t("discover.pick")}</PanelEmpty>
        )
      }
    />
  );
}

/** Thumbnail, name and private-link mark: the list row and its drag ghost draw the same. */
function FavCells({ f }: { f: Favorite }) {
  return (
    <>
      <Thumb src={f.thumbnail} className="size-9 shrink-0 rounded-chip" />
      <span className="min-w-0 flex-1 truncate text-14 font-medium text-text-1">{f.name}</span>
      {f.privateLink && (
        <span className="flex items-center gap-1 text-12 text-text-3">
          <Link2 size={12} strokeWidth={1.75} aria-hidden />
          {t("dest.private")}
        </span>
      )}
    </>
  );
}

const FavRow = memo(function FavRow({
  f,
  on,
  onPick,
}: {
  f: Favorite;
  on: boolean;
  onPick: (id: string) => void;
}) {
  const s = useSortable({ id: f.id, transition: SORT, animateLayoutChanges: slide });
  return (
    <li
      ref={s.setNodeRef}
      style={{
        transform: s.transform ? `translate3d(0, ${s.transform.y}px, 0)` : undefined,
        transition: s.transition,
      }}
      className={clsx(
        "relative h-14 [--slot-inset:0]",
        // dragged: the row is in the overlay, this node is the slot it lands in
        s.isDragging ? "drag-slot" : pickRowCls,
      )}
      data-hov
      data-picked={on || undefined}
    >
      {/* its own box: dnd-kit measures the outer one */}
      <div ref={flow} className="flex h-full items-center gap-1 pl-1">
        <button
          type="button"
          aria-label={t("favs.drag", { name: f.name })}
          className="inline-grid size-7 shrink-0 cursor-grab touch-none place-items-center rounded-chip text-text-3 transition-colors duration-[var(--dur-quick)] hover:bg-surface-4 hover:text-text-1"
          {...s.attributes}
          {...s.listeners}
        >
          <GripVertical size={14} strokeWidth={1.75} />
        </button>
        <button
          type="button"
          data-fav={f.id}
          aria-pressed={on}
          onClick={() => onPick(f.id)}
          className="flex h-full min-w-0 flex-1 items-center gap-3 rounded-control pr-3 text-left focus-visible:shadow-[inset_0_0_0_2px_var(--accent-text)]"
        >
          <FavCells f={f} />
        </button>
      </div>
    </li>
  );
});

/** The favourite in the air (DragOverlay): the same cells, no handlers. */
function FavGhost({ f }: { f: Favorite }) {
  return (
    // the plain outer box is what dnd-kit measures for the drop; the lift scale is on the inner one
    <div className="h-14">
      <div className="drag-ghost flex h-full items-center gap-1 rounded-control pl-1">
        <span className="inline-grid size-7 shrink-0 place-items-center text-text-1">
          <GripVertical size={14} strokeWidth={1.75} />
        </span>
        <span className="flex min-w-0 flex-1 items-center gap-3 pr-3">
          <FavCells f={f} />
        </span>
      </div>
    </div>
  );
}

/** Field that saves on blur or Enter; Esc reverts. */
function InlineText({
  label,
  value,
  placeholder,
  pii,
  maxLength = 200,
  onCommit,
}: {
  label: string;
  value: string;
  placeholder?: string;
  pii?: boolean;
  maxLength?: number;
  onCommit: (v: string) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const cancelled = useRef(false);
  const commit = () => {
    if (!cancelled.current && draft !== null && draft !== value) onCommit(draft);
    cancelled.current = false;
    setDraft(null);
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") e.currentTarget.blur();
    if (e.key === "Escape") {
      e.stopPropagation();
      cancelled.current = true;
      setDraft(null);
      e.currentTarget.blur();
    }
  };
  return (
    <input
      aria-label={label}
      placeholder={placeholder}
      value={draft ?? value}
      maxLength={maxLength}
      onChange={(e) => {
        cancelled.current = false;
        setDraft(e.target.value);
      }}
      onBlur={commit}
      onKeyDown={onKey}
      data-pii={pii || undefined}
      className={clsx(inputCls, "w-full")}
    />
  );
}

function Recents() {
  const qc = useQueryClient();
  const q = useQuery({
    queryKey: RECENTS_KEY,
    queryFn: () => call("recents_list"),
    meta: { silent: true },
  });
  const [clearing, setClearing] = useState(false);
  const [asking, setAsking] = useState(false);
  const clear = async () => {
    setClearing(true);
    try {
      await call("recents_clear");
      qc.setQueryData<Recent[]>(RECENTS_KEY, []);
    } catch (e) {
      reportError(e);
    } finally {
      setClearing(false);
    }
  };

  let body;
  if (q.isPending)
    body = (
      <div aria-hidden className="flex flex-col gap-0.5">
        {Array.from({ length: 2 }, (_, i) => (
          <div key={i} className="flex h-14 animate-pulse items-center gap-3 pr-3 pl-9">
            <span className="size-9 rounded-chip bg-[var(--skeleton)]" />
            <span className="h-3 w-1/3 rounded-full bg-[var(--skeleton)]" />
          </div>
        ))}
      </div>
    );
  else if (q.isError)
    body = (
      <ErrorLine
        message={t("recents.loadErr")}
        busy={q.isFetching}
        retry={() => void q.refetch()}
      />
    );
  else if (!q.data.length) body = <Quiet>{t("recents.empty")}</Quiet>;
  else
    body = (
      <ul className="flex flex-col gap-0.5" aria-label={t("recents.title")}>
        <Glider hoverOnly />
        {q.data.map((r) => (
          <li
            key={`${r.placeId}-${r.lastPlayedAt}`}
            ref={flow}
            className="flex h-14 items-center gap-3 rounded-control pr-2 pl-9"
            data-hov
          >
            <Thumb src={r.thumbnail} className="size-9 shrink-0 rounded-chip" />
            <span className="min-w-0 flex-1 truncate text-14 text-text-1">{r.name}</span>
            <span className="text-12 text-text-3">{ago(r.lastPlayedAt)}</span>
            <IconButton
              label={t("games.setDest")}
              onClick={() => sendToBar(String(r.placeId), r.name)}
            >
              <MapPin size={15} strokeWidth={1.75} />
            </IconButton>
          </li>
        ))}
      </ul>
    );

  return (
    <section aria-labelledby="recents-h" className="mt-6">
      <div className="mb-2 flex items-center gap-3">
        <h2 id="recents-h" className="flex-1 text-12 font-medium text-text-3">
          {t("recents.title")}
        </h2>
        {/* the whole history, no undo: asks first, like Unblock all */}
        {asking ? (
          <>
            <span role="status" className="text-13 text-text-2">
              {t("recents.clearAsk")}
            </span>
            <Button
              sm
              variant="danger"
              onClick={() => {
                setAsking(false);
                void clear();
              }}
            >
              {t("recents.clear")}
            </Button>
            <Button autoFocus sm variant="ghost" onClick={() => setAsking(false)}>
              {t("set.cancel")}
            </Button>
          </>
        ) : (
          <Button
            sm
            variant="ghost"
            disabled={!q.data?.length || clearing}
            onClick={() => setAsking(true)}
          >
            {clearing ? t("recents.clearing") : t("recents.clear")}
          </Button>
        )}
      </div>
      {body}
    </section>
  );
}
