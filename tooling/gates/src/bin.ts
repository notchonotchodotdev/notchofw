import { fileURLToPath } from "node:url";
import { main } from "./cli.ts";
import { createNodePorts } from "./node-ports.ts";

process.exitCode = main(process.argv.slice(2), createNodePorts(), fileURLToPath(new URL("../../..", import.meta.url)));
