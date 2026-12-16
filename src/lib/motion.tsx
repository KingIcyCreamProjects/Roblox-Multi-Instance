import { LazyMotion, type FeatureBundle } from "motion/react";
import { createContext, useContext, type ReactNode } from "react";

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
