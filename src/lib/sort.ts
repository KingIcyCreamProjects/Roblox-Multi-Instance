// Drag-to-reorder motion shared by the account list and Favourites. The look is in index.css
// (.drag-ghost, .drag-slot): the grabbed row lifts into a ghost that follows the pointer, its own
// node stays in the list as the landing slot, and the neighbours slide around that slot.
import type { DropAnimation, Modifier } from "@dnd-kit/core";
import { DUR, EASE } from "./motion";

/** The neighbours' slide. */
export const SORT = { duration: DUR.base * 1000, easing: `cubic-bezier(${EASE.join()})` };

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
