# 0030. Standalone apps share one notch through a hosting handoff

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-460 (T-2301)

## Context

notcho runs plugins in a shared host, `notcho.app`, the way Raycast runs extensions. Developers also want to ship a plugin as their own signed app (`notcho build --app`, milestone M23, the way Tauri or Expo ship an app), and later sell either kind in a marketplace. A Mac has one notch. Two apps that each drew their own panel over it would cover each other and fight over hover, clicks and the hotkey. The presentation manager (§9) only arbitrates between plugins inside one core.

Constraints:

- Every notcho app is sandboxed (§13.5, NOT-149) and signed by a different developer team. Apple's [App Groups](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.application-groups) are the sanctioned way for sandboxed apps to talk (Mach/XPC names prefixed by the group, Unix domain sockets inside the group container), but ["different developer teams can't use the same app group"](https://developer.apple.com/documentation/xcode/accessing-app-group-containers). An app group can't join notcho.app and a developer's app.
- Outside a group, a sandboxed app reaches another team's Mach service only with the `mach-lookup.global-name` temporary exception, which names each service exactly, and registers one only with `mach-register.global-name` ([App Sandbox Temporary Exception Entitlements](https://developer.apple.com/library/archive/documentation/Miscellaneous/Reference/EntitlementKeyReference/Chapters/AppSandboxTemporaryExceptionEntitlements.html)). Apple's developer technical support says the App Sandbox requires a listening Unix domain socket to be in an app group container ([Access Unix Socket from App Sandbox](https://developer.apple.com/forums/thread/788364)).
- What the sandbox already allows notcho: `network.client` and `network.server` (the developer connection listens on `127.0.0.1`, §13.4), and file access granted by a `files.home-relative-path` temporary exception (the same reference page).
- Package signing is designed in parallel (NOT-471, T-2401: developer Ed25519 keys, a signature file in the package, trust on first install). This ADR relies on it for "only signed apps hand over" and doesn't decide its format.
- Within 1.x the plugin API, manifest schema v1, protocol v1 and bridge ABI 1 change only additively (§21), so a newer 1.x core runs every 1.x plugin.

## Decision

### One runtime, one host

We will build every notcho app, notcho.app and each standalone app alike, from the same host with the full runtime (core, sandbox, macOS host). At any moment one of them is the **host** for the user's session: it draws the notch and runs plugins. The others are **guests**: they hand their plugin to the host and draw no notch. Inside the host, a guest's plugin is one more plugin, so §9.3's priority decides who owns the compact slots, as between any installed plugins.

Who hosts, in this order:

1. notcho.app, when it runs. A standalone app never launches it (amended 2026-12-26, below).
2. Otherwise the app with the newest runtime (the notcho version it was built with) among those running, so every plugin's `engines.notcho` and `build.abi` fit (§21).
3. On a tie, the app that started first.

A newly started app that outranks the host asks it to **yield**: the old host unloads its guests' plugins (`onUnload`, §12.3), stops drawing, and becomes a guest of the new one; its guests reconnect to the new host. When the host quits or crashes, the remaining apps elect a new host by the same order. While no host has a guest's plugin (during an election, at most a few seconds), that plugin isn't shown.

### Discovery and election on macOS

- A folder shared by every notcho app: `~/Library/Application Support/dev.notchonotcho.handoff/` (the real home folder, from `getpwuid`, not the container's). Each app's entitlements add a `com.apple.security.temporary-exception.files.home-relative-path.read-write` exception for `/Library/Application Support/dev.notchonotcho.handoff/` and nothing else. `notcho build --app` writes it (NOT-465); notcho.app gets it too (§13.5).
- Election is an exclusive `flock` on `host.lock` in that folder. The kernel drops the lock when its owner exits or crashes, so a dead host never blocks a new one, and of two apps starting at once exactly one gets it.
- The host listens on a WebSocket at `127.0.0.1` on a free port and writes `host.json` (`{ port, token, runtime, abi, bundleId, pid }`, mode 0600, written atomically) next to the lock. `token` is 32 random bytes, new on every start. A guest reads `host.json`, connects, and sends the token in its `hello`; a connection without it is closed.
- The channel speaks protocol v1's `Envelope` (§14.2) with `hello` version negotiation, so it reuses the protocol crate, its validation and its fakes. Messages (NOT-463 defines the payloads): `handoff.register` (the guest's `.notchoplugin` bytes, its grants, its storage and its app's name, icon and bundle id), `handoff.unregister`, `handoff.storage` (host → guest, each committed storage write), `handoff.grants` (guest → host, a grant changed in the guest's settings), `handoff.yield` and `handoff.notice` (host → guest: a refusal or an error, which the guest shows as its own notice).
- A guest that loses its connection (EOF, the host crashed) tries for the lock, then reconnects to whoever won.

The transport is loopback rather than XPC or a Unix domain socket because both of those need an app group across processes of different teams, and the host isn't a fixed party: XPC's exceptions name exact service names, but any standalone app may become the host. Loopback is already allowed by the entitlements notcho has, and works the same on every OS's sandbox.

### Trust

- Only a token holder connects: the token sits in a folder that other sandboxed apps can't read unless their entitlements name it. A process outside the sandbox running as the same user can read it, but such a process can already change the user's files and apps; the sandbox (§13.2) doesn't defend against it.
- Only signed packages are hosted: the host checks the registered package as an install (§12.3: package, manifest, `engines.notcho`, `build.abi`) and checks its developer signature (NOT-471). An unsigned or ad hoc package (`notcho dev`, a local `notcho build --app` without `--sign`) is hosted only while the host's Developer Mode is on, as a developer connection's side-load is (§13.4); otherwise the guest is told why (`handoff.notice`) and shows its plugin nowhere.
- A guest's plugin id must not be one the host already runs from another source (an installed plugin, or another guest); the second is refused with a notice naming the first, so a guest can't replace a plugin the user installed.
- The host never writes into a guest's container, and a guest never reads the host's: everything crosses the channel.

### Version skew

- The host checks a guest's plugin as it checks any install. A plugin whose `engines.notcho` or `build.abi` the host doesn't satisfy isn't shown until the older of the two apps updates, and that app prompts its user to update; no host yields for it (amended 2026-12-26, below).
- A guest whose runtime has a different major version than the host's (2.x and 1.x) can't share: neither yields, the guest's plugin isn't shown, and the older app prompts its user to update.
- The channel's own version is negotiated by `hello` (§14.2), like every v1 envelope.

### Single-app branding

- A standalone app runs in single-app mode (NOT-462): the bundle carries one plugin and a config written by `notcho build --app`; there is no plugin manager, no Install Plugin…, no bundled Focus and no developer connection unless the app is a development build.
- Its menu bar item, Settings and About use its `app` name and icon (§12.2). As a guest it keeps its menu bar item (its settings, about and Quit), so the user can still find and quit the app they installed; it draws no notch. As a host it draws the notch for everyone.
- notcho.app lists a guest's plugin in Settings → Plugins with `from <app name>` and the app's icon. It can be disabled there but not uninstalled; deleting the app removes it. When a standalone app hosts, its menu bar item adds the other apps' plugins as toggles, and its Settings → Plugins lists them, so the user can always reorder priority (§9.3).

### Permissions

- notcho permissions (§13.1) are granted per providing app: the guest asks for them in its own prompt, with its name and icon, the first time it runs, and keeps the grants in its own container. It sends them with `handoff.register` and each change with `handoff.grants`. The host enforces them as sent; the host's Settings show them read-only with "change in `<app name>`".
- OS permissions belong to the process that uses them. A hosted plugin's notifications, network requests and clipboard use come from the host app, so macOS shows the host's name for them. The user's notification setting for each app therefore matters, and the docs say so.
- A guest's priority position is the host's: the host's `priorityOrder` setting (§15.6) names the guest's plugin id like any other.

### Storage

- The providing app owns its plugin's storage: `storage.json` stays in the guest's container. The guest sends it with `handoff.register`; the host keeps it in memory behind a `KvStore` adapter (§3.2) and sends every committed write back with `handoff.storage`; the guest writes it atomically. A host crash loses at most writes the guest hadn't yet received, as a crash of an app that hosts itself loses the write in flight.
- A standalone app keeps its data in its own container under its own bundle id. Nothing is shared with notcho.app's plugin folders; the same plugin id installed in notcho.app and inside a standalone app are two plugins, and the second to register is refused (Trust).

### Updates

- Each app updates itself. notcho.app's update (planned for 1.1, §2) and a standalone app's (NOT-467) use a Sparkle 2 appcast with EdDSA signatures; a standalone app's feed URL and public key will be an additive field of the manifest's `app` section, written into its Info.plist by `notcho build --app`. Sparkle 2 supports sandboxed apps through its installer services.
- An updated guest relaunches and registers again; the host treats that as a plugin update (§12.3: reload, storage kept). An updated host relaunches; the remaining apps elect a host, and the updated one takes over again if it outranks the winner.

### Windows and Linux (NOT-470)

The same roles and order, with each OS's own channel: on Windows a named pipe per user session (`\\.\pipe\notcho-handoff-<SID>`, with a DACL for that user) whose first creator is the host (`FILE_FLAG_FIRST_PIPE_INSTANCE`), the client's Authenticode signature checked through its process id; on Linux a well-known name on the session bus (`dev.notchonotcho.Host`), owned with `DBUS_NAME_FLAG_ALLOW_REPLACEMENT` so notcho.app can take it with `DBUS_NAME_FLAG_REPLACE_EXISTING`; a Flatpak build adds `--own-name`/`--talk-name` for it.

## Alternatives considered

- **Each standalone app draws its own notch.** Two panels over one notch fight over the pointer and the hotkey, and the user can't order them; §9.3's arbitration needs one core.
- **Standalone apps require notcho.app.** That isn't a standalone app: users who never installed notcho would see nothing.
- **XPC with a launch agent.** A shared agent would have to be installed by one team and looked up by others with an exact-name `mach-lookup` exception; the host changes between apps of different teams, and a guest can't register a name another team's app can find without a matching exception in that app.
- **A Unix domain socket in the shared folder.** It would give peer identity (`LOCAL_PEERTOKEN`, then the code signature), but Apple's guidance puts a sandboxed listening socket in an app group container, which teams can't share. NOT-463 may try it under the file exception; if it works, it replaces the loopback socket without changing the roles, the order or the messages.
- **Copy the guest's package into the host's plugin folder** (an install). Uninstall would then not follow deleting the app, grants and storage would split from the app that asked for them, and the guest would need write access to the host's container.
- **notcho.app always hosts, launched at login by every standalone app's login item.** Without notcho.app installed there is still no host, and the user decided a standalone app never launches notcho.app (2026-12-26).

## Consequences

- Spec §2 (planned M23 work), §5 (roles), §12 (the `app` section, guest plugins), §13.5 (the shared folder's exception) and §15 (single-app mode, handoff) describe this, marked as planned for M23 where not built.
- The manifest gains the optional `app` section before the 1.0 freeze (NOT-461), so standalone builds need no schema v2.
- NOT-462 builds single-app mode, NOT-463 the handoff (election, channel, yield, the edge cases: two apps starting at once, a host older than a guest, a host crash), NOT-465 the entitlements, NOT-467 the update feed, NOT-470 the Windows and Linux channels.
- The host's entitlements grow by one file exception. Mac App Store review generally refuses temporary exceptions, so a standalone app sold there couldn't hand over; Developer ID distribution is the supported path.
- Plugins can't tell whether they run hosted or standalone: `environment` stays `"app"` (ADR 0027), and nothing in the plugin API changes.

## Amendment: a development build hosts its own plugin (NOT-499, T-2310a)

A development build (`notcho dev --standalone`, `"development": true` in `notcho-app.json`) takes no part in the handoff. It doesn't try for `host.lock`, writes no `host.json` and registers nothing; it runs its own plugin and draws its notch whoever hosts. As a guest it would hand its plugin to notcho.app, so the developer's reloads would land in a core that shows nothing. As a host it would collect the user's other apps' plugins into a build that is ad hoc signed, admits unsigned packages once Developer Mode is on, and quits with every `notcho dev` run, making the others elect again each time. Staying out, it only costs its developer a second notch drawn over the host's while both run.

## Amendment: what the review of the built handoff changed (NOT-505, T-2017b)

- **notcho.app draws while a standalone app hosts.** The Decision says an app that isn't the host draws no notch and that an old host stops drawing when it yields. notcho.app takes part as a host only: it has no plugin of its own to register, so it can't ask a standalone host to yield, and it keeps drawing its own notch until it wins the lock. While a standalone app hosts, the user sees two notches, notcho.app's and the host's. A standalone app that yields does stop drawing: its core holds its plugin and its notch goes.
- **notcho.app isn't launched yet.** Rule 1's "a standalone app launches notcho.app, hidden, and waits up to 3 s" isn't built: a standalone app elects without it, and notcho.app takes over when the user starts it.
- **The token never crosses the channel.** A guest that sent the token in its `hello` gave it, and then its package, grants and storage, to whoever held the port a stale `host.json` names. Now each side proves it knows the token instead: the guest sends a fresh nonce and HMAC-SHA256 keyed by the token over `notcho-handoff-guest`, a newline and the nonce; the host answers with the same over `notcho-handoff-host`, and the guest sends nothing more to a host whose proof doesn't match (spec §15.8). The labels keep a proof from being reflected to the other side. A captured guest proof could be replayed only to a host listening on the port its `host.json` names, which is the impostor's, so the host keeps no record of nonces.
- **A shared folder that fails hosts alone.** An error locking `host.lock` or reading `host.json` (no access, a file in the folder's place) is no longer read as another app holding the lock, which left a standalone app's plugin hidden for good. The app says why once and hosts its own plugins alone, as an app whose handoff can't start does, and doesn't elect again: the failure doesn't heal while it runs, and electing after hosting alone could make it a second host.

## Amendment: a host that can't write `host.json` (NOT-508, T-2304b)

- **A new host clears the last host's record first.** Winning the lock, an app removes `host.json` before it starts its channel and writes its own. A host that then fails (no port, a write that fails) leaves guests waiting for a record, not trying the dead or impostor host the old record names; it says why once, as before. A record it can't even remove fails the same way.
- **A guest that keeps failing says so.** A guest that fails to reach the host `host.json` names 8 times in a row (its port refuses, or it can't prove the token: about 2 s) tells its app once, a warning that its plugin isn't shown and it keeps trying; the streak, and so the notice, starts again only after a connection whose host proved the token.
- **Still no election after hosting alone.** An app whose shared folder failed doesn't elect again on a later wake. It runs its plugins unheld, and electing again would need it to hold them and stop drawing when it loses, a path only a yield takes today; nothing tells the handoff the Mac woke either. A restart of the app, after the folder is fixed, elects again.

## Amendment: how a standalone app updates itself (NOT-467, T-2308)

The user confirmed on 2026-12-26 Sparkle 2 with direct download, and that on a version mismatch the user is prompted to update, the update being required before the plugin is shown (the handoff's side of that is NOT-506). What was built follows the Decision; these details weren't in it:

- **The field** is `app.updates`, `{ feedUrl, publicKey }`, both required: an `https://` feed and the 32-byte EdDSA public key `generate_keys` prints. `notcho build --app` writes them as `SUFeedURL` and `SUPublicEDKey`, with `SUEnableInstallerLauncherService`, since a sandboxed app installs through Sparkle's installer service.
- **Sparkle is in every build, started in one.** It is a dependency of the app target, so notcho.app embeds it too, but only a standalone app's release build with a feed starts it (`NotchoHostKit.Updater` over the `AppUpdates` port). notcho.app keeps its own update path for 1.1; a development build never updates.
- **Per-app entitlements.** Sparkle's installer needs the mach-lookup names `<bundle id>-spks` and `<bundle id>-spki`, which depend on the developer's bundle id, so `notcho build --app` signs an app with updates with a copy of the template's entitlements that adds them, rather than putting them in `notcho.entitlements`.
- **Sparkle is re-signed with the developer's identity.** The hardened runtime loads only code of the app's own team, so the framework and its helpers are signed apart, inside out, before the app, never with `--deep`. An ad hoc app (a local build, `notcho dev --standalone`) is signed without the hardened runtime instead: an ad hoc signature has no team, so under it the app could load no framework at all.
- **The template lists its symlinks.** npm packs no symlinks and Sparkle.framework is made of them, so `app-template.sh` writes them to `SYMLINKS` and the CLI makes them again; making them on Windows needs Developer Mode.
- **A one-item feed.** `notcho build --app --dmg --appcast` signs the notarized DMG with Sparkle's `sign_update`, which reads the private key from the developer's keychain, and writes `appcast.xml` with that one version, the DMG beside the feed. Deltas, release notes and a history are left to Sparkle's `generate_appcast`.
- **`Updater.promptToUpdate()`** checks now and shows Sparkle's prompt; the menu's Check for Updates… calls it, and NOT-506 is to call it when the other app's version doesn't match.

## Amendment: the user's decisions of 2026-12-26 (NOT-460, NOT-506, T-2304b)

The user answered the ADR's open questions (recorded on NOT-460, NOT-471 and NOT-493). What changed the design:

- **A standalone app never launches notcho.app.** Rule 1's launch-hidden-and-wait-3-s was never built and is dropped. notcho.app hosts when the user runs it.
- **Separate apps, one notch.** notcho.app and each standalone app install, run and update on their own, but when several run only one draws the notch, showing the others' plugins. So notcho.app now takes part as a guest too, which supersedes the NOT-505 amendment's "notcho.app draws while a standalone app hosts": every app, notcho.app included, starts with its core held and draws only once it hosts. notcho.app has no plugin of its own to hand over, so it sends `handoff.join` (its app and runtime) instead of `handoff.register`. Within a major version a standalone host yields to it at once (rule 1), and notcho.app then hosts the standalone app's plugin. notcho.app is known by that, by having no bundled plugin, not by its bundle id, which any app could claim (but the join itself is self-asserted too: see the NOT-521 amendment). A second notcho.app joining one that hosts is told another one draws.
- **No yield because a plugin doesn't run.** A host no longer yields to a newer guest whose plugin it can't run, and notcho.app no longer stays a guest of a newer standalone host: rule 1 holds whatever their minor versions. The ranking that decides who draws when every plugin runs everywhere stays as the Decision says (the user wasn't asked to change it).
- **The older app updates.** On a version mismatch, a guest's plugin whose `engines.notcho` or `build.abi` the host doesn't satisfy, or apps of different major versions (1.x and 2.x), the plugin isn't shown until the older app (the lower runtime) updates. The host decides which (`Admission::Outdated`): when it is the older one, it prompts its own user and tells the guest why its plugin isn't shown (`handoff.notice`); when the guest is, it sends `handoff.outdated` (host → guest, a notice payload), and the guest prompts its user. A guest whose host runs a newer major version knows from `host.json` and prompts its user without connecting; a guest of a newer major version than its host connects and registers (or joins) anyway, so the older host learns it is the one to update. Every later major version must keep `hello`, `handoff.register`, `handoff.join`, `handoff.notice` and `handoff.outdated` as they are for that. Prompting is `NotchoHostKit.Updater.promptToUpdate()` (NOT-467) in a standalone app with a feed; notcho.app, which has no updater until 1.1, shows the notice alone, which says to update notcho.
- **Trust stays.** The loopback socket and the token in the shared folder are accepted, with the package signature as the real gate: a handed-over plugin must be signed, an unsigned one hosted only in the host's Developer Mode (NOT-471, NOT-493; unchanged). Each app keeps its own menu bar item, and updates itself (Developer ID, notarized, Sparkle 2, no Mac App Store for 1.0).

Considered: notcho.app handing all its plugins to a newer standalone host, as a guest like any other. It would move every installed plugin, its grants and storage, unsigned ones included, which a host refuses outside Developer Mode, into another team's app, so the user's own plugins could vanish whenever a newer standalone app ran first. notcho.app hosting within its major version, and the older app updating, keeps one notch without that.

## Amendment: an app that reaches no host draws alone (NOT-512, T-2304c)

- **Starting held needs a way out.** Since every app starts held and draws only once it hosts, an app whose election never ended drew nothing at all: another app holding the lock without a `host.json` (a stuck election, or an app that doesn't write one), or a host whose `host.json` names a port that refuses or that can't prove the token. Now the guest's client counts tries in a row that reach no host, and after 8 (`PATIENCE`: about 2 s, longer when each connection times out) tells the app, which lets its own plugins run, draws alone and says why (a warning). It keeps electing: reaching a host that proves the token, it holds its plugins, stops drawing and hands its plugin over as a guest; winning the lock, it hosts. This replaces the NOT-508 amendment's notice that the plugin isn't shown.
- **No second notch beside a reachable host.** Only tries that reach no host count. A guest connected to a host never draws, whatever the host answers (a refusal, another notcho.app, an older app to update), and neither does one that learns from `host.json` that the host runs a newer major version, since that host draws. A lock holder that draws but doesn't answer makes two notches until it answers or quits, which the warning explains.
- **One update prompt per launch for each prompt.** A guest registers again on every connection, and its host prompted its user each time. Each app now prompts once per launch for each prompt; the prompt names the other app and the versions at odds, so another version prompts again.

## Amendment: Windows and Linux use the same channel (NOT-470, T-2311)

The Decision's "Windows and Linux" section planned a named pipe on Windows and a session-bus name on Linux. What was built keeps the macOS channel instead, and those two are dropped:

- **The same loopback channel and lock.** The election is the same `host.lock` held with the OS's own file lock (`File::try_lock`: `LockFileEx` on Windows, `flock` on Linux), which the OS drops when its holder exits or crashes, and the same `host.json` with a loopback WebSocket whose sides prove the token with HMAC (the NOT-505 amendment). A named pipe or a bus name would only replace the election: the roles, the order and the messages stay, and the channel's trust is already the token in a folder of the user's plus the package signature (NOT-471), not the peer's code signature, which on Linux has no equivalent. One implementation, tested on every OS, beats three. A named pipe's first-instance flag and a bus name's replacement flag could replace the lock later without changing the messages.
- **The shared folder** is under the user's home folder, which the hosts read from `USERPROFILE` and `HOME`: `AppData/Local/dev.notchonotcho.handoff` on Windows (the per-user ACL of the profile keeps it the user's; `host.json` gets no Unix mode there) and `.local/state/dev.notchonotcho.handoff` on Linux, not `$XDG_STATE_HOME`, which a Flatpak sets per app, so two apps would find two folders. A Flatpak build needs `--filesystem=~/.local/state/dev.notchonotcho.handoff:create` and loopback networking for it; that, MSIX's equivalent and Authenticode are the packaging tickets' (NOT-438, NOT-447).
- **The app's own update.** Neither host has an updater yet, so an older Windows or Linux app shows the `outdated` notice alone, as notcho.app on macOS does.
- **The smallest app layout.** `notcho build --app --os windows|linux` makes a folder (the host's executable renamed for the app, `notcho-app.json`, the plugin under `Plugins/`, `icon.png`) and zips it; the hosts read the config beside their executable. Installers (MSIX, AppImage, Flatpak), signing and the template packages' release are left to NOT-438 and NOT-447.

## Amendment: the roles are self-asserted (NOT-521, T-2017c)

- **What the token proves.** The HMAC `hello` proves only that a process knows the token, which any process of the same user outside a sandbox can read from `host.json`. Nothing checks the role it then claims: `handoff.join` makes it notcho.app, so it can make a standalone host yield, take the lock and receive the other apps' plugins, with their grants and storage. Earlier text implied notcho.app couldn't be impersonated; it is known only by what it says, as every app is. This is the Trust section's model, stated plainly: such a process can already read and change most of the user's files and apps, so the boundary is the user's account and the token's folder, and package signatures (NOT-471) gate what any host runs, so an impersonator can't get an untrusted plugin shown.
- **Follow-up, not built: bind the notcho.app role on macOS.** The host could check the joining process's code signature before honouring `handoff.join`: find the peer's pid from its loopback port (`proc_listpids`, then `proc_pidfdinfo` with `PROC_PIDFDSOCKETINFO` to match the socket's ports, since TCP has no `LOCAL_PEERPID`), then `SecCodeCopyGuestWithAttributes` with that pid and `SecCodeCheckValidity` against a requirement naming notcho.app's bundle id and team (`identifier "dev.notchonotcho.app" and anchor apple generic and certificate leaf[subject.OU] = "<team id>"`). A pid can be reused between the lookup and the check, so the check is advisory unless the channel moves to a Unix socket in a shared folder, which gives an audit token (`LOCAL_PEERTOKEN`). Windows and Linux have no equal (the NOT-470 amendment), so this would narrow the risk on macOS only.
- **An outdated app shows nothing.** A guest that drew alone past its patience and then finds a newer major version's `host.json` is told `Guest::reachable(true)` first, so it holds its plugins and stops drawing before it is told to update, and never draws a second notch beside that host.
