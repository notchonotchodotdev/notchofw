import { resolve } from "node:path";
import type { Context } from "./suites.ts";

/** The C runtime's DLLs: the Visual C++ runtime and the universal C runtime, which a static build links in. */
const C_RUNTIME = /^(?:vcruntime|msvcp|ucrtbase|api-ms-win-crt-)/i;

/**
 * The DLLs a Windows executable (PE32 or PE32+) imports, from its import directory, in order; throws
 * on a file that isn't one. Delay-loaded DLLs aren't read: Rust's toolchain delay-loads none.
 */
export function importedDlls(file: Uint8Array): string[] {
  const view = new DataView(file.buffer, file.byteOffset, file.byteLength);
  if (view.getUint16(0, true) !== 0x5a4d) throw new Error("no MZ header");
  const header = view.getUint32(0x3c, true);
  if (view.getUint32(header, true) !== 0x4550) throw new Error("no PE signature");
  const sections = view.getUint16(header + 6, true);
  const optional = header + 24;
  const magic = view.getUint16(optional, true);
  if (magic !== 0x10b && magic !== 0x20b) throw new Error("unknown optional header");
  // The import directory is the second data directory.
  const imports = view.getUint32(optional + (magic === 0x20b ? 112 : 96) + 8, true);
  if (imports === 0) return [];
  const table = optional + view.getUint16(header + 20, true);
  const offset = (rva: number) => {
    for (let i = 0; i < sections; i++) {
      const section = table + 40 * i;
      const address = view.getUint32(section + 12, true);
      const size = Math.max(view.getUint32(section + 8, true), view.getUint32(section + 16, true));
      if (rva >= address && rva < address + size) return rva - address + view.getUint32(section + 20, true);
    }
    throw new Error(`RVA 0x${rva.toString(16)} is outside every section`);
  };
  const dlls: string[] = [];
  for (let descriptor = offset(imports); ; descriptor += 20) {
    const name = view.getUint32(descriptor + 12, true);
    if (name === 0) return dlls;
    const start = offset(name);
    const end = file.indexOf(0, start);
    if (end === -1) throw new Error("unterminated name");
    dlls.push(new TextDecoder("latin1").decode(file.subarray(start, end)));
  }
}

/** `static-crt <file>`: fails unless the Windows executable `file` imports no C runtime DLL (it links it statically). */
export function runStaticCrt(ctx: Context, file: string): number {
  const { ports } = ctx;
  const path = resolve(ports.cwd, file);
  const bytes = ports.readBytes(path);
  if (bytes === undefined) {
    ports.log(`✗ ${path} doesn't exist`);
    return 1;
  }
  let dlls: string[];
  try {
    dlls = importedDlls(bytes);
  } catch (error) {
    ports.log(`✗ ${file} isn't a Windows executable: ${(error as Error).message}`);
    return 1;
  }
  const runtime = dlls.filter((dll) => C_RUNTIME.test(dll));
  if (runtime.length > 0) {
    ports.log(`✗ ${file} needs the C runtime: ${runtime.join(", ")}`);
    return 1;
  }
  ports.log(`✓ ${file} links the C runtime statically (imports ${dlls.join(", ") || "no DLL"})`);
  return 0;
}
