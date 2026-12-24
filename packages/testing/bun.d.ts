// `notcho test` adds @notcho/test's matchers to bun:test's `expect` (its preload); this types them there. A test
// tsconfig lists it, as a new project's tsconfig.test.json does (spec §18).
declare module "bun:test" {
  import type { NotchoMatchers } from "@notcho/test";

  interface Matchers<T> extends NotchoMatchers<void> {}
}
