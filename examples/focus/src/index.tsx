import { Button, DateText, definePlugin, persistedStore, Stack, Text, useStore } from "@notcho/sdk";
import { focusSession } from "./session.ts";
import { initial, type Phase, status, type Timer } from "./timer.ts";

// A placeholder view: the real compact and expanded views come with the approved design (NOT-155, NOT-156).
const LABELS: Record<Phase, string> = { work: "Work", shortBreak: "Short break", longBreak: "Long break" };
const ACTIONS = { idle: "Start", running: "Pause", paused: "Resume" } as const;

// Persisted, so a reload or a restart resumes the session; onLoad's sync checks the stored value first.
const timer = persistedStore<Timer>("timer", initial);
const session = focusSession(timer, {
  now: Date.now,
  after(ms, run) {
    const id = setTimeout(run, ms);
    return () => clearTimeout(id);
  },
});

function Expanded() {
  const current = useStore(timer);
  const state = status(current);
  return (
    <Stack spacing={8} padding={16}>
      <Text style="headline">{LABELS[current.phase]}</Text>
      {current.endsAt !== null && <DateText date={current.endsAt} style="timer" countsDown />}
      <Stack direction="row" spacing={8}>
        <Button label={ACTIONS[state]} onPress={state === "running" ? session.pause : session.start} />
        <Button label="Skip" onPress={session.skip} />
        <Button label="Reset" onPress={session.reset} />
      </Stack>
    </Stack>
  );
}

export default definePlugin({ expanded: Expanded, onLoad: session.sync });
