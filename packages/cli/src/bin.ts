#!/usr/bin/env bun
import { readFileSync } from "node:fs";
import { addCommand } from "./add.ts";
import { buildCommand } from "./build.ts";
import { main } from "./cli.ts";
import { devCommand } from "./dev.ts";
import { doctorCommand } from "./doctor.ts";
import { feedCommand } from "./feed.ts";
import { keysCommand } from "./keys.ts";
import { loginCommand, logoutCommand } from "./market.ts";
import { createNodePorts } from "./node-ports.ts";
import { packCommand } from "./pack.ts";
import { publishCommand } from "./publish.ts";
import { withApp } from "./standalone.ts";
import { testCommand } from "./test.ts";
import { testHostCommand } from "./test-host.ts";
import { typesCommand } from "./types.ts";
import { validateCommand } from "./validate.ts";

const { version } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")) as { version: string };
const ports = createNodePorts(version);
process.exitCode = await main(
  process.argv.slice(2),
  [
    addCommand(ports),
    withApp(buildCommand(ports), ports),
    devCommand(ports),
    doctorCommand(ports),
    feedCommand(ports),
    keysCommand(ports),
    loginCommand(ports),
    logoutCommand(ports),
    packCommand(ports),
    publishCommand(ports),
    testCommand(ports),
    testHostCommand(ports),
    typesCommand(ports),
    validateCommand(ports),
  ],
  ports,
);
