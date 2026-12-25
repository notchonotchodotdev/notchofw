// The runtime-parity plugin (T-714): bundled with the SDK, it runs in QuickJS and in Node, driven by steps.json, and
// both must send the same frames and calls. It touches each part of the runtime: load info, the first frame, events,
// stores, batching, timers, host calls (resolved and rejected), notch state, format helpers, context, useReducer, memo
// and a deep tree.
import {
  Button,
  type Child,
  clipboard,
  createContext,
  definePlugin,
  format,
  memo,
  PermissionDeniedError,
  Stack,
  store,
  Text,
  useContext,
  useEffect,
  useNotchState,
  useReducer,
  useState,
  useStore,
} from "@notcho/sdk";

/** Levels below the root `Stack`: with the root and the bottom `Text`, the deepest tree the core accepts (32, §10.2). */
const DEEPEST_VALID = 30;
/**
 * A tree of 60: about twice as deep, and near the most the bridge can send (a frame is a JSON snapshot of at most 128
 * levels, and each tree level is a node and its children array). The reconciler's stack per level must leave room.
 */
const HEADROOM = 58;

const clicks = store(0);
const depth = store(DEEPEST_VALID);
let loadedWith = "";

/** One `Stack` per level, each inside its own component, so every level costs a component and a node. */
function Level({ below }: { below: number }): Child {
  return below === 0 ? (
    <Text>bottom</Text>
  ) : (
    <Stack>
      <Level below={below - 1} />
    </Stack>
  );
}

const Label = createContext("no provider");

function Labelled(): Child {
  return <Text>{useContext(Label)}</Text>;
}

/** A consumer that renders again only when the provider's value changes. */
const MemoLabelled = memo(Labelled);

let memoRenders = 0;
/** A memo component with no props: it renders once per mount, however often its parent does. */
const Rendered = memo(function Rendered(): Child {
  memoRenders++;
  return <Text>{`memo renders ${memoRenders}`}</Text>;
});

/** A reducer state given to its children through a provider, next to a consumer with no provider above it. */
function Tally(): Child {
  const [n, add] = useReducer(
    (total: number, by: number) => total + by,
    1,
    (start) => start * 10,
  );
  return (
    <Stack>
      <Label.Provider value={`tally ${n}`}>
        <Button label="tally" onPress={() => add(5)} />
        <Labelled />
      </Label.Provider>
      <Labelled />
      <Label.Provider value={`tally ${n}`}>
        <MemoLabelled />
      </Label.Provider>
      <Rendered />
    </Stack>
  );
}

function Expanded(): Child {
  const count = useStore(clicks);
  const levels = useStore(depth);
  const state = useNotchState();
  const [a, setA] = useState(0);
  const [b, setB] = useState(0);
  const [ticked, setTicked] = useState(false);
  const [copied, setCopied] = useState("not yet");
  useEffect(() => {
    const timer = setTimeout(() => setTicked(true), 10);
    return () => clearTimeout(timer);
  }, []);
  const copy = () =>
    clipboard.writeText("hi").then(
      () => setCopied("ok"),
      (error: Error) => setCopied(`${error.name} ${error instanceof PermissionDeniedError}`),
    );
  return (
    <Stack>
      <Text>{`${loadedWith}; clicks ${count}; a ${a} b ${b}; ticked ${ticked}; copied ${copied}; ${state}`}</Text>
      <Text format={format.number(0.25, { style: "percent" })} />
      <Button label="inc" onPress={() => clicks.set((n) => n + 1)} />
      <Button
        label="both"
        onPress={() => {
          setA(a + 1);
          setB(b + 1);
        }}
      />
      <Button label="copy" onPress={copy} />
      <Button label="deeper" onPress={() => depth.set(HEADROOM)} />
      <Tally />
      <Level below={levels} />
    </Stack>
  );
}

export default definePlugin({
  expanded: Expanded,
  onLoad(ctx) {
    loadedWith = `${ctx.plugin.id} ${ctx.platform} ${ctx.environment} macOS ${ctx.isMacOS} ${ctx.hostVersion} haptics ${ctx.supports("haptics")}`;
  },
});
