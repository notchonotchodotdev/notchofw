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
settings-move-up = Move up
settings-move-down = Move down
settings-uninstall-question = Uninstall { $name }?
settings-uninstall-detail = Its code, its stored data and its permissions are removed.
settings-launch-at-login = Launch at login
settings-launch-at-login-failed = Launch at login couldn't be changed: { $error }
settings-reveal-logs = Reveal Logs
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
