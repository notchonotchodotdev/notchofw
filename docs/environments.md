# Environments and flavors

A plugin often needs a different server, name or allowlist for development, staging and release. notcho builds it in a **mode**, which picks the `.env` files it reads, and optionally as a **flavor** from `notcho.config.ts`, which changes its manifest so each flavor installs beside the others.

## Variables

Put variables in `.env` files at the project's root. Only names starting with `NOTCHO_PUBLIC_` reach the plugin; the build inlines each one where the code reads it:

```bash
# .env
NOTCHO_PUBLIC_API_URL=https://api.example.com
```

```ts
const response = await fetch(`${process.env.NOTCHO_PUBLIC_API_URL}/quote`);
```

The sandbox has no `process`: `notcho build` replaces each `process.env.NOTCHO_PUBLIC_*` read with its value, and any other `process.env` read with `undefined`, so no other variable can end up in the bundle. `.notcho/env.d.ts`, which `notcho build` and `notcho types` write and a new project's `tsconfig.src.json` lists, types every `NOTCHO_PUBLIC_` name the `.env` files (`.env.example` included) and your shell set, each as `string | undefined`, since a mode may not set it.

**Everything inlined is public.** Anyone can read a plugin's bundle, so a `NOTCHO_PUBLIC_` variable must never hold a secret. `notcho validate` (and so `notcho build`) warns when a public name looks like one: a part `KEY`, `TOKEN`, `SECRET` or `PASSWORD`, as in `NOTCHO_PUBLIC_API_KEY`. Keep secrets on a server the plugin calls.

### Files and precedence

A mode reads these files, each overriding the one before, and then your shell's environment, which overrides them all (as Vite and Expo do), so CI can set a value without a file:

1. `.env`: every mode.
2. `.env.local`: every mode, on your machine only.
3. `.env.<mode>`: that mode, e.g. `.env.production`.
4. `.env.<mode>.local`: that mode, on your machine only.
5. Variables set in the shell, e.g. `NOTCHO_PUBLIC_API_URL=http://localhost:8080 notcho dev`.

A new project's `.gitignore` leaves out `.env*.local`; commit the others, and `.env.example`, which lists the names to set.

Each line is `NAME=value`; `export NAME=value` works too. Blank lines and lines starting with `#` are skipped, and an unquoted value ends at a ` #` comment. A value in single quotes is taken as written; one in double quotes unescapes `\n`, `\r`, `\t`, `\"` and `\\`. Quoted values can span lines. Variables aren't expanded (`$OTHER` stays as written). A line notcho can't read fails the build with its file and line.

## Modes

| Command                       | Default mode  |
| ----------------------------- | ------------- |
| `notcho dev`, `notcho test`   | `development` |
| `notcho build`, `notcho pack` | `production`  |

`--mode <name>` picks another, e.g. `notcho build --mode staging` reads `.env.staging`. A mode is lowercase letters, digits and dashes, starting with a letter; `local` isn't one, since `.env.local` is read in every mode.

The SDK says which mode the plugin was built in. Both are constants the build inlines, and a production build folds them, so its bundle drops the code behind `if (isDevelopment)`:

```ts
import { isDevelopment, mode } from "@notcho/sdk";

if (isDevelopment) console.log(`running in ${mode}`);
```

`process.env.NODE_ENV` is `"production"` in the production mode and `"development"` in every other, for npm packages that check it.

## Flavors

A flavor is a variant of the plugin built from the same code: dev, staging and prod builds that install side by side. Define them in `notcho.config.ts` at the project's root:

```ts
export default {
  flavors: {
    staging: {
      idSuffix: ".staging",
      name: "Focus Staging",
      versionSuffix: "-staging",
      network: { hosts: ["staging.example.com"] },
      mode: "staging",
    },
  },
};
```

Build one with `--flavor <name>` on `notcho build`, `notcho dev`, `notcho pack` and `notcho test`. Each field is optional:

| Field           | What it does                                                                                  |
| --------------- | --------------------------------------------------------------------------------------------- |
| `idSuffix`      | Added to `id` (and your `app.bundleId`): a different plugin, with its own storage and grants. |
| `name`          | Replaces the manifest's `name`.                                                               |
| `versionSuffix` | Added to the manifest's `version`, e.g. `1.0.0-staging`.                                      |
| `network`       | Replaces the manifest's `network`, so a flavor can reach its own hosts.                       |
| `mode`          | The mode it builds in, whose `.env` files it reads; `--mode` still wins.                      |
| `icon`          | Sets the standalone app's icon, the manifest's `app.icon`.                                    |
| `app`           | Merged over the manifest's [`app` section](manifest.md#app), field by field; its `icon` wins. |

The flavor changes only the built manifest, `dist/notcho.json`, never your `notcho.json`, and `notcho build` validates the flavor's manifest, so a suffix that makes the id or version invalid is reported there. `notcho pack --flavor staging` names the package after the flavor's id and version.

notcho reads `notcho.config.ts` with Bun, only when a flavor is asked for. Its default export must be plain data: an object with `flavors`, each named in lowercase letters, digits and dashes. An unknown field is an error, so a typo doesn't silently build the wrong plugin.

## Tests

`notcho test --mode <name> --flavor <name>` passes both to the tests, and `render` builds the plugins with them. A test can also pick its own:

```ts
const rendered = await render(plugin, { flavor: "staging", mode: "production" });
expect(rendered.plugins).toEqual(["com.example.focus.staging"]);
```
