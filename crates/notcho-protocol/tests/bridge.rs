//! The plugin bridge (spec §11.2, §11.3, §13.2): the core's load info, host calls, their replies,
//! and the permission each host API needs.

use notcho_protocol::bridge::{
    BRIDGE_ABI, CompactSize, Environment, ExpandOptions, ExpandedSize, FEATURES, FetchArgs,
    FetchReply, HostApi, HostCall, HostError, HostErrorName, HostOutcome, HostReply, LoadInfo,
    NotchAppearance, Platform, Preferences, SizePreset, StorageEntry,
};
use notcho_protocol::bridge::{ColorScheme, LayoutDirection};
use notcho_protocol::component::Component;
use notcho_protocol::event::Appearance;
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use notcho_protocol::state::PublicState;
use serde_json::{Value, json};

fn load_info() -> Value {
    json!({
        "plugin": { "id": "dev.notcho.timer", "version": "1.2.0" },
        "hostVersion": "1.0.0",
        "platform": "macos",
        "environment": "app",
        "features": ["haptics", "appearance"],
        "generation": 3,
        "storage": { "values": { "visits": 4 }, "quotaBytes": 5_242_880 },
        "granted": ["storage"],
        "preferences": {
            "languages": ["ar-EG", "en"],
            "layoutDirection": "rtl",
            "reduceMotion": true,
            "increaseContrast": false,
            "colorScheme": "dark",
        },
        "state": "compact",
        "display": {
            "id": "built-in",
            "bounds": { "x": 0.0, "y": 0.0, "width": 1512.0, "height": 982.0 },
            "scale": 2.0,
            "notch": { "x": 656.0, "y": 0.0, "width": 200.0, "height": 32.0 },
            "menuBarHeight": 32.0,
            "isBuiltin": true,
        },
    })
}

// ---- Load info ----------------------------------------------------------------------------------

#[test]
fn the_core_supports_each_component_and_prop_added_since_the_first_release() {
    // A plugin asks `ctx.supports("component.Pressable")` before it draws one, and falls back
    // on an older core that doesn't know it (§21); a prop is `prop.<Component>.<prop>`.
    assert_eq!(
        FEATURES,
        [
            "component.Pressable",
            "component.Sparkline",
            "prop.Text.marquee",
            "prop.Stack.animation",
            "prop.Icon.animation",
            "component.Menu",
        ]
    );
    for feature in FEATURES {
        let name = feature
            .strip_prefix("component.")
            .or_else(|| feature.strip_prefix("prop.")?.split('.').next())
            .expect("a component or a prop");
        assert!(Component::NAMES.contains(&name), "{feature}");
    }
}

#[test]
fn load_info_round_trips_in_camel_case() {
    let info: LoadInfo = serde_json::from_value(load_info()).unwrap();
    assert_eq!(info.plugin.id, "dev.notcho.timer");
    assert_eq!(info.plugin.version, "1.2.0");
    assert_eq!(info.host_version, "1.0.0");
    assert_eq!(info.platform, Platform::Macos);
    assert_eq!(info.environment, Environment::App);
    assert_eq!(info.features, ["haptics", "appearance"]);
    assert_eq!(info.generation, 3);
    let storage = info.storage.as_ref().unwrap();
    assert_eq!(storage.values["visits"], json!(4));
    assert_eq!(storage.quota_bytes, 5_242_880);
    assert_eq!(info.preferences.languages, ["ar-EG", "en"]);
    assert_eq!(info.state, PublicState::Compact);
    assert_eq!(info.display.scale(), 2.0);
    assert_eq!(serde_json::to_value(&info).unwrap(), load_info());
}

#[test]
fn load_info_has_no_storage_when_the_manifest_does_not_declare_it() {
    let mut info = load_info();
    info["storage"] = json!(null);
    assert_eq!(
        serde_json::from_value::<LoadInfo>(info).unwrap().storage,
        None
    );
}

#[test]
fn load_info_refuses_an_invalid_display_or_state() {
    let mut info = load_info();
    info["display"]["scale"] = json!(0);
    assert!(serde_json::from_value::<LoadInfo>(info).is_err());
    let mut info = load_info();
    info["state"] = json!("idle");
    assert!(
        serde_json::from_value::<LoadInfo>(info).is_err(),
        "plugins see the public state"
    );
}

#[test]
fn every_platform_has_its_lower_case_name() {
    for (name, platform) in [
        ("macos", Platform::Macos),
        ("windows", Platform::Windows),
        ("linux", Platform::Linux),
    ] {
        assert_eq!(serde_json::to_value(platform).unwrap(), json!(name));
    }
}

#[test]
fn every_environment_has_its_lower_case_name() {
    for (name, environment) in [
        ("app", Environment::App),
        ("simulator", Environment::Simulator),
        ("test", Environment::Test),
    ] {
        assert_eq!(serde_json::to_value(environment).unwrap(), json!(name));
    }
}

#[test]
fn an_unknown_platform_or_environment_is_refused() {
    // The simulator and the test host are environments now, not platforms: the platform is the OS.
    for platform in ["amiga", "simulator", "test"] {
        let mut info = load_info();
        info["platform"] = json!(platform);
        assert!(
            serde_json::from_value::<LoadInfo>(info).is_err(),
            "{platform}"
        );
    }
    for environment in [json!("cloud"), json!(null)] {
        let mut info = load_info();
        info["environment"] = environment.clone();
        assert!(
            serde_json::from_value::<LoadInfo>(info).is_err(),
            "{environment}"
        );
    }
}

#[test]
fn preferences_come_from_the_hosts_appearance() {
    let appearance = |right_to_left, dark| Appearance {
        reduce_motion: true,
        increase_contrast: true,
        locale: "en-CA".into(),
        right_to_left,
        languages: vec!["he".into(), "en-CA".into()],
        color_scheme: if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        },
    };
    let rtl = Preferences::from(&appearance(true, true));
    assert_eq!(
        serde_json::to_value(&rtl).unwrap(),
        json!({
            "languages": ["he", "en-CA"],
            "layoutDirection": "rtl",
            "reduceMotion": true,
            "increaseContrast": true,
            "colorScheme": "dark",
        })
    );
    let ltr = Preferences::from(&appearance(false, false));
    assert_eq!(ltr.layout_direction, LayoutDirection::Ltr);
    assert_eq!(ltr.color_scheme, ColorScheme::Light);
}

#[test]
fn preferences_default_to_english_left_to_right_light_and_nothing_on() {
    let defaults = json!({
        "languages": ["en"],
        "layoutDirection": "ltr",
        "reduceMotion": false,
        "increaseContrast": false,
        "colorScheme": "light",
    });
    assert_eq!(
        serde_json::to_value(Preferences::default()).unwrap(),
        defaults
    );
    // A test names only what it changes; the rest keeps the defaults.
    let some: Preferences = serde_json::from_value(json!({ "colorScheme": "dark" })).unwrap();
    assert_eq!(some.color_scheme, ColorScheme::Dark);
    assert_eq!(some.languages, ["en"]);
    for wrong in [
        json!({ "layoutDirection": "up" }),
        json!({ "colorScheme": "sepia" }),
    ] {
        assert!(
            serde_json::from_value::<Preferences>(wrong.clone()).is_err(),
            "{wrong}"
        );
    }
}

#[test]
fn the_generation_is_a_whole_number_of_zero_or_more() {
    for ok in [0, 1, 4_000_000_000_u32] {
        let mut info = load_info();
        info["generation"] = json!(ok);
        assert_eq!(
            serde_json::from_value::<LoadInfo>(info).unwrap().generation,
            ok
        );
    }
    for bad in [json!(-1), json!(1.5), json!("3")] {
        let mut info = load_info();
        info["generation"] = bad.clone();
        assert!(serde_json::from_value::<LoadInfo>(info).is_err(), "{bad}");
    }
}

#[test]
fn features_keep_the_order_sent_since_only_membership_matters() {
    let mut info = load_info();
    info["features"] = json!(["b", "a"]);
    assert_eq!(
        serde_json::from_value::<LoadInfo>(info).unwrap().features,
        ["b", "a"]
    );
}

// ---- Appearance ---------------------------------------------------------------------------------

#[test]
fn an_appearance_may_leave_out_every_field() {
    let a: NotchAppearance = serde_json::from_value(json!({})).unwrap();
    assert_eq!(a, NotchAppearance::default());
    assert_eq!(serde_json::to_value(a).unwrap(), json!({}));
}

#[test]
fn a_full_appearance_round_trips() {
    let full = json!({
        "cornerRadius": { "compact": { "top": 2.0, "bottom": 14.0 }, "expanded": { "bottom": 32.0 } },
        "position": "left",
        "offset": { "x": 12.0 },
        "background": "#000000cc",
        "border": { "width": 1.0, "color": "gray" },
        "shadow": { "radius": 8.0, "opacity": 0.4 },
        "spring": { "response": 0.38, "dampingFraction": 0.82 },
    });
    let a: NotchAppearance = serde_json::from_value(full.clone()).unwrap();
    assert_eq!(serde_json::to_value(a).unwrap(), full);
}

#[test]
fn an_appearance_refuses_an_unknown_position_or_colour() {
    for bad in [
        json!({ "position": "top" }),
        json!({ "background": "chartreuse" }),
        json!({ "border": { "width": 1, "color": "#12" } }),
    ] {
        assert!(
            serde_json::from_value::<NotchAppearance>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn an_appearance_spring_is_clamped_like_every_spring() {
    let a: NotchAppearance =
        serde_json::from_value(json!({ "spring": { "response": 9, "dampingFraction": 0 } }))
            .unwrap();
    let spring = a.spring.unwrap();
    assert_eq!((spring.response(), spring.damping_fraction()), (1.0, 0.5));
}

// ---- Host APIs and their permissions ------------------------------------------------------------

#[test]
fn each_host_api_needs_the_permission_of_spec_11_3() {
    use Permission::*;
    let table: Vec<(&str, Option<Permission>)> = HostApi::ALL
        .iter()
        .map(|api| (api.name(), api.permission()))
        .collect();
    assert_eq!(
        table,
        [
            ("notch.setActive", None),
            ("notch.expand", Some(NotchAlert)),
            ("notch.collapse", None),
            ("notch.setExpandedSize", None),
            ("notch.setCompactSize", None),
            ("notch.setAppearance", None),
            ("storage.set", Some(Storage)),
            ("storage.delete", Some(Storage)),
            ("fetch", Some(Network)),
            ("fetch.abort", Some(Network)),
            ("clipboard.readText", Some(ClipboardRead)),
            ("clipboard.writeText", Some(ClipboardWrite)),
            ("openUrl", Some(OpenUrl)),
        ]
    );
}

#[test]
fn a_host_api_is_found_by_its_name_and_sent_as_it() {
    for &api in HostApi::ALL {
        assert_eq!(HostApi::from_name(api.name()), Some(api));
        assert_eq!(serde_json::to_value(api).unwrap(), json!(api.name()));
    }
    assert_eq!(HostApi::from_name("notch.explode"), None);
    assert_eq!(
        HostApi::from_name("storage.get"),
        None,
        "reads come from the snapshot"
    );
}

// ---- Calls and replies --------------------------------------------------------------------------

#[test]
fn a_host_call_carries_an_id_an_api_and_its_arguments() {
    let wire = json!({ "id": 7, "api": "notch.expand", "args": { "duration": 3000 } });
    let call: HostCall = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(call.id, RequestId(7));
    assert_eq!(call.api, HostApi::NotchExpand);
    assert_eq!(call.args, json!({ "duration": 3000 }));
    assert_eq!(serde_json::to_value(&call).unwrap(), wire);
}

#[test]
fn a_host_call_to_an_unknown_api_is_refused() {
    let wire = json!({ "id": 1, "api": "notch.explode", "args": null });
    assert!(serde_json::from_value::<HostCall>(wire).is_err());
}

#[test]
fn a_reply_carries_the_value_or_a_named_error() {
    let ok = HostReply {
        id: RequestId(7),
        outcome: HostOutcome::Ok(json!(true)),
    };
    assert_eq!(
        serde_json::to_value(&ok).unwrap(),
        json!({ "id": 7, "outcome": { "type": "ok", "value": true } })
    );
    let denied = HostReply {
        id: RequestId(8),
        outcome: HostOutcome::Error(HostError {
            name: HostErrorName::PermissionDeniedError,
            message: "the user denied clipboard.read".into(),
        }),
    };
    let wire = serde_json::to_value(&denied).unwrap();
    assert_eq!(
        wire,
        json!({ "id": 8, "outcome": { "type": "error", "value": {
            "name": "PermissionDeniedError", "message": "the user denied clipboard.read"
        } } })
    );
    assert_eq!(serde_json::from_value::<HostReply>(wire).unwrap(), denied);
}

#[test]
fn a_host_error_is_named_as_the_plugin_sees_it() {
    use HostErrorName::*;
    for (name, error) in [
        ("PermissionNotDeclaredError", PermissionNotDeclaredError),
        ("PermissionDeniedError", PermissionDeniedError),
        ("GestureRequiredError", GestureRequiredError),
        ("NetworkBlockedError", NetworkBlockedError),
        ("StorageQuotaError", StorageQuotaError),
        ("TypeError", TypeError),
    ] {
        assert_eq!(error.as_str(), name);
        assert_eq!(serde_json::to_value(error).unwrap(), json!(name));
    }
}

// ---- Host call arguments ------------------------------------------------------------------------

#[test]
fn a_size_is_a_preset_or_a_custom_size() {
    for (name, preset) in [
        ("small", SizePreset::Small),
        ("medium", SizePreset::Medium),
        ("large", SizePreset::Large),
    ] {
        assert_eq!(
            serde_json::from_value::<CompactSize>(json!(name)).unwrap(),
            CompactSize::Preset(preset)
        );
        assert_eq!(
            serde_json::from_value::<ExpandedSize>(json!(name)).unwrap(),
            ExpandedSize::Preset(preset)
        );
    }
    let compact = json!({ "width": 60.0 });
    assert_eq!(
        serde_json::from_value::<CompactSize>(compact.clone()).unwrap(),
        CompactSize::Custom { width: 60.0 }
    );
    assert_eq!(
        serde_json::to_value(CompactSize::Custom { width: 60.0 }).unwrap(),
        compact
    );
    let expanded = json!({ "width": 360.0, "height": 96.0 });
    let size: ExpandedSize = serde_json::from_value(expanded.clone()).unwrap();
    assert_eq!(
        size,
        ExpandedSize::Custom {
            width: 360.0,
            height: 96.0
        }
    );
    assert_eq!(serde_json::to_value(size).unwrap(), expanded);
}

#[test]
fn an_invalid_size_is_refused() {
    for bad in [
        json!("huge"),
        json!({}),
        json!({ "width": "wide" }),
        json!(3),
    ] {
        assert!(
            serde_json::from_value::<CompactSize>(bad.clone()).is_err(),
            "{bad}"
        );
        assert!(
            serde_json::from_value::<ExpandedSize>(bad.clone()).is_err(),
            "{bad}"
        );
    }
    assert!(serde_json::from_value::<ExpandedSize>(json!({ "width": 360 })).is_err());
}

#[test]
fn expand_options_may_leave_out_the_duration() {
    let none: ExpandOptions = serde_json::from_value(json!({})).unwrap();
    assert_eq!(none.duration, None);
    let some: ExpandOptions = serde_json::from_value(json!({ "duration": 3000 })).unwrap();
    assert_eq!(some.duration, Some(3000.0));
    assert_eq!(serde_json::to_value(none).unwrap(), json!({}));
    assert_eq!(
        serde_json::to_value(some).unwrap(),
        json!({ "duration": 3000.0 })
    );
}

#[test]
fn expand_options_take_any_number_and_leave_the_rest_to_the_default() {
    // The core turns any number into an alert duration (§9.4), so none of these may fail here.
    let duration = |d: serde_json::Value| {
        serde_json::from_value::<ExpandOptions>(json!({ "duration": d }))
            .unwrap()
            .duration
    };
    assert_eq!(duration(json!(-1)), Some(-1.0), "negative");
    assert_eq!(duration(json!(0)), Some(0.0), "zero");
    assert_eq!(duration(json!(1.5)), Some(1.5), "fractional");
    assert_eq!(duration(json!(9000)), Some(9000.0), "over the 8 s cap");
    assert_eq!(duration(json!(1e300)), Some(1e300), "huge");
    // NaN can't be sent as JSON (`JSON.stringify` makes it null); not a number is left out.
    for not_a_number in [
        json!(null),
        json!("4000"),
        json!(true),
        json!([1]),
        json!({}),
    ] {
        assert_eq!(duration(not_a_number.clone()), None, "{not_a_number}");
    }
}

#[test]
fn a_storage_entry_is_a_key_and_a_json_value() {
    let wire = json!({ "key": "endsAt", "value": { "at": 5 } });
    let entry: StorageEntry = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(
        (entry.key.as_str(), &entry.value),
        ("endsAt", &json!({ "at": 5 }))
    );
    assert_eq!(serde_json::to_value(entry).unwrap(), wire);
}

#[test]
fn fetch_args_carry_the_request_with_its_body_as_base64() {
    let wire = json!({
        "method": "POST",
        "url": "https://api.example.com/",
        "headers": [["content-type", "application/octet-stream"], ["x-a", "1"], ["x-a", "2"]],
        "body": "AP8Q",
    });
    let args: FetchArgs = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(
        args,
        FetchArgs {
            method: "POST".into(),
            url: "https://api.example.com/".into(),
            headers: vec![
                ("content-type".into(), "application/octet-stream".into()),
                ("x-a".into(), "1".into()),
                ("x-a".into(), "2".into()),
            ],
            body: vec![0, 255, 16],
        }
    );
    assert_eq!(serde_json::to_value(args).unwrap(), wire);
}

#[test]
fn fetch_args_refuse_a_body_that_is_not_base64_or_a_missing_field() {
    let args = |body: Value| {
        serde_json::from_value::<FetchArgs>(
            json!({ "method": "GET", "url": "https://a.example/", "headers": [], "body": body }),
        )
    };
    assert_eq!(args(json!("")).unwrap().body, Vec::<u8>::new());
    for bad in [json!("not base64!"), json!("AP8"), json!(5), json!(null)] {
        assert!(args(bad.clone()).is_err(), "{bad}");
    }
    let no_body = json!({ "method": "GET", "url": "https://a.example/", "headers": [] });
    assert!(serde_json::from_value::<FetchArgs>(no_body).is_err());
}

#[test]
fn a_fetch_reply_carries_the_response_with_its_body_as_base64() {
    let reply = FetchReply {
        url: "https://api.example.com/final".into(),
        redirected: true,
        status: 404,
        headers: vec![("x-latin-1".into(), "caf\u{e9}".into())],
        body: vec![0xC3, 0x28],
    };
    let wire = json!({
        "url": "https://api.example.com/final",
        "redirected": true,
        "status": 404,
        "headers": [["x-latin-1", "caf\u{e9}"]],
        "body": "wyg=",
    });
    assert_eq!(serde_json::to_value(&reply).unwrap(), wire);
    assert_eq!(serde_json::from_value::<FetchReply>(wire).unwrap(), reply);
}

#[test]
fn the_bridge_abi_is_1_until_a_breaking_bridge_change() {
    // Frozen at 1.0.0 (§21): `notcho build` records it, the host refuses any other.
    assert_eq!(BRIDGE_ABI, 1);
}
