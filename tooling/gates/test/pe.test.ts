import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { importedDlls, runStaticCrt } from "../src/pe.ts";
import { fakePorts } from "./fakes.ts";

const SECTION_RVA = 0x1000;
const SECTION_FILE = 0x400;

/**
 * A minimal Windows executable importing `dlls`: its last section holds the import directory and the names,
 * `virtualSize` big in memory and `rawSize` in the file, after an empty one (`decoy`).
 */
function pe({
  dlls = [] as string[],
  plus = true,
  imports = true,
  importRva = SECTION_RVA,
  virtualSize = 0x400,
  rawSize = 0x400,
  decoy = false,
} = {}): Uint8Array {
  const file = new Uint8Array(0x800);
  const view = new DataView(file.buffer);
  file.set([0x4d, 0x5a]); // MZ
  view.setUint32(0x3c, 0x40, true);
  file.set([0x50, 0x45, 0, 0], 0x40); // PE\0\0
  view.setUint16(0x46, decoy ? 2 : 1, true);
  const optional = 0x58;
  const directories = optional + (plus ? 112 : 96);
  const optionalSize = directories - optional + 16 * 8;
  view.setUint16(0x54, optionalSize, true);
  view.setUint16(optional, plus ? 0x20b : 0x10b, true);
  if (imports) view.setUint32(directories + 8, importRva, true);
  if (decoy) view.setUint32(optional + optionalSize + 12, 0x8000, true);
  const section = optional + optionalSize + (decoy ? 40 : 0);
  view.setUint32(section + 8, virtualSize, true);
  view.setUint32(section + 12, SECTION_RVA, true);
  view.setUint32(section + 16, rawSize, true);
  view.setUint32(section + 20, SECTION_FILE, true);
  let name = 20 * (dlls.length + 1);
  dlls.forEach((dll, i) => {
    view.setUint32(SECTION_FILE + 20 * i + 12, SECTION_RVA + name, true);
    file.set(new TextEncoder().encode(`${dll}\0`), SECTION_FILE + name);
    name += dll.length + 1;
  });
  return file;
}

describe("importedDlls", () => {
  it("lists the DLLs a PE32+ executable imports", () => {
    expect(importedDlls(pe({ dlls: ["KERNEL32.dll", "VCRUNTIME140.dll"] }))).toEqual(["KERNEL32.dll", "VCRUNTIME140.dll"]);
  });

  it("reads a PE32 executable too", () => {
    expect(importedDlls(pe({ dlls: ["USER32.dll"], plus: false }))).toEqual(["USER32.dll"]);
  });

  it("finds none in an executable without an import directory", () => {
    expect(importedDlls(pe({ imports: false }))).toEqual([]);
    expect(importedDlls(pe())).toEqual([]);
  });

  it("refuses a file that isn't a Windows executable", () => {
    expect(() => importedDlls(new TextEncoder().encode("#!/bin/sh\n"))).toThrow("no MZ header");
    const noSignature = pe();
    noSignature[0x40] = 0;
    expect(() => importedDlls(noSignature)).toThrow("no PE signature");
    const badMagic = pe();
    badMagic[0x58] = 0;
    expect(() => importedDlls(badMagic)).toThrow("unknown optional header");
  });

  it("finds the import directory in a later section, by its size in memory or in the file", () => {
    expect(importedDlls(pe({ dlls: ["KERNEL32.dll"], decoy: true }))).toEqual(["KERNEL32.dll"]);
    expect(importedDlls(pe({ dlls: ["KERNEL32.dll"], virtualSize: 0x10 }))).toEqual(["KERNEL32.dll"]);
    expect(importedDlls(pe({ dlls: ["KERNEL32.dll"], rawSize: 0x10 }))).toEqual(["KERNEL32.dll"]);
  });

  it("refuses an import directory outside every section", () => {
    expect(() => importedDlls(pe({ importRva: SECTION_RVA + 0x400 }))).toThrow("outside every section");
    expect(() => importedDlls(pe({ importRva: 0x9000 }))).toThrow("outside every section");
    expect(() => importedDlls(pe({ importRva: SECTION_RVA - 1 }))).toThrow("outside every section");
  });

  it("refuses a truncated file or an unterminated name", () => {
    expect(() => importedDlls(pe({ dlls: ["KERNEL32.dll"] }).slice(0, 0x100))).toThrow();
    const unterminated = pe({ dlls: ["KERNEL32.dll"] }).slice(0, SECTION_FILE + 40 + 4);
    expect(() => importedDlls(unterminated)).toThrow("unterminated name");
  });
});

describe("runStaticCrt", () => {
  const run = (bytes?: Uint8Array) => {
    const fake = fakePorts({ cwd: "/work", ...(bytes && { bytes: { [resolve("/work", "bin/notcho.exe")]: bytes } }) });
    return { code: runStaticCrt({ root: "/repo", config: {} as never, ports: fake.ports }, "bin/notcho.exe"), logs: fake.logs };
  };

  it("passes an executable that links the C runtime statically", () => {
    expect(run(pe({ dlls: ["KERNEL32.dll", "ntdll.dll", "bcrypt.dll"] }))).toEqual({
      code: 0,
      logs: ["✓ bin/notcho.exe links the C runtime statically (imports KERNEL32.dll, ntdll.dll, bcrypt.dll)"],
    });
  });

  it("fails one that needs the Visual C++ or the universal C runtime", () => {
    for (const dll of ["VCRUNTIME140.dll", "vcruntime140_1.dll", "MSVCP140.dll", "ucrtbase.dll", "api-ms-win-crt-runtime-l1-1-0.dll"]) {
      expect(run(pe({ dlls: ["KERNEL32.dll", dll] }))).toEqual({ code: 1, logs: [`✗ bin/notcho.exe needs the C runtime: ${dll}`] });
    }
    expect(run(pe({ dlls: ["VCRUNTIME140.dll", "MSVCP140.dll"] })).logs).toEqual([
      "✗ bin/notcho.exe needs the C runtime: VCRUNTIME140.dll, MSVCP140.dll",
    ]);
  });

  it("passes one that imports nothing", () => {
    expect(run(pe())).toEqual({ code: 0, logs: ["✓ bin/notcho.exe links the C runtime statically (imports no DLL)"] });
  });

  it("doesn't take a DLL whose name only contains a runtime's", () => {
    expect(run(pe({ dlls: ["myvcruntime.dll"] })).code).toBe(0);
  });

  it("fails a missing file or one that isn't an executable", () => {
    expect(run()).toEqual({ code: 1, logs: [`✗ ${resolve("/work", "bin/notcho.exe")} doesn't exist`] });
    expect(run(new Uint8Array(4))).toEqual({ code: 1, logs: ["✗ bin/notcho.exe isn't a Windows executable: no MZ header"] });
  });
});
