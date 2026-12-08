// Drag-to-reorder motion shared by the account list and Favourites. The look is in index.css
// (.drag-ghost, .drag-slot): the grabbed row lifts into a ghost that follows the pointer, its own
// node stays in the list as the landing slot, and the neighbours slide around that slot.
import type { DropAnimation, Modifier } from "@dnd-kit/core";

/** The neighbours' slide. Mirrors --dur-base and --ease-out (dnd-kit takes numbers, not CSS vars). */
export const SORT = { duration: 180, easing: "cubic-bezier(0.16, 1, 0.3, 1)" };

/** The drop: the ghost flies into the slot, which stays lit until it lands. */
export const DROP: DropAnimation = {
  ...SORT,
  sideEffects: ({ active, dragOverlay }) => {
    active.node.dataset.landing = "";
    dragOverlay.node.dataset.settling = "";
    return () => {
      delete active.node.dataset.landing;
    };
  },
};

/** Rows only move up and down. */
export const lockX: Modifier = ({ transform }) => ({ ...transform, x: 0 });
