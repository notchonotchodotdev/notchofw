# Focus

A Pomodoro timer for the notch: 25-minute work sessions, a 5-minute break after each, and a 15-minute break after every fourth, or the lengths you set. It keeps time across sleep, clock changes and reloads.

## What it shows

Each phase has its own colour, icon and title, so colour is never the only signal: focus is amber (`#FFB547`) with a timer, a short break green (`#6EE7A0`) and a long break blue (`#7AB8FF`), each with a cup. A phase not yet started is grey (`#8E8E93`).

- **Beside the notch** (medium, 80 pt each side): the phase's icon on the left, a pause glyph while paused; the time left on the right, a live countdown while running. The plugin asks for these slots only while a session runs or is paused, or is done; idle, it gives them up. Done, a phase ran out and nothing has been done since: a check and "Done" in the next phase's colour.
- **The panel** (medium, 480 × 200 pt): on the left a ring of the time left, with the countdown and "left", "paused" or the phase's length under it. On the right the phase's title ("Ready to focus" before the first session starts), a gear for the settings, four dots for the work sessions done before the long break ("1 of 4 before the long break", "4 of 4 done" on the long break), and the buttons: Start, Pause or Resume, then Skip and Reset.
- **Settings**, behind the gear: a slider for each length (focus 5–60 minutes, short break 1–30, long break 5–45), and Done to go back. The lengths are kept across restarts. A new length applies to the next phase: a session running or paused keeps its own, and one not started yet takes it at once.
- **The alert**: when a phase runs out on its own (not when it is skipped or reset), the plugin asks to open the panel for 8 seconds. Focus is in the `alert` category, so it declares `notch.alert`. The panel says what ran out ("Focus done · 1 of 4", "Break done"), with Start break or Start focus, which starts the next phase, and Not now, which leaves it waiting and closes the panel. notcho may hold the alert back while the panel is open, refuse it (one alert per 30 seconds) or drop it after a minute's wait; the done state beside the notch stays either way, until you act, and across a restart.

## Run it

Set up the repository first ([Getting started](../../docs/getting-started.md), steps 1 and 2), then:

```bash
cd examples/focus
bun run dev       # the simulator: click the notch, then Start
bun run test      # every test: the model's and the plugin's, against the real core
bun run build     # type-check, bundle to dist/ and validate
bun run pack      # dev.notcho.examples.focus-1.0.0.notchoplugin
```

## How it is built

The plugin has four files, so most of its logic runs without the sandbox:

- **`src/timer.ts`: the model.** Pure functions of the timer and the wall-clock time: `start` (which also resumes), `pause`, `skip`, `reset`, `tick`, `retime` and `restore`, the lengths given to those that make a phase. There are no timers or globals in it. Each timer keeps the length it was made with. A running phase is stored as the time it ends, never as a count of ticks. A stopped phase keeps the milliseconds left. When a phase ends or is skipped, the next one waits for Start. Skipping a work session counts it toward the long break.
- **`src/session.ts`: the timer in a store.** `focusSession(store, lengths, clock, ending)` wraps each action. When its check finds a running phase at its end, it sets `ending.done` and calls `ending.alert`; any action of the user's clears done. Before it acts, it brings the timer up to date, so an end missed during sleep counts first. While the timer runs, one timeout reads the clock at least every second.
- **`src/settings.ts`: the lengths.** Each length's range, a stored length checked on its own (one out of range, or not a whole number of minutes, takes its default), and a slider's minutes turned into a length.
- **`src/display.ts`: what the views show.** The time left, the ring's fraction, the `mm:ss` text and the done title, as pure functions.
- **`src/index.tsx`: the entry and the views.** `persistedStore`s hold the timer, the done state and the lengths, so a reload resumes the session. `Date.now` and `setTimeout` are the clock. `onLoad` calls `sync`, which checks the stored value and finishes a session that ended while the plugin was unloaded.

### Time

- **Sleep.** Plugin timers count time asleep. If a session's end passes while the Mac sleeps, the overdue timeout fires on wake and the session completes then.
- **Clock changes.** The end is a wall-clock time. That is what the `DateText` countdown counts down to, and what storage keeps across restarts. When the clock moves, the end moves with the countdown. Moved forward past the end, the session ends within a second.
- **Render timing.** When a check ends a phase, the new panel arrives 4 ms later. The SDK renders in a 0 ms timeout, and deep in the chain of checks that timeout is held back to 4 ms, as in browsers. The tests allow for this delay.

## Tests

- **`test/*.test.ts`** unit-test the model, the session (with a fake clock) and what the views show. Vitest runs them in `bun run test`, and they count toward the repository's coverage and mutation gates. `notcho test` runs them too, because Bun's test runner accepts `vitest` imports.
- **`src/views.test.tsx`** checks each view state: the compact slots idle, focusing, on a break and paused; the panel idle, running, paused and on each break; the settings and Done; the lengths at their limits, kept, corrupt, and changed mid-session; the done state; and the buttons with virtual time.
- **`src/index.test.tsx`** runs the whole plugin in the real core and sandbox with `@notcho/test` and virtual time: `advanceTime`, `setClock`, `sleep` and `wake`, and seeded `storage` for reloads; and the alert: shown, queued while the panel is open, refused, expired, and its actions.

`src/index.tsx` runs only in the sandbox, so V8 coverage can't measure it. It is on the [coverage allowlist](../../coverage-allowlist.md), and `notcho test` covers it.
