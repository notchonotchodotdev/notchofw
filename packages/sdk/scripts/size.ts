/** The most the minified SDK runtime may weigh, since every plugin bundles it (spec §11.7). */
export const RUNTIME_LIMIT_BYTES = 30 * 1024;

/** Why a runtime of `bytes` is too big, or null when it fits. */
export function runtimeSizeError(bytes: number): string | null {
  return bytes > RUNTIME_LIMIT_BYTES
    ? `the SDK runtime is ${bytes} bytes minified; the limit is ${RUNTIME_LIMIT_BYTES} (spec §11.7)`
    : null;
}
