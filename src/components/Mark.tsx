import { SantaHat } from "./SantaHat";

/** A square seen past the one in front of it: the corner that shows, a gap away. */
const BEHIND = "M3 0H7A3 3 0 0 1 9.828 2H6A4 4 0 0 0 2 6V9.828A3 3 0 0 1 0 7V3A3 3 0 0 1 3 0Z";

// RMI mark: three stacked rounded squares (docs/brand/icon-mono.svg), one colour from currentColor.
// Nothing overlaps, so the paler ones stay clean, and at size 20 every edge is on a whole pixel.
export function Mark({ size = 20, className }: { size?: number; className?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      aria-hidden="true"
      style={{ zoom: "var(--ui-scale, 1)", overflow: "visible" }}
      className={className}
    >
      <g fill="currentColor" transform="translate(2.4 2.4) scale(1.2)">
        <path d={BEHIND} opacity="0.5" />
        <path d={BEHIND} transform="translate(3 3)" opacity="0.75" />
        <rect x="6" y="6" width="10" height="10" rx="3" />
      </g>
      <SantaHat />
    </svg>
  );
}
