#!/usr/bin/env bun
import { readFileSync } from "node:fs";
import { main } from "./cli.ts";
import { createNodePorts } from "./node-ports.ts";

const { version } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")) as { version: string };
process.exitCode = await main(process.argv.slice(2), [], createNodePorts(version));
