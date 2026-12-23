#!/usr/bin/env bun
import { readFileSync } from "node:fs";
import { create } from "./create.ts";
import { createNodePorts } from "./node-ports.ts";

const { version } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")) as { version: string };
process.exitCode = await create(process.argv.slice(2), createNodePorts(version));
