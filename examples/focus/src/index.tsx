import {
  Button,
  type ComponentProps,
  DateText,
  definePlugin,
  Icon,
  notch,
  Overlay,
  ProgressRing,
  persistedStore,
  Slider,
  Spacer,
  Stack,
  Text,
  useEffect,
  useNotchState,
  useState,
  useStore,
} from "@notcho/sdk";
import { countdown, doneTitle, fractionLeft, left } from "./display.ts";
import { focusSession } from "./session.ts";
import { LIMITS, restoreLengths, withLength } from "./settings.ts";
import { DEFAULT_LENGTHS, initial, type Lengths, LONG_BREAK_EVERY, type Phase, status, type Timer } from "./timer.ts";

// The views to the approved design (NOT-155). Colour is never the only signal: each phase has its own icon and title.
const MINUTE = 60_000;
const IDLE = "#8E8E93";
const LOOK: Record<Phase, { title: string; icon: ComponentProps<"Icon">["name"]; color: string }> = {
  work: { title: "Focus", icon: "timer", color: "#FFB547" },
  shortBreak: { title: "Short break", icon: "coffee", color: "#6EE7A0" },
  longBreak: { title: "Long break", icon: "coffee", color: "#7AB8FF" },
};
const ACTIONS = { idle: "Start", running: "Pause", paused: "Resume" } as const;
const PHASES: Phase[] = ["work", "shortBreak", "longBreak"];

// Persisted, so a reload or a restart resumes the session; onLoad's sync checks the stored value first.
const timer = persistedStore<Timer>("timer", initial);
const done = persistedStore<boolean>("done", false);
// The lengths set, checked wherever they are read (a stored value may be another version's).
const lengths = persistedStore<Lengths>("lengths", DEFAULT_LENGTHS);
const session = focusSession(
  timer,
  () => restoreLengths(lengths.get()),
  {
    now: Date.now,
    monotonic: () => performance.now(),
    after(ms, run) {
      const id = setTimeout(run, ms);
      return () => clearTimeout(id);
    },
  },
  {
    done,
    // Long enough to reach its buttons. Refused, expired or not granted, the done state beside the notch says it instead.
    alert: () => void notch.expand({ duration: 8000 }).catch(() => {}),
  },
);

const colorOf = (current: Timer) => (status(current) === "idle" ? IDLE : LOOK[current.phase].color);
/** Whether a phase ran out and the user hasn't acted since: only `true` is, whatever storage held. */
const useDone = () => useStore(done) === true;

function Leading() {
  const current = useStore(timer);
  if (useDone()) return <Icon name="check-circle" color={LOOK[current.phase].color} />;
  const icon = status(current) === "paused" ? "pause" : LOOK[current.phase].icon;
  return <Icon name={icon} color={colorOf(current)} />;
}

function Trailing() {
  const current = useStore(timer);
  if (useDone()) return <Text weight="medium" color={LOOK[current.phase].color} value="Done" />;
  const color = colorOf(current);
  if (current.endsAt !== null) return <DateText date={current.endsAt} style="timer" countsDown weight="medium" color={color} />;
  return <Text weight="medium" color={color} tabularDigits value={countdown(current.remaining)} />;
}

/** Re-renders every second while `on`, so the ring follows the countdown the host draws. */
function useEverySecond(on: boolean) {
  const [, setTick] = useState(0);
  useEffect(() => {
    if (!on) return;
    const id = setInterval(() => setTick((tick) => tick + 1), 1000);
    return () => clearInterval(id);
  }, [on]);
}

function Dial({ current }: { current: Timer }) {
  const state = status(current);
  const subtitle = state === "idle" ? `${current.length / MINUTE} min` : state === "paused" ? "paused" : "left";
  return (
    <Overlay>
      <ProgressRing value={fractionLeft(current, Date.now())} size={150} lineWidth={8} color={colorOf(current)} />
      <Stack align="center" spacing={2}>
        {/* Running or stopped, the countdown looks the same; a DateText's digits are tabular by default. */}
        {current.endsAt !== null ? (
          <DateText date={current.endsAt} style="timer" countsDown textStyle="largeTitle" weight="semibold" color={colorOf(current)} />
        ) : (
          <Text style="largeTitle" weight="semibold" color={colorOf(current)} tabularDigits value={countdown(left(current, Date.now()))} />
        )}
        <Text style="caption" color="secondary" value={subtitle} />
      </Stack>
    </Overlay>
  );
}

function Cycle({ current }: { current: Timer }) {
  const color = colorOf(current);
  const line =
    current.phase === "longBreak"
      ? `${LONG_BREAK_EVERY} of ${LONG_BREAK_EVERY} done`
      : `${current.cycle} of ${LONG_BREAK_EVERY} before the long break`;
  return (
    <Stack direction="row" spacing={6} align="center">
      {Array.from({ length: LONG_BREAK_EVERY }, (_, i) => (
        // The text next to the dots says the same for VoiceOver.
        <Icon key={String(i)} name={i < current.cycle ? "circle-filled" : "circle"} size={8} color={color} accessibilityHidden />
      ))}
      <Text style="footnote" color="secondary" value={line} />
    </Stack>
  );
}

/** The primary action, then Skip and Reset; once a phase has run out, the next phase's start and Not now. */
function Actions({ current }: { current: Timer }) {
  const state = status(current);
  const color = LOOK[current.phase].color;
  if (useDone())
    return (
      <Stack direction="row" spacing={8}>
        <Button label={current.phase === "work" ? "Start focus" : "Start break"} variant="primary" color={color} onPress={session.start} />
        <Button
          label="Not now"
          variant="plain"
          onPress={() => {
            session.dismiss();
            void notch.collapse();
          }}
        />
      </Stack>
    );
  return (
    <Stack direction="row" spacing={8}>
      <Button label={ACTIONS[state]} variant="primary" color={color} onPress={state === "running" ? session.pause : session.start} />
      <Button label="Skip" variant="plain" onPress={session.skip} />
      <Button label="Reset" variant="plain" onPress={session.reset} />
    </Stack>
  );
}

function Main({ current, openSettings }: { current: Timer; openSettings: () => void }) {
  const state = status(current);
  const title = useDone()
    ? doneTitle(current)
    : state === "idle" && current.phase === "work"
      ? "Ready to focus"
      : LOOK[current.phase].title;
  return (
    <Stack direction="row" spacing={24} align="center" padding={20}>
      <Dial current={current} />
      <Stack spacing={12} grow={1}>
        <Stack direction="row" align="center">
          <Text style="title" weight="semibold" color={colorOf(current)} value={title} />
          <Spacer />
          <Button icon="settings" variant="plain" accessibilityLabel="Settings" onPress={openSettings} />
        </Stack>
        <Cycle current={current} />
        <Actions current={current} />
      </Stack>
    </Stack>
  );
}

/** A slider for each length, kept as it moves; the session takes it in a phase not started (`retime`). */
function Settings({ close }: { close: () => void }) {
  const set = restoreLengths(useStore(lengths));
  return (
    <Stack spacing={10} padding={20}>
      <Stack direction="row" align="center">
        <Text style="headline" value="Settings" />
        <Spacer />
        <Button label="Done" variant="plain" onPress={close} />
      </Stack>
      {PHASES.map((phase) => (
        <Stack key={phase} direction="row" spacing={12} align="center">
          <Text width={90} value={LOOK[phase].title} />
          <Slider
            value={set[phase] / MINUTE}
            min={LIMITS[phase].min}
            max={LIMITS[phase].max}
            step={1}
            grow={1}
            accessibilityLabel={LOOK[phase].title}
            onChange={(value) => lengths.set(withLength(restoreLengths(lengths.get()), phase, value))}
          />
          <Text width={56} color="secondary" value={`${set[phase] / MINUTE} min`} />
        </Stack>
      ))}
    </Stack>
  );
}

function Expanded() {
  const current = useStore(timer);
  const [settings, setSettings] = useState(false);
  const notchState = useNotchState();
  // Only while the ring is on screen: a running session in a closed notch sends no frame a second.
  useEverySecond(current.endsAt !== null && notchState === "expanded");
  return settings ? <Settings close={() => setSettings(false)} /> : <Main current={current} openSettings={() => setSettings(true)} />;
}

export default definePlugin({
  compact: { leading: Leading, trailing: Trailing },
  expanded: Expanded,
  compactSize: "medium",
  expandedSize: "medium",
  onLoad() {
    // Beside the notch only while a session runs or is paused; idle, the plugin gives the compact slots up (§9.3).
    // Done (a phase ran out, and the user hasn't acted since) holds them too, so a refused or expired alert still shows.
    const claim = () => void notch.setActive(status(timer.get()) !== "idle" || done.get() === true);
    timer.subscribe(claim);
    done.subscribe(claim);
    lengths.subscribe(() => session.sync());
    session.sync();
    claim();
  },
});
