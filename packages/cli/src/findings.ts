/** One problem `notcho validate` found. Errors fail validation; warnings don't. */
export interface Finding {
  level: "error" | "warning";
  /** Project-relative, with forward slashes. Absent when a tool failed rather than a file (`notcho build --json`). */
  file?: string;
  line?: number;
  column?: number;
  message: string;
}
