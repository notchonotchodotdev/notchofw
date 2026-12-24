# 0004. Timers across sleep, without App Nap prevention

- **Status:** Accepted
- **Date:** 2026-12-22
- **Ticket:** NOT-9 (S-3)

## Context

Notcho is an `LSUIElement` app. Its core schedules timers with tokio (spec §3.2, `Scheduler` port); plugins use `setTimeout` and alerts (§9.4); the host redraws `DateText` every second. Two things could make timers wrong: App Nap, which can throttle the timers of an app that isn't visible, and system sleep. The spec planned to prevent App Nap while an alert is due within a minute (§15.4), pending this spike.

Spike S-3 built a throwaway sandboxed `LSUIElement` probe (bundle `dev.notchonotcho.spike.s3`) with a `.statusBar` panel. It measured two kinds of timer:

- A background thread waiting on `kevent` with a timeout, which is how tokio's driver waits on macOS.
- A main-run-loop `Timer`.

Runs were on macOS 27.2 with App Nap enabled (no `NSAppSleepDisabled` override).

**App Nap.** 1 s ticks, lateness against schedule:

| Phase                         | Length  | `kevent` median / max | `Timer` median / max |
| ----------------------------- | ------- | --------------------- | -------------------- |
| Panel visible                 | 2.5 min | 1.0 / 1.9 ms          | 1.1 / 1.1 ms         |
| Panel hidden                  | 2.5 min | 1.0 / 1.6 ms          | 1.1 / 1.1 ms         |
| Panel hidden, `beginActivity` | 2.5 min | 1.0 / 5.1 ms          | 1.1 / 1.2 ms         |
| Panel hidden                  | 10 min  | 1.0 / 4.4 ms          | 1.1 / 2.1 ms         |

During the 10-minute hidden run the process priority stayed at 46 in all 20 samples. A napped process drops to background priority, so the app was never napped.

**Sleep.** A new 90 s timer started every 20 s; the Mac then slept for about 64 s (twice, by hand):

| Timer                               | Spanned the sleep                                        | Did not span it |
| ----------------------------------- | -------------------------------------------------------- | --------------- |
| `kevent` timeout (tokio)            | fired after 153.9 s of real time: **late by the sleep**  | 90.0 s          |
| `DispatchSource` on a wall deadline | 90.0 s, or at wake if it fell due during sleep (107.3 s) | 90.0 s          |

- Across the sleep, `CLOCK_UPTIME_RAW` (`mach_absolute_time`, what Rust's `Instant` and tokio use on macOS) moved 8 s while `CLOCK_MONOTONIC_RAW` (`mach_continuous_time`) moved 74 s. The uptime clock stops while the Mac sleeps.
- `NSWorkspace.didWakeNotification` arrived promptly, after the overdue wall-clock timer.

## Decision

We will keep deadlines on a clock that counts sleep, and use tokio timers only to wake the core up.

- The `Clock` port's monotonic time counts sleep: `mach_continuous_time` on macOS. Each other host picks its own sleep-counting clock in its adapter.
- The `Scheduler` stores every deadline in that clock's time. On `did-wake` it fires every deadline that has passed, in deadline order, and re-arms the rest. A `setInterval` that missed several ticks fires once.
- **Update (NOT-28):** the waker is the core actor's condition-variable wait with a timeout, not a tokio timer. It waits on the same uptime-based clock, so the rule is unchanged: it only wakes the core, deadlines stay in sleep-counting time, and the did-wake event wakes the actor after a sleep.
- **Update (NOT-350):** a wait can end late by a share of its length: macOS coalesced a 16.5 ms wait to 24.75 ms in a latency tier 2 process, so render frames went every ~22.5 ms. The actor waits two thirds of the time left at a time and the last millisecond whole, which keeps deadlines within half a millisecond.
- **Update (NOT-359):** on Windows a condition-variable wait ends on the system timer tick, 15.6 ms by default: on a GitHub Windows runner a 0.5 ms wait took 13.6 ms (median) while `thread::sleep`, a high-resolution waitable timer, took 1.0 ms, and back-to-back frames came 27.4 ms apart (median; p99 31.9 ms) instead of 16.7. While the next deadline is under 100 ms away the actor holds `timeBeginPeriod(1)`, per process since Windows 10 2004, and ends it after: frames then came 17.4 ms apart (p99 18.6 ms). A waitable timer would need the actor to wait on handles instead of a condition variable, and so a new inbox and new loom models; the 1 ms resolution costs power only near a deadline. Windows 11 ignores the request while the process's windows are all hidden. Linux needs nothing (16.7 ms, p99 16.8 ms).
- The core does not prevent App Nap. No App Nap was seen, even hidden for 10 minutes, and the wake check covers correctness anyway: a late timer can fire late, but never lost or out of order.

## Alternatives considered

- **Trust tokio timers as they are**: rejected. A 25-minute Focus session with 10 minutes of sleep in it would end 10 minutes late.
- **Wall-clock deadlines**: rejected. The wall clock jumps when the user or NTP changes the time; the sleep-counting monotonic clock doesn't.
- **`beginActivity` while an alert is due within a minute**: dropped. It solved a problem the spike didn't find, and adds an assertion to manage.

## Consequences

- Spec §3.2 and §8.2 state that the monotonic clock counts sleep, and §15.4 drops App Nap prevention.
- `Clock` and `Scheduler` (T-301, T-302) and the event loop's timers (T-605) gain sleep cases with the virtual clock: a deadline that falls due during sleep fires once on wake, several fire in order, and an interval that missed ticks fires once.
- Not tested: a signed release build (App Nap could treat it differently from this ad-hoc-signed probe), a built-in display, and long sleeps. The hardware performance check (T-1407) re-measures timer lateness with the panel hidden for 10 minutes.
