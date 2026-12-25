//! The stage (spec §9, §10.2): plugins' frames go out on timers at most 60 a second with only
//! the visible slots, their `notch.*` calls reach the registry and the alert queue, alerts are
//! weighed once a tick, and a plugin that goes takes its frames and alerts with it.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::geometry::panel_size;
use notcho_core::host::HostCall;
use notcho_core::presentation::{FRAME_INTERVAL, Granted, Plugin, Refusal, Stage, Staged, Wait};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::UserSettings;
use notcho_core::state::{Event, Notch};
use notcho_protocol::bridge::{
    HostApi, HostCall as PluginCall, HostErrorName, HostOutcome, NotchAppearance, NotchPosition,
};
use notcho_protocol::component::Color;
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::Spring;
use notcho_protocol::frame::{RenderFrame, Seq};
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect};
use notcho_protocol::manifest::{Category, Presentation};
use notcho_protocol::state::{NotchState, OpenedBy};
use notcho_protocol::tree::{Mode, Slot};
use notcho_protocol::wire::{
    AlertDecision, AlertReason, Arbitration, CompactOwnership, PluginArbitration,
};
use serde_json::{Value as Json, json};

const A: &str = "com.example.a";
const B: &str = "com.example.b";

fn plugin(id: &str, category: Category) -> Plugin {
    Plugin {
        id: id.to_owned(),
        category,
        presentation: Presentation::OnDemand,
        has_page: true,
        may_alert: true,
    }
}

fn frame(plugin: &str, revision: u64, slots: Json) -> RenderFrame {
    let json = json!({ "revision": revision, "slots": slots }).to_string();
    RenderFrame::parse(Seq::default(), plugin, &json, Mode::Dev)
        .unwrap()
        .0
}

fn compact(value: &str) -> Json {
    json!({ "compactLeading": { "type": "Text", "props": { "value": value } } })
}

fn expanded_notch() -> Notch {
    Notch {
        state: NotchState::Expanded {
            opened_by: OpenedBy::User,
            focused: false,
        },
        ..Notch::default()
    }
}

struct Rig {
    stage: Stage,
    clock: Arc<VirtualClock>,
    timers: Arc<ClockScheduler>,
}

impl Rig {
    fn new() -> Self {
        let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
        Self {
            stage: Stage::default(),
            timers: Arc::new(ClockScheduler::new(clock.clone())),
            clock,
        }
    }

    fn now(&self) -> Duration {
        self.clock.monotonic()
    }

    /// Moves the clock on and fires the stage's timers that fell due, as the actor would.
    fn advance(&mut self, by: Duration) -> Staged {
        self.clock.advance(by);
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        let mut staged = Staged::default();
        for id in due {
            let fired = self.stage.on_timer(id, self.now());
            let fired = fired.expect("every timer is the stage's");
            staged.calls.extend(fired.calls);
            staged.replies.extend(fired.replies);
            staged.events.extend(fired.events);
        }
        staged
    }

    fn render(&mut self, plugin: &str, revision: u64, slots: Json) {
        let (now, frame) = (self.now(), frame(plugin, revision, slots));
        self.stage.rendered(frame, now, &*self.timers);
    }

    fn call(&mut self, plugin: &str, id: u64, api: HostApi, args: Json) -> Staged {
        let call = PluginCall {
            id: RequestId(id),
            api,
            args,
        };
        let now = self.now();
        self.stage.serve(plugin, call, now, &*self.timers)
    }

    fn tick(&mut self) -> Staged {
        let now = self.now();
        self.stage.tick(now)
    }
}

/// The render frames among `staged`'s host calls, as (plugin, revision, seq).
fn sent(staged: &Staged) -> Vec<(String, u64, u64)> {
    staged
        .calls
        .iter()
        .map(|call| match call {
            HostCall::Render(frame) => (frame.plugin.clone(), frame.revision, frame.seq.get()),
            other => panic!("not a frame: {other:?}"),
        })
        .collect()
}

/// `plugin`'s answers among `staged`'s replies, as (request id, outcome).
fn answers(staged: &Staged, plugin: &str) -> Vec<(u64, HostOutcome)> {
    staged
        .replies
        .iter()
        .filter(|(to, _)| to == plugin)
        .map(|(_, reply)| (reply.id.0, reply.outcome.clone()))
        .collect()
}

fn ok(value: Json) -> HostOutcome {
    HostOutcome::Ok(value)
}

fn error_name(outcome: &HostOutcome) -> HostErrorName {
    match outcome {
        HostOutcome::Error(error) => error.name,
        HostOutcome::Ok(value) => panic!("resolved {value}"),
    }
}

// ---- Frames ----------------------------------------------------------------------------------

#[test]
fn the_compact_owners_frame_goes_at_once_and_later_ones_coalesce_to_60_a_second() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("1"));
    assert_eq!(sent(&rig.advance(Duration::ZERO)), [(A.to_owned(), 1, 1)]);

    rig.render(A, 2, compact("2"));
    rig.render(A, 3, compact("3"));
    let early = FRAME_INTERVAL - Duration::from_millis(1);
    assert!(rig.advance(early).calls.is_empty(), "held for the interval");
    let staged = rig.advance(Duration::from_millis(1));
    assert_eq!(sent(&staged), [(A.to_owned(), 3, 2)], "merged, next seq");
}

#[test]
fn each_plugins_frame_goes_on_its_own_timer_and_only_the_visible_ones_are_sent() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.stage.add(plugin(B, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("a"));
    rig.render(B, 1, compact("b"));
    let staged = rig.advance(Duration::ZERO);
    assert_eq!(sent(&staged), [(A.to_owned(), 1, 1)], "B owns nothing");
}

#[test]
fn a_frame_for_a_slot_that_isnt_visible_when_it_goes_is_dropped() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.render(A, 1, compact("inactive"));
    assert!(rig.advance(Duration::ZERO).calls.is_empty(), "not active");

    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.stage.show(expanded_notch(), Some(A.to_owned()));
    let both = json!({
        "compactLeading": { "type": "Text", "props": { "value": "c" } },
        "expanded": { "type": "Text", "props": { "value": "e" } },
    });
    rig.render(A, 2, both);
    let staged = rig.advance(FRAME_INTERVAL);
    let [HostCall::Render(frame)] = staged.calls.as_slice() else {
        panic!("one frame: {staged:?}")
    };
    let slots: Vec<Slot> = frame.slots.keys().copied().collect();
    assert_eq!(slots, [Slot::Expanded], "the panel shows only the page");
}

#[test]
fn a_frame_from_a_plugin_that_went_before_its_due_time_is_dropped() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("1"));
    rig.advance(Duration::ZERO);
    rig.render(A, 2, compact("2"));
    rig.stage.gone(A);
    // Back before the old frame's due time: the dead sandbox's frame must not go.
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    assert!(rig.advance(FRAME_INTERVAL).calls.is_empty());
}

#[test]
fn coalescing_carries_across_a_restart_of_the_same_plugin() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("1"));
    rig.advance(Duration::ZERO);
    rig.stage.gone(A);

    // Restarted: a new generation, the same plugin.
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("again"));
    assert!(rig.advance(Duration::from_millis(1)).calls.is_empty());
    let staged = rig.advance(FRAME_INTERVAL);
    assert_eq!(sent(&staged), [(A.to_owned(), 1, 2)]);
}

#[test]
fn a_forgotten_plugin_s_next_frame_goes_at_once() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("1"));
    rig.advance(Duration::ZERO);
    rig.stage.gone(A);
    rig.stage.forget(A);

    // Installed again: a new plugin, with nothing carried over.
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("new"));
    let staged = rig.advance(Duration::ZERO);
    assert_eq!(sent(&staged), [(A.to_owned(), 1, 2)]);
}

#[test]
fn a_forgotten_plugin_may_alert_again_at_once() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Alert));
    rig.call(A, 1, HostApi::NotchExpand, json!({}));
    rig.tick();
    rig.stage.gone(A);
    rig.stage.forget(A);
    rig.stage.add(plugin(A, Category::Alert));
    rig.call(A, 2, HostApi::NotchExpand, json!({}));
    assert_eq!(answers(&rig.tick(), A), [(2, ok(json!(true)))]);
}

#[test]
fn a_set_active_flood_arms_one_flush_timer_per_plugin() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.stage.add(plugin(B, Category::Widget));
    for n in 0..100 {
        rig.call(A, n, HostApi::NotchSetActive, json!(n % 2 == 0));
        rig.call(B, n, HostApi::NotchSetActive, json!(n % 2 == 0));
    }
    rig.clock.advance(Duration::from_secs(1));
    let mut due = 0;
    rig.timers.fire_due(&mut |_| due += 1);
    assert_eq!(due, 2);
}

// ---- notch.setActive, collapse, the rest ---------------------------------------------------

#[test]
fn set_active_makes_the_plugin_the_compact_owner_and_resolves() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    let staged = rig.call(A, 7, HostApi::NotchSetActive, json!(true));
    assert_eq!(answers(&staged, A), [(7, ok(Json::Null))]);
    assert_eq!(rig.stage.registry().compact_owner(), Some(A));

    let staged = rig.call(A, 8, HostApi::NotchSetActive, json!("yes"));
    assert_eq!(
        error_name(&answers(&staged, A)[0].1),
        HostErrorName::TypeError
    );
}

#[test]
fn set_active_over_the_rate_limit_applies_when_the_window_allows() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    for n in 0..10 {
        rig.call(A, n, HostApi::NotchSetActive, json!(n % 2 == 0));
    }
    assert!(
        !rig.stage.registry().is_active(A),
        "ten changes, ending off"
    );
    let staged = rig.call(A, 10, HostApi::NotchSetActive, json!(true));
    assert_eq!(
        answers(&staged, A),
        [(10, ok(Json::Null))],
        "resolves at once"
    );
    assert!(!rig.stage.registry().is_active(A), "held back");
    rig.advance(Duration::from_secs(1));
    assert!(rig.stage.registry().is_active(A), "applied a second later");
}

#[test]
fn collapse_asks_the_state_machine_and_resolves() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    let staged = rig.call(A, 1, HostApi::NotchCollapse, Json::Null);
    assert_eq!(staged.events, [Event::Collapse(A.to_owned())]);
    assert_eq!(answers(&staged, A), [(1, ok(Json::Null))]);
}

fn laptop() -> DisplayInfo {
    let bounds = Rect::new(0.0, 0.0, 1512.0, 982.0).unwrap();
    let notch = Rect::new(653.0, 0.0, 206.0, 32.0).unwrap();
    DisplayInfo::new(
        DisplayId::new("laptop").unwrap(),
        bounds,
        2.0,
        Some(notch),
        37.0,
        true,
    )
    .unwrap()
}

/// The frame and look the stage gives `state` on the laptop, with the default user settings.
fn shape(stage: &Stage, state: NotchState) -> (Rect, NotchAppearance) {
    stage.shape(&laptop(), state, &UserSettings::default())
}

fn background(look: &NotchAppearance) -> Option<Color> {
    look.background.clone()
}

#[test]
fn sizes_and_appearance_are_kept_per_plugin_and_shape_the_owner_s_and_the_page_s_frames() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.stage.add(plugin(B, Category::Widget));
    let (notch_only, look) = shape(&rig.stage, NotchState::Idle);
    assert_eq!(
        notch_only,
        Rect::new(653.0, 0.0, 206.0, 32.0).unwrap(),
        "no owner"
    );
    assert_eq!(background(&look), Some(Color::Hex("#000000".into())));

    let calls = [
        (HostApi::NotchSetCompactSize, json!("small")),
        (
            HostApi::NotchSetExpandedSize,
            json!({ "width": 300, "height": 100 }),
        ),
        (
            HostApi::NotchSetAppearance,
            json!({ "background": "#ff0000" }),
        ),
    ];
    for (id, (api, args)) in (1..).zip(calls) {
        let staged = rig.call(B, id, api, args);
        assert_eq!(answers(&staged, B), [(id, ok(Json::Null))]);
    }
    let (frame, look) = shape(&rig.stage, NotchState::Idle);
    assert_eq!(frame, notch_only, "B doesn't own the notch yet");
    assert_eq!(background(&look), Some(Color::Hex("#000000".into())));

    rig.call(B, 4, HostApi::NotchSetActive, json!(true));
    let (frame, look) = shape(&rig.stage, NotchState::Idle);
    assert_eq!(
        frame,
        Rect::new(605.0, 0.0, 302.0, 32.0).unwrap(),
        "48 pt slots"
    );
    assert_eq!(
        background(&look),
        Some(Color::Hex("#ff0000".into())),
        "kept until it owned"
    );

    let open = expanded_notch().state;
    rig.stage.show(expanded_notch(), Some(A.to_owned()));
    let (panel, _) = shape(&rig.stage, open);
    assert_eq!(panel.size(), panel_size(None), "A's page is medium");
    rig.stage.show(expanded_notch(), Some(B.to_owned()));
    let (panel, _) = shape(&rig.stage, open);
    assert_eq!((panel.width(), panel.height()), (300.0, 100.0), "B's page");

    rig.stage.gone(B);
    rig.stage.add(plugin(B, Category::Widget));
    let (panel, _) = shape(&rig.stage, open);
    assert_eq!(
        panel.size(),
        panel_size(None),
        "a restart starts from the defaults"
    );
}

#[test]
fn sizes_and_appearance_that_dont_parse_are_type_errors() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    let apis = [
        HostApi::NotchSetCompactSize,
        HostApi::NotchSetExpandedSize,
        HostApi::NotchSetAppearance,
    ];
    for (id, api) in (1..).zip(apis) {
        let staged = rig.call(A, id, api, json!("huge"));
        let outcome = &answers(&staged, A)[0].1;
        assert_eq!(error_name(outcome), HostErrorName::TypeError, "{api:?}");
    }
}

#[test]
fn the_user_s_compact_width_and_appearance_apply_under_the_plugin_s() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    let mut user = UserSettings {
        compact_width: 30.0,
        ..UserSettings::default()
    };
    user.appearance.background = Some(Color::Hex("#00ff00".into()));
    let (frame, look) = rig.stage.shape(&laptop(), NotchState::Idle, &user);
    assert_eq!(frame.width(), 206.0 + 60.0, "capped at 30 pt a slot");
    assert_eq!(background(&look), Some(Color::Hex("#00ff00".into())));
}

#[test]
fn stamps_continue_the_render_frames_sequence() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, compact("1"));
    assert_eq!(sent(&rig.advance(Duration::ZERO)), [(A.to_owned(), 1, 1)]);
    assert_eq!(rig.stage.stamp().get(), 2);
}

#[test]
fn a_plugin_has_a_page_once_it_renders_its_expanded_slot() {
    let mut rig = Rig::new();
    rig.stage.add(Plugin {
        has_page: false,
        ..plugin(A, Category::Widget)
    });
    rig.render(A, 1, compact("c"));
    assert!(rig.stage.registry().pages().is_empty(), "compact only");
    rig.render(A, 2, json!({ "expanded": null }));
    assert_eq!(
        rig.stage.registry().pages(),
        [A],
        "an empty page is still a page"
    );
    rig.render(B, 1, json!({ "expanded": null }));
    assert_eq!(rig.stage.registry().pages(), [A], "B isn't loaded");
}

// ---- Alerts ----------------------------------------------------------------------------------

#[test]
fn an_alert_waits_for_the_tick_then_shows_and_resolves_true() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Alert));
    let staged = rig.call(A, 1, HostApi::NotchExpand, json!({ "duration": 6000 }));
    assert_eq!(staged, Staged::default(), "no answer before the tick");

    let staged = rig.tick();
    let granted = Granted {
        plugin: A.to_owned(),
        duration: Duration::from_secs(6),
    };
    assert_eq!(staged.alert, Some(granted));
    assert_eq!(answers(&staged, A), [(1, ok(json!(true)))]);
    assert_eq!(rig.tick(), Staged::default(), "answered once");
}

#[test]
fn an_alert_refused_at_once_resolves_false() {
    let mut rig = Rig::new();
    rig.stage.add(Plugin {
        has_page: false,
        ..plugin(A, Category::Alert)
    });
    rig.render(A, 1, compact("first frame"));
    let staged = rig.call(A, 1, HostApi::NotchExpand, json!({}));
    assert_eq!(answers(&staged, A), [(1, ok(json!(false)))], "no page");
}

#[test]
fn a_queued_alert_expires_after_60_seconds_and_resolves_false() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Alert));
    rig.stage.show(expanded_notch(), None);
    rig.call(A, 1, HostApi::NotchExpand, json!({}));
    let staged = rig.tick();
    assert!(
        staged.alert.is_none() && staged.replies.is_empty(),
        "queued"
    );
    assert!(rig.advance(Duration::from_secs(59)).replies.is_empty());
    let staged = rig.advance(Duration::from_secs(1));
    assert_eq!(answers(&staged, A), [(1, ok(json!(false)))]);
}

#[test]
fn an_alert_whose_plugin_goes_is_dropped_unanswered_and_the_machine_hears_of_it() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Alert));
    rig.stage.show(expanded_notch(), None);
    rig.call(A, 1, HostApi::NotchExpand, json!({}));
    let staged = rig.stage.gone(A);
    assert_eq!(staged.events, [Event::PluginGone(A.to_owned())]);
    assert!(staged.replies.is_empty(), "its sandbox is gone");
    assert_eq!(rig.stage.registry().plugin(A), None);
    rig.stage.show(Notch::default(), None);
    assert_eq!(rig.tick(), Staged::default(), "nothing left to weigh");
}

#[test]
fn an_alert_shown_then_crashing_tells_the_machine_its_plugin_is_gone() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Alert));
    rig.call(A, 1, HostApi::NotchExpand, json!({}));
    assert!(rig.tick().alert.is_some());
    let staged = rig.stage.gone(A);
    assert_eq!(staged.events, [Event::PluginGone(A.to_owned())]);
}

#[test]
fn a_timer_that_isnt_the_stages_is_left_to_others() {
    let mut rig = Rig::new();
    let other = rig.timers.set_timeout(Duration::ZERO);
    let now = rig.now();
    assert!(rig.stage.on_timer(other, now).is_none());
}

#[test]
fn an_api_outside_notch_is_a_type_error() {
    let mut rig = Rig::new();
    let staged = rig.call(A, 1, HostApi::OpenUrl, Json::Null);
    assert_eq!(
        error_name(&answers(&staged, A)[0].1),
        HostErrorName::TypeError
    );
}

#[test]
fn appearance_partials_merge_field_by_field_the_later_winning() {
    let mut rig = Rig::new();
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    let partials = [
        json!({ "background": "#ff0000", "shadow": { "radius": 8, "opacity": 0.5 } }),
        json!({ "background": "#0000ff", "position": "left" }),
        json!({}),
    ];
    for (id, partial) in (2..).zip(partials) {
        rig.call(A, id, HostApi::NotchSetAppearance, partial);
    }
    let (_, look) = shape(&rig.stage, NotchState::Idle);
    assert_eq!(background(&look), Some(Color::Hex("#0000ff".into())));
    assert_eq!(look.shadow.map(|s| s.radius), Some(8.0), "kept");
    assert_eq!(look.position, Some(NotchPosition::Left));
}

#[test]
fn the_spring_is_the_owner_s_then_the_user_s_then_the_default() {
    let mut rig = Rig::new();
    let user = Spring::new(0.5, 0.9);
    let mut look = NotchAppearance::default();
    assert_eq!(rig.stage.spring(&look), Spring::default());
    look.spring = Some(user);
    rig.stage.add(plugin(A, Category::Widget));
    rig.call(
        A,
        1,
        HostApi::NotchSetAppearance,
        json!({ "spring": { "response": 0.2, "dampingFraction": 0.6 } }),
    );
    assert_eq!(rig.stage.spring(&look), user, "A doesn't own the notch");
    rig.call(A, 2, HostApi::NotchSetActive, json!(true));
    assert_eq!(rig.stage.spring(&look), Spring::new(0.2, 0.6));
}

// ---- arbitration, for the simulator's panel (T-1106a) ---------------------------------------------

fn arbitrated(
    plugin: &str,
    compact: CompactOwnership,
    alert: Option<AlertDecision>,
) -> PluginArbitration {
    PluginArbitration {
        plugin: plugin.to_owned(),
        compact,
        alert,
    }
}

#[test]
fn arbitration_names_the_compact_owner_and_each_plugin_s_latest_alert_decision() {
    let mut rig = Rig::new();
    assert_eq!(rig.stage.arbitration(), Arbitration { plugins: vec![] });
    rig.stage.add(plugin(A, Category::Alert));
    rig.stage.add(Plugin {
        has_page: false,
        ..plugin(B, Category::Widget)
    });
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.call(B, 2, HostApi::NotchSetActive, json!(true));
    rig.render(B, 1, compact("b"));
    rig.call(B, 3, HostApi::NotchExpand, json!({}));
    rig.call(A, 4, HostApi::NotchExpand, json!({}));
    let owner = || CompactOwnership::OutRanked(A.to_owned());
    let no_page = AlertDecision::Refused(AlertReason::NoPage);
    assert_eq!(
        rig.stage.arbitration().plugins,
        [
            arbitrated(A, CompactOwnership::Owner, None),
            arbitrated(B, owner(), Some(no_page.clone())),
        ],
        "queued, not weighed yet"
    );
    rig.stage.show(expanded_notch(), None);
    rig.tick();
    let busy = AlertDecision::Waiting(AlertReason::NotchBusy);
    assert_eq!(rig.stage.arbitration().plugins[0].alert, Some(busy));
    rig.stage.show(Notch::default(), None);
    rig.tick();
    assert_eq!(
        rig.stage.arbitration().plugins[0].alert,
        Some(AlertDecision::Shown)
    );
    rig.call(A, 5, HostApi::NotchExpand, json!({}));
    let too_soon = AlertDecision::Refused(AlertReason::TooSoon);
    assert_eq!(rig.stage.arbitration().plugins[0].alert, Some(too_soon));

    rig.stage.gone(B);
    rig.stage.add(plugin(B, Category::Widget));
    assert_eq!(
        rig.stage.arbitration().plugins[1],
        arbitrated(B, CompactOwnership::Inactive, None),
        "a plugin back on the stage starts afresh"
    );
}

#[test]
fn every_reason_reads_as_its_wire_reason() {
    let pairs = [
        (Refusal::NotLoaded.into(), AlertReason::NotLoaded),
        (Refusal::NoPage.into(), AlertReason::NoPage),
        (Refusal::TooSoon.into(), AlertReason::TooSoon),
        (Refusal::AlreadyQueued.into(), AlertReason::AlreadyQueued),
        (Refusal::Expired.into(), AlertReason::Expired),
        (Refusal::Revoked.into(), AlertReason::Revoked),
        (
            Refusal::BelowOwner { owner: A.into() }.into(),
            AlertReason::BelowOwner(A.into()),
        ),
        (Wait::NotchBusy.into(), AlertReason::NotchBusy),
        (Wait::UserPointing.into(), AlertReason::UserPointing),
        (
            Wait::OutRanked { by: A.into() }.into(),
            AlertReason::OutRanked(A.into()),
        ),
        (Wait::FirstFrame.into(), AlertReason::FirstFrame),
    ];
    for (reason, wire) in pairs {
        let reason: AlertReason = reason;
        assert_eq!(reason, wire);
    }
}
