# The Windows and Linux hosts' own text in English: the source and the fallback (spec §15.6,
# ADR 0021). Arguments are text the host doesn't own (plugin names, file names, errors, the
# hotkey as the OS names it) and are never translated.

## The notification-area icon's menu.

menu-no-plugins = No Plugins Installed
menu-settings = Settings…
menu-install-plugin = Install Plugin…
menu-check-for-plugin-updates = Check for Plugin Updates…
menu-about = About notcho
menu-quit = Quit notcho
menu-developer-mode = Developer Mode
# A standalone app's (spec §15.8): its name.
menu-about-app = About { $app }
menu-quit-app = Quit { $app }
menu-enable-plugin = Enable { $app }…

## About.

about-version = Version { $version }

## The onboarding, shown until the user has seen it (spec §15.6).

onboarding-title = Welcome to notcho
onboarding-intro = notcho puts small plugins at the top of your screen. Hover over the notch, or press the hotkey, to open it.
onboarding-focus = notcho comes with Focus, a Pomodoro timer, which asks for its permissions before it installs. Turn plugins on or off, or install more, from notcho's icon or Settings.
onboarding-got-it = Got it

## Settings.

settings-title = notcho Settings
settings-title-app = { $app } Settings
settings-general = General
settings-display = Display
settings-display-built-in = Built-in display
settings-display-main = Main display
settings-display-all = All displays
# A display chosen before that isn't connected now: its id.
settings-display-gone = { $display } (not connected)
# The hotkey as the OS names it, such as Ctrl+Alt+N.
settings-hotkey = Hotkey: { $hotkey }
settings-hotkey-none = Hotkey: none
settings-hotkey-record = Record Hotkey…
settings-hotkey-recording = Press the new hotkey, or Esc
settings-hotkey-invalid = That can't be a hotkey: use F1–F20, or a letter or a digit with Ctrl.
settings-compact-width = Compact width: { $width } pt
settings-narrower = Narrower
settings-wider = Wider
settings-hide-in-full-screen = Hide in full screen
settings-plugins = Plugins
settings-plugin = Plugin
settings-from = from { $app }: change its permissions there
settings-loading-plugins = Loading plugins…
settings-no-plugins = No plugins installed
settings-uninstall = Uninstall…
settings-re-enable = Re-enable
settings-revoked = The key that signed it was revoked, so it may not be what its developer made. Uninstall it unless you trust this copy.
settings-blocked = The marketplace blocked this version. Update it, or uninstall it.
settings-license-trial = Trial
settings-license-trial-days = Trial: { $days ->
    [one] { $days } day left
   *[other] { $days } days left
}
settings-license-buy = Buy…
settings-license-restore = Restore Purchase…
settings-license-licensed = Licensed
settings-license-grace = Licensed; the subscription's renewal is pending
settings-license-missing = Needs a license: there is none on this device
settings-license-expired = Its license has expired
settings-license-revoked = Its license was revoked
settings-license-wrong-device = Its license is for another device
settings-license-out-of-range = Its license doesn't cover this version
settings-license-invalid = Its license isn't valid
settings-license-device = This device: { $device }
settings-move-up = Move up
settings-move-down = Move down
# What a screen reader says for Move up and Move down: the plugin's name.
settings-move-up-named = Move { $plugin } up
settings-move-down-named = Move { $plugin } down
settings-uninstall-question = Uninstall { $name }?
settings-uninstall-detail = Its code, its stored data and its permissions are removed.
settings-launch-at-login = Launch at login
settings-launch-at-login-failed = Launch at login couldn't be changed: { $error }
settings-reveal-logs = Reveal Logs
settings-store = Store
settings-store-loading = Loading the store…
settings-store-unavailable = The store isn't available in this version of notcho: it needs the marketplace's key, which a later version ships.
settings-store-failed = The store couldn't load: { $error }
settings-store-try-again = Try Again
settings-store-search = Search the store
settings-store-none = No plugins found
settings-store-verified = Verified by { $marketplace }
settings-store-domain = Verified domain: { $domain }
settings-store-rating = Rated { $rating } of 5
settings-store-asks = Asks for: { $permissions }
settings-store-install = Install
settings-store-update = Update
settings-store-installed = Installed
# A screen reader's name for each listing's button.
settings-store-install-named = Install { $name }
settings-store-update-named = Update { $name }
settings-developer = Developer
settings-developer-connection = Developer connection
settings-developer-connection-detail = Lets notcho dev --app side-load plugins from this computer. It turns off when the app quits.
settings-developer-asking = Allow { $name } ({ $plugin }) to load?
settings-developer-asking-detail = notcho dev --app wants to side-load it. It gets the storage and permissions of its id.
settings-developer-allow = Allow
settings-developer-deny = Deny
settings-developer-approved = Approved sessions
settings-developer-none = None
settings-developer-session = { $name } ({ $plugin })
settings-developer-disconnect = Disconnect
developer-failed = The developer connection didn't start: { $error }
cancel = Cancel

## Installing a package the user opened.

package-filter = notcho plugin
package-not-a-package = it isn't a notcho plugin (.notchoplugin).
package-not-installed = “{ $file }” couldn't be installed: { $reason }

## The global hotkey (Windows).

hotkey-types = The hotkey { $hotkey } types a character with AltGr on this keyboard layout, so it isn't set. Choose another in Settings.
hotkey-taken = The hotkey { $hotkey } is taken by Windows or another app. Choose another in Settings.
hotkey-failed = The hotkey { $hotkey } couldn't be registered (error { $error }). Choose another in Settings.

## The permission prompt before an install (spec §12.3). Its message is sentences one after the
## other; `{ " " }` keeps the space after one, for a language that writes one.

prompt-install = Install “{ $name }” { $version }?
# An update: the installed version, then the new one.
prompt-update = Update “{ $name }” { $installed } to { $version }?
prompt-downgrade = Downgrade “{ $name }” { $installed } to { $version }?
prompt-install-button = Install
prompt-update-button = Update
prompt-downgrade-button = Downgrade
prompt-downgrade-anyway = Install the older version anyway
prompt-by = By { $author }.{ " " }
prompt-unsigned = notcho can't tell who made this plugin or whether it was changed.{ " " }
# The key: its fingerprint.
prompt-signed = Verified: signed by its developer (key { $key }).{ " " }
prompt-countersigned = Checked by { $marketplace } and signed by its developer (key { $key }).{ " " }
prompt-newly-signed = The installed version isn't signed; from now on, only updates signed with this key can replace it.{ " " }
prompt-update-detail = This replaces the installed plugin and keeps its data.{ " " }
prompt-downgrade-detail = This version is older than the installed one, which it replaces.{ " " }
# An update to a version that needs a license, of a plugin installed free (NOT-547).
prompt-paid-detail = This version needs a license to run. Cancel to keep the free version.{ " " }
prompt-no-permissions = It asks for no permissions.
prompt-permissions = It asks to:

## What a permission lets a plugin do: the prompt's and Settings' checkboxes.

permission-notch-alert = Show alerts in the notch
permission-storage = Keep its own data
permission-network = Use the network
permission-clipboard-read = Read the clipboard
permission-clipboard-write = Write to the clipboard
permission-open-url = Open links

## A notice's title, by how serious it is.

notice-info = notcho
notice-warning = notcho warning
notice-error = notcho error

## What assistive technology reads.

# A page dot: its page's place, and how many pages there are.
page-dot = Page { $page } of { $pages }
# A Sparkline's values in the locale's digits.
sparkline-summary = Lowest { $lowest }, highest { $highest }, last { $last }

## A relative time on Linux, where GLib has none (Windows' ICU and the Mac's formatter have
## their own): a count of units to come, or past.

relative-in-seconds = { $count ->
        [one] in { $count } second
       *[other] in { $count } seconds
    }
relative-seconds-ago = { $count ->
        [one] { $count } second ago
       *[other] { $count } seconds ago
    }
relative-in-minutes = { $count ->
        [one] in { $count } minute
       *[other] in { $count } minutes
    }
relative-minutes-ago = { $count ->
        [one] { $count } minute ago
       *[other] { $count } minutes ago
    }
relative-in-hours = { $count ->
        [one] in { $count } hour
       *[other] in { $count } hours
    }
relative-hours-ago = { $count ->
        [one] { $count } hour ago
       *[other] { $count } hours ago
    }
relative-in-days = { $count ->
        [one] in { $count } day
       *[other] in { $count } days
    }
relative-days-ago = { $count ->
        [one] { $count } day ago
       *[other] { $count } days ago
    }
relative-in-weeks = { $count ->
        [one] in { $count } week
       *[other] in { $count } weeks
    }
relative-weeks-ago = { $count ->
        [one] { $count } week ago
       *[other] { $count } weeks ago
    }
relative-in-months = { $count ->
        [one] in { $count } month
       *[other] in { $count } months
    }
relative-months-ago = { $count ->
        [one] { $count } month ago
       *[other] { $count } months ago
    }
relative-in-years = { $count ->
        [one] in { $count } year
       *[other] in { $count } years
    }
relative-years-ago = { $count ->
        [one] { $count } year ago
       *[other] { $count } years ago
    }

## The global hotkey (Linux).

hotkey-taken-by-app = The hotkey { $hotkey } is taken by another app. Choose another in Settings.
hotkey-declined = The hotkey { $hotkey } wasn't allowed by the desktop.
hotkey-unavailable = The hotkey { $hotkey } can't be registered on this desktop.
# What the desktop's shortcut dialog says the hotkey does.
shortcut-open = Open notcho
