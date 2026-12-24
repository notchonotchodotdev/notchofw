# Focus

A Pomodoro timer for the notch: 25-minute work sessions, a 5-minute break after each, and a 15-minute break after every fourth. It keeps time across sleep, clock changes and reloads.

For now it has the timer model and a placeholder panel (a label, a countdown and Start, Skip and Reset buttons). The real compact and expanded views come later.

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

The plugin has three files, so most of its logic runs without the sandbox:

- **`src/timer.ts`: the model.** Pure functions of the timer and the wall-clock time: `start` (which also resumes), `pause`, `skip`, `reset`, `tick` and `restore`. There are no timers or globals in it. A running phase is stored as the time it ends, never as a count of ticks. A stopped phase keeps the milliseconds left. When a phase ends or is skipped, the next one waits for Start. Skipping a work session counts it toward the long break.
- **`src/session.ts`: the timer in a store.** `focusSession(store, clock)` wraps each action. Before it acts, it brings the timer up to date, so an end missed during sleep counts first. While the timer runs, one timeout reads the clock at least every second.
- **`src/index.tsx`: the entry.** A `persistedStore` holds the timer, so a reload resumes the session. `Date.now` and `setTimeout` are the clock. `onLoad` calls `sync`, which checks the stored value and finishes a session that ended while the plugin was unloaded.

### Time

- **Sleep.** Plugin timers count time asleep. If a session's end passes while the Mac sleeps, the overdue timeout fires on wake and the session completes then.
- **Clock changes.** The end is a wall-clock time. That is what the `DateText` countdown counts down to, and what storage keeps across restarts. When the clock moves, the end moves with the countdown. Moved forward past the end, the session ends within a second.
- **Render timing.** When a check ends a phase, the new panel arrives 4 ms later. The SDK renders in a 0 ms timeout, and deep in the chain of checks that timeout is held back to 4 ms, as in browsers. The tests allow for this delay.

## Tests

- **`test/*.test.ts`** unit-test the model and the session with a fake clock. Vitest runs them in `bun run test`, and they count toward the repository's coverage and mutation gates. `notcho test` runs them too, because Bun's test runner accepts `vitest` imports.
- **`src/index.test.tsx`** runs the whole plugin in the real core and sandbox with `@notcho/test` and virtual time: `advanceTime`, `setClock`, `sleep` and `wake`, and seeded `storage` for reloads.

`src/index.tsx` runs only in the sandbox, so V8 coverage can't measure it. It is on the [coverage allowlist](../../coverage-allowlist.md), and `notcho test` covers it.
