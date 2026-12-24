//! Heap (64 MB) and stack (512 KB) limits (spec §13.2, ADR 0005). The CPU limit is off here, so
//! runaway allocation reaches the heap limit however slow the machine.

mod common;

use common::{
    call, call_with, load, load_of, start, start_loading, stopped, threw, without_cpu_limit,
};
use notcho_sandbox::{JobError, Outbound};
use serde_json::json;

fn load_quickjs(bundle: &str) -> Result<(), JobError> {
    load(&without_cpu_limit(), bundle).1
}

const STACK_OVERFLOW: &str = "Maximum call stack size exceeded";

// ---- Heap ----------------------------------------------------------------------------------------

#[test]
fn one_allocation_past_the_limit_runs_out_of_memory() {
    for allocation in [
        "new ArrayBuffer(200 * 1024 * 1024)",
        "'x'.repeat(1e8)",
        "'x'.repeat(64 * 1024 * 1024).length + 'y'.repeat(64 * 1024 * 1024).length",
        "new Array(2 ** 25).fill(0)",
    ] {
        assert_eq!(
            load_quickjs(&format!(
                "globalThis.keep = {allocation}; export default {{}};"
            )),
            Err(JobError::OutOfMemory),
            "{allocation}"
        );
    }
}

#[test]
fn many_small_allocations_run_out_of_memory() {
    assert_eq!(
        load_quickjs("const all = []; for (;;) all.push({ a: [1, 2, 3] }); export default {};"),
        Err(JobError::OutOfMemory)
    );
}

#[test]
fn just_under_the_limit_is_fine() {
    assert_eq!(
        load_quickjs("globalThis.keep = new ArrayBuffer(48 * 1024 * 1024); export default {};"),
        Ok(())
    );
}

#[test]
fn a_plugin_cannot_catch_running_out_of_memory() {
    // QuickJS-NG makes every InternalError, "out of memory" included, uncatchable.
    assert_eq!(
        load_quickjs(
            "try { globalThis.keep = new ArrayBuffer(200 * 1024 * 1024); } catch {}
             export default {};"
        ),
        Err(JobError::OutOfMemory)
    );
}

#[test]
fn memory_comes_back_when_the_plugin_drops_its_references() {
    let (plugin, _) = load(
        &without_cpu_limit(),
        "let kept = null;
         export default {
           grow() { kept = new ArrayBuffer(40 * 1024 * 1024); },
           release() { kept = null; },
         };",
    );
    assert_eq!(call(&*plugin, "grow"), Ok(()));
    assert_eq!(call(&*plugin, "release"), Ok(()));
    assert_eq!(call(&*plugin, "grow"), Ok(()), "the first 40 MB was freed");
}

#[test]
fn after_running_out_of_memory_the_plugin_is_crashed_and_others_keep_running() {
    let engine = without_cpu_limit();
    let (greedy, _) = load(
        &engine,
        "export default { grow() { globalThis.keep = 'x'.repeat(1e8); }, ping() {} };",
    );
    let (neighbour, _) = load(&engine, "export default { ping() {} };");
    assert_eq!(call(&*greedy, "grow"), Err(JobError::OutOfMemory));
    assert_eq!(call(&*greedy, "ping"), Err(JobError::Crashed));
    assert_eq!(call(&*neighbour, "ping"), Ok(()));
}

#[test]
fn running_out_of_memory_in_a_microtask_crashes_the_plugin() {
    let (plugin, _) = load(
        &without_cpu_limit(),
        "export default {
           grow() { queueMicrotask(() => { const all = []; for (;;) all.push([0]); }); },
         };",
    );
    assert_eq!(call(&*plugin, "grow"), Err(JobError::OutOfMemory));
    assert_eq!(call(&*plugin, "grow"), Err(JobError::Crashed));
}

#[test]
fn a_thrown_null_counts_as_out_of_memory() {
    // QuickJS throws null when it can't even allocate the error (ADR 0005).
    assert_eq!(
        load_quickjs("throw null; export default {};"),
        Err(JobError::OutOfMemory)
    );
}

/// A counter that renders each press twice, at once and after a 0 ms timer, as the SDK batches
/// renders, then can try to take most of the 64 MB heap. `LEAK` is code each press runs.
const PRESSES: &str = "
let host;
let presses = 0;
const leaked = [];
const frame = (revision) => ({
  revision,
  slots: { expanded: { type: 'Button', props: { label: `pressed ${presses}` }, handlers: { onPress: `1.${revision}` } } },
});
export default {
  onLoad(h) { host = h; host.render(frame(1)); },
  press() {
    presses += 1;
    host.render(frame(2 * presses));
    setTimeout(() => host.render(frame(2 * presses + 1)), 0);
    LEAK;
  },
  grow() { globalThis.keep = new ArrayBuffer(60 * 1024 * 1024); },
};
";

/// Presses `presses` times, then takes 60 MB, which fits only if the presses left under about
/// 4 MB behind: 200 B each, half what the bench lane suspected (T-1864).
fn grow_after_pressing(leak: &str, presses: usize) -> Result<(), JobError> {
    let (plugin, loaded, sent) = start(&without_cpu_limit(), &PRESSES.replace("LEAK", leak));
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*plugin, "onLoad"), Ok(()));
    for _ in 0..presses {
        assert_eq!(call(&*plugin, "press"), Ok(()));
    }
    let grown = call(&*plugin, "grow");
    drop(plugin);
    let renders = stopped(&sent)
        .into_iter()
        .filter(|message| matches!(message, Outbound::Render { .. }))
        .count();
    assert_eq!(renders, 1 + 2 * presses, "every press rendered twice");
    grown
}

#[test]
fn rendering_on_every_press_keeps_no_memory() {
    assert_eq!(grow_after_pressing("", 20_000), Ok(()));
}

#[test]
fn memory_kept_on_every_press_would_be_caught() {
    assert_eq!(
        grow_after_pressing("leaked.push('x'.repeat(200) + presses)", 20_000),
        Err(JobError::OutOfMemory)
    );
}

// ---- Stack ---------------------------------------------------------------------------------------

#[test]
fn deep_recursion_overflows_the_stack_without_crashing() {
    let (plugin, loaded) = load(
        &without_cpu_limit(),
        "export default { recurse() { const f = () => f() + 1; f(); }, ping() {} };",
    );
    assert_eq!(loaded, Ok(()));
    let message = threw(call(&*plugin, "recurse"));
    assert!(message.contains(STACK_OVERFLOW), "{message}");
    assert_eq!(
        call(&*plugin, "ping"),
        Ok(()),
        "a stack overflow isn't a crash"
    );
}

#[test]
fn a_plugin_can_catch_its_own_stack_overflow() {
    assert_eq!(
        load_quickjs(
            "const f = () => f() + 1;
             let caught = '';
             try { f(); } catch (e) { caught = String(e); }
             if (!caught.includes('Maximum call stack size exceeded')) throw new Error(caught);
             export default {};"
        ),
        Ok(())
    );
}

#[test]
fn deep_structures_overflow_the_stack_without_crashing() {
    for overflow in [
        "JSON.parse('['.repeat(1e5) + ']'.repeat(1e5))",
        "let a = []; for (let i = 0; i < 1e5; i++) a = [a]; JSON.stringify(a)",
        "let p = {}; for (let i = 0; i < 1e5; i++) p = new Proxy(p, {}); p.x",
    ] {
        let message = threw(load_quickjs(&format!("{overflow}; export default {{}};")));
        assert!(message.contains(STACK_OVERFLOW), "{overflow}: {message}");
    }
}

#[test]
fn moderate_recursion_is_fine() {
    // On overflow it reports how deep it got, so a platform with bigger frames says by how much.
    assert_eq!(
        load_quickjs(
            "let deepest = 0;
             const f = (n) => { deepest = Math.max(deepest, n); return n < 400 ? f(n + 1) : n; };
             try { f(0); } catch { throw `overflowed at depth ${deepest}`; }
             export default {};"
        ),
        Ok(())
    );
}

#[test]
fn native_code_called_at_the_deepest_js_frame_has_room() {
    // Each level does its native work after the deeper call overflowed; work that overflows
    // throws to the level above, which tries again. So it runs as deep as the JS limit allows, and
    // the Rust it calls (bridge, serde_json, source map, logger) lives on the thread's headroom.
    let mut load = load_of(
        "let host;
         const nested = (n) => (n === 0 ? 0 : [nested(n - 1)]);
         const work = () => {
           host.render(nested(120));
           host.call('notch.setActive', nested(120));
           console.error(new Error('deep'));
           structuredClone(nested(120));
         };
         const deep = (n) => { try { return deep(n + 1); } catch { work(); return n; } };
         export default { onLoad(h) { host = h; }, run() { return deep(0) > 100; } };",
        &[],
    );
    load.source_map = Some(r#"{"version":3,"sources":["a.ts"],"mappings":"AAAA"}"#.to_owned());
    let (plugin, loaded, _sent) = start_loading(&without_cpu_limit(), load);
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*plugin, "onLoad"), Ok(()));
    assert_eq!(call_with(&*plugin, "run", vec![]), Ok(json!(true)));
}
