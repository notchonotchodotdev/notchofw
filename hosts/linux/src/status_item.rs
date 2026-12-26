//! The tray icon (spec §15.6, ADR 0026): a StatusNotifierItem on the session bus with its menu
//! over `com.canonical.dbusmenu`, registered with the desktop's StatusNotifierWatcher where it has
//! one (KDE, most others; GNOME with the AppIndicator extension). Raw D-Bus calls only (spec §3.3):
//! the items are notcho-hostkit's `MenuItem::items`, laid out by the library's `tray`, and a chosen
//! item goes to the handler it is given.

use std::cell::RefCell;
use std::collections::HashMap;
use std::process;
use std::rc::Rc;

use glib::prelude::*;
use gtk::{gio, glib};
use notcho_hostkit::app_menu::MenuItem;
use notcho_linux::desktop::tray_pixmap;
use notcho_linux::tray::{MenuEntry, chosen};

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const ITEM: &str = r#"<node><interface name="org.kde.StatusNotifierItem">
  <property name="Category" type="s" access="read"/>
  <property name="Id" type="s" access="read"/>
  <property name="Title" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="IconName" type="s" access="read"/>
  <property name="IconPixmap" type="a(iiay)" access="read"/>
  <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
  <property name="ItemIsMenu" type="b" access="read"/>
  <property name="Menu" type="o" access="read"/>
  <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
  <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
  <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
  <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
</interface></node>"#;
const MENU: &str = r#"<node><interface name="com.canonical.dbusmenu">
  <property name="Version" type="u" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="TextDirection" type="s" access="read"/>
  <method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/></method>
  <method name="GetGroupProperties"><arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/></method>
  <method name="GetProperty"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
  <method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method>
  <method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method>
  <method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
  <method name="AboutToShowGroup"><arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/></method>
  <signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal>
</interface></node>"#;

/// A tray picture as `IconPixmap` lists it: width, height and ARGB pixels.
pub type Pixmap = (i32, i32, Vec<u8>);

/// The menu shown, and its revision, which `LayoutUpdated` tells the tray about.
struct Menu {
    items: Vec<MenuItem>,
    entries: Vec<MenuEntry>,
    revision: u32,
}

/// The tray icon while it is registered; it goes when dropped.
pub struct StatusItem {
    bus: gio::DBusConnection,
    menu: Rc<RefCell<Menu>>,
    registrations: Vec<gio::RegistrationId>,
    _name: gio::OwnerId,
}

impl StatusItem {
    /// Puts the icon of the app `name` in the tray, its picture `pixmap` (notcho's island
    /// without one), `choose` hearing each item the user picks, `activate` a click on the icon
    /// itself (which opens Settings). A desktop without a watcher shows no icon.
    pub fn new(
        bus: &gio::DBusConnection,
        (items, entries): (Vec<MenuItem>, Vec<MenuEntry>),
        (name, pixmap): (&str, Option<Pixmap>),
        choose: impl Fn(MenuItem) + 'static,
        activate: impl Fn() + 'static,
    ) -> Option<Self> {
        let menu = Rc::new(RefCell::new(Menu {
            items,
            entries,
            revision: 1,
        }));
        let choose = Rc::new(choose);
        let item = gio::DBusNodeInfo::for_xml(ITEM)
            .ok()?
            .lookup_interface("org.kde.StatusNotifierItem")?;
        let dbusmenu = gio::DBusNodeInfo::for_xml(MENU)
            .ok()?
            .lookup_interface("com.canonical.dbusmenu")?;
        let mut registrations = Vec::new();
        let size = 22;
        let pixmap = pixmap.unwrap_or_else(|| (size as i32, size as i32, tray_pixmap(size)));
        let title = name.to_owned();
        let registered = bus
            .register_object(ITEM_PATH, &item)
            .property(move |_, _, _, _, name| item_property(name, &title, &pixmap))
            .method_call(move |_, _, _, _, method, _, invocation| {
                if method == "Activate" {
                    activate();
                }
                invocation.return_value(None);
            })
            .build();
        registrations.push(registered.inspect_err(|e| log("the tray icon", e)).ok()?);
        let served = menu.clone();
        let registered = bus
            .register_object(MENU_PATH, &dbusmenu)
            .property(|_, _, _, _, name| match name {
                "Version" => 3u32.to_variant(),
                "Status" => "normal".to_variant(),
                _ => "ltr".to_variant(),
            })
            .method_call(move |_, _, _, _, method, args, invocation| {
                let (reply, item) = menu_reply(&served.borrow(), method, &args);
                invocation.return_value(reply.as_ref());
                if let Some(item) = item {
                    // After the reply: choosing may change the menu.
                    let choose = choose.clone();
                    glib::idle_add_local_once(move || choose(item));
                }
            })
            .build();
        registrations.push(registered.inspect_err(|e| log("the tray menu", e)).ok()?);
        let name = format!("org.kde.StatusNotifierItem-{}-1", process::id());
        let watcher = bus.clone();
        let owner = gio::bus_own_name_on_connection(
            bus,
            &name,
            gio::BusNameOwnerFlags::NONE,
            move |_, name| register(&watcher, name),
            |_, _| {},
        );
        Some(Self {
            bus: bus.clone(),
            menu,
            registrations,
            _name: owner,
        })
    }

    /// Shows `items` from now on.
    pub fn set_items(&self, (items, entries): (Vec<MenuItem>, Vec<MenuEntry>)) {
        let revision = {
            let mut menu = self.menu.borrow_mut();
            if menu.items == items && menu.entries == entries {
                return;
            }
            (menu.items, menu.entries) = (items, entries);
            menu.revision += 1;
            menu.revision
        };
        let sent = self.bus.emit_signal(
            None,
            MENU_PATH,
            "com.canonical.dbusmenu",
            "LayoutUpdated",
            Some(&(revision, 0i32).to_variant()),
        );
        if let Err(e) = sent {
            log("the tray menu wasn't updated", &e);
        }
    }
}

impl Drop for StatusItem {
    fn drop(&mut self) {
        for id in self.registrations.drain(..) {
            let _ = self.bus.unregister_object(id);
        }
    }
}

/// Asks the desktop's watcher to show the icon.
fn register(bus: &gio::DBusConnection, name: &str) {
    bus.call(
        Some("org.kde.StatusNotifierWatcher"),
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
        "RegisterStatusNotifierItem",
        Some(&(name,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
        |reply| {
            if let Err(e) = reply {
                log("no tray to show the icon in", &e);
            }
        },
    );
}

/// The tray icon's property `name`, of the type `ITEM` declares: the app's `title` and
/// `pixmap`.
fn item_property(name: &str, title: &str, pixmap: &Pixmap) -> glib::Variant {
    match name {
        "Category" => "ApplicationStatus".to_variant(),
        "Id" | "Title" => title.to_variant(),
        "Status" => "Active".to_variant(),
        "IconName" => "".to_variant(),
        "IconPixmap" => vec![pixmap.clone()].to_variant(),
        "ToolTip" => ("", Vec::<Pixmap>::new(), title, "").to_variant(),
        "ItemIsMenu" => false.to_variant(),
        "Menu" => glib::variant::ObjectPath::try_from(MENU_PATH.to_owned())
            .expect("a valid path")
            .to_variant(),
        _ => ().to_variant(),
    }
}

/// The reply to dbusmenu's `method` called with `args`, of the type `MENU` declares (GDBus
/// refuses any other), and the item a click on one chose. A variant inside a tuple or an array
/// is boxed by `to_variant`, so a built `glib::Variant` goes in once, unboxed.
fn menu_reply(
    menu: &Menu,
    method: &str,
    args: &glib::Variant,
) -> (Option<glib::Variant>, Option<MenuItem>) {
    let reply = match method {
        "GetLayout" => {
            glib::Variant::tuple_from_iter([menu.revision.to_variant(), layout(&menu.entries)])
        }
        "GetGroupProperties" => {
            let ids: Vec<i32> = args.child_value(0).get().unwrap_or_default();
            let found: Vec<(i32, HashMap<String, glib::Variant>)> = menu
                .entries
                .iter()
                .filter(|e| ids.is_empty() || ids.contains(&e.id))
                .map(|e| (e.id, properties(e)))
                .collect();
            (found,).to_variant()
        }
        "GetProperty" => ("".to_variant(),).to_variant(),
        "Event" => {
            let (id, kind) = (args.child_value(0).get::<i32>(), args.child_value(1));
            let item = (kind.str() == Some("clicked"))
                .then(|| id.and_then(|id| chosen(&menu.items, id)).cloned())
                .flatten();
            return (None, item);
        }
        "EventGroup" => (Vec::<i32>::new(),).to_variant(),
        "AboutToShow" => (false,).to_variant(),
        // AboutToShowGroup, the one method left: GDBus calls only those `MENU` declares.
        _ => (Vec::<i32>::new(), Vec::<i32>::new()).to_variant(),
    };
    (Some(reply), None)
}

/// The root (id 0) holding every entry, as `(ia{sv}av)`.
fn layout(entries: &[MenuEntry]) -> glib::Variant {
    let children: Vec<glib::Variant> = entries
        .iter()
        .map(|e| (e.id, properties(e), Vec::<glib::Variant>::new()).to_variant())
        .collect();
    let mut root = HashMap::new();
    root.insert("children-display".to_owned(), "submenu".to_variant());
    (0i32, root, children).to_variant()
}

fn properties(e: &MenuEntry) -> HashMap<String, glib::Variant> {
    let mut props = HashMap::new();
    if e.separator {
        props.insert("type".to_owned(), "separator".to_variant());
        return props;
    }
    props.insert("label".to_owned(), e.label.to_variant());
    props.insert("enabled".to_owned(), e.enabled.to_variant());
    if let Some(on) = e.toggle {
        props.insert("toggle-type".to_owned(), "checkmark".to_variant());
        props.insert("toggle-state".to_owned(), i32::from(on).to_variant());
    }
    props
}

fn log(what: &str, e: &glib::Error) {
    // not localized: stderr
    eprintln!("notcho: {what}: {e}");
}

#[cfg(test)]
mod tests {
    //! The replies' types against `ITEM` and `MENU` (T-2206b: GLib refused GetLayout's `(uv)`).
    //! They run where GTK is, on Linux.

    use notcho_hostkit::app_mode::AppMode;
    use notcho_hostkit::host_text::HostText;
    use notcho_linux::tray::entries;

    use super::*;

    fn menu() -> Menu {
        let items = vec![MenuItem::Separator, MenuItem::Quit];
        let entries = entries(&items, &HostText::new(&["en".to_owned()]), &AppMode::Shared);
        Menu {
            items,
            entries,
            revision: 7,
        }
    }

    fn reply(method: &str, args: &glib::Variant) -> glib::Variant {
        let (reply, item) = menu_reply(&menu(), method, args);
        assert_eq!(item, None);
        reply.expect("a reply")
    }

    fn type_of(variant: &glib::Variant) -> &str {
        variant.type_().as_str()
    }

    #[test]
    fn get_layout_is_the_revision_and_the_root_each_child_boxed_once() {
        let layout = reply(
            "GetLayout",
            &(0i32, -1i32, Vec::<String>::new()).to_variant(),
        );
        assert_eq!(type_of(&layout), "(u(ia{sv}av))");
        assert_eq!(layout.child_value(0).get::<u32>(), Some(7));
        let root = layout.child_value(1);
        assert_eq!(root.child_value(0).get::<i32>(), Some(0));
        let children = root.child_value(2);
        assert_eq!(children.n_children(), 2);
        let child = children.child_value(1).as_variant().expect("a boxed child");
        assert_eq!(type_of(&child), "(ia{sv}av)");
        assert_eq!(child.child_value(0).get::<i32>(), Some(6), "Quit's");
    }

    #[test]
    fn get_group_properties_lists_the_ids_asked_or_all_for_none() {
        let some = reply(
            "GetGroupProperties",
            &(vec![6i32], Vec::<String>::new()).to_variant(),
        );
        assert_eq!(type_of(&some), "(a(ia{sv}))");
        assert_eq!(some.child_value(0).n_children(), 1);
        let all = reply(
            "GetGroupProperties",
            &(Vec::<i32>::new(), Vec::<String>::new()).to_variant(),
        );
        assert_eq!(all.child_value(0).n_children(), 2);
    }

    #[test]
    fn get_property_is_one_variant_holding_a_string() {
        let property = reply("GetProperty", &(1i32, "label").to_variant());
        assert_eq!(type_of(&property), "(v)");
        let value = property.child_value(0).as_variant().expect("a boxed value");
        assert_eq!(type_of(&value), "s");
    }

    #[test]
    fn the_other_methods_reply_as_declared() {
        let ids = vec![1i32].to_variant();
        let events = vec![(1i32, "clicked", "".to_variant(), 0u32)];
        assert_eq!(
            type_of(&reply("EventGroup", &(events,).to_variant())),
            "(ai)"
        );
        assert_eq!(type_of(&reply("AboutToShow", &(1i32,).to_variant())), "(b)");
        assert_eq!(
            type_of(&reply("AboutToShowGroup", &(ids,).to_variant())),
            "(aiai)"
        );
    }

    #[test]
    fn a_click_chooses_its_item_and_has_no_reply() {
        let click = |id: i32, kind: &str| {
            menu_reply(
                &menu(),
                "Event",
                &(id, kind, "".to_variant(), 0u32).to_variant(),
            )
        };
        assert_eq!(click(6, "clicked"), (None, Some(MenuItem::Quit)));
        assert_eq!(click(6, "hovered"), (None, None));
        assert_eq!(click(16, "clicked"), (None, None), "the separator");
        assert_eq!(click(9, "clicked"), (None, None));
    }

    #[test]
    fn each_item_property_is_of_its_declared_type() {
        let pixmap = (1, 1, vec![0, 0, 0, 0]);
        for (name, declared) in [
            ("Category", "s"),
            ("Id", "s"),
            ("Title", "s"),
            ("Status", "s"),
            ("IconName", "s"),
            ("IconPixmap", "a(iiay)"),
            ("ToolTip", "(sa(iiay)ss)"),
            ("ItemIsMenu", "b"),
            ("Menu", "o"),
        ] {
            let property = item_property(name, "notcho", &pixmap);
            assert_eq!(type_of(&property), declared, "{name}");
        }
    }
}
