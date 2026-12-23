import "@/lib/i18n/accounts";
import {
  closestCenter,
  DndContext,
  DragOverlay,
  PointerSensor,
  useSensor,
  useSensors,
  type CollisionDetection,
  type DragEndEvent,
  type Modifier,
} from "@dnd-kit/core";
import { arrayMove, SortableContext, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import * as Tooltip from "@radix-ui/react-tooltip";
import clsx from "clsx";
import { FolderPlus, Plus, Search, X } from "lucide-react";
import { useReducedMotionConfig } from "motion/react";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { useSettings } from "@/app/useSettings";
import { keyLetter, useUi } from "@/app/store";
import { toast } from "@/components/Toasts";
import { Button } from "@/components/ui/Button";
import { Glider } from "@/components/ui/Glider";
import { EmptyState } from "@/features/home/EmptyState";
import { useElsewhere, useTargets } from "@/features/devices/elsewhere";
import { usePlay } from "@/features/playbar/usePlay";
import type { AccountView, AccountsList } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { DROP, lockX } from "@/lib/sort";
import { AccountRow, GroupGhost, GroupHeader, HEAD_H, RowGhost, SkeletonRows } from "./AccountRow";
import { startNewGroup } from "./AccountMenu";
import { Inspector, PANEL_W } from "./Inspector";
import {
  buildRows,
  cookiesIn,
  emptySel,
  move,
  pendingIn,
  select,
  selectGroup,
  type Row,
} from "./model";
import { useAccountActions, useAccounts } from "./useAccounts";

// Mirrors --row-h in tokens.css (comfortable 3rem / compact 2.5rem) at 100% UI scale; group
// headers are HEAD_H. Both are multiplied by the UI scale for the virtualizer.
const ROW_H = { comfortable: 48, compact: 40 } as const;

type UAData = { userAgentData?: { platform?: string } };
const isMac = /mac/i.test(
  (navigator as Navigator & UAData).userAgentData?.platform ?? navigator.userAgent,
);
// header buttons below 34rem: a square around the icon
const ICON_WHEN_NARROW = "shrink-0 @max-[34rem]:w-[var(--control-h)] @max-[34rem]:px-0";
// module-level: a fresh options object each render gives every row new grip listeners
const GRAB = { activationConstraint: { distance: 4 } };
// Group drags collapse the list, so the header's rect moves; keep the overlay on the pointer.
const onPointerY: Modifier = ({ activatorEvent, draggingNodeRect, transform }) =>
  activatorEvent instanceof MouseEvent && draggingNodeRect
    ? {
        ...transform,
        y:
          transform.y + activatorEvent.clientY - draggingNodeRect.top - draggingNodeRect.height / 2,
      }
    : transform;

const editable = (el: EventTarget | null) =>
  el instanceof HTMLElement &&
  (el.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName));

export function AccountsScreen() {
  const { data: list, isPending, refetch } = useAccounts();
  const openAdd = useUi((u) => u.openAdd);

  let body;
  if (isPending) {
    // the loaded layout's frame (list + side panel), so only the content fades in
    body = (
      <div className="flex h-full gap-4 px-7 pt-1 pb-3">
        <div role="status" aria-label={t("accounts.loading")} className="min-w-0 flex-1">
          <SkeletonRows />
        </div>
        <div aria-hidden className={clsx("glass-panel", PANEL_W)} />
      </div>
    );
  } else if (!list) {
    body = (
      <Column>
        <div role="alert" className="flex flex-col items-start gap-3 px-6 pt-10">
          <p className="text-14 text-text-1">{t("accounts.loadErr")}</p>
          <Button variant="primary" onClick={() => void refetch()}>
            {t("error.retry")}
          </Button>
        </div>
      </Column>
    );
  } else if (!list.accounts.length) {
    body = (
      <EmptyState
        onSignIn={() => openAdd("signin")}
        onImport={() => useUi.setState({ importOpen: true })}
      />
    );
  } else {
    body = <Loaded list={list} />;
  }
  return body;
}

/** Names a header button: in a narrow list it shrinks to its icon. */
function Hint({ text, children }: { text: string; children: React.ReactNode }) {
  return (
    <Tooltip.Root>
      <Tooltip.Trigger asChild>{children}</Tooltip.Trigger>
      <Tooltip.Portal>
        <Tooltip.Content
          sideOffset={6}
          className="glass z-50 rounded-chip px-2 py-1 text-12 text-text-1"
        >
          {text}
        </Tooltip.Content>
      </Tooltip.Portal>
    </Tooltip.Root>
  );
}

function Column({ children }: { children: React.ReactNode }) {
  return <div className="flex h-full flex-col px-7 pt-2">{children}</div>;
}

const LOCK_X = [lockX];
const ON_POINTER_Y = [onPointerY];

function Loaded({ list: passed }: { list: AccountsList }) {
  // Read at render, not only passed down: a drop writes the new order to the cache in the same
  // tick, but React Query tells its subscribers a task later. The render that ends the drag (it
  // clears `dragId`) must already show the new order, or the ghost flies back to the old slot.
  const list = useAccounts().data ?? passed;
  const sel = useUi((u) => u.sel);
  const setSel = useUi((u) => u.setSel);
  const selGroup = useUi((u) => u.selGroup);
  const { data: uiLayout } = useSettings((s) => `${s.ui.density}|${s.ui.scale}`);
  const act = useAccountActions();
  const { play } = usePlay();
  const [query, setQuery] = useState("");
  const collapsed = useUi((u) => u.collapsed);
  const [dropping, setDropping] = useState(false);
  /** row key being dragged (an account id or `group:<name>`): the ghost in the overlay */
  const [dragId, setDragId] = useState<string | null>(null);
  /** group being dragged: all groups render collapsed meanwhile, so only headers move */
  const dragGroup = dragId?.startsWith("group:") ? dragId.slice(6) : null;
  const reduced = !!useReducedMotionConfig();
  const scrollRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const foldTimer = useRef<ReturnType<typeof setTimeout>>(undefined);

  const groupOrder = useMemo(() => {
    const seen = new Set(list.groups);
    const g = [...list.groups];
    for (const a of list.accounts) {
      if (!seen.has(a.group)) {
        seen.add(a.group);
        g.push(a.group);
      }
    }
    return g;
  }, [list]);
  const rows = useMemo(
    () => buildRows(list, query, dragGroup ? new Set(groupOrder) : collapsed),
    [list, query, collapsed, dragGroup, groupOrder],
  );
  const selSet = useMemo(() => new Set(sel.ids), [sel.ids]);
  const order = useMemo(() => rows.flatMap((r) => (r.kind === "account" ? [r.a.id] : [])), [rows]);
  const orderSet = useMemo(() => new Set(order), [order]);
  const orderRef = useRef(order);
  orderRef.current = order;
  const keys = useMemo(() => rows.map((r) => r.key), [rows]);
  const elsewhere = useElsewhere();
  const searching = !!query.trim();
  const [densityStr, scaleStr] = (uiLayout ?? "comfortable|100").split("|");
  const scale = Number(scaleStr ?? 100) / 100;
  const rowH = ROW_H[densityStr === "compact" ? "compact" : "comfortable"] * scale;
  const headH = HEAD_H * scale;

  const dragAt = dragId ? keys.indexOf(dragId) : -1;
  const v = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => (rows[i].kind === "group" ? headH : rowH),
    getItemKey: (i) => rows[i].key,
    overscan: 10,
    // the list fades out over its first and last 24px: the cursor row stops clear of them
    scrollPaddingStart: 24 * scale,
    scrollPaddingEnd: 24 * scale,
    // the dragged row stays mounted when auto-scroll carries it out of the window: it is the
    // landing slot, and dnd-kit sorts around its node
    rangeExtractor: (range) => {
      const at = defaultRangeExtractor(range);
      return dragAt < 0 || at.includes(dragAt) ? at : [...at, dragAt].sort((a, b) => a - b);
    },
  });
  useEffect(() => v.measure(), [rowH, headH, v]);

  // A search hides rows: selected accounts, anchor and cursor it hides leave the selection,
  // so no entry point acts on hidden rows and ArrowDown from search picks the first visible hit.
  useEffect(() => {
    if (!searching) return;
    const cur = useUi.getState().sel;
    const ids = cur.ids.filter((id) => orderSet.has(id));
    const anchor = cur.anchor && orderSet.has(cur.anchor) ? cur.anchor : null;
    const cursor = cur.cursor && orderSet.has(cur.cursor) ? cur.cursor : null;
    if (ids.length < cur.ids.length || anchor !== cur.anchor || cursor !== cur.cursor)
      setSel({ ids, anchor, cursor });
  }, [searching, orderSet, setSel]);
  // targets cached before any row menu opens: its "Run on" item must not pop in after opening
  useTargets();

  // Keep the keyboard cursor in view (not on a rows rebuild: a presence update must not snap back).
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  useEffect(() => {
    // a clicked row is already under the pointer: moving it could put a double-click on its neighbour
    if (!sel.cursor || scrollRef.current?.dataset.mouse) return;
    const i = rowsRef.current.findIndex((r) => r.key === sel.cursor);
    // the first account brings its group header with it
    if (i >= 0) v.scrollToIndex(i === 1 ? 0 : i, { align: "auto" });
  }, [sel.cursor, v]);

  // Ctrl/Cmd+F, or just start typing, to search.
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && !e.shiftKey && keyLetter(e) === "f") {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
        return;
      }
      if (mod || e.altKey || e.key.length !== 1 || e.key === " " || editable(e.target)) return;
      if (document.querySelector('[role="dialog"],[role="menu"]')) return;
      e.preventDefault();
      setQuery((q) => q + e.key);
      searchRef.current?.focus();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const focusList = () => scrollRef.current?.focus({ preventScroll: true });
  const clearSearch = () => {
    setQuery("");
    searchRef.current?.focus();
  };

  const pick = useCallback(
    (e: MouseEvent, id: string, force?: "replace") => {
      const mode = force ?? (e.shiftKey ? "range" : e.ctrlKey || e.metaKey ? "toggle" : "replace");
      setSel(select(useUi.getState().sel, orderRef.current, id, mode));
      scrollRef.current?.focus({ preventScroll: true });
    },
    [setSel],
  );
  const open = useCallback((id: string) => play([id]), [play]);

  const groupIds = (name: string) =>
    rows.find((r): r is Extract<Row, { kind: "group" }> => r.kind === "group" && r.name === name)
      ?.ids ?? [];

  const moveAccount = (id: string, d: number) => {
    const a = byId.get(id);
    if (!a || searching) return;
    const ids = groupIds(a.group);
    const i = ids.indexOf(id);
    const j = i + d;
    if (!Number.isFinite(d) || j < 0 || j >= ids.length) return;
    if (byId.get(ids[j])?.pinned !== a.pinned) return;
    void act.reorder(a.group, arrayMove(ids, i, j));
  };
  const moveGroup = (name: string, d: number) => {
    const i = groupOrder.indexOf(name);
    let j = i + d;
    // empty groups have no header on screen: step over them, or the move looks like nothing happened
    while (groupOrder[j] !== undefined && !list.accounts.some((a) => a.group === groupOrder[j]))
      j += d;
    if (searching || j < 0 || j >= groupOrder.length) return;
    void act.reorderGroups(arrayMove(groupOrder, i, j));
  };
  const moveGroupRef = useRef(moveGroup);
  moveGroupRef.current = moveGroup;
  const renameGroupRef = useRef(act.renameGroup);
  renameGroupRef.current = act.renameGroup;

  const onToggleGroup = useCallback(
    (name: string, wasCollapsed: boolean, ids: string[]) => {
      const cur = useUi.getState().sel;
      if (!wasCollapsed && cur.cursor && ids.includes(cur.cursor)) setSel({ ...cur, cursor: null });
      // index.css slides the rows for this one change (never while scrolling or dragging)
      const box = scrollRef.current;
      if (box) {
        box.dataset.folding = "";
        clearTimeout(foldTimer.current);
        foldTimer.current = setTimeout(() => delete box.dataset.folding, 220);
      }
      useUi.setState(({ collapsed: c }) => {
        const n = new Set(c);
        if (n.has(name)) n.delete(name);
        else n.add(name);
        return { collapsed: n };
      });
    },
    [setSel],
  );
  const onSelectGroup = useCallback(
    (
      name: string,
      ids: string[],
      wasCollapsed: boolean,
      e: { ctrlKey: boolean; metaKey: boolean },
    ) =>
      e.ctrlKey || e.metaKey
        ? setSel(selectGroup(useUi.getState().sel, ids))
        : useUi.getState().selectGroupOf(name, ids, wasCollapsed),
    [setSel],
  );
  const onMoveGroup = useCallback((name: string, d: number) => moveGroupRef.current(name, d), []);
  const onPlayGroup = useCallback((ids: string[]) => play(ids), [play]);
  const onRenameGroup = useCallback(
    (name: string, to: string) => void renameGroupRef.current(name, to),
    [],
  );

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.target !== e.currentTarget) return;
    const mod = e.ctrlKey || e.metaKey;
    const k = e.key;
    // a held key must not remove account after account, or launch over and over
    if (e.repeat && ["Delete", "Backspace", "Enter"].includes(k)) return e.preventDefault();
    const cursor = sel.cursor;
    // a search hides rows; never delete or launch selected accounts the user can't see
    const shown = searching ? sel.ids.filter((id) => orderSet.has(id)) : sel.ids;
    if (k === "ArrowDown" || k === "ArrowUp" || k === "Home" || k === "End") {
      e.preventDefault();
      const d = k === "ArrowDown" ? 1 : k === "ArrowUp" ? -1 : k === "End" ? Infinity : -Infinity;
      if (e.altKey && cursor) return moveAccount(cursor, d);
      setSel(move(sel, order, d, e.shiftKey ? "range" : mod ? "cursor" : "replace"));
    } else if (k === " " && cursor) {
      e.preventDefault();
      setSel(select(sel, order, cursor, "toggle"));
    } else if (k === "Enter") {
      const ids = shown.length ? shown : cursor && orderSet.has(cursor) ? [cursor] : [];
      if (ids.length) play(ids);
    } else if (k === "Delete" || (k === "Backspace" && e.metaKey)) {
      e.preventDefault();
      if (!shown.length) return;
      // the cursor moves to the next row left (the previous one at the end), not back to the top
      const shownSet = new Set(shown);
      const at = cursor && shownSet.has(cursor) ? order.indexOf(cursor) : -1;
      const left = (id: string) => !shownSet.has(id);
      const next =
        at < 0
          ? undefined
          : (order.slice(at + 1).find(left) ?? order.slice(0, at).reverse().find(left));
      if (next) setSel({ ids: [next], anchor: next, cursor: next });
      else if (at >= 0) setSel(emptySel);
      void act.remove(shown);
    } else if (k === "F2" && cursor) {
      e.preventDefault();
      setSel(select(sel, order, cursor, "replace"));
      useUi.getState().focusField("alias", cursor);
    } else if (mod && keyLetter(e) === "a") {
      e.preventDefault();
      setSel({ ids: order, anchor: order[0] ?? null, cursor: sel.cursor ?? order[0] ?? null });
    } else if (k === "Escape" && sel.ids.length) {
      setSel({ ...emptySel, cursor });
    }
  };

  const sensors = useSensors(useSensor(PointerSensor, GRAB));
  const byId = useMemo(() => new Map(list.accounts.map((a) => [a.id, a])), [list]);
  // Rows only sort within their own group and pinned block; headers only among headers.
  const collide = useCallback<CollisionDetection>(
    (args) => {
      const from = String(args.active.id);
      const me = byId.get(from);
      const y = args.pointerCoordinates?.y;
      const r = args.collisionRect;
      return closestCenter({
        ...args,
        // judged from the pointer, not the dragged rect: a group drag collapses the list under it
        collisionRect: y == null ? r : { ...r, top: y - r.height / 2, bottom: y + r.height / 2 },
        droppableContainers: args.droppableContainers.filter((c) => {
          const id = String(c.id);
          if (from.startsWith("group:")) return id.startsWith("group:");
          const o = byId.get(id);
          return !!me && !!o && o.group === me.group && o.pinned === me.pinned;
        }),
      });
    },
    [byId],
  );
  const onDragStart = useCallback(
    ({ active }: { active: { id: string | number } }) => setDragId(String(active.id)),
    [],
  );
  const onDragCancel = useCallback(() => setDragId(null), []);
  const onDragEnd = ({ active, over }: DragEndEvent) => {
    setDragId(null);
    // a search typed mid-drag hides rows: the order on screen is not the whole group
    if (!over || active.id === over.id || searching) return;
    const from = String(active.id);
    const to = String(over.id);
    const groupOf = (key: string) =>
      key.startsWith("group:") ? key.slice(6) : byId.get(key)?.group;
    if (from.startsWith("group:")) {
      const target = groupOf(to);
      if (!target) return;
      void act.reorderGroups(
        arrayMove(groupOrder, groupOrder.indexOf(from.slice(6)), groupOrder.indexOf(target)),
      );
      return;
    }
    const g = groupOf(from);
    // ponytail: drops across groups are ignored; "Move to group" covers it
    if (to.startsWith("group:") || !g || groupOf(to) !== g) return;
    const ids = groupIds(g);
    void act.reorder(g, arrayMove(ids, ids.indexOf(from), ids.indexOf(to)));
  };

  const newGroup = useCallback(() => startNewGroup(useUi.getState().sel.ids), []);
  const total = list.accounts.length;
  // Remove (side panel, row menu) takes the focused button away with the account: carry on from
  // the list instead of nowhere. The menu hands focus back a task later, so look after that.
  const lastTotal = useRef(total);
  useEffect(() => {
    const fewer = total < lastTotal.current;
    lastTotal.current = total;
    if (!fewer) return;
    const id = setTimeout(() => document.activeElement === document.body && focusList(), 50);
    return () => clearTimeout(id);
  }, [total]);
  const groupMode = useMemo(
    () => selGroup !== null && sel.ids.every((id) => byId.get(id)?.group === selGroup),
    [selGroup, sel.ids, byId],
  );
  const destOf = (a: AccountView) => a.launchTarget ?? list.groupTargets[a.group];
  const dragRow = dragId ? byId.get(dragId) : undefined;
  return (
    <div className="flex h-full gap-4 px-7 pt-1 pb-3">
      <section aria-label={t("nav.accounts")} className="@container flex min-w-0 flex-1 flex-col">
        <div className="flex h-11 shrink-0 items-center gap-2 pb-1">
          <div className="relative w-[16.25rem] min-w-[7.5rem] shrink">
            <Search
              size={14}
              strokeWidth={1.75}
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-[10px] -translate-y-1/2 text-text-3"
            />
            <input
              ref={searchRef}
              type="search"
              value={query}
              aria-label={t("accounts.search")}
              placeholder={
                total > 1 ? t("accounts.searchN", { n: total }) : t("accounts.searchShort")
              }
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  setQuery("");
                  focusList();
                } else if (e.key === "ArrowDown") {
                  e.preventDefault();
                  focusList();
                  if (!sel.cursor) setSel(move(sel, order, 1, "replace"));
                }
              }}
              className="h-[var(--control-h)] w-full rounded-control bg-field pr-8 pb-0.5 pl-8 @[34rem]:pr-14 text-13 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline)] transition-shadow duration-[var(--dur-quick)] placeholder:text-text-3 hover:shadow-[inset_0_0_0_1px_var(--hairline-strong)] focus-visible:shadow-[var(--focus-ring)] [&::-webkit-search-cancel-button]:hidden"
            />
            {query ? (
              <button
                type="button"
                aria-label={t("accounts.clearSearch")}
                onClick={clearSearch}
                className="absolute top-1/2 right-1 inline-grid size-6 -translate-y-1/2 place-items-center rounded-chip text-text-3 transition-colors duration-[var(--dur-quick)] hover:bg-surface-4 hover:text-text-1"
              >
                <X size={14} strokeWidth={1.75} />
              </button>
            ) : (
              <kbd className="pointer-events-none absolute hidden @[34rem]:block top-1/2 right-2.5 -translate-y-1/2 font-sans text-12 text-text-3">
                {t(isMac ? "accounts.searchKeyMac" : "accounts.searchKey")}
              </kbd>
            )}
          </div>
          {searching && (
            <span className="shrink-0 text-12 whitespace-nowrap text-text-3 tnum">
              {t("accounts.countOf", { n: order.length, total })}
            </span>
          )}
          <Hint text={t("accounts.newGroup")}>
            <Button className={clsx("ml-auto", ICON_WHEN_NARROW)} onClick={newGroup}>
              <FolderPlus size={14} strokeWidth={1.75} />
              <span className="sr-only @[34rem]:not-sr-only">{t("accounts.newGroup")}</span>
            </Button>
          </Hint>
          <Hint text={t("accounts.add")}>
            <Button className={ICON_WHEN_NARROW} onClick={() => useUi.getState().openAdd("signin")}>
              <Plus size={14} strokeWidth={1.75} />
              <span className="sr-only @[34rem]:not-sr-only">{t("accounts.add")}</span>
            </Button>
          </Hint>
        </div>

        <div
          className={clsx(
            "relative min-h-0 flex-1",
            dropping && "outline-2 -outline-offset-4 outline-accent-text outline-dashed",
          )}
          onDragOver={(e) => {
            if (!e.dataTransfer.types.includes("text/plain")) return;
            e.preventDefault();
            setDropping(true);
          }}
          onDragLeave={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDropping(false);
          }}
          onDrop={(e) => {
            setDropping(false);
            const text = e.dataTransfer.getData("text/plain");
            if (!text) return;
            e.preventDefault();
            const cookies = cookiesIn(text);
            const pairs = cookies.length ? [] : pendingIn(text);
            if (cookies.length) useUi.getState().openAdd("cookies", cookies.join("\n"));
            else if (pairs.length) useUi.getState().openAdd("pending", pairs.join("\n"));
            else toast(t("drop.none"));
          }}
        >
          {rows.length === 0 ? (
            <div className="flex flex-col items-start gap-3 pt-6">
              <p className="max-w-full text-14 [overflow-wrap:anywhere] text-text-1">
                {t("accounts.noMatch", { q: query.trim() })}
              </p>
              <Button onClick={clearSearch}>{t("accounts.clearSearch")}</Button>
            </div>
          ) : (
            <div
              ref={scrollRef}
              role="grid"
              aria-label={t("accounts.listLabel")}
              aria-multiselectable
              aria-rowcount={rows.length}
              aria-activedescendant={sel.cursor ? `row-${sel.cursor}` : undefined}
              tabIndex={0}
              onKeyDown={(e) => {
                delete e.currentTarget.dataset.mouse;
                onKeyDown(e);
              }}
              onPointerDown={(e) => (e.currentTarget.dataset.mouse = "1")}
              // focus left the list: an old click must not hide the ring when Tab comes back
              onBlur={(e) => {
                if (!e.currentTarget.contains(e.relatedTarget))
                  delete e.currentTarget.dataset.mouse;
              }}
              onFocus={(e) => {
                // first arrow press picks the first row; with a selection, resume there
                if (e.target !== e.currentTarget || sel.cursor) return;
                // first shown selected row (a collapsed group's rows are hidden)
                const cursor = rows.find((r) => r.kind === "account" && selSet.has(r.a.id));
                if (cursor?.kind === "account") setSel({ ...sel, cursor: cursor.a.id });
              }}
              // stable gutter: rows do not shift when the list starts or stops overflowing
              className={clsx(
                // the scrollbar sits in the gap to the side panel, so rows end where the buttons do
                "accounts-grid -mr-2.5 h-full overflow-y-auto pb-6 outline-none [scrollbar-gutter:stable]",
                // a mask would clip the ghost dragged past the list's edge
                !dragId && "fade-b",
              )}
            >
              <DndContext
                sensors={sensors}
                collisionDetection={collide}
                modifiers={LOCK_X}
                onDragStart={onDragStart}
                onDragCancel={onDragCancel}
                onDragEnd={onDragEnd}
              >
                <SortableContext items={keys} strategy={verticalListSortingStrategy}>
                  <div role="rowgroup" className="relative" style={{ height: v.getTotalSize() }}>
                    {/* not while dragging: the rows move out from under it */}
                    {!dragId && <Glider className="pill-soft" on="[data-picked]" />}
                    {v.getVirtualItems().map((vi) => {
                      const r = rows[vi.index];
                      if (r.kind === "group") {
                        return (
                          <GroupHeader
                            key={r.key}
                            name={r.name}
                            ids={r.ids}
                            index={vi.index}
                            count={r.ids.length}
                            total={r.total}
                            collapsed={r.collapsed}
                            start={vi.start}
                            selected={selGroup === r.name && r.ids.every((id) => selSet.has(id))}
                            dragDisabled={searching}
                            onToggle={onToggleGroup}
                            onSelect={onSelectGroup}
                            onMove={onMoveGroup}
                            onNewGroup={newGroup}
                            onPlay={onPlayGroup}
                            onRename={onRenameGroup}
                          />
                        );
                      }
                      const selected = selSet.has(r.a.id);
                      const whereDevice =
                        r.a.userId !== null ? elsewhere.get(r.a.userId)?.device : undefined;
                      return (
                        <AccountRow
                          key={r.key}
                          a={r.a}
                          index={vi.index}
                          start={vi.start}
                          selected={selected}
                          active={sel.cursor === r.a.id}
                          whereDevice={whereDevice}
                          dest={destOf(r.a)}
                          mark={
                            !selected || groupMode
                              ? null
                              : dragId || sel.ids.length > 1
                                ? "own"
                                : "slide"
                          }
                          dragDisabled={searching}
                          onPick={pick}
                          onOpen={open}
                        />
                      );
                    })}
                  </div>
                </SortableContext>
                <DragOverlay
                  zIndex={50}
                  dropAnimation={reduced ? null : DROP}
                  modifiers={dragGroup ? ON_POINTER_Y : undefined}
                >
                  {dragGroup ? (
                    <GroupGhost name={dragGroup} count={groupIds(dragGroup).length} />
                  ) : dragRow ? (
                    <RowGhost a={dragRow} dest={destOf(dragRow)} />
                  ) : null}
                </DragOverlay>
              </DndContext>
            </div>
          )}
        </div>
      </section>
      <Inspector list={list} />
    </div>
  );
}
