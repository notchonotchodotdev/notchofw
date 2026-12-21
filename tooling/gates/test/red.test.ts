import { expect, it } from "vitest";
import { sign } from "../src/red.ts";

it("covers only the positive branch", () => {
  expect(sign(1)).toBe("+");
});
