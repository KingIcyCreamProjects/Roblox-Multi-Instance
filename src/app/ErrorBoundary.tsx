import { Component, Suspense, lazy, type ErrorInfo, type ReactNode } from "react";
import { logError } from "@/lib/report";

const ErrorFallback = lazy(() =>
  import("./ErrorFallback").then((m) => ({ default: m.ErrorFallback })),
);

export class ErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    logError(`${error.message}\n${info.componentStack ?? ""}`);
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <Suspense fallback={<div className="app-win" />}>
        <ErrorFallback error={error} />
      </Suspense>
    );
  }
}
