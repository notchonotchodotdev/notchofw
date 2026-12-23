/** Runs `task` in a later task of the event loop; in the sandbox, `setTimeout(task, 0)` (§11.3). */
export type Defer = (task: () => void) => void;

/**
 * Batches requests so each key is flushed once per task (§11.8): the first request in a task defers a flush, and
 * every key requested before it runs is flushed with it. A request made during the flush waits for the next task.
 */
export function batch<K>(defer: Defer, flush: (keys: K[]) => void): (key: K) => void {
  let pending: Set<K> | undefined;
  return (key) => {
    if (pending === undefined) {
      const keys = new Set<K>();
      pending = keys;
      defer(() => {
        pending = undefined;
        flush([...keys]);
      });
    }
    pending.add(key);
  };
}
