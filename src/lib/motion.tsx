import { LazyMotion, useIsPresent, type FeatureBundle } from "motion/react";
import { createContext, useContext, type ReactNode } from "react";
import { webkit } from "./webkit";

/** The motion set of tokens.css, in seconds, for what takes numbers instead of CSS vars. */
export const EASE: [number, number, number, number] = webkit
  ? [0.25, 0.5, 0.2, 1]
  : [0.16, 1, 0.3, 1];
export const DUR = { quick: 0.12, base: 0.18, move: 0.22, hero: 0.35 };

/** For an `m.div` in an AnimatePresence: it comes and goes like a menu (index.css, `.menu`), and takes
 * no click on its way out. */
export function usePop() {
  const out = { opacity: 0, y: -2, scale: 0.98 };
  return {
    initial: out,
    animate: { opacity: 1, y: 0, scale: 1 },
    exit: out,
    transition: { duration: DUR.quick, ease: EASE },
    inert: !useIsPresent(),
  };
}

const InMotion = createContext(false);

let featuresPromise: Promise<FeatureBundle> | null = null;

/** Async loader for motion's domMax feature bundle (layout + animations), deferred off cold boot. */
export const loadMotionFeatures = () =>
  (featuresPromise ??= import("./motionDomMax").then((m) => m.default));

/** Supplies lazy motion features to `m.*` children without pulling `domMax` into cold boot. */
export function MotionFeatures({ children }: { children: ReactNode }) {
  if (useContext(InMotion)) return children;
  return (
    <InMotion.Provider value={true}>
      <LazyMotion features={loadMotionFeatures}>{children}</LazyMotion>
    </InMotion.Provider>
  );
}
