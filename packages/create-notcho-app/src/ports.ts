/** Everything create-notcho-app needs from the outside world (spec §3.2). */
export interface Ports {
  cwd: string;
  /** The generator's own version, which the generated project's @notcho packages get. */
  version: string;
  /** A folder's entry names, or undefined when it doesn't exist. */
  entries(dir: string): string[] | undefined;
  /** Makes a folder and any missing parents. */
  mkdir(dir: string): void;
  /** Writes a file, text or bytes, making its folder first. */
  writeFile(path: string, data: string | Uint8Array): void;
  out(line: string): void;
  err(line: string): void;
}
