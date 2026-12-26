//! The app's one instance on the session bus (spec §15.6, ADR 0026): the name the library's
//! `relaunch::bus_name` gives, owned while the app runs, and `relaunch::INTERFACE`'s `Open`, which
//! a later launch calls with its files before it quits. Raw D-Bus calls only (spec §3.3):
//! decisions in the library's `relaunch`.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use glib::prelude::*;
use gtk::{gio, glib};
use notcho_linux::relaunch::{INTERFACE, OBJECT_PATH, bus_name, owns};

const NODE: &str = r#"<node><interface name="dev.notchonotcho.Instance">
  <method name="Open"><arg name="files" type="aay" direction="in"/></method>
</interface></node>"#;
/// `RequestName`'s `DBUS_NAME_FLAG_DO_NOT_QUEUE`: a launch that isn't first doesn't wait.
const DO_NOT_QUEUE: u32 = 4;

/// Makes this launch the app `id`'s one instance on `bus`, `opened` hearing each later launch's
/// files from the main loop once it runs: true. False when the app already runs, which was handed
/// `files`. A bus that refuses the name leaves this launch on its own: true.
pub fn claim(
    bus: &gio::DBusConnection,
    id: &str,
    files: &[PathBuf],
    opened: impl Fn(Vec<PathBuf>) + 'static,
) -> bool {
    let name = bus_name(id);
    // Served before the name is owned, so a later launch never finds the name without it.
    let served = serve(bus, opened);
    let requested = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        Some(&(name.as_str(), DO_NOT_QUEUE).to_variant()),
        Some(glib::VariantTy::new("(u)").expect("a valid type")),
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
    );
    let reply = match requested {
        Ok(reply) => reply.child_value(0).get::<u32>().unwrap_or_default(),
        Err(e) => {
            // not localized: stderr
            eprintln!("notcho: the app's bus name wasn't taken: {e}");
            return true;
        }
    };
    if owns(reply) {
        return true;
    }
    if let Some(served) = served {
        let _ = bus.unregister_object(served);
    }
    let files: Vec<Vec<u8>> = files
        .iter()
        .map(|file| file.as_os_str().as_bytes().to_vec())
        .collect();
    let handed = bus.call_sync(
        Some(&name),
        OBJECT_PATH,
        INTERFACE,
        "Open",
        Some(&(files,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        10_000,
        None::<&gio::Cancellable>,
    );
    if let Err(e) = handed {
        // not localized: stderr
        eprintln!("notcho: the app already running wasn't reached: {e}");
    }
    false
}

/// Serves `Open` on `bus`, each call's files to `opened`.
fn serve(
    bus: &gio::DBusConnection,
    opened: impl Fn(Vec<PathBuf>) + 'static,
) -> Option<gio::RegistrationId> {
    let interface = gio::DBusNodeInfo::for_xml(NODE)
        .ok()?
        .lookup_interface(INTERFACE)?;
    bus.register_object(OBJECT_PATH, &interface)
        .method_call(move |_, _, _, _, _, args, invocation| {
            let files: Vec<Vec<u8>> = args.child_value(0).get().unwrap_or_default();
            invocation.return_value(None);
            opened(
                files
                    .into_iter()
                    .map(|file| PathBuf::from(OsString::from_vec(file)))
                    .collect(),
            );
        })
        .build()
        // not localized: stderr
        .inspect_err(|e| eprintln!("notcho: later launches won't be heard: {e}"))
        .ok()
}
