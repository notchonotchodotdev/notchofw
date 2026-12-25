/** @jsxImportSource @notcho/sdk */
import { type Child, useEffect, useRef } from "@notcho/sdk";
import { InlineAlert, type InlineAlertProps } from "./inline-alert.tsx";

export interface ToastProps extends InlineAlertProps {
  /** Called once `duration` has passed; the parent stops rendering the toast. */
  onDismiss: () => void;
  /** In ms; 4 s by default. */
  duration?: number;
}

/** An inline alert that dismisses itself. Unmounted early, it clears its timer, so `onDismiss` never runs. */
export function Toast({ onDismiss, duration = 4_000, ...alert }: ToastProps): Child {
  // The latest onDismiss, so a parent's new callback each render doesn't restart the timer.
  const dismiss = useRef(onDismiss);
  dismiss.current = onDismiss;
  useEffect(() => {
    const timer = setTimeout(() => dismiss.current(), duration);
    return () => clearTimeout(timer);
  }, [duration]);
  return <InlineAlert {...alert} />;
}
