// `notcho test` preloads this (spec §18): @notcho/test's matchers in every test file's `expect`.
import { expect } from "bun:test";
import { matchers } from "@notcho/test";

expect.extend(matchers);
