# Permissions

A plugin can draw in the notch and run timers with no permissions. Anything else, it has to ask for. The manifest declares a permission, the user grants it, and the notcho core checks every call. Nothing in a plugin's code can change a grant. The design is in the [specification](../spec.md), §13.

## The permissions

| Permission        | Lets the plugin                                  | APIs                         | User gesture |
| ----------------- | ------------------------------------------------ | ---------------------------- | ------------ |
| `notch.alert`     | Expand the notch without the user doing anything | `notch.expand`               | no           |
| `storage`         | Keep key-value data between runs                 | `storage`, `persistedStore`  | no           |
| `network`         | Fetch from the hosts in `network.hosts`          | `fetch`, remote `Image` URLs | no           |
| `clipboard.read`  | Read text from the clipboard                     | `clipboard.readText`         | yes          |
| `clipboard.write` | Write text to the clipboard                      | `clipboard.writeText`        | yes          |
| `openUrl`         | Open `https:` and `mailto:` links                | `openUrl`                    | yes          |

Declare them in `notcho.json`:

```json
{
  "permissions": ["network", "storage"],
  "network": { "hosts": ["api.example.com"] }
}
```

Ask only for what the plugin uses. `notcho validate` (and so `notcho build`) reports an API used without its permission as an error, and a permission declared but never used as a warning. A component from `@notcho/ui` counts as using what it calls: a plugin that opens links only through `Link` uses `openUrl`. A plugin that fetches only through an npm package (an API client) uses `network`: the warning reads the built bundle for `fetch`. A plugin in the `alert` category must declare `notch.alert`.

## How a call is checked

Each call to a permissioned API is checked in this order. The first failure wins:

1. **Declared?** If the manifest doesn't list the permission, the call throws `PermissionNotDeclaredError` at once, before anything is sent. (`fetch` rejects with it instead of throwing.)
2. **Granted?** If the user didn't grant it, or took it back, the call fails with `PermissionDeniedError`.
3. **Gesture?** For the clipboard and `openUrl`, the call must arrive less than 1 s after one of the plugin's handlers (`onPress`, `onChange`, …) started. Otherwise it fails with `GestureRequiredError`. One handler's window covers any number of calls.

A call that passed runs to the end, even if the user revokes the grant meanwhile.

```tsx
import { Button, openUrl } from "@notcho/sdk";

// Works: the call starts inside the handler's gesture window.
export const Help = () => <Button label="Help" onPress={() => void openUrl("https://notchonotcho.dev")} />;
```

Calling `openUrl` from a timer or an effect fails with `GestureRequiredError`, even when the permission is granted.

## What the user sees

### Installing

When the user installs a plugin, notcho shows its name, author, version and every permission it asks for. The user grants or denies each one. A denied permission isn't an error at install: the plugin installs, and calls that need it fail with `PermissionDeniedError`. Design the plugin to work, or say what's missing, without its optional permissions.

Cancelling the prompt declines the install. Nothing is installed, and nothing changes. A prompt left unanswered for 10 minutes is cancelled the same way.

### Updating

Installing a package with the same `id` updates the plugin. The user sees a warning that it replaces the installed plugin, and the full permission list again:

- Permissions the old version was granted, and the new one still asks for, start selected.
- A permission the new version no longer asks for is revoked.
- Storage is kept.
- A lower version needs the user to confirm the downgrade.

Cancelling the update keeps the installed version and its grants as they were. [Publishing](publishing.md#permission-changes) has more on updates. A failed update (a full disk, say) also leaves them as they were.

### Changing their mind

The user can grant or revoke any permission in Settings at any time. A running plugin notices on its next call. To update the UI as soon as it changes, read `usePermissions()`, which re-renders with the permissions the plugin declares and the user currently grants:

```tsx
import { Button, Text, usePermissions } from "@notcho/sdk";

export function Sync() {
  const granted = usePermissions();
  if (!granted.includes("network")) return <Text color="secondary">Allow network access in Settings to sync</Text>;
  return <Button label="Sync now" onPress={() => {}} />;
}
```

### Uninstalling

Uninstalling stops the plugin (its `onUnload` gets at most 1 s), deletes its code and storage, then revokes its grants.

## Network rules

The `network` permission reaches only the hosts in `network.hosts` (see [the manifest](manifest.md#network-hosts)). On top of that:

- `https:` only. In developer mode, a side-loaded plugin may also use `http://localhost` and `http://127.0.0.1`.
- Every redirect is checked against the list too. At most 5 redirects are followed. `Authorization` and `Cookie` headers are dropped when a redirect goes to another origin.
- A host whose address is private, loopback, link-local or a cloud metadata address is refused, even if it is listed. This stops DNS rebinding.
- No cookies. A fixed `User-Agent`. You can't set `Host`, `User-Agent`, `Content-Length` and the other headers notcho sets; trying is a `TypeError`.
- 10 s to connect, 30 s in all. Response bodies are capped at 10 MB.
- A blocked host fails with `NetworkBlockedError`, which names the host and says how to allow it.

When the plugin stops, every fetch still in flight is aborted.

## Errors at a glance

| Error                        | Fix                                                                               |
| ---------------------------- | --------------------------------------------------------------------------------- |
| `PermissionNotDeclaredError` | Add the permission to `permissions` in `notcho.json`.                             |
| `PermissionDeniedError`      | The user said no. Explain why the plugin needs it; they can allow it in Settings. |
| `GestureRequiredError`       | Call the API from a handler, within 1 s of the user's action.                     |
| `NetworkBlockedError`        | Add the host to `network.hosts`, and use `https:`.                                |

See [the SDK's errors](sdk.md#errors) for the rest.
