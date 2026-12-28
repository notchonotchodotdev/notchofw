# The core's user-facing messages in English: the source and the fallback (ADR 0021).
# Notices (`HostNotice.message`) and `CoreError` messages are rendered from here. Arguments are
# text the core doesn't own (plugin ids, paths, errors from plugins or the OS) or another message.

## Passed through: text the core doesn't own, shown as it is.

text = { $text }

## The core itself.

core-crashed-restarted = the core crashed and restarted: { $error }
core-crashed-stopped = the core crashed { $count } times in a minute and stopped: { $error }
registry-unreadable = { $error }; no plugin runs until it is fixed

## A running plugin.

plugin-interrupted = { $plugin } was interrupted: { $error }
plugin-failed = { $plugin } failed: { $error }
plugin-errors-held = { $error } (and { $count } more errors since the last notice)
plugin-crashed-dev = { $plugin } crashed: { $error }; reload it to run it again
plugin-crashed-restarting = { $plugin } crashed: { $error }; it restarts in { $seconds } s
plugin-crashed-disabled = { $plugin } crashed 3 times in 5 minutes and was disabled: { $error }
plugin-suspended = { $plugin } was suspended: it ran over its CPU time 3 times in a minute
plugin-frame-refused = { $plugin } rendered a frame that was refused: { $error }
plugin-unlicensed = { $plugin } needs a license to run: { $reason }
plugin-not-started = { $plugin } couldn't start and was disabled: { $error }
plugin-code-unreadable = its installed code couldn't be read: { $error }
plugin-code-missing = it is missing

## The host's commands that failed on the core.

command-not-installed = not installed: { $error }
command-not-uninstalled = not uninstalled: { $error }
command-grants-not-stored = grants not stored: { $error }
command-not-enabled = not enabled: { $error }
command-not-disabled = not disabled: { $error }
command-not-loaded = not loaded: { $error }
command-not-unloaded = not unloaded: { $error }

## The host's commands the core refused (`CoreError` messages).

file-refused = { $path }: { $error }
file-not-a-file = not a file
file-too-large = larger than { $megabytes } MB
permission-unknown = unknown permission { $name }
setting-refused = { $key }: { $error }
manifest-refused = the manifest: { $error }
config-data-not-absolute = the data folder must be absolute: { $path }
config-display-invalid = the display: { $error }

## Settings.

settings-newer = settings schema version { $version } is newer than this notcho supports ({ $supported }); changes won't be saved
settings-corrupt = corrupt settings, backed up to { $backup } and reset: { $error }
settings-io = settings I/O failed: { $error }
settings-read-only = settings schema version { $version } is newer than this notcho supports ({ $supported }); not saved
settings-not-loaded = settings not loaded: { $error }
settings-not-saved = settings not saved: { $error }
setting-invalid = setting `{ $key }` is invalid ({ $error }); using the default

## Stores and the plugin registry.

store-io = store I/O failed: { $error }
store-newer = store schema version { $version } is newer than this notcho supports ({ $supported })
store-corrupt = corrupt store, backed up to { $backup }: { $error }
registry-too-many-enabled = at most { $count } plugins can be enabled: disable one first
registry-not-installed = { $plugin } isn't installed
registry-store = the plugin registry: { $error }
registry-files = the plugin folders: { $error }
registry-revocation = the revocation of { $key } isn't signed by that key or a marketplace
registry-block = the block of { $plugin } isn't signed by a marketplace
registry-unblock = the unblock of { $plugin } isn't signed by a marketplace
registry-license-revocation = the revocation of license { $license } isn't signed by a license key

## Installing, side-loading and uninstalling.

install-engines = { $plugin } needs notcho { $engines }; this is notcho { $host }
install-abi = { $plugin } was built for bridge ABI { $abi }; this notcho supports ABI { $supported }
install-no-build = { $plugin } has no build section: package it with `notcho build`
install-copy = { $plugin } couldn't be copied ({ $error }); nothing was changed
install-version-unreadable = { $plugin } is installed, but its version couldn't be read ({ $error }); uninstall it first
install-unknown-request = no install is waiting for permission request { $request }
install-uninstalling = { $plugin } is being uninstalled; install it again once that has finished
install-trust = { $plugin } can't be installed: { $error }
install-blocked = { $plugin } { $version } can't be installed: the marketplace blocked it ({ $reason })
side-load-already-loaded = { $plugin } is already side-loaded
side-load-not-loaded = { $plugin } isn't side-loaded
uninstall-remove = { $plugin } couldn't be removed ({ $error }); nothing was changed
uninstall-not-uninstalling = { $plugin } isn't being uninstalled

## Packages.

package-malformed = not a valid package: { $error }
package-compressed-too-large = the package is over 20 MB
package-uncompressed-too-large = the package unpacks to over 50 MB
package-too-many-entries = the package has { $count } entries, at most { $most } are allowed
package-ratio-too-high = { $name } compresses more than { $ratio }:1
package-encrypted = { $name } is encrypted
package-symlink = { $name } is a symlink
package-unsafe-path = { $name } is not a safe relative path
package-nested-archive = { $name } is an archive
package-duplicate = { $name } is in the package twice
package-unexpected-file = { $name } is not allowed: a package holds notcho.json, index.js, index.js.map and assets/ images (PNG, JPEG, GIF, WebP)
package-missing = the package has no { $name }
package-not-utf8 = { $name } is not UTF-8 text

## The hosting handoff between notcho apps (ADR 0030).

handoff-major = notcho { $guest } can't share the notch with notcho { $host }
handoff-update = update { $app } to share the notch: { $reason }
handoff-update-host = update { $host } to share the notch with { $app }: { $reason }
handoff-host-outdated = { $app } isn't shown until { $host } is updated: { $reason }
handoff-notcho-hosts = another notcho draws the notch, so this one's plugins aren't shown
handoff-unsigned = { $app }'s plugin isn't signed; notcho hosts unsigned plugins only in Developer Mode
handoff-refused = { $app }'s plugin wasn't hosted: { $reason }
handoff-signature = its signature doesn't verify: { $error }
handoff-blocked = the marketplace blocked version { $version } ({ $reason })
handoff-taken = { $plugin } already runs here from { $source }, so { $app }'s copy isn't shown
handoff-invalid = its handoff message is invalid
handoff-channel = the handoff channel didn't start: { $error }
handoff-unreachable = notcho can't reach the app that shares the notch, so this app draws its own until it can; it keeps trying
package-signature = not a validly signed package: { $error }

## Package signatures (ADR 0031).

signature-too-large = notcho.sig is over 64 KB
signature-malformed = notcho.sig is not a valid signature: { $error }
signature-newer = notcho.sig is version { $version }: a newer notcho is needed to check it
signature-missing = the signature lists { $name }, which the package doesn't hold
signature-unlisted = { $name } is in the package but not in its signature
signature-tampered = { $name } changed after the package was signed
signature-other-plugin = the signature is for plugin { $signed }, but the manifest's id is { $manifest }
signature-other-version = the signature is for version { $signed }, but the manifest's version is { $manifest }
signature-bad-key = { $key } is not an Ed25519 public key
signature-bad-signature = the developer's signature doesn't match the package
signature-broken-rotation = key rotation { $number } doesn't verify
signature-bad-countersignature = { $marketplace }'s countersignature doesn't verify
trust-unsigned = the update isn't signed, but the installed plugin is signed by { $pinned }: only an update signed by the same developer can replace it; uninstall the plugin first to install this one
trust-key-changed = the update is signed by { $signer }, but the installed plugin is signed by { $pinned }: only an update signed by the same developer can replace it; uninstall the plugin first to install this one
trust-revoked = the key { $key } was revoked: nothing it signed can be installed
trust-unreadable-pin = the installed plugin's developer key { $key } can't be read: uninstall the plugin first to install this one

## Update feeds (ADR 0031's amendment).

document-too-large = the document is too large
document-malformed = the document is not valid: { $error }
document-newer = the document is version { $version }: a newer notcho is needed to read it
catalog-unknown-key = the catalog is signed by { $key }, which isn't a marketplace key this notcho knows
catalog-bad-signature = the marketplace's signature doesn't match the catalog
catalog-expired = the catalog expired at { $expires } (seconds since 1970, UTC): it may be an old copy
license-missing = there is no license for it on this device
license-expired = its license expired
license-revoked = its license was revoked
license-not-activated = this device is no longer activated for its license
license-wrong-device = its license is for another device
license-out-of-range = its license doesn't cover this version
license-invalid = its license isn't valid: { $error }
license-unknown-key = the license is signed by { $key }, which isn't a license key this notcho knows
license-bad-signature = the marketplace's signature doesn't match the license
license-other-plugin = the license is for { $plugin }
feed-too-large = the update feed is over 256 KB
feed-malformed = the update feed is not valid: { $error }
feed-newer = the update feed is version { $version }: a newer notcho is needed to read it
feed-other-plugin = the update feed is for plugin { $plugin }
feed-signature = the update feed's signature doesn't verify: { $error }
feed-bad-signature = the developer's signature doesn't match the update feed
feed-untrusted = the update feed isn't trusted: { $error }
feed-expired = the update feed expired at { $expires } (seconds since 1970, UTC): it may be an old copy kept to hold the plugin back
feed-wrong-size = { $source ->
    [store] the download is { $got } bytes, but the store says { $expected }
   *[feed] the update is { $got } bytes, but its feed says { $expected }
}
feed-wrong-hash = { $source ->
    [store] the download's SHA-256 isn't the one the store gives
   *[feed] the update's SHA-256 isn't the one its feed gives
}
feed-package = the update isn't a valid package: { $error }
feed-other-package = { $source ->
    [store] the download is { $id } { $version }, not the version the store gives
   *[feed] the update is { $id } { $version }, not the version its feed gives
}
update-failed = not updated from its feed: { $error }
revocations-failed = the marketplace's revocation list wasn't read: { $error }
licenses-refresh-failed = the licenses weren't refreshed: { $error }
store-not-listed = the store's catalog doesn't list { $plugin }
store-not-installed = not installed from the store: { $error }
updates-none = No plugin updates: every plugin with an update feed is up to date
updates-failed = Not every plugin could be checked for updates; the log says why
updates-guest = Plugin updates aren't checked while another app draws the notch
updates-off = This app doesn't check for plugin updates
plugin-withdrawn = disabled: a marketplace revoked the key that signed it, which it does for malware; uninstall it in Settings
plugin-blocked = disabled: the marketplace blocked this version ({ $reason }); update or uninstall it in Settings
plugin-block-failed = the marketplace blocked this version ({ $reason }), but it couldn't be disabled: { $error }; uninstall it in Settings
plugin-withdraw-failed = a marketplace revoked the key that signed it, which it does for malware, but it couldn't be disabled: { $error }; uninstall it in Settings
update-fetch = { $url } couldn't be fetched: { $error }
update-status = { $url } answered HTTP { $status }
update-redirect = { $url } redirects more than 5 times, or not to an https URL with a host name
update-address = { $url } is not an https URL with a host name
